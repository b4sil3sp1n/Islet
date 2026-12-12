import AppKit
import Combine
import SwiftUI

// MARK: - Options

enum ThemeAppearance: String, CaseIterable, Identifiable {
    case dark, light, system
    var id: Self { self }
    var title: String {
        switch self {
        case .dark: "Sombre"
        case .light: "Clair"
        case .system: "Auto"
        }
    }
}

enum IslandMaterial: String, CaseIterable, Identifiable {
    case solid, glass
    var id: Self { self }
    var title: String { self == .solid ? "Opaque" : "Liquid Glass" }
}

enum IslandSize: String, CaseIterable, Identifiable {
    case compact, standard, large
    var id: Self { self }
    var title: String {
        switch self {
        case .compact: "Compacte"
        case .standard: "Standard"
        case .large: "Large"
        }
    }
    var openWidth: CGFloat {
        switch self {
        case .compact: 600
        case .standard: 660
        case .large: 740
        }
    }
}

enum AnimationSpeed: String, CaseIterable, Identifiable {
    case relaxed, standard, snappy
    var id: Self { self }
    var title: String {
        switch self {
        case .relaxed: "Douces"
        case .standard: "Standard"
        case .snappy: "Vives"
        }
    }
    /// Multiplies spring response times.
    var factor: Double {
        switch self {
        case .relaxed: 1.25
        case .standard: 1
        case .snappy: 0.78
        }
    }
}

enum AccentChoice: String, CaseIterable, Identifiable {
    case artwork, blue, indigo, purple, pink, red, orange, yellow, green, mint, graphite
    var id: Self { self }

    var title: String {
        switch self {
        case .artwork: "Pochette"
        case .blue: "Bleu"
        case .indigo: "Indigo"
        case .purple: "Violet"
        case .pink: "Rose"
        case .red: "Rouge"
        case .orange: "Orange"
        case .yellow: "Jaune"
        case .green: "Vert"
        case .mint: "Menthe"
        case .graphite: "Graphite"
        }
    }

    /// Fixed palette (nil for `.artwork`, which follows the cover).
    var nsColor: NSColor? {
        switch self {
        case .artwork: nil
        case .blue: NSColor(srgbRed: 0.04, green: 0.52, blue: 1, alpha: 1)
        case .indigo: NSColor(srgbRed: 0.37, green: 0.36, blue: 0.9, alpha: 1)
        case .purple: NSColor(srgbRed: 0.69, green: 0.32, blue: 0.87, alpha: 1)
        case .pink: NSColor(srgbRed: 1, green: 0.22, blue: 0.47, alpha: 1)
        case .red: NSColor(srgbRed: 1, green: 0.27, blue: 0.23, alpha: 1)
        case .orange: NSColor(srgbRed: 1, green: 0.62, blue: 0.04, alpha: 1)
        case .yellow: NSColor(srgbRed: 1, green: 0.8, blue: 0.0, alpha: 1)
        case .green: NSColor(srgbRed: 0.2, green: 0.78, blue: 0.35, alpha: 1)
        case .mint: NSColor(srgbRed: 0.0, green: 0.78, blue: 0.75, alpha: 1)
        case .graphite: NSColor(srgbRed: 0.56, green: 0.56, blue: 0.58, alpha: 1)
        }
    }
}

// MARK: - Theme

/// Everything that customises the island's look, resolved from preferences and the system.
struct IslandTheme: Equatable {
    var appearance: ThemeAppearance = .dark
    var material: IslandMaterial = .solid
    var size: IslandSize = .standard
    var speed: AnimationSpeed = .standard
    var accent: AccentChoice = .artwork
    var shadow = true
    var glowBorder = false
    var showNotificationsTab = true
    var showTimerTab = true
    var showShelfTab = true
    var showCaptureTab = true
    var showNotesTab = true
    var showClaudeTab = true
    var showControlsTab = true
    /// Order of the open island's tabs, as arranged in Settings.
    var tabOrder: [NotchViewModel.Tab] = NotchViewModel.Tab.allCases
    var systemIsDark = true
    var reduceMotion = false

    static let `default` = IslandTheme()

    /// Colour scheme of the *open* island. The closed island always stays black so it
    /// melts into the hardware notch.
    var scheme: ColorScheme {
        switch appearance {
        case .dark: .dark
        case .light: .light
        case .system: systemIsDark ? .dark : .light
        }
    }

    var usesGlass: Bool { material == .glass }

    /// Fill of the open island when it isn't made of glass.
    var openSurface: Color { scheme == .dark ? .black : Color(white: 0.965) }

    /// Accent for a given artwork colour, adjusted to stay legible on the current surface.
    func accentNSColor(artwork: NSColor) -> NSColor {
        let base = accent.nsColor ?? artwork
        guard scheme == .light else { return base }
        // On a light surface the bright artwork accents need to be deeper.
        let rgb = base.usingColorSpace(.sRGB) ?? base
        var h: CGFloat = 0, s: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        rgb.getHue(&h, saturation: &s, brightness: &b, alpha: &a)
        if s < 0.12 { return NSColor(white: 0.25, alpha: 1) }
        return NSColor(hue: h, saturation: max(s, 0.55), brightness: min(b, 0.72), alpha: 1)
    }

    func accent(artwork: NSColor) -> Color { Color(nsColor: accentNSColor(artwork: artwork)) }

    /// Fixed accent for UI that has no artwork (notifications, tabs…).
    var uiAccent: Color { accent(artwork: AccentChoice.blue.nsColor!) }

    /// Text / glyph colour that stays readable on top of `uiAccent` (dark on yellow, mint…).
    var onAccent: Color {
        let color = accentNSColor(artwork: AccentChoice.blue.nsColor!).usingColorSpace(.sRGB) ?? .white
        let luminance = 0.2126 * color.redComponent + 0.7152 * color.greenComponent + 0.0722 * color.blueComponent
        return luminance > 0.6 ? .black : .white
    }
}

private struct IslandThemeKey: EnvironmentKey {
    static let defaultValue = IslandTheme.default
}

extension EnvironmentValues {
    var islandTheme: IslandTheme {
        get { self[IslandThemeKey.self] }
        set { self[IslandThemeKey.self] = newValue }
    }
}

// MARK: - Store

/// Resolves the theme from preferences and keeps it current: settings changes, system
/// light/dark switches and the "Reduce motion" accessibility option.
@MainActor
final class ThemeStore: ObservableObject {
    @Published private(set) var theme: IslandTheme

    private var cancellables = Set<AnyCancellable>()

    init() {
        theme = Self.resolve()
        AnimationTuning.apply(theme)

        NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
            .debounce(for: .milliseconds(60), scheduler: DispatchQueue.main)
            .sink { [weak self] _ in self?.refresh() }
            .store(in: &cancellables)
        DistributedNotificationCenter.default()
            .publisher(for: Notification.Name("AppleInterfaceThemeChangedNotification"))
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.refresh() }
            .store(in: &cancellables)
        NSWorkspace.shared.notificationCenter
            .publisher(for: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.refresh() }
            .store(in: &cancellables)
    }

    func refresh() {
        let next = Self.resolve()
        guard next != theme else { return }
        AnimationTuning.apply(next)
        withAnimation(.smooth(duration: 0.35)) { theme = next }
    }

    static func resolve() -> IslandTheme {
        let defaults = UserDefaults.standard
        func value<T: RawRepresentable>(_ key: String, _ fallback: T) -> T where T.RawValue == String {
            defaults.string(forKey: key).flatMap(T.init(rawValue:)) ?? fallback
        }
        var theme = IslandTheme()
        theme.appearance = value(Preferences.Key.appearance, ThemeAppearance.dark)
        theme.material = value(Preferences.Key.material, IslandMaterial.solid)
        theme.size = value(Preferences.Key.islandSize, IslandSize.standard)
        theme.speed = value(Preferences.Key.animationSpeed, AnimationSpeed.standard)
        theme.accent = value(Preferences.Key.accent, AccentChoice.artwork)
        theme.shadow = defaults.bool(forKey: Preferences.Key.islandShadow)
        theme.glowBorder = defaults.bool(forKey: Preferences.Key.glowBorder)
        theme.showNotificationsTab = defaults.bool(forKey: Preferences.Key.showNotificationsTab)
        theme.showTimerTab = defaults.bool(forKey: Preferences.Key.showTimerTab)
        theme.showShelfTab = defaults.bool(forKey: Preferences.Key.showShelfTab)
        theme.showCaptureTab = defaults.bool(forKey: Preferences.Key.showCaptureTab)
        theme.showNotesTab = defaults.bool(forKey: Preferences.Key.showNotesTab)
        theme.showClaudeTab = defaults.bool(forKey: Preferences.Key.showClaudeTab)
        theme.showControlsTab = defaults.bool(forKey: Preferences.Key.showControlsTab)
        theme.tabOrder = Preferences.tabOrder()
        theme.systemIsDark = NSApp?.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) != .aqua
        theme.reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        // Liquid Glass needs macOS 26; earlier systems keep the opaque island.
        if #unavailable(macOS 26.0) { theme.material = .solid }
        return theme
    }
}

#if DEBUG
extension ThemeStore {
    /// Snapshot helper: overrides the theme without touching the user's preferences.
    func debugSet(_ theme: IslandTheme) { self.theme = theme }
}
#endif

/// Global animation tuning, read by the island's `Animation` presets.
enum AnimationTuning {
    nonisolated(unsafe) static var factor: Double = 1
    nonisolated(unsafe) static var reduceMotion = false

    static func apply(_ theme: IslandTheme) {
        factor = theme.speed.factor
        reduceMotion = theme.reduceMotion
    }

    /// A spring scaled by the user's speed, or a short cross-fade when motion is reduced.
    static func spring(response: Double, damping: Double) -> Animation {
        if reduceMotion { return .easeInOut(duration: 0.2) }
        return .spring(response: response * factor, dampingFraction: damping)
    }
}
