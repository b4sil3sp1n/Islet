import AppKit
import ImageIO
import SwiftUI

/// Tracks what is playing: Music and Spotify natively, any other player (YouTube or
/// Deezer in a browser, the Deezer app, VLC, Podcasts…) through the system's Now Playing.
///
/// Music and Spotify: metadata arrives through the players' public distributed
/// notifications (no polling, no permission). Artwork, playback position and controls use
/// AppleScript, which macOS gates behind the "Automation" permission prompt. Scripts are
/// always wrapped in an `is running` check so Islet never launches a player by itself.
/// Other players: see `NowPlayingBridge`. Every player shares the same interface.
@MainActor
final class NowPlayingService: ObservableObject {
    enum Player: String, CaseIterable {
        case music = "com.apple.Music"
        case spotify = "com.spotify.client"

        var notificationName: Notification.Name {
            switch self {
            case .music: Notification.Name("com.apple.Music.playerInfo")
            case .spotify: Notification.Name("com.spotify.client.PlaybackStateChanged")
            }
        }

        var displayName: String { self == .music ? "Musique" : "Spotify" }

        var isRunning: Bool {
            !NSRunningApplication.runningApplications(withBundleIdentifier: rawValue).isEmpty
        }

        var appURL: URL? { NSWorkspace.shared.urlForApplication(withBundleIdentifier: rawValue) }

        var icon: NSImage? { appURL.map { NSWorkspace.shared.icon(forFile: $0.path) } }

        /// Wraps commands in a guard so the script never launches the app.
        func script(_ body: String) -> String {
            """
            if application id "\(rawValue)" is running then
                tell application id "\(rawValue)"
                    \(body)
                end tell
            end if
            """
        }
    }

    struct Track: Equatable {
        var id: String
        var title: String
        var artist: String
        var album: String
        var duration: TimeInterval
    }

    /// Where the current track comes from.
    enum Source: Equatable {
        case scripted(Player)
        /// Any other app, by bundle identifier, through the system's Now Playing.
        case system(String)

        var bundleID: String {
            switch self {
            case .scripted(let player): player.rawValue
            case .system(let bundleID): bundleID
            }
        }
    }

    @Published private(set) var source: Source?
    /// The scripted player (Music, Spotify) currently shown, if any.
    private var player: Player? {
        if case .scripted(let player) = source { return player }
        return nil
    }
    @Published private(set) var track: Track?
    @Published private(set) var isPlaying = false
    @Published private(set) var artwork: NSImage?
    @Published private(set) var accent: NSColor = .white
    @Published private(set) var position: TimeInterval = 0
    @Published private(set) var positionDate = Date()

    private let runner = AppleScriptRunner()
    private let bridge = NowPlayingBridge()
    /// Last state reported by the system's Now Playing (other players).
    private var systemState: NowPlayingBridge.State?
    private var artworkTrackID: String?
    private var observers: [NSObjectProtocol] = []

    private static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCache = URLCache(memoryCapacity: 4 * 1024 * 1024, diskCapacity: 0)
        config.timeoutIntervalForRequest = 10
        config.timeoutIntervalForResource = 15
        return URLSession(configuration: config)
    }()

    init() {
        let center = DistributedNotificationCenter.default()
        for player in Player.allCases {
            let token = center.addObserver(forName: player.notificationName, object: nil, queue: .main) { [weak self] note in
                let info = note.userInfo ?? [:]
                MainActor.assumeIsolated { self?.handle(info, from: player) }
            }
            observers.append(token)
        }

        let terminated = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didTerminateApplicationNotification, object: nil, queue: .main
        ) { [weak self] note in
            let bundleID = (note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.bundleIdentifier
            MainActor.assumeIsolated {
                guard let self, let bundleID, bundleID == self.player?.rawValue else { return }
                self.clear()
                if self.systemState != nil { self.bridge.send(.refresh) }
            }
        }
        observers.append(terminated)

        refreshFromRunningPlayers()

        bridge.onState = { [weak self] state in self?.handleSystem(state) }
        updateBridge()
        NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.updateBridge() }
        }
    }

    private func updateBridge() {
        bridge.setEnabled(Preferences.bool(Preferences.Key.showMedia) && Preferences.bool(Preferences.Key.otherPlayers))
    }

    // MARK: - Public API

    func elapsed(at date: Date) -> TimeInterval {
        guard let track else { return 0 }
        var value = position
        if isPlaying { value += date.timeIntervalSince(positionDate) }
        return track.duration > 0 ? min(max(value, 0), track.duration) : max(value, 0)
    }

    /// Name of the app playing ("Spotify", "Safari", "Deezer"…).
    var playerName: String? {
        guard let source else { return nil }
        if case .scripted(let player) = source { return player.displayName }
        return Self.appName(for: source.bundleID)
    }

    var playerIcon: NSImage? {
        guard let source else { return nil }
        if case .scripted(let player) = source { return player.icon }
        return NSWorkspace.shared.urlForApplication(withBundleIdentifier: source.bundleID)
            .map { NSWorkspace.shared.icon(forFile: $0.path) }
    }

    /// Seeking needs a known duration (live streams have none).
    var canSeek: Bool { (track?.duration ?? 0) > 0 }

    func togglePlayPause() {
        guard let source else { return }
        isPlaying.toggle()
        setPosition(elapsed(at: Date()))
        switch source {
        case .scripted(let player): runner.run(player.script("playpause"))
        case .system: bridge.send(.toggle)
        }
    }

    /// The last skip asked from Islet: 1 next, -1 previous (the next cover slides in
    /// from that side).
    private var skipDirection = 0
    private var skipDate = Date.distantPast
    /// How the current cover arrived: 1 / -1 slid in after a skip, 0 cross-faded.
    @Published private(set) var artworkSlide = 0

    func next() {
        guard let source else { return }
        skipDirection = 1
        skipDate = Date()
        switch source {
        case .scripted(let player): runner.run(player.script("next track"))
        case .system: bridge.send(.next)
        }
    }

    func previous() {
        guard let source else { return }
        skipDirection = -1
        skipDate = Date()
        switch source {
        case .scripted(let player): runner.run(player.script("previous track"))
        case .system: bridge.send(.previous)
        }
    }

    func seek(to seconds: TimeInterval) {
        guard let source, let track else { return }
        let clamped = min(max(seconds, 0), max(track.duration, 0))
        setPosition(clamped)
        switch source {
        case .scripted(let player):
            let value = String(format: "%.2f", locale: Locale(identifier: "en_US_POSIX"), clamped)
            runner.run(player.script("set player position to \(value)"), cacheable: false)
        case .system:
            bridge.seek(to: clamped)
        }
    }

    /// Re-syncs the playback position (called when the island opens).
    func refreshPosition() {
        guard let player, track != nil else { return }  // System players report it themselves.
        runner.run(player.script("return player position")) { [weak self] result in
            guard let self, self.player == player, let seconds = result?.doubleValue else { return }
            self.setPosition(seconds)
        }
    }

    func openPlayer() {
        if case .system(let bundleID) = source {
            if let app = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).first {
                app.activate()
                return
            }
            if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) {
                NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration())
            }
            return
        }
        let target = player ?? (Player.spotify.isRunning ? .spotify : .music)
        guard let url = target.appURL else { return }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration())
    }

    private static var appNames: [String: String] = [:]

    private static func appName(for bundleID: String) -> String {
        if let cached = appNames[bundleID] { return cached }
        var name = bundleID
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) {
            let bundle = Bundle(url: url)
            name = (bundle?.object(forInfoDictionaryKey: "CFBundleDisplayName") as? String)
                ?? (bundle?.object(forInfoDictionaryKey: "CFBundleName") as? String)
                ?? url.deletingPathExtension().lastPathComponent
        }
        appNames[bundleID] = name
        return name
    }

    // MARK: - Other players (system Now Playing)

    private func handleSystem(_ state: NowPlayingBridge.State?) {
        // Music and Spotify come through their own, richer channel.
        if let state, Player(rawValue: state.bundleID) != nil { return }
        systemState = state
        guard let state else {
            if case .system = source {
                clear()
                // Music or Spotify may still be there, paused.
                refreshFromRunningPlayers()
            }
            return
        }
        // A scripted player that is playing keeps the island; otherwise the latest wins.
        if player != nil, isPlaying, !state.isPlaying { return }
        let system = Source.system(state.bundleID)
        let newTrack = Track(id: "\(state.bundleID)|\(state.title)|\(state.artist)|\(state.album)",
                             title: state.title, artist: state.artist, album: state.album,
                             duration: state.duration)
        if source != system { source = system }
        if track != newTrack { track = newTrack }
        if isPlaying != state.isPlaying { isPlaying = state.isPlaying }
        position = state.position
        positionDate = state.positionDate
        let artworkKey = newTrack.id + "|" + state.artworkID
        if let data = state.artwork {
            artworkTrackID = artworkKey
            processArtwork(data, trackID: artworkKey)
        } else if state.artworkID.isEmpty, artworkTrackID != artworkKey {
            artworkTrackID = artworkKey
            setArtwork(nil, accent: .white)
        }
    }

    // MARK: - Notifications

    private func handle(_ info: [AnyHashable: Any], from source: Player) {
        let state = info["Player State"] as? String ?? ""
        if state == "Stopped" {
            if self.source == nil || player == source {
                clear()
                // Another app may be playing through the system: show it again.
                if systemState != nil { bridge.send(.refresh) }
            }
            return
        }
        // Another player is actively playing: ignore paused chatter from this one.
        if state != "Playing", let current = self.source, current != .scripted(source), isPlaying { return }

        let title = info["Name"] as? String ?? ""
        let artist = info["Artist"] as? String ?? ""
        let album = info["Album"] as? String ?? ""
        let durationMs: Double = switch source {
        case .music: (info["Total Time"] as? NSNumber)?.doubleValue ?? 0
        case .spotify: (info["Duration"] as? NSNumber)?.doubleValue ?? 0
        }
        let newTrack = Track(
            id: "\(source.rawValue)|\(title)|\(artist)|\(album)",
            title: title, artist: artist, album: album,
            duration: durationMs / 1000
        )
        apply(player: source, track: newTrack, playing: state == "Playing")

        if source == .spotify, let seconds = (info["Playback Position"] as? NSNumber)?.doubleValue {
            setPosition(seconds)
        } else {
            refreshPosition()
        }
    }

    private func apply(player source: Player, track newTrack: Track, playing: Bool) {
        if self.source != .scripted(source) { self.source = .scripted(source) }
        if track != newTrack { track = newTrack }
        if isPlaying != playing { isPlaying = playing }
        if artworkTrackID != newTrack.id {
            artworkTrackID = newTrack.id
            fetchArtwork(for: source, trackID: newTrack.id)
        }
    }

    private func clear() {
        source = nil
        track = nil
        isPlaying = false
        artwork = nil
        accent = .white
        artworkTrackID = nil
        setPosition(0)
    }

    private func setPosition(_ seconds: TimeInterval) {
        position = seconds
        positionDate = Date()
    }

    // MARK: - Initial state

    private func refreshFromRunningPlayers() {
        for source in Player.allCases where source.isRunning {
            let durationExpression = source == .music ? "duration of t" : "(duration of t) / 1000"
            let body = """
            if player state is stopped then return {"stopped"}
            set t to current track
            return {player state as text, name of t, artist of t, album of t, \(durationExpression), player position}
            """
            runner.run(source.script(body)) { [weak self] result in
                guard let self, let result, result.numberOfItems >= 6 else { return }
                let state = result.atIndex(1)?.stringValue ?? ""
                guard state == "playing" || (state == "paused" && self.source == nil) else { return }
                let title = result.atIndex(2)?.stringValue ?? ""
                let artist = result.atIndex(3)?.stringValue ?? ""
                let album = result.atIndex(4)?.stringValue ?? ""
                let track = Track(
                    id: "\(source.rawValue)|\(title)|\(artist)|\(album)",
                    title: title, artist: artist, album: album,
                    duration: result.atIndex(5)?.doubleValue ?? 0
                )
                self.apply(player: source, track: track, playing: state == "playing")
                self.setPosition(result.atIndex(6)?.doubleValue ?? 0)
            }
        }
    }

    // MARK: - Artwork

    private func fetchArtwork(for source: Player, trackID: String) {
        switch source {
        case .music:
            let body = """
            try
                if (count of artworks of current track) > 0 then return raw data of artwork 1 of current track
            end try
            return missing value
            """
            runner.run(source.script(body)) { [weak self] result in
                guard let self, self.artworkTrackID == trackID else { return }
                guard let data = result?.data, !data.isEmpty else { self.setArtwork(nil, accent: .white); return }
                self.processArtwork(data, trackID: trackID)
            }
        case .spotify:
            runner.run(source.script("return artwork url of current track")) { [weak self] result in
                guard let self, self.artworkTrackID == trackID, let string = result?.stringValue else { return }
                self.downloadSpotifyArtwork(string, trackID: trackID)
            }
        }
    }

    private func downloadSpotifyArtwork(_ string: String, trackID: String) {
        // Only HTTPS requests to Spotify's image CDN are allowed.
        guard let url = URL(string: string), url.scheme == "https", let host = url.host?.lowercased(),
              host == "i.scdn.co" || host.hasSuffix(".scdn.co") || host.hasSuffix(".spotifycdn.com")
        else { return }

        Task { [weak self] in
            guard let (data, response) = try? await Self.session.data(from: url),
                  (response as? HTTPURLResponse)?.statusCode == 200,
                  data.count < 8_000_000
            else { return }
            self?.processArtwork(data, trackID: trackID)
        }
    }

    private func processArtwork(_ data: Data, trackID: String) {
        Task { [weak self] in
            // Decode off the main thread.
            let processed = await Task.detached(priority: .utility) { ArtworkProcessor.process(data) }.value
            guard let self, self.artworkTrackID == trackID else { return }
            self.setArtwork(processed?.image, accent: processed?.accent ?? .white)
        }
    }

    private func setArtwork(_ image: NSImage?, accent: NSColor) {
        // A cover that follows a skip from Islet slides in from that side.
        let slide = Date().timeIntervalSince(skipDate) < 5 ? skipDirection : 0
        skipDate = .distantPast
        if artworkSlide != slide { artworkSlide = slide }
        // Animated: a non-square cover reshapes the artwork frame (and the island).
        withAnimation(.spring(response: 0.45, dampingFraction: 0.85)) {
            artwork = image
        }
        self.accent = accent
    }

    /// Width / height of the current cover, clamped to sensible bounds. Spotify podcasts
    /// and video episodes often have 16:9 covers.
    var artworkAspect: CGFloat {
        guard let size = artwork?.size, size.height > 0 else { return 1 }
        return min(max(size.width / size.height, 0.75), 1.78)
    }
}

#if DEBUG
extension NowPlayingService {
    /// Used by the `--snapshot` developer mode only.
    func debugInject(track: Track, artwork: NSImage?, accent: NSColor, playing: Bool, position: TimeInterval) {
        source = .scripted(.music)
        self.track = track
        self.artwork = artwork
        self.accent = accent
        isPlaying = playing
        setPosition(position)
    }
}
#endif

/// Decodes artwork safely (ImageIO, size-capped, downsampled) and extracts an accent color.
enum ArtworkProcessor {
    struct Result: @unchecked Sendable {
        let image: NSImage
        let accent: NSColor
    }

    static func process(_ data: Data) -> Result? {
        guard data.count < 20_000_000,
              let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 300,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
        ]
        guard var cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        if let trimmed = trimLetterbox(cgImage) { cgImage = trimmed }
        let image = NSImage(cgImage: cgImage, size: NSSize(width: cgImage.width, height: cgImage.height))
        return Result(image: image, accent: accentColor(of: cgImage))
    }

    /// Crops uniform black (or near-black) bars added around a picture to fit a square,
    /// so the real shape of the cover shows. Returns nil when there's nothing to trim.
    static func trimLetterbox(_ image: CGImage) -> CGImage? {
        let width = image.width, height = image.height
        guard width > 20, height > 20,
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let data = context.data else { return nil }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        let pixels = data.bindMemory(to: UInt8.self, capacity: width * height * 4)

        func isDark(x: Int, y: Int) -> Bool {
            let i = (y * width + x) * 4
            return Int(pixels[i]) + Int(pixels[i + 1]) + Int(pixels[i + 2]) < 3 * 18
        }
        // A line is a bar if (almost) every sampled pixel on it is dark.
        func rowIsBar(_ y: Int) -> Bool { stride(from: 0, to: width, by: 3).allSatisfy { isDark(x: $0, y: y) } }
        func columnIsBar(_ x: Int) -> Bool { stride(from: 0, to: height, by: 3).allSatisfy { isDark(x: x, y: $0) } }

        var top = 0, bottom = height - 1, left = 0, right = width - 1
        while top < height / 3, rowIsBar(top) { top += 1 }
        while bottom > height * 2 / 3, rowIsBar(bottom) { bottom -= 1 }
        while left < width / 3, columnIsBar(left) { left += 1 }
        while right > width * 2 / 3, columnIsBar(right) { right -= 1 }

        let minBar = max(width, height) / 25
        let trimVertical = top >= minBar && height - 1 - bottom >= minBar
        let trimHorizontal = left >= minBar && width - 1 - right >= minBar
        guard trimVertical || trimHorizontal else { return nil }
        let rect = CGRect(x: trimHorizontal ? left : 0, y: trimVertical ? top : 0,
                          width: (trimHorizontal ? right - left + 1 : width),
                          height: (trimVertical ? bottom - top + 1 : height))
        return context.makeImage()?.cropping(to: rect)
    }

    /// Saturation-weighted average color, brightened so it reads well on black.
    static func accentColor(of image: CGImage) -> NSColor {
        let side = 12
        var pixels = [UInt8](repeating: 0, count: side * side * 4)
        let drawn: Bool = pixels.withUnsafeMutableBytes { buffer in
            guard let context = CGContext(
                data: buffer.baseAddress, width: side, height: side, bitsPerComponent: 8,
                bytesPerRow: side * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.interpolationQuality = .medium
            context.draw(image, in: CGRect(x: 0, y: 0, width: side, height: side))
            return true
        }
        guard drawn else { return .white }

        var r = 0.0, g = 0.0, b = 0.0, total = 0.0
        for i in stride(from: 0, to: pixels.count, by: 4) {
            let pr = Double(pixels[i]) / 255, pg = Double(pixels[i + 1]) / 255, pb = Double(pixels[i + 2]) / 255
            let maxC = max(pr, pg, pb), minC = min(pr, pg, pb)
            let saturation = maxC == 0 ? 0 : (maxC - minC) / maxC
            let weight = 0.05 + saturation * saturation * maxC
            r += pr * weight; g += pg * weight; b += pb * weight; total += weight
        }
        guard total > 0 else { return .white }

        let average = NSColor(srgbRed: r / total, green: g / total, blue: b / total, alpha: 1)
        var hue: CGFloat = 0, saturation: CGFloat = 0, brightness: CGFloat = 0, alpha: CGFloat = 0
        average.getHue(&hue, saturation: &saturation, brightness: &brightness, alpha: &alpha)
        if saturation < 0.12 { return NSColor(white: 0.92, alpha: 1) }
        return NSColor(hue: hue, saturation: min(saturation * 1.2, 0.8), brightness: max(brightness, 0.85), alpha: 1)
    }
}
