import Foundation

/// User preferences, stored in UserDefaults.
enum Preferences {
    enum Key {
        static let showMedia = "showMediaActivity"
        static let showTrackPeek = "showTrackPeek"
        /// Players other than Music and Spotify (browsers, Deezer…), via the system's Now Playing.
        static let otherPlayers = "otherPlayers"
        static let notifications = "notificationsEnabled"
        static let showNotificationPeek = "showNotificationPeek"
        static let showVolumeHUD = "showVolumeHUD"
        static let showBattery = "showBatteryActivity"
        static let showAudioDevice = "showAudioDeviceActivity"
        static let showCalendarAlerts = "showCalendarAlerts"
        static let showOnLockScreen = "showOnLockScreen"
        static let openOnHover = "openOnHover"
        static let hapticFeedback = "hapticFeedback"
        static let showOnScreensWithoutNotch = "showOnScreensWithoutNotch"
        /// Backing pixels the island reaches below the reported notch height (see NSScreen).
        static let notchBottomPixels = "notchBottomPixels"
        static let swipeGestures = "swipeGestures"
        static let autoCheckUpdates = "autoCheckUpdates"
        static let lastAnnouncedUpdate = "lastAnnouncedUpdate"

        // Appearance
        static let appearance = "appearance"
        static let material = "islandMaterial"
        static let islandSize = "islandSize"
        static let animationSpeed = "animationSpeed"
        static let accent = "accentColor"
        static let islandShadow = "islandShadow"
        static let glowBorder = "glowBorder"
        static let showNotificationsTab = "showNotificationsTab"
        static let showTimerTab = "showTimerTab"
        static let showShelfTab = "showShelfTab"
        static let showCaptureTab = "showCaptureTab"
        static let showNotesTab = "showNotesTab"
        static let showClaudeTab = "showClaudeTab"
        /// Comma-separated tab identifiers, in the user's order.
        static let tabOrder = "tabOrder"

        // Claude
        static let claudeModel = "claudeModel"
        static let claudeEffort = "claudeEffort"
        static let claudeAutonomy = "claudeAutonomy"
        /// Claude's working folder (a path).
        static let claudeFolder = "claudeFolder"
        /// Claude Desktop: tasks that finish show in the island.
        static let claudeDesktopAlerts = "claudeDesktopAlerts"
        /// Claude Desktop: its own banners are dismissed as soon as they appear.
        static let claudeReplaceBanners = "claudeReplaceBanners"
        /// Claude Code (CLI) hooks installed and the island listening to them.
        static let claudeCodeEnabled = "claudeCodeEnabled"
        /// Claude Code's permission requests can be answered in the island.
        static let claudeCodeApprovals = "claudeCodeApprovals"
        /// The closed island shows when Claude Code is working.
        static let claudeCodeActivity = "claudeCodeActivity"

        /// ⌃⌥C opens the eyedropper from any app.
        static let colorPickerShortcut = "colorPickerShortcut"
        static let showControlsTab = "showControlsTab"

        // Notes
        static let quickNoteShortcut = "quickNoteShortcut"

        // Screen capture
        static let captureDelay = "captureDelay"
        static let captureToClipboard = "captureToClipboard"
        static let captureCursor = "captureCursor"
        static let captureClicks = "captureClicks"
        static let captureMicrophone = "captureMicrophone"
    }

    static func registerDefaults() {
        UserDefaults.standard.register(defaults: [
            Key.showMedia: true,
            Key.showTrackPeek: true,
            Key.otherPlayers: true,
            Key.notifications: true,
            Key.showNotificationPeek: true,
            Key.showVolumeHUD: true,
            Key.showBattery: true,
            Key.showAudioDevice: true,
            Key.showCalendarAlerts: true,
            Key.showOnLockScreen: true,
            Key.openOnHover: false,
            Key.hapticFeedback: true,
            Key.showOnScreensWithoutNotch: true,
            Key.notchBottomPixels: 2,
            Key.swipeGestures: true,
            Key.autoCheckUpdates: true,
            Key.appearance: ThemeAppearance.dark.rawValue,
            Key.material: IslandMaterial.solid.rawValue,
            Key.islandSize: IslandSize.standard.rawValue,
            Key.animationSpeed: AnimationSpeed.standard.rawValue,
            Key.accent: AccentChoice.artwork.rawValue,
            Key.islandShadow: true,
            Key.glowBorder: false,
            Key.showNotificationsTab: true,
            Key.showTimerTab: true,
            Key.showShelfTab: true,
            Key.showCaptureTab: true,
            Key.showNotesTab: true,
            Key.showClaudeTab: true,
            Key.showControlsTab: true,
            Key.colorPickerShortcut: true,
            Key.claudeModel: ClaudeService.Model.opus.rawValue,
            Key.claudeEffort: ClaudeService.Effort.low.rawValue,
            Key.claudeAutonomy: ClaudeService.Autonomy.ask.rawValue,
            Key.claudeDesktopAlerts: true,
            Key.claudeReplaceBanners: true,
            Key.claudeCodeEnabled: false,
            Key.claudeCodeApprovals: true,
            Key.claudeCodeActivity: true,
            Key.quickNoteShortcut: QuickNoteShortcut.controlOptionN.rawValue,
            Key.captureDelay: 0,
            Key.captureToClipboard: false,
            Key.captureCursor: false,
            Key.captureClicks: false,
            Key.captureMicrophone: false,
        ])
    }

    static func bool(_ key: String) -> Bool {
        UserDefaults.standard.bool(forKey: key)
    }

    /// The tabs in the user's order. Unknown names are dropped; tabs added by a newer
    /// version (missing from the saved order) keep their default place.
    static func tabOrder() -> [NotchViewModel.Tab] {
        let saved = (UserDefaults.standard.string(forKey: Key.tabOrder) ?? "")
            .split(separator: ",").compactMap { NotchViewModel.Tab(rawValue: String($0)) }
        var order: [NotchViewModel.Tab] = []
        for tab in saved where !order.contains(tab) { order.append(tab) }
        for (index, tab) in NotchViewModel.Tab.allCases.enumerated() where !order.contains(tab) {
            // Right after the tab that precedes it by default, or first.
            let before = NotchViewModel.Tab.allCases[..<index].last(where: { order.contains($0) })
            let at = before.flatMap { order.firstIndex(of: $0) }.map { $0 + 1 } ?? 0
            order.insert(tab, at: at)
        }
        return order
    }

    static func setTabOrder(_ order: [NotchViewModel.Tab]) {
        UserDefaults.standard.set(order.map(\.rawValue).joined(separator: ","), forKey: Key.tabOrder)
    }
}
