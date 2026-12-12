#if DEBUG
import AppKit

/// `Islet --claude-code-selftest`: installs the hooks into a throwaway CLAUDE_CONFIG_DIR,
/// runs the hook client against a throwaway socket, answers a permission, and checks
/// what Claude Code would read. Touches neither ~/.claude nor the running Islet.
@MainActor
enum ClaudeCodeSelfTest {
    static func run() {
        let env = ProcessInfo.processInfo.environment
        guard let config = env["CLAUDE_CONFIG_DIR"], env["ISLET_CLAUDE_SOCKET"] != nil,
              !config.hasPrefix(FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude").path)
        else { fail("set CLAUDE_CONFIG_DIR and ISLET_CLAUDE_SOCKET to temp paths") }

        // 1. Install next to an existing hook, then uninstall.
        let settings = URL(fileURLWithPath: config).appendingPathComponent("settings.json")
        try? FileManager.default.createDirectory(atPath: config, withIntermediateDirectories: true)
        try? #"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo mine"}]}]}}"#
            .write(to: settings, atomically: true, encoding: .utf8)
        do { try ClaudeCodeBridge.install() } catch { fail("install: \(error)") }
        let installed = (try? String(contentsOf: settings, encoding: .utf8)) ?? ""
        check(ClaudeCodeBridge.isInstalled() && ClaudeCodeBridge.isCurrent(), "installed")
        check(installed.contains("echo mine") && installed.contains("\"model\""), "kept the user's own settings")
        do { try ClaudeCodeBridge.install() } catch { fail("reinstall") }
        let twice = (try? String(contentsOf: settings, encoding: .utf8)) ?? ""
        check(twice.components(separatedBy: "--claude-hook").count - 1 == 5, "reinstall doesn't duplicate (5 hooks)")
        do { try ClaudeCodeBridge.uninstall() } catch { fail("uninstall") }
        let removed = (try? String(contentsOf: settings, encoding: .utf8)) ?? ""
        check(!removed.contains("--claude-hook") && removed.contains("echo mine"), "uninstall removes only Islet's hooks")

        // 2. Events through the socket.
        let bridge = ClaudeCodeBridge()
        UserDefaults.standard.set(true, forKey: Preferences.Key.claudeCodeApprovals)
        UserDefaults.standard.set(true, forKey: Preferences.Key.claudeCodeActivity)
        var events: [String] = []
        bridge.onEvent = { event in
            switch event {
            case .finished(let project, let detail, _): events.append("finished:\(project):\(detail)")
            case .needsInput(let project, let detail, _): events.append("input:\(project):\(detail)")
            case .permission(let permission):
                events.append("permission:\(permission.request.title)")
                // Answer like a click on "Autoriser".
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { bridge.allow(permission) }
            }
        }
        bridge.setEnabled(true)

        let exe = Bundle.main.executablePath ?? CommandLine.arguments[0]
        func hook(_ json: String) async -> String {
            await Task.detached {
                let process = Process()
                process.executableURL = URL(fileURLWithPath: exe)
                process.arguments = [ClaudeCodeHook.flag]
                let input = Pipe(), output = Pipe()
                process.standardInput = input
                process.standardOutput = output
                try? process.run()
                input.fileHandleForWriting.write(Data(json.utf8))
                try? input.fileHandleForWriting.close()
                let data = output.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                return String(data: data, encoding: .utf8) ?? ""
            }.value
        }

        Task { @MainActor in
            let base = #""session_id":"s1","cwd":"/tmp/mon-site","transcript_path":"/tmp/x.jsonl""#
            let submit = await hook("{\(base),\"hook_event_name\":\"UserPromptSubmit\",\"prompt\":\"hi\"}")
            check(submit.isEmpty, "UserPromptSubmit prints nothing (nothing added to the context)")
            try? await Task.sleep(for: .milliseconds(200))
            check(bridge.working["s1"] == "mon-site", "working session tracked")

            let answer = await hook("{\(base),\"hook_event_name\":\"PermissionRequest\",\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"npm test\",\"description\":\"Lance les tests\"}}")
            check(answer.contains("\"behavior\":\"allow\"") && answer.contains("\"hookEventName\":\"PermissionRequest\""),
                  "permission answered from the island: \(answer)")
            check(bridge.pending.isEmpty, "no pending permission left")

            let question = await hook("{\(base),\"hook_event_name\":\"PermissionRequest\",\"tool_name\":\"AskUserQuestion\",\"tool_input\":{\"questions\":[{\"question\":\"Quelle suite ?\",\"header\":\"Suite\",\"options\":[{\"label\":\"A\"},{\"label\":\"B\"}],\"multiSelect\":false}]}}")
            check(question.isEmpty, "a question isn't held: Claude Code shows its own choices at once")
            try? await Task.sleep(for: .milliseconds(200))
            check(events.contains("input:mon-site:Quelle suite ?"), "the island says Claude asks, in plain words")
            check(bridge.pending.isEmpty, "no permission card for a question")
            let echo = await hook("{\(base),\"hook_event_name\":\"Notification\",\"notification_type\":\"permission_prompt\",\"message\":\"Claude needs your permission to use AskUserQuestion\"}")
            check(echo.isEmpty, "Notification prints nothing")
            try? await Task.sleep(for: .milliseconds(200))
            check(events.filter { $0.hasPrefix("input:") }.count == 1, "no second card for the same moment")
            let mcp = ToolDescription.permission(id: "x", tool: "mcp__github__create_issue",
                                                 input: ["title": "Bug encoche", "body": "…", "labels": ["a"]], data: Data())
            check(mcp.title == "Utiliser create issue (github)" && mcp.detail == "Bug encoche", "readable MCP tool: \(mcp.title) / \(mcp.detail)")

            let stop = await hook("{\(base),\"hook_event_name\":\"Stop\",\"last_assistant_message\":\"**Tests** verts.\\nDétails\"}")
            check(stop.isEmpty, "Stop prints nothing")
            try? await Task.sleep(for: .milliseconds(200))
            check(bridge.working.isEmpty, "work ends on Stop")
            check(events.contains("permission:Exécuter une commande"), "permission event")
            check(events.contains("finished:mon-site:Tests verts."), "finished event: \(events)")

            bridge.setEnabled(false)
            let alone = await hook("{\(base),\"hook_event_name\":\"PermissionRequest\",\"tool_name\":\"Bash\",\"tool_input\":{}}")
            check(alone.isEmpty, "Islet not listening: the hook stays silent (normal prompt)")
            print("ALL CLAUDE CODE CHECKS PASSED")
            exit(0)
        }
        RunLoop.main.run(until: Date().addingTimeInterval(20))
        fail("timeout")
    }

    private static func check(_ condition: Bool, _ label: String) {
        print((condition ? "✓ " : "✗ ") + label)
        if !condition { exit(1) }
    }

    private static func fail(_ message: String) -> Never {
        print("✗ " + message)
        exit(1)
    }
}
#endif
