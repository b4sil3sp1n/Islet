import AppKit
import Carbon.HIToolbox

/// Shortcut that opens a quick note from any app.
enum QuickNoteShortcut: String, CaseIterable, Identifiable {
    case controlOptionN, optionCommandN, controlOptionCommandN, off
    var id: Self { self }

    var symbols: String? {
        switch self {
        case .optionCommandN: "⌥⌘N"
        case .controlOptionN: "⌃⌥N"
        case .controlOptionCommandN: "⌃⌥⌘N"
        case .off: nil
        }
    }

    var title: String { symbols ?? "Aucun" }

    fileprivate var carbonModifiers: UInt32? {
        switch self {
        case .optionCommandN: UInt32(optionKey | cmdKey)
        case .controlOptionN: UInt32(controlKey | optionKey)
        case .controlOptionCommandN: UInt32(controlKey | optionKey | cmdKey)
        case .off: nil
        }
    }

    /// For displaying the shortcut in a menu.
    var menuModifiers: NSEvent.ModifierFlags {
        switch self {
        case .optionCommandN: [.option, .command]
        case .controlOptionN: [.control, .option]
        case .controlOptionCommandN: [.control, .option, .command]
        case .off: []
        }
    }

    static var current: QuickNoteShortcut {
        UserDefaults.standard.string(forKey: Preferences.Key.quickNoteShortcut).flatMap(Self.init(rawValue:)) ?? .controlOptionN
    }
}

/// A system-wide shortcut, through the Carbon hot key API: it needs no Accessibility or
/// Input Monitoring permission (Islet never sees any other keystroke), and costs nothing
/// until the keys are pressed.
@MainActor
final class HotKeyService {
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private var action: () -> Void = {}
    /// Tells this service's shortcut apart from the others' (each instance holds one).
    private let identifier: UInt32
    private(set) var registered: QuickNoteShortcut = .off
    private var registeredKey: (code: UInt32, modifiers: UInt32)?

    init(id: UInt32 = 1) {
        identifier = id
    }

    func register(_ shortcut: QuickNoteShortcut, action: @escaping () -> Void) {
        self.action = action
        guard shortcut != registered else { return }
        unregister()
        guard let modifiers = shortcut.carbonModifiers else { return }
        registered = register(code: UInt32(kVK_ANSI_N), modifiers: modifiers) ? shortcut : .off
    }

    /// Any key with Carbon modifiers (`controlKey | optionKey`…); nil modifiers unregisters.
    @discardableResult
    func register(keyCode: Int, modifiers: UInt32?, action: @escaping () -> Void) -> Bool {
        self.action = action
        guard let modifiers else {
            unregister()
            return false
        }
        if let current = registeredKey, current.code == UInt32(keyCode), current.modifiers == modifiers { return true }
        unregister()
        return register(code: UInt32(keyCode), modifiers: modifiers)
    }

    private func register(code: UInt32, modifiers: UInt32) -> Bool {
        installHandlerIfNeeded()
        let id = EventHotKeyID(signature: OSType(0x4953_4C54), id: identifier) // "ISLT"
        let status = RegisterEventHotKey(code, modifiers, id, GetApplicationEventTarget(), 0, &hotKey)
        if status == noErr { registeredKey = (code, modifiers) }
        return status == noErr
    }

    func unregister() {
        if let hotKey { UnregisterEventHotKey(hotKey) }
        hotKey = nil
        registered = .off
        registeredKey = nil
    }

    private func installHandlerIfNeeded() {
        guard handler == nil else { return }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, event, userData in
            guard let userData, let event else { return OSStatus(eventNotHandledErr) }
            var pressed = EventHotKeyID()
            let status = GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                           nil, MemoryLayout<EventHotKeyID>.size, nil, &pressed)
            let service = Unmanaged<HotKeyService>.fromOpaque(userData).takeUnretainedValue()
            // Carbon delivers hot keys on the main thread. Another service's key goes on
            // to the next handler.
            let mine = MainActor.assumeIsolated { status == noErr && pressed.id == service.identifier }
            guard mine else { return OSStatus(eventNotHandledErr) }
            MainActor.assumeIsolated { service.action() }
            return noErr
        }, 1, &spec, Unmanaged.passUnretained(self).toOpaque(), &handler)
    }
}
