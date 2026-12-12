import AppKit

/// Size and position of the hardware notch (or of a simulated one on screens without a notch).
struct NotchMetrics: Equatable {
    var size: CGSize
    /// Horizontal center of the notch, in global screen coordinates.
    var centerX: CGFloat
    var hasHardwareNotch: Bool
    /// How far the island reaches below `safeAreaInsets.top` (part of `size.height`), to
    /// meet the hardware notch's bottom edge exactly. The resting island subtracts it.
    var bottomAdjust: CGFloat = 0

    static let fallback = NotchMetrics(size: CGSize(width: 185, height: 32), centerX: 0, hasHardwareNotch: false)
}

extension NSScreen {
    /// The notch as macOS currently reports it (menu bar areas on both sides of it).
    private var reportsNotch: Bool {
        safeAreaInsets.top > 0 && auxiliaryTopLeftArea != nil && auxiliaryTopRightArea != nil
    }

    /// True for a screen with a hardware notch, even while macOS stops reporting it
    /// (lock screen, login window: no menu bar, so no areas around the notch).
    var hasNotch: Bool { reportsNotch || NotchCache.metrics(for: self) != nil }

    var displayID: CGDirectDisplayID? {
        deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID
    }

    /// The hardware notch's anti-aliased sides bleed past the auxiliary areas: overscan its
    /// width so the island fully hides them.
    static let notchOverscan = CGSize(width: 2, height: 0)

    /// The hardware notch ends below `safeAreaInsets.top`: macOS draws the menu bar 1 pt
    /// taller (34 pt for a 33 pt inset) to cover it, and an island stopping at the inset
    /// leaves a sliver of the notch showing underneath. The island reaches this many backing
    /// pixels further down: 2 by default (1 pt on Retina, flush with the menu bar), fine-
    /// tunable per Mac in Settings › Général › Écrans.
    var notchBottomAdjust: CGFloat {
        let pixels = UserDefaults.standard.object(forKey: Preferences.Key.notchBottomPixels) as? Int ?? 2
        return CGFloat(min(max(pixels, -4), 8)) / max(backingScaleFactor, 1)
    }

    var notchMetrics: NotchMetrics {
        if reportsNotch, let left = auxiliaryTopLeftArea, let right = auxiliaryTopRightArea {
            // The camera housing sits exactly in the middle of the screen, but the menu bar
            // areas around it can differ by a point (e.g. 763 vs 762 pt): centre on the
            // screen and take the wider half on both sides, so the island is symmetric.
            let center = frame.midX
            let halfWidth = max(center - (frame.minX + left.width), (frame.maxX - right.width) - center)
            let metrics = NotchMetrics(
                size: CGSize(width: halfWidth * 2 + Self.notchOverscan.width, height: safeAreaInsets.top + Self.notchOverscan.height),
                centerX: center,
                hasHardwareNotch: true
            )
            NotchCache.store(metrics, for: self)
            return metrics.adjusted(by: notchBottomAdjust)
        }
        // Notch known from before (e.g. on the lock screen): keep its real size, otherwise
        // the island would shrink to a simulated notch and slide under the camera.
        if let cached = NotchCache.metrics(for: self) { return cached.adjusted(by: notchBottomAdjust) }
        // No notch: simulate a slim one, as tall as the menu bar.
        let menuBarHeight = frame.maxY - visibleFrame.maxY
        return NotchMetrics(
            size: CGSize(width: 180, height: menuBarHeight > 10 ? menuBarHeight : 24),
            centerX: frame.midX,
            hasHardwareNotch: false
        )
    }
}

private extension NotchMetrics {
    func adjusted(by adjust: CGFloat) -> NotchMetrics {
        var metrics = self
        metrics.size.height += adjust
        metrics.bottomAdjust = adjust
        return metrics
    }
}

/// Remembers each screen's real notch (size, and centre relative to the screen), in
/// memory and in preferences so it is known even when Islet starts on the lock screen.
enum NotchCache {
    private static let key = "notchCache"
    nonisolated(unsafe) private static var memory: [String: [String: Double]] =
        UserDefaults.standard.dictionary(forKey: key) as? [String: [String: Double]] ?? [:]

    private static func id(_ screen: NSScreen) -> String? {
        screen.displayID.map { String(CGDisplayModelNumber($0)) + "-" + String(CGDisplayVendorNumber($0)) + "-" + String(Int(screen.frame.width)) }
    }

    static func store(_ metrics: NotchMetrics, for screen: NSScreen) {
        guard let id = id(screen) else { return }
        let entry = ["width": metrics.size.width, "height": metrics.size.height,
                     "center": metrics.centerX - screen.frame.minX]
        guard memory[id] != entry.mapValues(Double.init) else { return }
        memory[id] = entry.mapValues(Double.init)
        UserDefaults.standard.set(memory, forKey: key)
    }

    static func metrics(for screen: NSScreen) -> NotchMetrics? {
        guard let id = id(screen), let entry = memory[id],
              let width = entry["width"], let height = entry["height"], let center = entry["center"] else { return nil }
        return NotchMetrics(size: CGSize(width: width, height: height),
                            centerX: screen.frame.minX + center, hasHardwareNotch: true)
    }
}
