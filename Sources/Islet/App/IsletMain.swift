import AppKit

@main
enum IsletMain {
    @MainActor
    static func main() {
        // Claude Code hook client: forwards one event to the running Islet and exits,
        // without starting the app (see ClaudeCodeHook).
        if CommandLine.arguments.dropFirst().first == ClaudeCodeHook.flag {
            exit(ClaudeCodeHook.run())
        }
        let app = NSApplication.shared
        #if DEBUG
        if let index = CommandLine.arguments.firstIndex(of: "--snapshot"), index + 1 < CommandLine.arguments.count {
            DebugSnapshot.run(into: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
            return
        }
        if let index = CommandLine.arguments.firstIndex(of: "--readme-shots"), index + 1 < CommandLine.arguments.count {
            ReadmeShots.run(into: URL(fileURLWithPath: CommandLine.arguments[index + 1]))
            return
        }
        if CommandLine.arguments.contains("--claude-code-selftest") {
            ClaudeCodeSelfTest.run()
            return
        }
        if CommandLine.arguments.contains("--ax-dump") {
            NotificationService.debugDump()
            return
        }
        #endif
        let delegate = AppDelegate()
        app.delegate = delegate
        // Agent app: no Dock icon, never steals focus from the frontmost app.
        app.setActivationPolicy(.accessory)
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
