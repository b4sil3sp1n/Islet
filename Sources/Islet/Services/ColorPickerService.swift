import AppKit
import SwiftUI

/// The eyedropper: picks a colour anywhere on screen with macOS' own magnifier
/// (`NSColorSampler`, which needs no screen-recording permission: the system draws the
/// loupe and only hands back the colour that was clicked), copies it, and keeps the
/// last few.
@MainActor
final class ColorPickerService: ObservableObject {
    enum Format: String, CaseIterable, Identifiable {
        case hex, rgb, hsl
        var id: Self { self }
        var title: String { rawValue.uppercased() }
    }

    struct Picked: Identifiable, Equatable {
        let id: UUID
        /// sRGB components, 0…1.
        let red: Double, green: Double, blue: Double

        var color: Color { Color(.sRGB, red: red, green: green, blue: blue) }
        var nsColor: NSColor { NSColor(srgbRed: red, green: green, blue: blue, alpha: 1) }

        func string(_ format: Format) -> String {
            let r = Int((red * 255).rounded()), g = Int((green * 255).rounded()), b = Int((blue * 255).rounded())
            switch format {
            case .hex: return String(format: "#%02X%02X%02X", r, g, b)
            case .rgb: return "rgb(\(r), \(g), \(b))"
            case .hsl:
                let (h, s, l) = hsl
                return "hsl(\(h), \(s)%, \(l)%)"
            }
        }

        private var hsl: (Int, Int, Int) {
            let maxC = max(red, green, blue), minC = min(red, green, blue)
            let l = (maxC + minC) / 2
            guard maxC != minC else { return (0, 0, Int((l * 100).rounded())) }
            let d = maxC - minC
            let s = l > 0.5 ? d / (2 - maxC - minC) : d / (maxC + minC)
            var h: Double
            switch maxC {
            case red: h = (green - blue) / d + (green < blue ? 6 : 0)
            case green: h = (blue - red) / d + 2
            default: h = (red - green) / d + 4
            }
            h *= 60
            return (Int(h.rounded()) % 360, Int((s * 100).rounded()), Int((l * 100).rounded()))
        }

        /// Light colours get dark text on top of them, and the reverse.
        var isLight: Bool { 0.2126 * red + 0.7152 * green + 0.0722 * blue > 0.6 }
    }

    @Published private(set) var recents: [Picked] = []
    @Published var format: Format {
        didSet { UserDefaults.standard.set(format.rawValue, forKey: Self.formatKey) }
    }
    @Published private(set) var isPicking = false

    /// A colour was picked (shown in the closed island).
    var onPicked: ((Picked) -> Void)?

    private static let recentsKey = "colorPickerRecents"
    private static let formatKey = "colorPickerFormat"
    private static let maxRecents = 12
    private var sampler: NSColorSampler?

    init() {
        format = UserDefaults.standard.string(forKey: Self.formatKey).flatMap(Format.init(rawValue:)) ?? .hex
        let saved = UserDefaults.standard.array(forKey: Self.recentsKey) as? [[Double]] ?? []
        recents = saved.compactMap { values in
            guard values.count == 3, values.allSatisfy({ (0...1).contains($0) }) else { return nil }
            return Picked(id: UUID(), red: values[0], green: values[1], blue: values[2])
        }
    }

    /// Shows the system loupe. Escape cancels it.
    func pick() {
        guard !isPicking else { return }
        isPicking = true
        let sampler = NSColorSampler()
        self.sampler = sampler
        // The loupe takes the keyboard (Escape) only while Islet is active: give the
        // focus back to the app the user was in afterwards.
        let previous = NSWorkspace.shared.frontmostApplication
        NSApp.activate(ignoringOtherApps: true)
        sampler.show { [weak self] color in
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.isPicking = false
                    self.sampler = nil
                    if let previous, previous.bundleIdentifier != Bundle.main.bundleIdentifier {
                        previous.activate()
                    }
                    guard let color, let srgb = color.usingColorSpace(.sRGB) else { return }
                    let picked = Picked(id: UUID(), red: Double(srgb.redComponent), green: Double(srgb.greenComponent),
                                        blue: Double(srgb.blueComponent))
                    self.add(picked)
                    self.copy(picked)
                    self.onPicked?(picked)
                }
            }
        }
    }

    func copy(_ picked: Picked, format: Format? = nil) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(picked.string(format ?? self.format), forType: .string)
    }

    func remove(_ picked: Picked) {
        recents.removeAll { $0.id == picked.id }
        save()
    }

    func clear() {
        recents.removeAll()
        save()
    }

    private func add(_ picked: Picked) {
        // The same colour picked again moves to the front.
        recents.removeAll { $0.string(.hex) == picked.string(.hex) }
        recents.insert(picked, at: 0)
        if recents.count > Self.maxRecents { recents.removeLast(recents.count - Self.maxRecents) }
        save()
    }

    private func save() {
        UserDefaults.standard.set(recents.map { [$0.red, $0.green, $0.blue] }, forKey: Self.recentsKey)
    }
}

#if DEBUG
extension ColorPickerService {
    /// Used by the `--snapshot` developer mode only (never saved).
    func debugInject(_ colors: [(Double, Double, Double)]) {
        recents = colors.map { Picked(id: UUID(), red: $0.0, green: $0.1, blue: $0.2) }
    }
}
#endif
