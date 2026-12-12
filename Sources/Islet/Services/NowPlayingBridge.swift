import AppKit
import OSLog

/// What the system's "Now Playing" shows, for players other than Music and Spotify
/// (YouTube or Deezer in a browser, the Deezer app, VLC, Podcasts…).
///
/// macOS 15.4+ only answers Now Playing requests from Apple-signed processes: the bundled
/// `MediaBridge.dylib` (Sources/MediaBridge) is loaded into the system's `/usr/bin/perl`,
/// which reads Now Playing and relays commands. It is event-driven (no polling, no CPU
/// at rest), and it exits as soon as Islet closes its stdin (Islet quit or crashed).
@MainActor
final class NowPlayingBridge {
    struct State: Equatable {
        var bundleID: String
        var title: String
        var artist: String
        var album: String
        var duration: TimeInterval
        /// Position at `positionDate`.
        var position: TimeInterval
        var positionDate: Date
        var isPlaying: Bool
        var artworkID: String
        /// Only present when the picture changed.
        var artwork: Data?
    }

    enum Command: String { case toggle, play, pause, next, previous, refresh }

    /// nil: nothing plays anywhere.
    var onState: ((State?) -> Void)?

    private static let log = Logger(subsystem: "io.github.islet.Islet", category: "media-bridge")
    private var process: Process?
    private var input: FileHandle?
    private var buffer = Data()
    private var restarts = 0
    private var enabled = false

    static var libraryURL: URL? {
        Bundle.main.url(forResource: "MediaBridge", withExtension: "dylib")
    }

    static var isAvailable: Bool {
        libraryURL != nil && FileManager.default.isExecutableFile(atPath: "/usr/bin/perl")
    }

    func setEnabled(_ on: Bool) {
        guard on != enabled else { return }
        enabled = on
        if on {
            restarts = 0
            start()
        } else {
            stop()
            onState?(nil)
        }
    }

    func send(_ command: Command) { write(command.rawValue) }

    func seek(to seconds: TimeInterval) {
        write(String(format: "seek %.2f", locale: Locale(identifier: "en_US_POSIX"), seconds))
    }

    // MARK: - Process

    private func start() {
        guard enabled, process == nil, let library = Self.libraryURL, Self.isAvailable else { return }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
        // The library path is an argument (never interpolated into the script).
        process.arguments = ["-e", """
            use DynaLoader;
            my $h = DynaLoader::dl_load_file($ARGV[0], 0) or die DynaLoader::dl_error();
            my $s = DynaLoader::dl_find_symbol($h, "islet_media_bridge") or die "symbol";
            DynaLoader::dl_install_xsub("main::bridge", $s);
            bridge();
            """, library.path]
        process.environment = ["PATH": "/usr/bin:/bin", "LANG": "en_US.UTF-8"]
        let stdin = Pipe(), stdout = Pipe()
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        process.qualityOfService = .utility

        stdout.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.received(data) }
            }
        }
        process.terminationHandler = { [weak self] finished in
            let status = finished.terminationStatus
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.terminated(status: status) }
            }
        }
        do {
            try process.run()
            self.process = process
            input = stdin.fileHandleForWriting
        } catch {
            Self.log.error("Bridge failed to start: \(error.localizedDescription, privacy: .public)")
        }
    }

    private func stop() {
        let running = process
        process = nil
        try? input?.close()
        input = nil
        buffer.removeAll()
        (running?.standardOutput as? Pipe)?.fileHandleForReading.readabilityHandler = nil
        if let running, running.isRunning { running.terminate() }
    }

    private func terminated(status: Int32) {
        guard process != nil else { return }
        process = nil
        input = nil
        buffer.removeAll()
        onState?(nil)
        // Restarts after a crash, a few times, ever more slowly; status 2 = MediaRemote
        // unavailable on this macOS: no point retrying.
        guard enabled, status != 2, restarts < 5 else {
            Self.log.notice("Bridge stopped (status \(status))")
            return
        }
        restarts += 1
        let delay = Double(restarts * restarts) * 2
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.start() }
    }

    private func write(_ line: String) {
        guard let input, let data = (line + "\n").data(using: .utf8) else { return }
        do { try input.write(contentsOf: data) } catch { Self.log.error("Bridge write failed") }
    }

    // MARK: - Messages

    private func received(_ data: Data) {
        guard !data.isEmpty else { return }
        buffer.append(data)
        // A message with artwork is large: guard against a runaway line.
        if buffer.count > 16 * 1024 * 1024 { buffer.removeAll(); return }
        while let newline = buffer.firstIndex(of: 0x0A) {
            let line = buffer[buffer.startIndex..<newline]
            buffer.removeSubrange(buffer.startIndex...newline)
            parse(Data(line))
        }
    }

    private func parse(_ line: Data) {
        guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any] else { return }
        if object["empty"] != nil {
            onState?(nil)
            return
        }
        if object["error"] != nil { return }
        restarts = 0
        let bundle = (object["parent"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            ?? (object["bundle"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            ?? (object["pid"] as? Int).flatMap { NSRunningApplicationLookup.bundleID(pid: pid_t($0)) }
            ?? ""
        let playing = (object["playing"] as? Bool) ?? ((object["playing"] as? Int) ?? 0 != 0)
        let elapsed = (object["elapsed"] as? Double) ?? 0
        let rate = (object["rate"] as? Double) ?? 0
        let stamp = (object["timestamp"] as? Double).map { Date(timeIntervalSince1970: $0) } ?? Date()
        // Elapsed time is reported at `timestamp`: bring it up to now.
        let now = Date()
        let position = playing && rate > 0 ? elapsed + now.timeIntervalSince(stamp) * rate : elapsed
        let state = State(
            bundleID: bundle,
            title: object["title"] as? String ?? "",
            artist: object["artist"] as? String ?? "",
            album: object["album"] as? String ?? "",
            duration: (object["duration"] as? Double) ?? 0,
            position: max(position, 0),
            positionDate: now,
            isPlaying: playing,
            artworkID: object["artworkID"] as? String ?? "",
            artwork: (object["artwork"] as? String).flatMap { Data(base64Encoded: $0) }
        )
        guard !state.title.isEmpty else { return }
        onState?(state)
    }
}

private enum NSRunningApplicationLookup {
    static func bundleID(pid: pid_t) -> String? {
        guard pid > 0 else { return nil }
        return NSRunningApplication(processIdentifier: pid)?.bundleIdentifier
    }
}
