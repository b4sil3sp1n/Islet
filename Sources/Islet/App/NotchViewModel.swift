import AppKit
import Combine
import SwiftUI

/// Single source of truth for the island: open/closed state, which live activity is
/// shown while closed, and the resulting geometry.
@MainActor
final class NotchViewModel: ObservableObject {
    enum Status: Equatable { case closed, peeking, open }

    enum Tab: String, CaseIterable, Identifiable {
        case home, notifications, timer, controls, notes, shelf, capture, claude
        var id: Self { self }
        /// Pages that need more height: the island stretches when they show.
        var isTall: Bool { self == .notes || self == .claude }
        var title: String {
            switch self {
            case .home: "Accueil"
            case .notifications: "Notifications"
            case .timer: "Minuteur"
            case .notes: "Notes"
            case .shelf: "Étagère"
            case .capture: "Capture"
            case .claude: "Claude"
            case .controls: "Contrôles"
            }
        }
        var symbol: String {
            switch self {
            case .home: "house.fill"
            case .notifications: "bell.fill"
            case .timer: "timer"
            case .notes: "note.text"
            case .shelf: "tray.full.fill"
            case .capture: "camera.viewfinder"
            case .claude: "sparkle"
            case .controls: "slider.vertical.3"
            }
        }
    }

    /// What the closed island displays on both sides of the camera.
    enum Compact: Equatable {
        case idle
        case media
        case skip(forward: Bool)
        /// Track changed while closed: title and artist slide out under the camera.
        case trackPeek(title: String, artist: String)
        case timer
        case timerDone
        /// A notification just arrived: app icon + sender, message under the camera.
        case notification(id: UUID, bundleID: String?, title: String, body: String)
        /// A new version of Islet is available.
        case update(version: String)
        /// Seconds left before a screenshot / recording starts.
        case captureCountdown(remaining: Int, video: Bool)
        /// A screen recording is running (tap to stop).
        case recording(started: Date)
        /// A screenshot just landed: thumbnail card under the camera.
        case captured(id: UUID)
        /// Files are being dragged somewhere on screen: the island invites the drop.
        case fileDrag
        /// Claude (in Islet or Claude Desktop) finished a task or needs the user.
        case claudeCard(ClaudeCard)
        /// Claude is working in the island's Claude tab while the island is closed.
        case claudeWorking
        /// The eyedropper just picked (and copied) a colour.
        case colorPicked(ColorPickerService.Picked)

        /// Height the activity adds under the camera row.
        var extraHeight: CGFloat {
            switch self {
            case .trackPeek, .notification, .update: NotchViewModel.peekRowHeight
            case .audioDevice: NotchViewModel.deviceCardHeight
            case .captured: NotchViewModel.captureCardHeight
            case .claudeCard: NotchViewModel.claudeCardHeight
            default: 0
            }
        }
        case lock(locked: Bool)
        case volume(level: Float, muted: Bool)
        case battery(level: Int, charging: Bool)
        case audioDevice(name: String, symbol: String)
        case event(title: String, start: Date, color: NSColor)

        /// Stable identity per activity kind, so content cross-fades only when the kind changes.
        var kind: String {
            switch self {
            case .idle: "idle"
            case .media, .skip, .trackPeek: "media"
            case .timer, .timerDone: "timer"
            case .notification: "notification"
            case .update: "update"
            case .lock: "lock"
            case .volume: "volume"
            case .battery: "battery"
            case .audioDevice: "audio"
            case .event: "event"
            case .captureCountdown: "countdown"
            case .recording: "recording"
            case .captured: "captured"
            case .fileDrag: "fileDrag"
            case .claudeCard: "claudeCard"
            case .claudeWorking: "claudeWorking"
            case .colorPicked: "color"
            }
        }
    }

    @Published private(set) var status: Status = .closed
    @Published var tab: Tab = .home
    @Published private(set) var compact: Compact = .idle
    /// The open padlock is fading into the camera, before the island folds back.
    @Published private(set) var lockFadingOut = false
    /// The activity shown before `compact` (picks the incoming activity's timing).
    private(set) var previousCompact: Compact = .idle
    @Published private(set) var notch: NotchMetrics = .fallback
    @Published private(set) var isDropTargeted = false
    /// Where files dragged over the open island will go (the half under the pointer).
    enum DropTarget: Equatable { case shelf, claude }
    @Published private(set) var dropTarget: DropTarget = .shelf
    /// How many items the drag in progress carries.
    @Published private(set) var dragItemCount = 0
    /// The Claude tab should focus its field (files were just handed to Claude).
    @Published var claudeComposerPending = false
    /// The open layout is in the view tree (stays mounted while it fades out on close).
    @Published private(set) var expandedMounted = false
    /// Drives the open content's opacity: everything fades together, on one curve.
    @Published private(set) var expandedVisible = false
    /// Scale the open content starts from, so its width matches the island's width at the
    /// moment it starts to open (then both grow on the same spring).
    @Published private(set) var openOriginScale: CGFloat = 0.5
    /// The open content has grown to full size (animated on the shape's spring).
    @Published private(set) var expandedGrown = false
    /// A reply field has keyboard focus: the island must not auto-close.
    @Published private(set) var isComposing = false

    let media = NowPlayingService()
    /// Live offset of a two-finger swipe on the player.
    let mediaSwipe = SwipeOffset()
    let volume = VolumeService()
    let battery = BatteryService()
    let calendar = CalendarService()
    /// Turns the calendar's weeks (arrows, swipes).
    let weekPager = WeekPager()
    let lock = LockService()
    let shelf = ShelfStore()
    let timer = TimerService()
    let notifications = NotificationService()
    let themeStore = ThemeStore()
    let updater = UpdateService()
    let capture = ScreenCaptureService()
    #if DEBUG
    /// The self-test works on throwaway notes, never on the user's.
    let notes = NotesStore(fileURL: CommandLine.arguments.contains("--notes-selftest") ? nil : NotesStore.defaultURL)
    /// Self-test: keeps the island open whatever happens around it.
    var debugKeepOpen = false
    #else
    let notes = NotesStore()
    #endif
    let claude = ClaudeService()
    let brightness = BrightnessService()
    let colorPicker = ColorPickerService()
    let claudeDesktop = ClaudeDesktopWatcher()
    let claudeCode = ClaudeCodeBridge()

    var openSettings: (() -> Void)?
    /// Lets the panel take / release keyboard focus (set by the window controller).
    var setKeyboardFocus: ((Bool) -> Void)?
    /// Makes the window big enough for an island of this size ahead of time (set by the
    /// window controller).
    var reserveWindow: ((CGSize) -> Void)?

    private var transient: Compact?
    private var transientTask: Task<Void, Never>?
    private var hoverOpenTask: Task<Void, Never>?
    private var unmountTask: Task<Void, Never>?
    private var lastDataRefresh = Date.distantPast
    private var pointerInside = false
    private var cancellables = Set<AnyCancellable>()

    init() {
        weekPager.calendar = calendar
        wireServices()
        recomputeCompact(animated: false)
        // Warm-up: build the open layout once, invisibly, shortly after launch (view graph,
        // fonts, glass and Metal pipelines), so even the very first opening is smooth.
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(1.5))
            self?.prewarm()
            try? await Task.sleep(for: .seconds(1.5))
            self?.scheduleUnmount(after: .zero)
            try? await Task.sleep(for: .seconds(1))
            Self.prewarmClaudeCard()
        }
    }

    // MARK: - Geometry

    /// Width of the open island body, from the chosen size (never narrower than the
    /// camera plus room for the header on each side).
    var openWidth: CGFloat { max(themeStore.theme.size.openWidth, notch.size.width + 400) }

    /// Tabs shown in the open island, per the user's choice (the shelf always shows
    /// while it holds files).
    var visibleTabs: [Tab] {
        let theme = themeStore.theme
        return theme.tabOrder.filter { tab in
            switch tab {
            case .home: true
            case .notifications: theme.showNotificationsTab
            case .timer: theme.showTimerTab || timer.isActive
            case .notes: theme.showNotesTab || self.tab == .notes
            case .shelf: theme.showShelfTab || !shelf.items.isEmpty
            case .capture: theme.showCaptureTab || capture.isRecording || !capture.recents.isEmpty && tab == .capture
            case .claude: theme.showClaudeTab || self.tab == .claude || !claudeCode.pending.isEmpty
            case .controls: theme.showControlsTab || self.tab == .controls
            }
        }
    }
    /// Height of the open island's content (under the camera row). The Notes tab is
    /// taller, to leave room for writing and drawing: the island stretches when it shows.
    var openContentHeight: CGFloat { tab.isTall ? Self.notesContentHeight : Self.baseContentHeight }
    static let baseContentHeight: CGFloat = 178
    static let notesContentHeight: CGFloat = 262
    /// Extra height of the closed island while a track peek is shown.
    nonisolated static let peekRowHeight: CGFloat = 26
    /// Extra height of the audio device connection card.
    nonisolated static let deviceCardHeight: CGFloat = 80
    /// Extra height of the "capture saved" card.
    nonisolated static let captureCardHeight: CGFloat = 62
    /// Extra height of a Claude card (task finished, waiting for you).
    nonisolated static let claudeCardHeight: CGFloat = 55
    /// How long the audio device connection card stays.
    static let deviceCardDuration: TimeInterval = 4.2

    /// Width of each "ear" on both sides of the camera for a compact activity.
    func sideWidth(for compact: Compact) -> CGFloat {
        let h = notch.size.height
        switch compact {
        case .idle: return 0
        case .media, .skip: return max(h + 10, (h - 12) * media.artworkAspect + 18)
        case .trackPeek, .notification: return h + 40
        case .update: return h + 40
        case .timer: return h + 30
        case .timerDone: return 76
        case .lock: return h + 12
        case .volume: return 104
        case .battery: return 74
        case .audioDevice: return 118
        case .event: return 120
        case .captureCountdown: return h + 22
        case .recording: return h + 34
        case .captured: return 74
        case .fileDrag: return h + 34
        case .claudeCard: return 116
        case .claudeWorking: return h + 22
        case .colorPicked: return 78
        }
    }

    /// Size of the island body (without the concave top "flares").
    var islandSize: CGSize {
        let n = notch.size
        switch status {
        case .open:
            return CGSize(width: openWidth, height: n.height + openContentHeight)
        case .closed where compact == .idle && notch.hasHardwareNotch:
            // At rest the island hides entirely behind the camera housing: `notch` is
            // overscanned to cover the hardware's edges while an activity shows, which
            // would otherwise leave a thin black band under the notch.
            return CGSize(width: n.width - NotchViewModel.restInset.width * 2,
                          height: n.height - notch.bottomAdjust - NotchViewModel.restInset.height)
        case .closed, .peeking:
            var size = CGSize(width: n.width + sideWidth(for: compact) * 2, height: n.height)
            size.height += compact.extraHeight
            if status == .peeking {
                size.width += 18
                size.height += 6
            }
            return size
        }
    }

    var radii: (top: CGFloat, bottom: CGFloat) {
        switch status {
        case .open: return (14, 30)
        case .peeking: return (8, 15)
        case .closed:
            if case .audioDevice = compact { return (10, 28) }
            if case .captured = compact { return (10, 22) }
            if case .claudeCard = compact { return (10, 22) }
            // At rest: no flares, so nothing sticks out beside the camera.
            if compact == .idle && notch.hasHardwareNotch { return (0, 10) }
            if compact.extraHeight > 0 { return (8, 18) }
            return compact == .idle ? (5, 10) : (7, 13)
        }
    }

    /// Room the window keeps while the island is open or about to open: wide and tall
    /// enough for the tallest page (Notes), so switching tabs never resizes the window in
    /// the middle of the island's spring (a synchronous resize would stall its frames).
    var openFrameSize: CGSize {
        CGSize(width: openWidth + 14 * 2, height: notch.size.height + Self.notesContentHeight)
    }

    /// Total frame including the flares.
    var islandFrameSize: CGSize {
        CGSize(width: islandSize.width + radii.top * 2, height: islandSize.height)
    }

    /// How far inside the notch (as macOS reports it) the island sits at rest.
    static let restInset = CGSize(width: 3, height: 2)

    func updateNotch(_ metrics: NotchMetrics) {
        notch = metrics
    }

    // MARK: - Open / close

    func open(tab: Tab? = nil) {
        guard !lock.isLocked else { return }
        hoverOpenTask?.cancel()
        transientTask?.cancel()
        // Clicking a fresh notification opens straight onto the list.
        if case .notification = transient { self.tab = .notifications }
        if case .update = transient { self.tab = .home }
        if case .captured = transient { self.tab = .capture }
        if case .colorPicked = transient { self.tab = .controls }
        if case .claudeCard(let card) = compact, card.opensClaudeTab { self.tab = .claude }
        if capture.isRecording { self.tab = .capture }
        transient = nil
        if let tab { self.tab = tab }
        guard status != .open else { return }

        // Choreography: the content grows out of the notch on the very same spring as the
        // shape (see `IslandGrowth`), starting at the island's current width, so it tracks
        // the outline at every frame. A single opacity fades everything in together.
        unmountTask?.cancel()
        openOriginScale = AnimationTuning.reduceMotion ? 1 : min(max(islandSize.width / openWidth, 0.25), 1)
        // Usually already mounted (pre-warmed on hover); otherwise `IslandGrowth` animates
        // from its first appearance.
        expandedMounted = true
        withAnimation(.islandOpen) {
            status = .open
            expandedGrown = true
            compact = baseCompact()
        }
        withAnimation(.easeOut(duration: 0.22).delay(0.03)) { expandedVisible = true }
        // Never load data during the animation: it would drop its first frames.
        refreshData(after: .milliseconds(450))
    }

    /// Builds the open layout ahead of time (invisible), and refreshes its data, so that
    /// opening only has to animate.
    func prewarm() {
        guard status != .open, !lock.isLocked else { return }
        unmountTask?.cancel()
        if !expandedMounted {
            expandedGrown = false
            expandedMounted = true
        }
        refreshData(after: .zero)
    }

    private func refreshData(after delay: Duration) {
        guard Date().timeIntervalSince(lastDataRefresh) > 5 else { return }
        lastDataRefresh = Date()
        Task { [weak self] in
            if delay > .zero { try? await Task.sleep(for: delay) }
            self?.media.refreshPosition()
            self?.calendar.reload()
            self?.brightness.refresh()
        }
    }

    private func scheduleUnmount(after delay: Duration) {
        unmountTask?.cancel()
        unmountTask = Task { [weak self] in
            if delay > .zero { try? await Task.sleep(for: delay) }
            guard let self, !Task.isCancelled, self.status != .open, !self.pointerInside else { return }
            self.expandedMounted = false
            self.expandedGrown = false
        }
    }

    func close() {
        hoverOpenTask?.cancel()
        guard status == .open else { return }
        #if DEBUG
        if debugKeepOpen { return }
        #endif
        endComposing()
        // Content leaves first (fast), the shape follows; the open layout is unmounted
        // once invisible.
        withAnimation(.easeOut(duration: 0.12)) { expandedVisible = false }
        withAnimation(.islandClose) {
            status = .closed
            if tab == .shelf && shelf.items.isEmpty { tab = .home }
            // Activities that only show while closed (Claude at work) come back with the shape.
            let next = targetCompact()
            if next != compact {
                if next.kind != compact.kind { previousCompact = compact }
                compact = next
            }
        }
        notes.endSession()
        unmountTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(160))
            guard let self, !Task.isCancelled, self.status != .open else { return }
            self.expandedMounted = false
            self.expandedGrown = false
        }
    }

    /// A click on the closed island: stops a recording or a countdown, opens what a Claude
    /// card points to, otherwise opens.
    func islandTapped() {
        guard status != .open else { return }
        if case .claudeCard(let card) = compact {
            openClaudeCard(card)
            return
        }
        switch capture.state {
        case .recording:
            capture.stopRecording()
        case .countdown, .preparing:
            capture.cancel()
        default:
            open()
        }
    }

    // MARK: - Screen capture

    func startCapture(_ mode: ScreenCaptureService.Mode) {
        guard capture.state == .idle else { return }
        guard capture.ensurePermission() else { return }
        let wasOpen = status == .open
        transientTask?.cancel()
        transient = nil
        close()
        // Long enough for the island to tuck itself behind the camera before shooting.
        capture.start(mode, settle: wasOpen ? .milliseconds(420) : .milliseconds(150))
    }

    /// The island is kept at rest (hidden behind the camera) while a screenshot is taken.
    private var captureHidesIsland: Bool {
        switch capture.state {
        case .preparing, .capturing: true
        default: false
        }
    }

    // MARK: - Claude

    /// Draws a Claude card once, off screen, shortly after launch: fonts, symbols and views
    /// are then ready, and the first real card doesn't cost its opening frames.
    private static func prewarmClaudeCard() {
        let card = ClaudeCard(id: "warm", source: .desktop(nil), kind: .finished, title: "Claude", detail: "Prêt", project: "Islet")
        let view = HStack {
            ClaudeCardMark(kind: .finished)
            ClaudeCardView(card: card, hovering: true)
            ClaudeCardStatus(kind: .finished, queued: 1)
            ClaudeCardStatus(kind: .needsInput, queued: 0)
            ClaudeCardStatus(kind: .permission, queued: 0)
        }
        .frame(width: 420, height: 60)
        .environment(\.colorScheme, .dark)
        let renderer = ImageRenderer(content: view)
        renderer.scale = NSScreen.main?.backingScaleFactor ?? 2
        _ = renderer.nsImage
    }

    private var claudeQueue: [ClaudeCard] = []

    private func updateClaudeDesktop() {
        let on = Preferences.bool(Preferences.Key.claudeDesktopAlerts)
        claudeDesktop.setEnabled(on)
        notifications.claudeDesktop = on ? claudeDesktop : nil
        claudeCode.setEnabled(Preferences.bool(Preferences.Key.claudeCodeEnabled))
    }

    /// Claude Code in a terminal or an IDE (through its hooks).
    private func claudeCodeEvent(_ event: ClaudeCodeBridge.Event) {
        switch event {
        case .finished(let project, let detail, let terminal):
            presentClaudeCard(ClaudeCard(id: UUID().uuidString, source: .terminal(terminal), kind: .finished,
                                         title: "Claude Code a terminé", detail: detail, project: project))
        case .needsInput(let project, let detail, let terminal):
            presentClaudeCard(ClaudeCard(id: UUID().uuidString, source: .terminal(terminal), kind: .needsInput,
                                         title: "Claude Code attend votre réponse", detail: detail, project: project))
        case .permission:
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
            }
            // Shown by `baseCompact` for as long as it waits.
            recomputeCompact()
        }
    }

    private func claudeDesktopEvent(_ event: ClaudeDesktopWatcher.Event, fromBanner: Bool) {
        // From the session records: the banner (if any) never came, list it too.
        if !fromBanner {
            notifications.addExternal(bundleID: ClaudeDesktopWatcher.bundleID, appName: "Claude",
                                      title: event.title, subtitle: event.project ?? "", body: event.detail, route: event.route)
        }
        let kind: ClaudeCard.Kind = switch event.kind {
        case .finished: .finished
        case .needsInput: .needsInput
        case .permission: .permission
        }
        presentClaudeCard(ClaudeCard(id: UUID().uuidString, source: .desktop(event.route), kind: kind,
                                     title: event.title, detail: event.detail, project: event.project))
    }

    private func claudeAttention(_ attention: ClaudeService.Attention) {
        guard status != .open else { return }
        switch attention {
        case .permission:
            // Shown by `baseCompact` for as long as it waits.
            recomputeCompact()
        case .finished(let exchange):
            let first = exchange.answer.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
            let detail = ClaudeService.plainLine(first)
            presentClaudeCard(ClaudeCard(id: UUID().uuidString, source: .islet, kind: .finished,
                                         title: exchange.label ?? exchange.question, detail: detail, project: nil))
        }
    }

    /// Shows a card, or queues it behind the one on screen (they then follow each other
    /// without the island folding back in between).
    private var claudeCardArriving = false

    private func presentClaudeCard(_ card: ClaudeCard) {
        guard !lock.isLocked, status != .open else { return }
        if case .claudeCard(var current) = transient {
            claudeQueue.append(card)
            current.queued = claudeQueue.count
            transient = .claudeCard(current)
            recomputeCompact()
            return
        }
        if claudeCardArriving {
            claudeQueue.append(card)
            return
        }
        // The window grows first; the island springs open two frames later, on a window
        // that already fits it, so its very first frames are drawn.
        claudeCardArriving = true
        let side = sideWidth(for: .claudeCard(card))
        reserveWindow?(CGSize(width: notch.size.width + side * 2 + 18 + 20,
                              height: notch.size.height + Self.claudeCardHeight + 6))
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.035) { [weak self] in
            guard let self else { return }
            self.claudeCardArriving = false
            guard !self.lock.isLocked, self.status != .open else { return }
            var first = card
            first.queued = self.claudeQueue.count
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
            }
            self.showTransient(.claudeCard(first), for: 5.5, holdWhileHovered: true)
        }
    }

    /// Next queued card, in place of the one leaving. False when the queue is empty.
    private func showNextClaudeCard() -> Bool {
        guard !claudeQueue.isEmpty, status != .open, !lock.isLocked else {
            claudeQueue.removeAll()
            return false
        }
        var next = claudeQueue.removeFirst()
        next.queued = claudeQueue.count
        showTransient(.claudeCard(next), for: 4.5, holdWhileHovered: true)
        return true
    }

    /// A click on a Claude card: the conversation in Claude Desktop, or the Claude tab.
    func openClaudeCard(_ card: ClaudeCard) {
        switch card.source {
        case .islet:
            claudeQueue.removeAll()
            open(tab: .claude)
        case .desktop(let route):
            ClaudeDesktopWatcher.open(route: route)
            transientTask?.cancel()
            if !showNextClaudeCard() {
                transient = nil
                recomputeCompact()
            }
        case .terminal(let terminal):
            // A permission is answered in the island; anything else goes back to the terminal.
            if card.kind == .permission {
                open(tab: .claude)
                return
            }
            terminal.activate()
            transientTask?.cancel()
            if !showNextClaudeCard() {
                transient = nil
                recomputeCompact()
            }
        }
    }

    // MARK: - Eyedropper

    /// Picks a colour on screen. The island first gets out of the way if it is open.
    func pickColor() {
        guard !lock.isLocked, !colorPicker.isPicking else { return }
        if status == .open {
            close()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.32) { [weak self] in self?.colorPicker.pick() }
        } else {
            colorPicker.pick()
        }
    }

    private func colorPicked(_ picked: ColorPickerService.Picked) {
        if Preferences.bool(Preferences.Key.hapticFeedback) {
            NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
        }
        showTransient(.colorPicked(picked), for: 2.8, holdWhileHovered: true)
    }

    // MARK: - Quick note

    /// The quick-note shortcut: opens the island on a fresh note, ready to type. Pressed
    /// again while typing, it puts the island away.
    func quickNote() {
        guard !lock.isLocked else { return }
        if status == .open && tab == .notes && isComposing {
            close()
            return
        }
        withAnimation(NotesView.spring) { notes.prepareQuickNote() }
        if status == .open {
            withAnimation(.islandOpen) { tab = .notes }
        } else {
            open(tab: .notes)
        }
    }

    // MARK: - Keyboard (replies, notes)

    func beginComposing() {
        guard !isComposing else { return }
        isComposing = true
        setKeyboardFocus?(true)
    }

    func endComposing() {
        guard isComposing else { return }
        isComposing = false
        setKeyboardFocus?(false)
    }

    /// Called by the window controller whenever the pointer enters/leaves the island.
    func pointerChanged(inside: Bool) {
        guard inside != pointerInside else { return }
        pointerInside = inside

        if inside {
                guard status == .closed else { return }
            withAnimation(.islandHover) { status = .peeking }
            prewarm()
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
            }
            // A Claude card stays a card under the pointer: a click opens its conversation.
            var showsClaudeCard = false
            if case .claudeCard = compact { showsClaudeCard = true }
            if Preferences.bool(Preferences.Key.openOnHover) && !showsClaudeCard {
                hoverOpenTask = Task { [weak self] in
                    try? await Task.sleep(for: .milliseconds(280))
                    guard let self, !Task.isCancelled, self.pointerInside, self.status == .peeking else { return }
                    self.open()
                }
            }
        } else {
            hoverOpenTask?.cancel()
            // The open island stays open until the user clicks outside it (or swipes up).
            if status == .peeking {
                withAnimation(.islandHover) { status = .closed }
                // Keep the pre-warmed layout a moment, in case the pointer comes back.
                scheduleUnmount(after: .seconds(2))
            }
        }
    }

    // MARK: - Drag & drop

    /// Files can also go to Claude (its tab is shown and Claude is set up).
    var claudeTakesDrops: Bool { visibleTabs.contains(.claude) }

    func setDropTargeted(_ targeted: Bool) {
        guard targeted != isDropTargeted else { return }
        withAnimation(.spring(response: 0.36, dampingFraction: 0.82)) { isDropTargeted = targeted }
        if targeted {
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
            }
            // With Claude around, the island offers both destinations (see DropChooser).
            open(tab: claudeTakesDrops ? nil : .shelf)
        }
    }

    func setDropTarget(_ target: DropTarget) {
        guard claudeTakesDrops, target != dropTarget else { return }
        withAnimation(.spring(response: 0.3, dampingFraction: 0.72)) { dropTarget = target }
        if Preferences.bool(Preferences.Key.hapticFeedback) {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        }
    }

    func setDragItemCount(_ count: Int) {
        if dragItemCount != count { dragItemCount = count }
    }

    /// Files are being dragged in another app: the closed island shows a drop invitation.
    private(set) var fileDragging = false

    func fileDragChanged(active: Bool) {
        guard active != fileDragging else { return }
        fileDragging = active
        recomputeCompact()
    }

    func handleDrop(_ urls: [URL]) -> Bool {
        if claudeTakesDrops && dropTarget == .claude {
            return giveToClaude(urls)
        }
        let added = shelf.add(urls)
        withAnimation(.snappy) { tab = .shelf }
        return added
    }

    /// Hands files to Claude: they wait in its composer, which takes the keyboard for the
    /// question. (Also used by the shelf's "Demander à Claude".)
    @discardableResult
    func giveToClaude(_ urls: [URL]) -> Bool {
        let added = claude.attach(urls)
        if status != .open { open(tab: .claude) } else { withAnimation(.islandOpen) { tab = .claude } }
        claudeComposerPending = true
        let count = claude.attachments.count
        NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested, userInfo: [
            .announcement: count == 1 ? "Fichier joint pour Claude" : "\(count) fichiers joints pour Claude",
            .priority: NSAccessibilityPriorityLevel.high.rawValue,
        ])
        return added > 0
    }

    // MARK: - Live activities

    func flashSkip(forward: Bool) {
        guard status != .open else { return }
        showTransient(.skip(forward: forward), for: 0.9)
    }

    private func wireServices() {
        media.$isPlaying.removeDuplicates()
            .combineLatest(media.$track.map { $0 != nil }.removeDuplicates())
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.recomputeCompact() }
            .store(in: &cancellables)

        lock.$isLocked.removeDuplicates().dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] locked in self?.lockChanged(locked) }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .debounce(for: .milliseconds(150), scheduler: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.recomputeCompact()
                self.notifications.setEnabled(Preferences.bool(Preferences.Key.notifications))
                self.updateClaudeDesktop()
            }
            .store(in: &cancellables)
        notifications.setEnabled(Preferences.bool(Preferences.Key.notifications))
        updateClaudeDesktop()

        // Adjusting the island's bottom edge: show an activity meanwhile, to judge the fit.
        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .map { _ in UserDefaults.standard.object(forKey: Preferences.Key.notchBottomPixels) as? Int ?? 2 }
            .removeDuplicates()
            .dropFirst()
            .debounce(for: .milliseconds(200), scheduler: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self, self.status != .open else { return }
                if self.compact == .idle {
                    self.showTransient(.volume(level: self.volume.level, muted: self.volume.isMuted), for: 2.5)
                }
            }
            .store(in: &cancellables)
        claudeDesktop.onEvent = { [weak self] event in self?.claudeDesktopEvent(event, fromBanner: false) }
        notifications.onClaudeDesktop = { [weak self] event in self?.claudeDesktopEvent(event, fromBanner: true) }

        claude.$exchanges
            .map { $0.last?.isRunning ?? false }
            .removeDuplicates()
            .combineLatest(claude.$permission.map { $0?.id }.removeDuplicates())
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in DispatchQueue.main.async { self?.recomputeCompact() } }
            .store(in: &cancellables)
        claude.onAttention = { [weak self] attention in self?.claudeAttention(attention) }

        claudeCode.onEvent = { [weak self] event in self?.claudeCodeEvent(event) }
        claudeCode.$pending.map(\.count).removeDuplicates()
            .combineLatest(claudeCode.$working.map(\.isEmpty).removeDuplicates())
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in DispatchQueue.main.async { self?.recomputeCompact() } }
            .store(in: &cancellables)
        // The app moved since the hooks were installed: point them at this copy.
        if Preferences.bool(Preferences.Key.claudeCodeEnabled), !ClaudeCodeBridge.isCurrent() {
            try? ClaudeCodeBridge.install()
        }

        // Theme changes can resize the island or hide the current tab.
        themeStore.$theme
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.objectWillChange.send()
                if !self.visibleTabs.contains(self.tab) { self.tab = .home }
            }
            .store(in: &cancellables)

        volume.onExternalChange = { [weak self] level, muted in
            guard let self, Preferences.bool(Preferences.Key.showVolumeHUD), !self.lock.isLocked else { return }
            self.showTransient(.volume(level: level, muted: muted), for: 1.6)
        }
        volume.onDeviceChange = { [weak self] name, symbol in
            guard let self, Preferences.bool(Preferences.Key.showAudioDevice), !name.isEmpty else { return }
            self.showTransient(.audioDevice(name: name, symbol: symbol), for: Self.deviceCardDuration)
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                // Lands with the checkmark (see ConnectedCheck).
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.05) {
                    NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
                }
            }
        }
        battery.onEvent = { [weak self] event in
            guard let self, Preferences.bool(Preferences.Key.showBattery) else { return }
            switch event {
            case .pluggedIn: self.showTransient(.battery(level: self.battery.level, charging: true), for: 2.6)
            case .lowBattery: self.showTransient(.battery(level: self.battery.level, charging: false), for: 3.5)
            }
        }
        media.$track
            .compactMap { $0 }
            .removeDuplicates { $0.id == $1.id }
            .dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] track in self?.trackChanged(track) }
            .store(in: &cancellables)

        updater.onAvailable = { [weak self] release in
            guard let self, !self.lock.isLocked else { return }
            self.showTransient(.update(version: release.version), for: 6)
        }
        updater.startAutomaticChecks()
        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .map { _ in Preferences.bool(Preferences.Key.autoCheckUpdates) }
            .removeDuplicates()
            .dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.updater.startAutomaticChecks() }
            .store(in: &cancellables)

        notifications.onNew = { [weak self] item in
            guard let self, Preferences.bool(Preferences.Key.showNotificationPeek), !self.lock.isLocked else { return }
            let body = item.subtitle.isEmpty ? item.body : [item.subtitle, item.body].filter { !$0.isEmpty }.joined(separator: " · ")
            self.showTransient(.notification(id: item.id, bundleID: item.bundleID, title: item.title, body: body), for: 4.5)
        }
        Publishers.CombineLatest($status, $tab)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] status, tab in
                if status == .open && tab == .notifications { self?.notifications.markAllRead() }
            }
            .store(in: &cancellables)

        timer.$state.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.recomputeCompact() }
            .store(in: &cancellables)
        timer.onFinish = { [weak self] in
            guard let self else { return }
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
            }
            self.showTransient(.timerDone, for: 4)
        }

        capture.$state.removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self else { return }
                // `capture.state` is read by `recomputeCompact` after the publish lands.
                DispatchQueue.main.async { self.recomputeCompact() }
            }
            .store(in: &cancellables)
        capture.onTick = { [weak self] _ in
            guard self != nil, Preferences.bool(Preferences.Key.hapticFeedback) else { return }
            NSHapticFeedbackManager.defaultPerformer.perform(.generic, performanceTime: .now)
        }
        capture.onCaptured = { [weak self] capture in
            guard let self else { return }
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
            }
            if self.status == .open {
                withAnimation(.snappy) { self.tab = .capture }
            } else {
                self.showTransient(.captured(id: capture.id), for: 4.5)
            }
        }
        capture.$recents
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.objectWillChange.send() }
            .store(in: &cancellables)

        colorPicker.onPicked = { [weak self] picked in self?.colorPicked(picked) }

        calendar.onUpcoming = { [weak self] event in
            self?.showTransient(.event(title: event.title, start: event.start, color: event.color), for: 6)
        }
    }

    private func trackChanged(_ track: NowPlayingService.Track) {
        guard Preferences.bool(Preferences.Key.showMedia), Preferences.bool(Preferences.Key.showTrackPeek),
              !lock.isLocked, !track.title.isEmpty else { return }
        showTransient(.trackPeek(title: track.title, artist: track.artist), for: 3.2)
    }

    private func lockChanged(_ locked: Bool) {
        if locked {
            // No animation when locking: macOS pauses or throttles app animations on the
            // lock screen, which could freeze the island mid-way (narrower than the padlock,
            // which then looked cut by the camera). Jump straight to the final state; the
            // screen is switching anyway, so nobody sees the transition.
            capture.cancel()
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                endComposing()
                status = .closed
                expandedVisible = false
                expandedMounted = false
                expandedGrown = false
                transientTask?.cancel()
                transient = nil
                compact = baseCompact()
            }
        } else if Preferences.bool(Preferences.Key.showOnLockScreen) {
            // Same view identity as the locked state, so the padlock animates open.
            showTransient(.lock(locked: false), for: 1.3)
        } else {
            recomputeCompact()
        }
    }

    private func showTransient(_ activity: Compact, for duration: TimeInterval, holdWhileHovered: Bool = false) {
        guard status != .open, !captureHidesIsland else { return }
        if case .countdown = capture.state { return }
        transientTask?.cancel()
        transient = activity
        recomputeCompact()
        lockFadingOut = false
        transientTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(duration))
            guard let self, !Task.isCancelled else { return }
            if holdWhileHovered {
                // Stays while the pointer is on it (it may be read, or about to be clicked).
                while self.pointerInside && !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(250))
                }
                guard !Task.isCancelled else { return }
            }
            if case .claudeCard = activity, self.showNextClaudeCard() { return }
            if case .lock = activity {
                // Unlocked: the padlock first melts into the camera while the island keeps
                // its size (if the island shrank at the same time, its edge would cut the
                // padlock off at once); the island then folds back once it's nearly gone.
                withAnimation(.timingCurve(0.4, 0, 0.6, 1, duration: 0.42)) { self.lockFadingOut = true }
                try? await Task.sleep(for: .milliseconds(300))
                guard !Task.isCancelled else { return }
            }
            self.transient = nil
            self.recomputeCompact()
            if self.lockFadingOut {
                try? await Task.sleep(for: .milliseconds(600))
                if case .lock = self.compact {} else { self.lockFadingOut = false }
            }
        }
    }

    private func baseCompact() -> Compact {
        if lock.isLocked && Preferences.bool(Preferences.Key.showOnLockScreen) { return .lock(locked: true) }
        switch capture.state {
        case .countdown(let mode, let remaining): return .captureCountdown(remaining: remaining, video: mode.isVideo)
        case .recording(let started): return .recording(started: started)
        case .preparing, .capturing: return .idle
        case .idle: break
        }
        if let request = claude.permission, status != .open {
            return .claudeCard(ClaudeCard(id: "permission-\(request.id)", source: .islet, kind: .permission,
                                          title: request.title, detail: request.reason ?? request.detail, project: nil))
        }
        if let pending = claudeCode.pending.first, status != .open {
            return .claudeCard(ClaudeCard(id: "cli-\(pending.id)", source: .terminal(pending.terminal), kind: .permission,
                                          title: pending.request.title, detail: pending.request.reason ?? pending.request.detail,
                                          project: pending.project))
        }
        if timer.isActive { return .timer }
        if claude.isBusy && status != .open { return .claudeWorking }
        if media.isPlaying && media.track != nil && Preferences.bool(Preferences.Key.showMedia) { return .media }
        // Claude Code at work in a terminal: below the music, which matters more.
        if !claudeCode.working.isEmpty && status != .open && Preferences.bool(Preferences.Key.claudeCodeActivity) {
            return .claudeWorking
        }
        return .idle
    }

    private func targetCompact() -> Compact {
        captureHidesIsland ? .idle : (fileDragging && !lock.isLocked ? .fileDrag : (transient ?? baseCompact()))
    }

    private func recomputeCompact(animated: Bool = true) {
        let next = targetCompact()
        guard next != compact else { return }
        if next.kind != compact.kind { previousCompact = compact }
        if animated {
            // Going back to rest (e.g. after unlocking): a soft, settled shrink rather
            // than a springy one, in step with the content being drawn into the camera.
            withAnimation(next == .idle ? .islandSettle : .islandActivity) { compact = next }
        } else {
            compact = next
        }
    }
}

/// A Claude moment shown under the camera.
struct ClaudeCard: Equatable {
    enum Source: Equatable {
        case islet
        /// Claude Desktop, with the link to the conversation when known.
        case desktop(URL?)
        /// Claude Code, in this terminal or IDE.
        case terminal(ClaudeCodeBridge.Terminal)
    }

    /// A click opens the island's Claude tab (rather than another app).
    var opensClaudeTab: Bool {
        switch source {
        case .islet: true
        case .terminal: kind == .permission
        case .desktop: false
        }
    }
    enum Kind: Equatable { case finished, needsInput, permission }

    var id: String
    var source: Source
    var kind: Kind
    var title: String
    var detail: String
    var project: String?
    /// Cards waiting behind this one.
    var queued = 0
}

#if DEBUG
extension NotchViewModel {
    /// Snapshot / self-test helper: a Claude card on the closed island.
    func debugShowClaudeCard(_ card: ClaudeCard) {
        presentClaudeCard(card)
    }

    /// Used by the `--snapshot` developer mode only.
    func debugForce(status: Status, compact: Compact, tab: Tab = .home) {
        self.status = status
        expandedMounted = status == .open
        expandedVisible = status == .open
        expandedGrown = status == .open
        self.compact = compact
        self.tab = tab
    }

    func debugSetNotch(_ metrics: NotchMetrics) { notch = metrics }

    func debugSetDrop(targeted: Bool, target: DropTarget, count: Int) {
        isDropTargeted = targeted
        dropTarget = target
        dragItemCount = count
    }

    func debugStartTimer(_ seconds: TimeInterval, remaining: TimeInterval) {
        timer.start(remaining)
        timer.debugSetDuration(seconds)
    }
}
#endif

extension Animation {
    /// Slightly bouncy, like the iPhone's Dynamic Island expanding.
    static var islandOpen: Animation { AnimationTuning.spring(response: 0.42, damping: 0.8) }
    /// Critically damped: closing should feel quick and settled.
    static var islandClose: Animation { AnimationTuning.spring(response: 0.36, damping: 1) }
    static var islandHover: Animation { AnimationTuning.spring(response: 0.3, damping: 0.68) }
    static var islandActivity: Animation { AnimationTuning.spring(response: 0.4, damping: 0.8) }
    static var islandSettle: Animation { AnimationTuning.spring(response: 0.5, damping: 0.95) }
}
