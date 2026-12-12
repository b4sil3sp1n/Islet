import AppKit
import Darwin
import OSLog

/// Claude Code (the `claude` CLI, in a terminal or an IDE) in the island: a task that ends,
/// Claude waiting for the user, and permission requests that can be answered right in the
/// island.
///
/// How it works: once the user turns it on, Islet adds a few hooks to
/// `~/.claude/settings.json`. Each hook runs Islet's own binary in a tiny client mode
/// (`--claude-hook`, see `ClaudeCodeHook`) which forwards the event over a Unix socket
/// that only this user can open, then exits. Nothing leaves the Mac. When Islet isn't
/// running, the hooks do nothing and Claude Code behaves as usual.
@MainActor
final class ClaudeCodeBridge: ObservableObject {
    /// The app the hook ran under (Terminal, iTerm, Warp, a JetBrains IDE, VS Code…).
    struct Terminal: Equatable {
        var pid: pid_t
        var bundlePath: String?

        var bundleID: String? { bundlePath.flatMap { Bundle(path: $0)?.bundleIdentifier } }

        /// A terminal app (rather than an IDE): its own prompt is right where the user looks.
        var isDedicatedTerminal: Bool {
            guard let id = bundleID else { return false }
            return Self.terminals.contains(id)
        }

        private static let terminals: Set<String> = [
            "com.apple.Terminal", "com.googlecode.iterm2", "dev.warp.Warp-Stable", "dev.warp.Warp",
            "com.mitchellh.ghostty", "net.kovidgoyal.kitty", "io.alacritty", "org.alacritty", "com.github.wez.wezterm",
        ]

        /// The running app itself (the hook's ancestor may be one of its helpers).
        var runningApp: NSRunningApplication? {
            if pid > 0, let app = NSRunningApplication(processIdentifier: pid),
               app.activationPolicy == .regular, bundlePath == nil || app.bundleURL?.path == bundlePath {
                return app
            }
            guard let bundlePath else { return nil }
            return NSWorkspace.shared.runningApplications.first { $0.bundleURL?.path == bundlePath }
        }

        func activate() {
            if let app = runningApp {
                app.activate()
            } else if let bundlePath {
                NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: bundlePath),
                                                   configuration: NSWorkspace.OpenConfiguration())
            }
        }
    }

    struct Permission: Identifiable, Equatable {
        let id: String
        let request: ClaudeService.PermissionRequest
        let project: String
        let terminal: Terminal
        /// Claude Code's own "don't ask again" rules for this action, if it offered some.
        let suggestions: Data?
        fileprivate let socket: Int32

        static func == (a: Permission, b: Permission) -> Bool { a.id == b.id }
    }

    enum Event {
        case finished(project: String, detail: String, terminal: Terminal)
        case needsInput(project: String, detail: String, terminal: Terminal)
        case permission(Permission)
    }

    @Published private(set) var pending: [Permission] = []
    /// Sessions working on a prompt right now (session id → project).
    @Published private(set) var working: [String: String] = [:]

    var onEvent: ((Event) -> Void)?

    private static let log = Logger(subsystem: "io.github.islet.Islet", category: "claude-code")
    private var listener: Int32 = -1
    private var acceptSource: DispatchSourceRead?
    private var clientSources: [Int32: DispatchSourceRead] = [:]
    private var workingSince: [String: Date] = [:]
    /// When the island last announced that a session waits for the user (no double cards).
    private var announcedAt: [String: Date] = [:]
    private var staleTask: Task<Void, Never>?
    /// How long a permission waits in the island before the terminal's own prompt shows.
    nonisolated static let permissionWait: TimeInterval = 75

    // MARK: - Server

    func setEnabled(_ on: Bool) {
        if on { start() } else { stop() }
    }

    private func start() {
        guard listener < 0 else { return }
        let url = ClaudeCodeHook.socketURL
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        unlink(url.path)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let path = Array(url.path.utf8CString)
        guard path.count <= MemoryLayout.size(ofValue: address.sun_path) else { close(fd); return }
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            path.withUnsafeBytes { buffer.copyMemory(from: $0) }
        }
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard bound == 0, chmod(url.path, 0o600) == 0, listen(fd, 8) == 0 else {
            Self.log.error("Socket setup failed: \(errno, privacy: .public)")
            close(fd)
            return
        }
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        listener = fd
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        source.setEventHandler { [weak self] in MainActor.assumeIsolated { self?.acceptClients() } }
        source.resume()
        acceptSource = source
        staleTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(60))
                self?.dropStaleSessions()
            }
        }
    }

    private func stop() {
        guard listener >= 0 else { return }
        for permission in pending { reply(permission, ["behavior": "ask"]) }
        pending.removeAll()
        acceptSource?.cancel()
        acceptSource = nil
        close(listener)
        listener = -1
        unlink(ClaudeCodeHook.socketURL.path)
        staleTask?.cancel()
        working.removeAll()
    }

    private func acceptClients() {
        while true {
            let client = accept(listener, nil, nil)
            guard client >= 0 else { return }
            // Only processes of this same user may talk to Islet.
            var uid: uid_t = 0, gid: gid_t = 0
            guard getpeereid(client, &uid, &gid) == 0, uid == getuid() else {
                close(client)
                continue
            }
            // Accepted sockets inherit the listener's non-blocking mode: reads below block
            // (with a timeout) on a background queue.
            _ = fcntl(client, F_SETFL, fcntl(client, F_GETFL) & ~O_NONBLOCK)
            var timeout = timeval(tv_sec: 2, tv_usec: 0)
            setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
            var noSigPipe: Int32 = 1
            setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let line = ClaudeCodeHook.readLine(client, limit: 2 * 1024 * 1024)
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self, let line else { close(client); return }
                        self.received(line, from: client)
                    }
                }
            }
        }
    }

    // MARK: - Events

    private func received(_ data: Data, from client: Int32) {
        guard let message = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let hook = message["hook"] as? [String: Any],
              let event = hook["hook_event_name"] as? String
        else { close(client); return }
        let info = message["terminal"] as? [String: Any]
        let terminal = Terminal(pid: pid_t((info?["pid"] as? Int) ?? 0), bundlePath: info?["app"] as? String)
        let cwd = hook["cwd"] as? String ?? ""
        let project = cwd.isEmpty ? "Claude Code" : (cwd as NSString).lastPathComponent
        let session = hook["session_id"] as? String ?? ""

        if event == "PermissionRequest" {
            handlePermission(hook, project: project, terminal: terminal, client: client)
            return
        }
        close(client)
        switch event {
        case "UserPromptSubmit":
            guard Preferences.bool(Preferences.Key.claudeCodeActivity) else { return }
            working[session] = project
            workingSince[session] = Date()
        case "Stop":
            endWork(session)
            let last = (hook["last_assistant_message"] as? String) ?? ""
            let line = last.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
            onEvent?(.finished(project: project, detail: ClaudeService.plainLine(line).isEmpty ? "Tâche terminée"
                                                                                               : ClaudeService.plainLine(line),
                               terminal: terminal))
        case "SessionEnd", "Interrupt":
            endWork(session)
        case "Notification":
            let type = hook["notification_type"] as? String ?? ""
            let text = hook["message"] as? String ?? ""
            // The island just announced it (a question from Claude, a permission handed back
            // to the terminal): the same moment again is noise.
            if let last = announcedAt[session], Date().timeIntervalSince(last) < 20 { return }
            switch type {
            case "idle_prompt", "agent_needs_input", "elicitation_dialog":
                endWork(session)
                onEvent?(.needsInput(project: project, detail: text.isEmpty ? "Claude attend votre réponse" : text,
                                     terminal: terminal))
            case "permission_prompt":
                // Already answered (or shown) through the island: only when the terminal
                // isn't the app in front, so its prompt might go unseen.
                guard !terminal.isFrontmost else { return }
                onEvent?(.needsInput(project: project, detail: text.isEmpty ? "Claude attend votre accord" : text,
                                     terminal: terminal))
            default:
                break
            }
        default:
            break
        }
    }

    private func endWork(_ session: String) {
        if working.removeValue(forKey: session) != nil { workingSince[session] = nil }
    }

    /// A prompt interrupted without a Stop event never ends: forget it after a while.
    private func dropStaleSessions() {
        let limit = Date().addingTimeInterval(-20 * 60)
        for (session, since) in workingSince where since < limit { endWork(session) }
    }

    private func handlePermission(_ hook: [String: Any], project: String, terminal: Terminal, client: Int32) {
        let tool = hook["tool_name"] as? String ?? ""
        let input = hook["tool_input"] as? [String: Any] ?? [:]
        let session = hook["session_id"] as? String ?? ""

        // Not an action to allow but Claude talking to the user (a question with choices,
        // a plan to approve): answered in Claude Code's own interface, the island only
        // tells that Claude waits, in plain words.
        if let waiting = Self.conversational(tool: tool, input: input) {
            Self.write(["behavior": "ask"], to: client)
            close(client)
            announcedAt[session] = Date()
            onEvent?(.needsInput(project: project, detail: waiting, terminal: terminal))
            return
        }

        // In a terminal app that's in front, its own prompt is right there: let it show.
        guard Preferences.bool(Preferences.Key.claudeCodeApprovals), !tool.isEmpty,
              !(terminal.isDedicatedTerminal && terminal.isFrontmost),
              !CGSessionIsLocked()
        else {
            Self.write(["behavior": "ask"], to: client)
            close(client)
            return
        }
        let inputData = (try? JSONSerialization.data(withJSONObject: input)) ?? Data("{}".utf8)
        let cwd = (hook["cwd"] as? String).map { URL(fileURLWithPath: $0) }
        let id = UUID().uuidString
        let request = ToolDescription.permission(id: id, tool: tool, input: input, data: inputData, folder: cwd)
        let suggestions = (hook["permission_suggestions"] as? [Any]).flatMap {
            $0.isEmpty ? nil : try? JSONSerialization.data(withJSONObject: $0)
        }
        let permission = Permission(id: id, request: request, project: project, terminal: terminal,
                                    suggestions: suggestions, socket: client)
        pending.append(permission)
        if !session.isEmpty, working[session] == nil { working[session] = project }

        // Claude Code cancelled the hook (Escape, session closed): drop the request.
        let source = DispatchSource.makeReadSource(fileDescriptor: client, queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                var byte: UInt8 = 0
                if recv(client, &byte, 1, MSG_PEEK | MSG_DONTWAIT) <= 0 { self?.forget(id) }
            }
        }
        source.resume()
        clientSources[client] = source

        // Not answered in time: the terminal's own prompt takes over.
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(Self.permissionWait))
            guard let self, let permission = self.pending.first(where: { $0.id == id }) else { return }
            self.answer(permission, ["behavior": "ask"])
        }
        onEvent?(.permission(permission))
    }

    /// What the user is asked, for tools that ask the user something rather than act.
    private static func conversational(tool: String, input: [String: Any]) -> String? {
        switch tool {
        case "AskUserQuestion":
            let questions = input["questions"] as? [[String: Any]] ?? []
            let first = (questions.first?["question"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let more = questions.count > 1 ? " (+\(questions.count - 1))" : ""
            return first.isEmpty ? "Claude vous pose une question" : first + more
        case "ExitPlanMode":
            return "Claude propose un plan : à valider dans le terminal"
        default:
            return nil
        }
    }

    // MARK: - Answers

    func allow(_ permission: Permission, always: Bool = false) {
        var response: [String: Any] = ["behavior": "allow"]
        if always, let data = permission.suggestions, let rules = try? JSONSerialization.jsonObject(with: data) {
            response["updatedPermissions"] = rules
        }
        answer(permission, response)
    }

    func deny(_ permission: Permission) {
        answer(permission, ["behavior": "deny",
                            "message": "L'utilisateur a refusé cette action depuis Islet. Ne la retente pas autrement ; demande-lui comment continuer si besoin."])
    }

    /// Shows Claude Code's own prompt in the terminal instead.
    func answerInTerminal(_ permission: Permission) {
        answer(permission, ["behavior": "ask"])
        permission.terminal.activate()
    }

    private func answer(_ permission: Permission, _ response: [String: Any]) {
        guard pending.contains(permission) else { return }
        reply(permission, response)
        pending.removeAll { $0.id == permission.id }
    }

    private func reply(_ permission: Permission, _ response: [String: Any]) {
        clientSources.removeValue(forKey: permission.socket)?.cancel()
        Self.write(response, to: permission.socket)
        close(permission.socket)
    }

    private func forget(_ id: String) {
        guard let permission = pending.first(where: { $0.id == id }) else { return }
        clientSources.removeValue(forKey: permission.socket)?.cancel()
        close(permission.socket)
        pending.removeAll { $0.id == id }
    }

    private static func write(_ object: [String: Any], to socket: Int32) {
        guard var data = try? JSONSerialization.data(withJSONObject: object) else { return }
        data.append(0x0A)
        data.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let written = Darwin.write(socket, buffer.baseAddress! + offset, buffer.count - offset)
                if written <= 0 { return }
                offset += written
            }
        }
    }

    // MARK: - Installation (~/.claude/settings.json)

    enum InstallError: LocalizedError {
        case unreadable
        var errorDescription: String? {
            "~/.claude/settings.json n'est pas un JSON valide : Islet ne le modifie pas. Corrigez-le puis réessayez."
        }
    }

    static var settingsURL: URL {
        let base = ProcessInfo.processInfo.environment["CLAUDE_CONFIG_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude")
        return base.appendingPathComponent("settings.json")
    }

    /// The hook command, quoted for the shell (the app may live in a folder with spaces).
    static var hookCommand: String {
        let path = Bundle.main.executablePath ?? CommandLine.arguments[0]
        return "'" + path.replacingOccurrences(of: "'", with: "'\\''") + "' " + ClaudeCodeHook.flag
    }

    private static let events: [(name: String, async: Bool)] = [
        ("PermissionRequest", false), ("Notification", true), ("Stop", true),
        ("UserPromptSubmit", true), ("SessionEnd", true),
    ]

    /// Islet's hooks are present (with any path).
    static func isInstalled() -> Bool {
        guard let settings = try? readSettings(), let hooks = settings["hooks"] as? [String: Any] else { return false }
        return hooks.values.contains { groups in
            (groups as? [[String: Any]])?.contains(where: isIsletGroup) ?? false
        }
    }

    /// Islet's hooks point at this copy of the app.
    static func isCurrent() -> Bool {
        guard let settings = try? readSettings(), let hooks = settings["hooks"] as? [String: Any] else { return false }
        return events.allSatisfy { event in
            ((hooks[event.name] as? [[String: Any]]) ?? []).contains { group in
                ((group["hooks"] as? [[String: Any]]) ?? []).contains { ($0["command"] as? String) == hookCommand }
            }
        }
    }

    static func install() throws {
        var settings = try readSettings()
        var hooks = removingIsletHooks(settings["hooks"] as? [String: Any] ?? [:])
        for event in events {
            var handler: [String: Any] = ["type": "command", "command": hookCommand]
            if event.async {
                handler["async"] = true
            } else {
                // A bit longer than the island waits, so it always answers in time.
                handler["timeout"] = Int(permissionWait) + 30
            }
            var groups = hooks[event.name] as? [[String: Any]] ?? []
            groups.append(["hooks": [handler]])
            hooks[event.name] = groups
        }
        settings["hooks"] = hooks
        try writeSettings(settings)
    }

    static func uninstall() throws {
        var settings = try readSettings()
        let hooks = removingIsletHooks(settings["hooks"] as? [String: Any] ?? [:])
        if hooks.isEmpty { settings.removeValue(forKey: "hooks") } else { settings["hooks"] = hooks }
        try writeSettings(settings)
    }

    private static func isIsletGroup(_ group: [String: Any]) -> Bool {
        ((group["hooks"] as? [[String: Any]]) ?? []).contains {
            ($0["command"] as? String)?.hasSuffix(" " + ClaudeCodeHook.flag) == true
        }
    }

    private static func removingIsletHooks(_ hooks: [String: Any]) -> [String: Any] {
        var result = hooks
        for (event, value) in hooks {
            guard let groups = value as? [[String: Any]] else { continue }
            let kept = groups.filter { !isIsletGroup($0) }
            if kept.isEmpty { result.removeValue(forKey: event) } else { result[event] = kept }
        }
        return result
    }

    private static func readSettings() throws -> [String: Any] {
        guard let data = try? Data(contentsOf: settingsURL) else { return [:] }
        if data.allSatisfy({ $0 == 0x20 || $0 == 0x0A || $0 == 0x0D || $0 == 0x09 }) { return [:] }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw InstallError.unreadable }
        return object
    }

    private static func writeSettings(_ settings: [String: Any]) throws {
        let url = settingsURL
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        // One-time copy of the user's file as it was before Islet first touched it.
        let backup = url.deletingLastPathComponent().appendingPathComponent("settings.json.islet-backup")
        if FileManager.default.fileExists(atPath: url.path), !FileManager.default.fileExists(atPath: backup.path) {
            try? FileManager.default.copyItem(at: url, to: backup)
        }
        let data = try JSONSerialization.data(withJSONObject: settings,
                                              options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        try data.write(to: url, options: .atomic)
    }
}

private extension ClaudeCodeBridge.Terminal {
    var isFrontmost: Bool {
        guard let front = NSWorkspace.shared.frontmostApplication else { return false }
        if let bundlePath { return front.bundleURL?.path == bundlePath }
        return pid > 0 && front.processIdentifier == pid
    }
}

private func CGSessionIsLocked() -> Bool {
    guard let session = CGSessionCopyCurrentDictionary() as? [String: Any] else { return false }
    return (session["CGSSessionScreenIsLocked"] as? Bool) ?? false
}

// MARK: - Hook client

/// `Islet --claude-hook`: what Claude Code runs for each hook. Reads the event on stdin,
/// hands it to the running Islet, and for a permission request prints Islet's answer.
/// Runs before any AppKit setup and exits at once; never prints anything when Islet isn't
/// there (Claude Code then carries on as if there were no hook).
enum ClaudeCodeHook {
    static let flag = "--claude-hook"

    static var socketURL: URL {
        #if DEBUG
        // Self-test only: a throwaway socket, never the real one.
        if let path = ProcessInfo.processInfo.environment["ISLET_CLAUDE_SOCKET"] { return URL(fileURLWithPath: path) }
        #endif
        return FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Islet/claude-code.sock")
    }

    static func run() -> Int32 {
        let input = FileHandle.standardInput.readDataToEndOfFile()
        guard input.count < 4 * 1024 * 1024,
              let hook = try? JSONSerialization.jsonObject(with: input) as? [String: Any],
              let event = hook["hook_event_name"] as? String
        else { return 0 }

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return 0 }
        defer { close(fd) }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let path = Array(socketURL.path.utf8CString)
        guard path.count <= MemoryLayout.size(ofValue: address.sun_path) else { return 0 }
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            path.withUnsafeBytes { buffer.copyMemory(from: $0) }
        }
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard connected == 0 else { return 0 }
        var noSigPipe: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))

        var terminal: [String: Any] = [:]
        if let app = hostApp() {
            terminal["pid"] = Int(app.pid)
            if let bundle = app.bundle { terminal["app"] = bundle }
        }
        guard var message = try? JSONSerialization.data(withJSONObject: ["hook": hook, "terminal": terminal]) else { return 0 }
        message.append(0x0A)
        let sent = message.withUnsafeBytes { buffer -> Bool in
            var offset = 0
            while offset < buffer.count {
                let written = write(fd, buffer.baseAddress! + offset, buffer.count - offset)
                if written <= 0 { return false }
                offset += written
            }
            return true
        }
        guard sent, event == "PermissionRequest" else { return 0 }

        // Waits for the user's answer in the island (Islet answers "ask" in time).
        var timeout = timeval(tv_sec: Int(ClaudeCodeBridge.permissionWait) + 20, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        guard let line = readLine(fd, limit: 1024 * 1024),
              let response = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let behavior = response["behavior"] as? String, behavior == "allow" || behavior == "deny"
        else { return 0 }

        var decision: [String: Any] = ["behavior": behavior]
        if behavior == "allow", let rules = response["updatedPermissions"] { decision["updatedPermissions"] = rules }
        if behavior == "deny", let text = response["message"] as? String { decision["message"] = text }
        let output: [String: Any] = ["hookSpecificOutput": ["hookEventName": "PermissionRequest", "decision": decision]]
        if let data = try? JSONSerialization.data(withJSONObject: output) {
            FileHandle.standardOutput.write(data)
        }
        return 0
    }

    /// Reads up to a newline (or the end), within `limit` bytes.
    static func readLine(_ fd: Int32, limit: Int) -> Data? {
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 16 * 1024)
        while data.count < limit {
            let count = read(fd, &buffer, buffer.count)
            if count <= 0 { break }
            if let newline = buffer[0..<count].firstIndex(of: 0x0A) {
                data.append(contentsOf: buffer[0..<newline])
                return data
            }
            data.append(contentsOf: buffer[0..<count])
        }
        return data.isEmpty ? nil : data
    }

    /// The first ancestor process that is an app (the terminal or the IDE Claude Code
    /// runs in), so the island can bring it forward.
    private static func hostApp() -> (pid: pid_t, bundle: String?)? {
        var pid = getppid()
        for _ in 0..<40 {
            guard pid > 1 else { return nil }
            var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
            if proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 {
                let path = String(cString: buffer)
                // The outermost bundle: VS Code or Cursor run their terminal under a helper
                // app nested inside the main one.
                if path.contains(".app/Contents/"), let range = path.range(of: ".app/") {
                    return (pid, String(path[..<range.lowerBound]) + ".app")
                }
            }
            var info = kinfo_proc()
            var size = MemoryLayout<kinfo_proc>.size
            var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
            guard sysctl(&mib, 4, &info, &size, nil, 0) == 0, size > 0 else { return nil }
            pid = info.kp_eproc.e_ppid
        }
        return nil
    }
}
