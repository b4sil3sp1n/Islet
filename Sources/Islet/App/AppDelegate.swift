import AppKit
import Carbon.HIToolbox
import OSLog
import Combine
import SwiftUI

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var viewModel: NotchViewModel!
    private var notchController: NotchWindowController!
    private var statusItem: NSStatusItem?
    private var statusMenu: NSMenu?
    private var settingsWindow: NSWindow?
    private var panel: MenuBarPanelController!
    private let audioDevices = AudioDeviceStore()
    private let appVolumes = AppVolumeService()
    private let hotKeys = HotKeyService()
    private let pipetteHotKey = HotKeyService(id: 2)
    private var pipetteItem: NSMenuItem?
    private var quickNoteItem: NSMenuItem?
    private var cancellables = Set<AnyCancellable>()

    func applicationDidFinishLaunching(_ notification: Notification) {
        Preferences.registerDefaults()

        viewModel = NotchViewModel()
        viewModel.openSettings = { [weak self] in self?.showSettings() }
        notchController = NotchWindowController(viewModel: viewModel)

        setupStatusItem()
        setupQuickNoteShortcut()

        #if DEBUG
        // Developer check of the Notes tab without clicking: `Islet --open-notes`.
        if let index = CommandLine.arguments.firstIndex(of: "--notes-selftest"), index + 1 < CommandLine.arguments.count {
            NotesSelfTest.run(vm: viewModel, output: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
        }
        if let index = CommandLine.arguments.firstIndex(of: "--claude-selftest"), index + 1 < CommandLine.arguments.count {
            ClaudeSelfTest.run(vm: viewModel, output: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
        }
        if let index = CommandLine.arguments.firstIndex(of: "--audio-panel-test"), index + 1 < CommandLine.arguments.count {
            let output = URL(fileURLWithPath: CommandLine.arguments[index + 1])
            try? FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(2))
                guard let self else { return }
                self.statusItemClicked()
                func grab(_ name: String) {
                    let process = Process()
                    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
                    // Whole menu bar corner, to see the shadow too.
                    process.arguments = ["-x", "-R", "1100,0,452,600", output.appendingPathComponent(name + ".png").path]
                    try? process.run()
                }
                try? await Task.sleep(for: .milliseconds(700))
                grab("open")
                try? await Task.sleep(for: .milliseconds(600))
                self.statusItemClicked()
                for i in 0..<4 {
                    grab("close-\(i)")
                    try? await Task.sleep(for: .milliseconds(70))
                }
                try? await Task.sleep(for: .milliseconds(800))
                NSApp.terminate(nil)
            }
        }
        if let index = CommandLine.arguments.firstIndex(of: "--banner-test"), index + 1 < CommandLine.arguments.count {
            NotificationService.debugBannerTest(output: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
        }
        if CommandLine.arguments.contains("--open-notes") {
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in self?.viewModel.open(tab: .notes) }
        }
        // Developer check of the whole update path (download, checksum, signature, replace,
        // relaunch) without clicking: `Islet --update-test`.
        if CommandLine.arguments.contains("--update-test") {
            Task {
                await viewModel.updater.check(userInitiated: true)
                await viewModel.updater.install()
            }
        }
        #endif
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationWillTerminate(_ notification: Notification) {
        viewModel?.notes.flush()
        viewModel?.claude.shutdown()
        viewModel?.notifications.restoreHiddenWindow()
    }

    // MARK: - Quick note

    private func setupQuickNoteShortcut() {
        applyQuickNoteShortcut()
        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .map { _ in QuickNoteShortcut.current }
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.applyQuickNoteShortcut() }
            .store(in: &cancellables)

        applyPipetteShortcut()
        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .map { _ in Preferences.bool(Preferences.Key.colorPickerShortcut) }
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.applyPipetteShortcut() }
            .store(in: &cancellables)
    }

    /// ⌃⌥C: the eyedropper, from any app.
    private func applyPipetteShortcut() {
        let on = Preferences.bool(Preferences.Key.colorPickerShortcut)
        let ok = pipetteHotKey.register(keyCode: kVK_ANSI_C, modifiers: on ? UInt32(controlKey | optionKey) : nil) { [weak self] in
            self?.viewModel.pickColor()
        }
        pipetteItem?.keyEquivalent = ok ? "c" : ""
        pipetteItem?.keyEquivalentModifierMask = ok ? [.control, .option] : []
    }

    private func applyQuickNoteShortcut() {
        let shortcut = QuickNoteShortcut.current
        hotKeys.register(shortcut) { [weak self] in self?.viewModel.quickNote() }
        Logger(subsystem: "io.github.islet.Islet", category: "notes")
            .notice("Quick note shortcut: \(shortcut.rawValue, privacy: .public) → \(self.hotKeys.registered.rawValue, privacy: .public)")
        quickNoteItem?.keyEquivalent = hotKeys.registered == .off ? "" : "n"
        quickNoteItem?.keyEquivalentModifierMask = hotKeys.registered.menuModifiers
    }

    // MARK: - Menu bar item

    /// Left click: the audio control panel. Right click: a short classic menu.
    private func setupStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.image = NSImage(systemSymbolName: "rectangle.topthird.inset.filled",
                                     accessibilityDescription: "Islet")
        item.button?.target = self
        item.button?.action = #selector(statusItemClicked)
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        statusItem = item

        let menu = NSMenu()
        menu.addItem(makeItem("Ouvrir l'île", #selector(openIsland), key: ""))
        let quickNote = makeItem("Nouvelle note", #selector(newQuickNote), key: "")
        menu.addItem(quickNote)
        quickNoteItem = quickNote
        let pipette = makeItem("Pipette", #selector(pickColor), key: "")
        menu.addItem(pipette)
        pipetteItem = pipette
        applyPipetteShortcut()
        menu.addItem(makeItem("Réglages…", #selector(showSettings), key: ","))
        menu.addItem(.separator())
        menu.addItem(makeItem("Quitter Islet", #selector(quit), key: "q"))
        statusMenu = menu

        let content = MenuBarPanel(
            vm: viewModel, media: viewModel.media, volume: viewModel.volume,
            devices: audioDevices, apps: appVolumes, themeStore: viewModel.themeStore,
            openSettings: { [weak self] in
                self?.panel.close()
                self?.showSettings()
            },
            openIsland: { [weak self] in
                self?.panel.close()
                self?.viewModel.open()
            },
            quit: { NSApp.terminate(nil) },
            onHeightChange: { [weak self] height in self?.resizePanel(to: height) }
        )
        panel = MenuBarPanelController(content: content)
        panel.onVisibilityChange = { [weak self] shown in
            self?.statusItem?.button?.highlight(shown)
        }

        // While recording, the icon becomes a stop button.
        viewModel.capture.$state
            .receive(on: DispatchQueue.main)
            .sink { [weak self] state in
                let recording: Bool
                if case .recording = state { recording = true } else { recording = false }
                self?.updateStatusIcon(recording: recording)
            }
            .store(in: &cancellables)
    }

    private func updateStatusIcon(recording: Bool) {
        guard let button = statusItem?.button else { return }
        if recording {
            let config = NSImage.SymbolConfiguration(paletteColors: [.white, .systemRed])
            button.image = NSImage(systemSymbolName: "stop.circle.fill", accessibilityDescription: "Arrêter l'enregistrement")?
                .withSymbolConfiguration(config)
            button.toolTip = "Arrêter l'enregistrement"
        } else {
            button.image = NSImage(systemSymbolName: "rectangle.topthird.inset.filled", accessibilityDescription: "Islet")
            button.toolTip = nil
        }
    }

    private func resizePanel(to height: CGFloat) {
        panel.setContentHeight(height)
    }

    @objc private func statusItemClicked() {
        guard let button = statusItem?.button else { return }
        if NSApp.currentEvent?.type == .rightMouseUp {
            panel.close()
            statusItem?.menu = statusMenu
            button.performClick(nil)
            statusItem?.menu = nil
            return
        }
        if viewModel.capture.isRecording {
            viewModel.capture.stopRecording()
            return
        }
        if panel.isShown {
            panel.close()
        } else {
            appVolumes.refresh()
            panel.show { [weak button] in
                guard let button, let window = button.window else { return nil }
                return window.convertToScreen(button.convert(button.bounds, to: nil))
            }
        }
    }

    private func makeItem(_ title: String, _ action: Selector, key: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    @objc private func openIsland() {
        viewModel.open()
    }

    @objc private func newQuickNote() {
        viewModel.quickNote()
    }

    @objc private func pickColor() {
        viewModel.pickColor()
    }

    @objc func showSettings() {
        if settingsWindow == nil {
            let host = NSHostingController(rootView: SettingsView().environmentObject(viewModel.updater))
            let window = NSWindow(contentViewController: host)
            window.title = "Réglages d'Islet"
            window.styleMask = [.titled, .closable, .fullSizeContentView]
            window.titlebarAppearsTransparent = true
            window.isReleasedWhenClosed = false
            window.setContentSize(NSSize(width: 540, height: 640))
            window.center()
            settingsWindow = window
        }
        NSApp.activate()
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    @objc private func quit() {
        NSApp.terminate(nil)
    }
}
