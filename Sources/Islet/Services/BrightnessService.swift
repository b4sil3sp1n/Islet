import AppKit
import CoreGraphics

/// Brightness of the built-in display and of the keyboard backlight.
///
/// macOS has no public API for either: the display goes through DisplayServices and the
/// keyboard through CoreBrightness (the private frameworks Control Center itself uses).
/// Both are loaded on first use, need no permission, and are only touched while the
/// Controls page is visible or a slider moves. Each one is reported unavailable when
/// its framework, symbol or hardware is missing (external display, desktop Mac).
@MainActor
final class BrightnessService: ObservableObject {
    /// 0…1, nil when the display can't be controlled.
    @Published private(set) var display: Float?
    /// 0…1, nil when there is no controllable keyboard backlight.
    @Published private(set) var keyboard: Float?

    /// Writes go through one serial queue, latest value wins: dragging a slider at 120 Hz
    /// never piles up calls (each is a round trip to a system daemon).
    private let queue = DispatchQueue(label: "islet.brightness", qos: .userInitiated)
    private let pendingDisplay = Latest()
    private let pendingKeyboard = Latest()
    /// While the user drags, refreshes don't fight the slider.
    private var holdUntil = Date.distantPast

    #if DEBUG
    /// README shots / snapshots: fixed values, never refreshed from this Mac.
    func debugInject(display: Float, keyboard: Float) {
        self.display = display
        self.keyboard = keyboard
        holdUntil = .distantFuture
    }
    #endif

    func refresh() {
        guard Date() >= holdUntil else { return }
        let display = DisplayBrightness.shared.get()
        let keyboard = KeyboardBacklight.shared.get()
        if self.display != display { self.display = display }
        if self.keyboard != keyboard { self.keyboard = keyboard }
    }

    func setDisplay(_ value: Float) {
        let value = min(max(value, 0), 1)
        display = value
        holdUntil = Date().addingTimeInterval(0.8)
        guard pendingDisplay.put(value) else { return }
        let pending = pendingDisplay
        queue.async { if let latest = pending.take() { DisplayBrightness.shared.set(latest) } }
    }

    func setKeyboard(_ value: Float) {
        let value = min(max(value, 0), 1)
        keyboard = value
        holdUntil = Date().addingTimeInterval(0.8)
        guard pendingKeyboard.put(value) else { return }
        let pending = pendingKeyboard
        queue.async { if let latest = pending.take() { KeyboardBacklight.shared.set(latest) } }
    }
}

/// The most recent value waiting to be written.
private final class Latest: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Float?

    /// True when no write was scheduled yet (the caller schedules one).
    func put(_ new: Float) -> Bool {
        lock.lock(); defer { lock.unlock() }
        let schedule = value == nil
        value = new
        return schedule
    }

    func take() -> Float? {
        lock.lock(); defer { lock.unlock() }
        defer { value = nil }
        return value
    }
}

/// DisplayServices, for the built-in display.
private final class DisplayBrightness: @unchecked Sendable {
    static let shared = DisplayBrightness()

    private typealias Get = @convention(c) (CGDirectDisplayID, UnsafeMutablePointer<Float>) -> Int32
    private typealias Set = @convention(c) (CGDirectDisplayID, Float) -> Int32
    private typealias Can = @convention(c) (CGDirectDisplayID) -> Bool
    private let getter: Get?
    private let setter: Set?
    private let can: Can?

    private init() {
        let handle = dlopen("/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices", RTLD_LAZY)
        getter = handle.flatMap { dlsym($0, "DisplayServicesGetBrightness") }.map { unsafeBitCast($0, to: Get.self) }
        setter = handle.flatMap { dlsym($0, "DisplayServicesSetBrightness") }.map { unsafeBitCast($0, to: Set.self) }
        can = handle.flatMap { dlsym($0, "DisplayServicesCanChangeBrightness") }.map { unsafeBitCast($0, to: Can.self) }
    }

    /// The built-in panel (the one with the notch), whichever screen is main.
    private var builtIn: CGDirectDisplayID? {
        var count: UInt32 = 0
        var ids = [CGDirectDisplayID](repeating: 0, count: 8)
        guard CGGetOnlineDisplayList(8, &ids, &count) == .success else { return nil }
        return ids.prefix(Int(count)).first { CGDisplayIsBuiltin($0) != 0 }
    }

    func get() -> Float? {
        guard let getter, let display = builtIn, can?(display) ?? true else { return nil }
        var value: Float = 0
        guard getter(display, &value) == 0, value.isFinite else { return nil }
        return min(max(value, 0), 1)
    }

    func set(_ value: Float) {
        guard let setter, let display = builtIn else { return }
        _ = setter(display, value)
    }
}

/// CoreBrightness' KeyboardBrightnessClient, for the built-in keyboard's backlight.
private final class KeyboardBacklight: @unchecked Sendable {
    static let shared = KeyboardBacklight()

    private typealias GetFn = @convention(c) (AnyObject, Selector, UInt64) -> Float
    private typealias SetFn = @convention(c) (AnyObject, Selector, Float, UInt64) -> Bool
    private let client: NSObject?
    private let keyboardID: UInt64?
    private let lock = NSLock()

    private static let getSelector = NSSelectorFromString("brightnessForKeyboard:")
    private static let setSelector = NSSelectorFromString("setBrightness:forKeyboard:")

    private init() {
        guard dlopen("/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness", RTLD_LAZY) != nil,
              let type = NSClassFromString("KeyboardBrightnessClient") as? NSObject.Type
        else {
            client = nil
            keyboardID = nil
            return
        }
        let client = type.init()
        let idsSelector = NSSelectorFromString("copyKeyboardBacklightIDs")
        guard client.responds(to: idsSelector), client.responds(to: Self.getSelector), client.responds(to: Self.setSelector),
              let ids = client.perform(idsSelector)?.takeRetainedValue() as? [NSNumber], let first = ids.first
        else {
            self.client = nil
            keyboardID = nil
            return
        }
        self.client = client
        keyboardID = first.uint64Value
    }

    func get() -> Float? {
        lock.lock(); defer { lock.unlock() }
        guard let client, let keyboardID, let method = client.method(for: Self.getSelector) else { return nil }
        let value = unsafeBitCast(method, to: GetFn.self)(client, Self.getSelector, keyboardID)
        return value.isFinite ? min(max(value, 0), 1) : nil
    }

    func set(_ value: Float) {
        lock.lock(); defer { lock.unlock() }
        guard let client, let keyboardID, let method = client.method(for: Self.setSelector) else { return }
        _ = unsafeBitCast(method, to: SetFn.self)(client, Self.setSelector, value, keyboardID)
    }
}
