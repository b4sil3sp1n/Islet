import AppKit
import OSLog
import Combine
import SwiftUI

/// Owns the notch panel: positions it over the notch, resizes it to fit the island,
/// translates pointer / click / swipe events into view-model intents.
///
/// Performance notes:
/// - The window is only as large as the island (plus room for its shadow), so the
///   rest of the menu bar stays clickable and nothing is composited needlessly.
/// - Pointer tracking relies on an `NSTrackingArea` (events only while the cursor
///   is over the window) instead of a global mouse-move monitor.
@MainActor
final class NotchWindowController {
    private static let log = Logger(subsystem: "io.github.islet.Islet", category: "window")
    private let viewModel: NotchViewModel
    private let panel = NotchPanel()
    private let container = NotchContainerView()

    private var screen: NSScreen?
    private var currentSize: CGSize = .zero
    private var shrinkWork: DispatchWorkItem?
    private var monitors: [Any] = []
    private var cancellables = Set<AnyCancellable>()
    private var delegatedToLockScreen = false
    private var appBeforeTyping: NSRunningApplication?
    /// Where a press started in another app while the island was open (nil once it's a drag).
    private var outsidePressLocation: NSPoint?

    /// Files dragged toward the island (see `FileDropCatcher`).
    private lazy var dropCatcher = FileDropCatcher(level: panel.level)
    /// Drag pasteboard's change count when the mouse button went down in another app.
    private var dragPasteboardBaseline: Int?
    private var fileDragTask: Task<Void, Never>?
    private var fileDragActive = false
    private var fileDragInZone = false
    private var fileDropDelivered = false

    private var scrollAccumulation: CGSize = .zero
    private var scrollGestureConsumed = false
    private var scrollGestureStartedInHeader = false
    private var scrollGestureStartedOverPlayer = false
    private var scrollGestureStartedOverCalendar = false
    /// A two-finger swipe is turning the calendar's weeks (follows the fingers until release).
    private var calendarSwipeActive = false

    init(viewModel: NotchViewModel) {
        self.viewModel = viewModel

        let hosting = NotchHostingView(rootView: NotchRootView(vm: viewModel))
        hosting.sizingOptions = []
        hosting.translatesAutoresizingMaskIntoConstraints = true
        hosting.autoresizingMask = [.width, .height]
        container.addSubview(hosting)
        container.islandRect = { [weak self] in self?.islandRectInContainer() ?? .zero }
        container.onPointerUpdate = { [weak self] in self?.evaluatePointer() }
        container.isOpen = { [weak self] in self?.viewModel.status == .open }
        container.onDragTargeted = { [weak self] targeted in self?.viewModel.setDropTargeted(targeted) }
        container.onDrop = { [weak self] urls in self?.deliverDrop(urls, via: "panel") ?? false }
        dropCatcher.onTargeted = { [weak self] targeted in
            guard let self, self.fileDragActive else { return }
            if targeted { self.setFileDragInZone(true) }
        }
        dropCatcher.onDrop = { [weak self] urls in self?.deliverDrop(urls, via: "catcher") ?? false }
        container.onClickOutsideIsland = { [weak self] in
            Self.log.notice("Close: click outside the island")
            self?.viewModel.close()
        }
        panel.contentView = container
        viewModel.setKeyboardFocus = { [weak self] focused in self?.setKeyboardFocus(focused) }
        viewModel.reserveWindow = { [weak self] island in self?.reserve(island) }

        observe()
        installMonitors()
        rebuild()
    }

    // MARK: - Setup

    private func observe() {
        Publishers.CombineLatest3(viewModel.$status, viewModel.$compact, viewModel.$notch)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _, _, _ in self?.layoutChanged() }
            .store(in: &cancellables)

        // Island size option.
        viewModel.themeStore.$theme
            .map(\.size)
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.layoutChanged() }
            .store(in: &cancellables)

        // A non-square cover widens the media activity.
        viewModel.media.$artwork
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.layoutChanged() }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.rebuild() }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .debounce(for: .milliseconds(150), scheduler: DispatchQueue.main)
            .sink { [weak self] _ in self?.rebuild() }
            .store(in: &cancellables)
    }

    private func installMonitors() {
        // A click in another app closes the island, but only once released without moving:
        // pressing on a file in Finder to drag it onto the shelf must keep the island open.
        // Mouse-button monitors need no special permission.
        if let monitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .leftMouseDragged, .leftMouseUp, .rightMouseDown],
            handler: { [weak self] event in
                let type = event.type
                let location = NSEvent.mouseLocation
                MainActor.assumeIsolated { self?.handleOutsideMouse(type, at: location) }
            }
        ) {
            monitors.append(monitor)
        }

        // Trackpad swipes over the island (local: only events targeted at our panel).
        if let monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel, handler: { [weak self] event in
            // Only plain values cross into the main-actor context (NSEvent isn't Sendable).
            let sample = ScrollSample(event)
            let windowNumber = event.windowNumber
            let consumed = MainActor.assumeIsolated { () -> Bool in
                guard let self, windowNumber == self.panel.windowNumber else { return false }
                return self.handleScroll(sample)
            }
            return consumed ? nil : event
        }) {
            monitors.append(monitor)
        }
    }

    private func handleOutsideMouse(_ type: NSEvent.EventType, at location: NSPoint) {
        trackFileDrag(type)
        // Never a click "outside" if it landed on the island itself (it went through it).
        if type == .leftMouseDown || type == .rightMouseDown, viewModel.status == .open,
           let island = islandRectOnScreen(), island.contains(location) {
            Self.log.notice("Ignored: a click inside the island reached another app")
            outsidePressLocation = nil
            return
        }
        switch type {
        case .leftMouseDown:
            outsidePressLocation = viewModel.status == .open ? location : nil
        case .leftMouseDragged:
            // Moved far enough: a drag (e.g. a file toward the shelf), not a click.
            if let start = outsidePressLocation, hypot(location.x - start.x, location.y - start.y) > 6 {
                outsidePressLocation = nil
            }
        case .leftMouseUp:
            guard outsidePressLocation != nil else { return }
            outsidePressLocation = nil
            guard viewModel.status == .open else { return }
            Self.log.notice("Close: click in another app")
            viewModel.close()
        case .rightMouseDown:
            guard viewModel.status == .open else { return }
            viewModel.close()
        default:
            break
        }
    }

    // MARK: - Placement

    private func targetScreen() -> NSScreen? {
        if let notched = NSScreen.screens.first(where: { $0.hasNotch }) { return notched }
        guard Preferences.bool(Preferences.Key.showOnScreensWithoutNotch) else { return nil }
        return NSScreen.screens.first
    }

    private func rebuild() {
        guard let screen = targetScreen() else {
            self.screen = nil
            panel.orderOut(nil)
            return
        }
        self.screen = screen
        let metrics = screen.notchMetrics
        Self.log.debug("Notch: \(Int(metrics.size.width), privacy: .public)×\(Int(metrics.size.height), privacy: .public) hardware=\(metrics.hasHardwareNotch, privacy: .public)")
        if metrics != viewModel.notch { viewModel.updateNotch(metrics) }

        applyFrame(size: targetWindowSize())
        panel.orderFrontRegardless()

        if !delegatedToLockScreen && Preferences.bool(Preferences.Key.showOnLockScreen) {
            delegatedToLockScreen = SkyLight.moveToLockScreenSpace(panel)
            Logger(subsystem: "io.github.islet.Islet", category: "window")
                .info("Lock screen delegation: \(self.delegatedToLockScreen ? "ok" : "unavailable", privacy: .public)")
        }
    }

    private func targetWindowSize() -> CGSize {
        // While hovering, the window already has its open size: clicking to open then
        // needs no resize (which used to cost the first frames of the animation).
        // Open: the room of the tallest page, whatever the tab (see `openFrameSize`).
        let island = viewModel.status == .closed ? viewModel.islandFrameSize : viewModel.openFrameSize
        // Extra room so the open island's shadow is not clipped by the window bounds.
        var margin = viewModel.status != .closed ? CGSize(width: 44, height: 56) : CGSize(width: 14, height: 14)
        // Locked: keep plenty of room around the island, in case a resize reaches the lock
        // screen late (the window is transparent and nothing is clicked there).
        if viewModel.lock.isLocked { margin.width = max(margin.width, 80) }
        // Even width: centring it on the notch then never needs rounding (which shifted the
        // island by half a point to one side).
        let width = ceil((island.width + margin.width * 2) / 2) * 2
        return CGSize(width: width, height: ceil(island.height + margin.height))
    }

    /// Grows the window ahead of a bigger activity, so the island's spring starts on a
    /// window that already fits it (a resize in the same frame drops the first ones).
    private func reserve(_ island: CGSize) {
        var margin = CGSize(width: 14, height: 14)
        if viewModel.lock.isLocked { margin.width = 80 }
        let width = ceil((island.width + margin.width * 2) / 2) * 2
        let wanted = CGSize(width: max(width, currentSize.width), height: max(ceil(island.height + margin.height), currentSize.height))
        guard wanted != currentSize else { return }
        shrinkWork?.cancel()
        applyFrame(size: wanted)
        // Given back if the activity doesn't come after all.
        let work = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.applyFrame(size: self.targetWindowSize())
                self.evaluatePointer()
            }
        }
        shrinkWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5, execute: work)
    }

    private func layoutChanged() {
        let target = targetWindowSize()
        shrinkWork?.cancel()

        if fileDragActive { dropCatcher.show(over: dropZone()) }

        // Grow immediately (content animates inside), shrink once the close animation is over.
        let grown = CGSize(width: max(target.width, currentSize.width), height: max(target.height, currentSize.height))
        if grown != currentSize { applyFrame(size: grown) }
        if grown != target {
            let work = DispatchWorkItem { [weak self] in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.applyFrame(size: self.targetWindowSize())
                    self.evaluatePointer()
                }
            }
            shrinkWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6, execute: work)
        }
        evaluatePointer()
    }

    private func applyFrame(size: CGSize) {
        guard let screen else { return }
        currentSize = size
        let frame = NSRect(
            x: round(viewModel.notch.centerX - size.width / 2),
            y: screen.frame.maxY - size.height,
            width: size.width,
            height: size.height
        )
        guard panel.frame != frame else { return }
        // Synchronous display: on the lock screen the window gets no regular display cycle,
        // so without it a resize isn't shown and wide activities (the padlock) get clipped
        // by the old, narrower window.
        panel.setFrame(frame, display: true)
    }

    // MARK: - Files dragged onto the island

    /// A press in another app: remember the drag pasteboard's state, to tell a file drag
    /// (Finder writes the files there) from any other drag (text selection, a window…).
    /// No permission needed: these are the same mouse-button events as the click monitor.
    private func trackFileDrag(_ type: NSEvent.EventType) {
        switch type {
        case .leftMouseDown:
            fileDragTask?.cancel()
            fileDragTask = nil
            if fileDragActive { endFileDrag() }
            dragPasteboardBaseline = NSPasteboard(name: .drag).changeCount
        case .leftMouseDragged:
            guard fileDragTask == nil, let baseline = dragPasteboardBaseline else { return }
            // Once a drag session starts, the source app may keep the mouse events to itself:
            // the button state is polled instead, only while the button stays down.
            fileDragTask = Task { [weak self] in await self?.followDrag(baseline: baseline) }
        default:
            break
        }
    }

    private func followDrag(baseline: Int) async {
        let pasteboard = NSPasteboard(name: .drag)
        let started = Date()
        while !Task.isCancelled, NSEvent.pressedMouseButtons & 1 != 0 {
            if fileDragActive {
                let mouse = NSEvent.mouseLocation
                setFileDragInZone(dropZone().contains(mouse))
                if fileDragInZone {
                    // Left half: the shelf; right half: Claude (see DropChooser).
                    viewModel.setDropTarget(mouse.x < viewModel.notch.centerX ? .shelf : .claude)
                }
                try? await Task.sleep(for: .milliseconds(40))
            } else {
                if pasteboard.changeCount != baseline && FileDrag.carriesFiles(pasteboard) {
                    beginFileDrag()
                    continue
                }
                // A drag that hasn't picked up files after a while never will (selection…).
                if Date().timeIntervalSince(started) > 2 { break }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        guard !Task.isCancelled else { return }
        fileDragTask = nil
        dragPasteboardBaseline = nil
        if fileDragActive { endFileDrag() }
    }

    private func beginFileDrag() {
        guard screen != nil, !viewModel.lock.isLocked else { return }
        Self.log.notice("File drag started")
        fileDragActive = true
        fileDragInZone = false
        fileDropDelivered = false
        viewModel.setDragItemCount(FileDrag.urls(on: NSPasteboard(name: .drag)).count)
        // The panel lives in the lock-screen space, which never takes drops: let drags
        // through it to the catcher underneath.
        panel.ignoresMouseEvents = true
        dropCatcher.show(over: dropZone())
        viewModel.fileDragChanged(active: true)
    }

    private func endFileDrag() {
        let inZone = fileDragInZone || dropZone().contains(NSEvent.mouseLocation)
        // Read now: the source may clear the drag pasteboard soon after the drop.
        let urls = inZone ? FileDrag.urls(on: NSPasteboard(name: .drag)) : []
        fileDragActive = false
        Task { [weak self] in
            // Give AppKit's drop (on the catcher) time to land first.
            try? await Task.sleep(for: .milliseconds(250))
            guard let self, !self.fileDragActive else { return }
            if inZone && !self.fileDropDelivered && !urls.isEmpty {
                // Released over the island but the window server didn't route the drop to
                // us (the source shows its slide-back): take the files anyway.
                _ = self.deliverDrop(urls, via: "release")
            }
            self.panel.ignoresMouseEvents = false
            self.dropCatcher.hide()
            self.setFileDragInZone(false)
            self.viewModel.fileDragChanged(active: false)
        }
    }

    private func setFileDragInZone(_ inZone: Bool) {
        guard inZone != fileDragInZone else { return }
        fileDragInZone = inZone
        viewModel.setDropTargeted(inZone)
    }

    private func deliverDrop(_ urls: [URL], via source: String) -> Bool {
        Self.log.notice("Drop (\(source, privacy: .public)): \(urls.count, privacy: .public) item(s)")
        fileDropDelivered = true
        return viewModel.handleDrop(urls)
    }

    /// Where dropped files are taken: the open island, or a generous area around the notch
    /// (the resting island hides behind the camera).
    private func dropZone() -> NSRect {
        guard let screen else { return .zero }
        let notch = viewModel.notch
        if viewModel.status == .open {
            let size = viewModel.islandSize
            return NSRect(x: notch.centerX - size.width / 2 - 16, y: screen.frame.maxY - size.height - 16,
                          width: size.width + 32, height: size.height + 16)
        }
        let width = max(viewModel.islandSize.width, notch.size.width) + 200
        let height = max(viewModel.islandSize.height, notch.size.height) + 44
        return NSRect(x: notch.centerX - width / 2, y: screen.frame.maxY - height, width: width, height: height)
    }

    // MARK: - Keyboard

    /// The panel is non-activating: it can take the keyboard without activating Islet or
    /// deactivating the user's app. Focus is handed back as soon as typing ends.
    private func setKeyboardFocus(_ focused: Bool) {
        if focused {
            appBeforeTyping = NSWorkspace.shared.frontmostApplication
            panel.allowsKey = true
            panel.makeKeyAndOrderFront(nil)
            Logger(subsystem: "io.github.islet.Islet", category: "window")
                .notice("Keyboard focus requested, panel key: \(self.panel.isKeyWindow, privacy: .public)")
        } else {
            panel.makeFirstResponder(nil)
            panel.allowsKey = false
            appBeforeTyping?.activate()
            appBeforeTyping = nil
        }
    }

    // MARK: - Pointer

    private func islandRectInContainer() -> NSRect {
        let island = viewModel.islandFrameSize
        let bounds = container.bounds
        return NSRect(
            x: (bounds.width - island.width) / 2,
            y: bounds.height - island.height,
            width: island.width,
            height: island.height
        )
    }

    private func islandRectOnScreen() -> NSRect? {
        guard let screen else { return nil }
        // At rest the island sits inside the notch: still react over the whole notch.
        var island = viewModel.islandFrameSize
        island.width = max(island.width, viewModel.notch.size.width)
        island.height = max(island.height, viewModel.notch.size.height)
        return NSRect(
            x: viewModel.notch.centerX - island.width / 2,
            y: screen.frame.maxY - island.height,
            width: island.width,
            height: island.height + 2 // include the very top pixel row
        )
    }

    private func evaluatePointer() {
        guard let rect = islandRectOnScreen() else { return }
        let inside = rect.insetBy(dx: -2, dy: 0).contains(NSEvent.mouseLocation)
        viewModel.pointerChanged(inside: inside)
    }

    // MARK: - Swipe gestures

    /// Returns true when the event was consumed.
    /// The parts of a scroll event the swipe logic needs.
    private struct ScrollSample: Sendable {
        var precise: Bool
        var phase: NSEvent.Phase
        var momentumPhase: NSEvent.Phase
        var deltaX: CGFloat
        var deltaY: CGFloat
        var inverted: Bool

        init(_ event: NSEvent) {
            precise = event.hasPreciseScrollingDeltas
            phase = event.phase
            momentumPhase = event.momentumPhase
            deltaX = event.scrollingDeltaX
            deltaY = event.scrollingDeltaY
            inverted = event.isDirectionInvertedFromDevice
        }
    }

    private func handleScroll(_ event: ScrollSample) -> Bool {
        guard Preferences.bool(Preferences.Key.swipeGestures), event.precise else { return false }

        if event.phase == .began || event.phase == .mayBegin {
            scrollAccumulation = .zero
            scrollGestureConsumed = false
            scrollGestureStartedOverPlayer = false
            scrollGestureStartedOverCalendar = false
            calendarSwipeActive = false
            if let rect = islandRectOnScreen() {
                let mouse = NSEvent.mouseLocation
                let headerBottom = rect.maxY - viewModel.notch.size.height - 6
                scrollGestureStartedInHeader = mouse.y >= headerBottom
                if viewModel.status == .open, viewModel.tab == .home, !scrollGestureStartedInHeader {
                    // The player's column on the home page (see HomeView): flare + padding.
                    let playerMinX = rect.minX + 14 + 20
                    let playerWidth = ((viewModel.openWidth - 40 - 33) * 0.58).rounded()
                    scrollGestureStartedOverPlayer = mouse.x >= playerMinX && mouse.x <= playerMinX + playerWidth
                    // Past the divider: the calendar's column.
                    scrollGestureStartedOverCalendar = mouse.x > playerMinX + playerWidth + 16 && mouse.x < rect.maxX - 14 - 12
                }
            }
        }
        if event.momentumPhase != [] { return scrollGestureConsumed }
        if event.phase == .ended || event.phase == .cancelled {
            viewModel.mediaSwipe.release()
            if calendarSwipeActive {
                // Far enough (a third of a week's width): the page turns; otherwise it settles.
                let dx = scrollAccumulation.width
                if event.phase == .ended && abs(dx) > max(viewModel.weekPager.width * 0.3, 50) {
                    viewModel.weekPager.go(dx < 0 ? 1 : -1)
                } else {
                    viewModel.weekPager.release()
                }
                calendarSwipeActive = false
            }
            defer { scrollGestureConsumed = false }
            return scrollGestureConsumed
        }

        // Normalise so that positive = fingers moving down / right, whatever "natural scrolling" says.
        let sign: CGFloat = event.inverted ? 1 : -1
        if calendarSwipeActive {
            // The week follows the fingers for the whole gesture.
            scrollAccumulation.width += event.deltaX * sign
            viewModel.weekPager.track(scrollAccumulation.width)
            return true
        }
        guard !scrollGestureConsumed else { return true }
        scrollAccumulation.width += event.deltaX * sign
        scrollAccumulation.height += event.deltaY * sign

        let dx = scrollAccumulation.width, dy = scrollAccumulation.height
        let horizontal = abs(dx) > abs(dy) * 1.5
        switch viewModel.status {
        case .closed, .peeking:
            if dy > 18 && abs(dy) > abs(dx) {
                viewModel.mediaSwipe.release()
                viewModel.open()
                scrollGestureConsumed = true
            } else if viewModel.media.track != nil, horizontal {
                trackMediaSwipe(dx, threshold: 40, limit: 10)
            }
        case .open:
            if scrollGestureStartedInHeader && dy < -18 && abs(dy) > abs(dx) {
                Self.log.notice("Close: swipe up")
                viewModel.close()
                scrollGestureConsumed = true
            } else if scrollGestureStartedOverPlayer, viewModel.media.track != nil, horizontal {
                trackMediaSwipe(dx, threshold: 56, limit: 22)
            } else if scrollGestureStartedOverCalendar, horizontal, abs(dx) > 6, !viewModel.weekPager.isTurning {
                calendarSwipeActive = true
                scrollGestureConsumed = true
                viewModel.weekPager.track(dx)
            }
        }
        return scrollGestureConsumed
    }

    /// Two fingers sideways on the player: it follows the fingers, then skips once far
    /// enough (left: next, right: previous), with a tick.
    private func trackMediaSwipe(_ dx: CGFloat, threshold: CGFloat, limit: CGFloat) {
        viewModel.mediaSwipe.track(dx, limit: limit)
        guard abs(dx) > threshold else { return }
        let forward = dx < 0
        forward ? viewModel.media.next() : viewModel.media.previous()
        viewModel.flashSkip(forward: forward)
        if Preferences.bool(Preferences.Key.hapticFeedback) {
            NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
        }
        viewModel.mediaSwipe.release()
        scrollGestureConsumed = true
    }
}
