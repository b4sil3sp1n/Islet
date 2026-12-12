#if DEBUG
import AppKit
import SwiftUI

/// Developer tool (debug builds only): renders the screenshots used in the README.
///   swift run Islet --readme-shots docs/images
@MainActor
enum ReadmeShots {
    static func run(into directory: URL) {
        Preferences.registerDefaults()
        SnapshotMode.isActive = true
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        let vm = NotchViewModel()
        vm.debugSetNotch(NotchMetrics(size: CGSize(width: 187, height: 34), centerX: 0, hasHardwareNotch: true))
        vm.media.debugInject(
            track: .init(id: "demo", title: "Midnight City", artist: "M83", album: "Hurry Up, We're Dreaming", duration: 243),
            artwork: artwork(), accent: NSColor(srgbRed: 0.98, green: 0.45, blue: 0.62, alpha: 1),
            playing: true, position: 96
        )
        let today = Calendar.current.startOfDay(for: Date())
        vm.calendar.debugInject([
            .init(id: "1", title: "Cours de design d'interaction", start: today.addingTimeInterval(9 * 3600),
                  end: today.addingTimeInterval(11 * 3600), isAllDay: false, color: .systemOrange, location: "Salle B204"),
            .init(id: "2", title: "Réunion projet tutoré", start: today.addingTimeInterval(14 * 3600),
                  end: today.addingTimeInterval(15 * 3600), isAllDay: false, color: .systemBlue, location: nil),
            .init(id: "3", title: "Sport", start: today.addingTimeInterval(18 * 3600),
                  end: today.addingTimeInterval(19.5 * 3600), isAllDay: false, color: .systemGreen, location: nil),
        ])
        vm.notifications.debugInject([
            .init(bundleID: "com.apple.MobileSMS", appName: "Messages", title: "Léa", subtitle: "",
                  body: "On se retrouve à 19 h devant le ciné ? J'ai pris les places 🎬", date: Date().addingTimeInterval(-40), isLive: true, canReply: true),
            .init(bundleID: "com.apple.mail", appName: "Mail", title: "Scolarité", subtitle: "Planning du semestre",
                  body: "Le planning du semestre est disponible.", date: Date().addingTimeInterval(-900), isLive: false, canReply: false),
            .init(bundleID: "com.apple.iCal", appName: "Calendrier", title: "Soutenance", subtitle: "",
                  body: "Demain à 10:00 · Salle B204", date: Date().addingTimeInterval(-3600), isLive: false, canReply: false),
        ])
        vm.debugStartTimer(25 * 60, remaining: 17 * 60 + 42)
        // Fixed values rather than this Mac's live battery and volume.
        vm.battery.debugInject(level: 76)
        vm.volume.debugInject(level: 0.55)
        vm.brightness.debugInject(display: 0.62, keyboard: 0.35)
        vm.colorPicker.debugInject([(0.98, 0.45, 0.62), (0.2, 0.55, 0.95), (0.13, 0.78, 0.5), (0.99, 0.8, 0.2), (0.55, 0.36, 0.96)])
        let shot = ScreenCaptureService.Capture(
            url: URL(fileURLWithPath: "/tmp/Capture d’écran 2026-12-11 à 10.24.18.png"),
            thumbnail: screenshot(), isVideo: false, date: Date())
        vm.capture.debugInject(shot)

        var dark = IslandTheme()
        dark.accent = .artwork
        var light = IslandTheme()
        light.appearance = .light
        light.accent = .indigo

        let scenes: [(String, NotchViewModel.Status, NotchViewModel.Compact, NotchViewModel.Tab, IslandTheme)] = [
            ("open-home", .open, .media, .home, dark),
            ("open-notifications", .open, .media, .notifications, dark),
            ("open-timer", .open, .media, .timer, dark),
            ("open-light", .open, .media, .home, light),
            ("closed-media", .closed, .media, .home, dark),
            ("closed-track", .closed, .trackPeek(title: "Midnight City", artist: "M83"), .home, dark),
            ("closed-notification", .closed, .notification(id: UUID(), bundleID: "com.apple.MobileSMS", title: "Léa",
                                                            body: "On se retrouve à 19 h devant le ciné ?"), .home, dark),
            ("closed-airpods", .closed, .audioDevice(name: "AirPods Pro", symbol: "airpods.pro"), .home, dark),
            ("closed-timer", .closed, .timer, .home, dark),
            ("closed-volume", .closed, .volume(level: 0.62, muted: false), .home, dark),
            ("closed-recording", .closed, .recording(started: Date().addingTimeInterval(-47)), .home, dark),
            ("closed-captured", .closed, .captured(id: shot.id), .home, dark),
            ("open-capture", .open, .media, .capture, dark),
            ("closed-file-drag", .closed, .fileDrag, .home, dark),
            ("closed-color", .closed, .colorPicked(.init(id: UUID(), red: 0.98, green: 0.45, blue: 0.62)), .home, dark),
            ("closed-claude-code", .closed, .claudeCard(ClaudeCard(id: "readme-cli", source: .terminal(.init(pid: 0, bundlePath: nil)),
                                                                   kind: .permission, title: "Exécuter une commande",
                                                                   detail: "npm run build", project: "portfolio")), .home, dark),
            ("open-controls", .open, .media, .controls, dark),
            ("closed-claude", .closed, .claudeCard(ClaudeCard(id: "readme", source: .desktop(nil), kind: .finished,
                                                              title: "Refonte de la page d'accueil",
                                                              detail: "La grille remplace le carrousel, et les tests passent.",
                                                              project: "site-vitrine", queued: 1)), .home, dark),
        ]
        vm.notes.debugInject(NotesDemo.notes())
        for (name, kind) in [("open-notes", Note.Kind.sketch), ("open-notes-text", .text)] {
            vm.themeStore.debugSet(dark)
            if let note = vm.notes.notes.first(where: { $0.kind == kind }) { vm.notes.select(note.id) }
            vm.debugForce(status: .open, compact: .media, tab: .notes)
            save(desktop(NotchRootView(vm: vm), width: 860, height: 370), name, in: directory)
        }
        vm.claude.debugInject([
            (question: "Résume ce texte en quelques points.", label: "Résumer : « Compte rendu de la réunion projet tutoré du 10 décembre… »",
             answer: "• Maquettes validées, **démo prévue vendredi**.\n• Léa reprend l'onboarding, Hugo les tests.\n• Reste à fixer la date de la soutenance."),
        ])
        vm.themeStore.debugSet(dark)
        vm.debugForce(status: .open, compact: .media, tab: .claude)
        save(desktop(NotchRootView(vm: vm), width: 860, height: 370), "open-claude", in: directory)
        vm.claude.debugInjectAgent(permission: true)
        vm.debugForce(status: .open, compact: .media, tab: .claude)
        save(desktop(NotchRootView(vm: vm), width: 860, height: 370), "open-claude-agent", in: directory)
        vm.claude.debugInject([])

        // Files dragged over the island, Claude's half under the pointer.
        vm.themeStore.debugSet(dark)
        vm.debugForce(status: .open, compact: .media, tab: .home)
        vm.debugSetDrop(targeted: true, target: .claude, count: 2)
        save(desktop(NotchRootView(vm: vm), width: 860, height: 290), "open-drop-claude", in: directory)
        vm.debugSetDrop(targeted: false, target: .shelf, count: 0)

        for (name, status, compact, tab, theme) in scenes {
            vm.themeStore.debugSet(theme)
            vm.debugForce(status: status, compact: compact, tab: tab)
            let height: CGFloat = status == .open ? 290 : (compact.extraHeight > 0 ? 150 : 90)
            save(desktop(NotchRootView(vm: vm), width: 860, height: height), name, in: directory)
        }

        // 3D models.
        let kinds: [AudioDeviceKind] = [.earbudsPro, .earbuds, .overEar, .headphones, .speaker, .laptop]
        let models = HStack(spacing: 0) {
            ForEach(Array(kinds.enumerated()), id: \.offset) { _, kind in
                Image(nsImage: DeviceModelView.debugRender(kind, size: 300)).resizable().frame(width: 150, height: 150)
            }
        }
        .background(.black)
        save(models, "models-3d", in: directory)

        // Appearance previews from the settings.
        var glass = IslandTheme(); glass.material = .glass; glass.accent = .pink
        var mint = IslandTheme(); mint.size = .compact; mint.accent = .mint; mint.glowBorder = true
        let previews = VStack(spacing: 12) {
            HStack(spacing: 12) {
                ThemePreview(theme: dark).frame(width: 420, height: 190)
                ThemePreview(theme: light).frame(width: 420, height: 190)
            }
            HStack(spacing: 12) {
                ThemePreview(theme: glass).frame(width: 420, height: 190)
                ThemePreview(theme: mint).frame(width: 420, height: 190)
            }
        }
        .padding(12)
        .background(Color(white: 0.12))
        save(previews, "themes", in: directory)
        // Menu bar panel, light and dark.
        vm.themeStore.debugSet(IslandTheme())
        let apps = AppVolumeService()
        apps.debugInject([.init(id: "com.apple.Music", name: "Musique", level: 0.72, muted: false),
                          .init(id: "com.spotify.client", name: "Spotify", level: 0, muted: true)], alert: 0.45)
        let devices = AudioDeviceStore()
        let panel = HStack(alignment: .top, spacing: 16) {
            ForEach([ColorScheme.light, .dark], id: \.self) { scheme in
                MenuBarPanel(vm: vm, media: vm.media, volume: vm.volume, devices: devices, apps: apps,
                             themeStore: vm.themeStore, openSettings: {}, quit: {})
                    .background(scheme == .dark ? Color(white: 0.16) : Color(white: 0.96))
                    .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .environment(\.colorScheme, scheme)
            }
        }
        .padding(16)
        .background(LinearGradient(colors: [Color(red: 0.3, green: 0.4, blue: 0.7), Color(red: 0.8, green: 0.55, blue: 0.65)],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
        save(panel, "menu-bar-panel", in: directory)

        print("README screenshots written to \(directory.path)")
    }

    private static func desktop<Content: View>(_ content: Content, width: CGFloat, height: CGFloat) -> some View {
        ZStack(alignment: .top) {
            LinearGradient(colors: [Color(red: 0.2, green: 0.3, blue: 0.6), Color(red: 0.45, green: 0.38, blue: 0.7),
                                    Color(red: 0.85, green: 0.55, blue: 0.65)],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            Rectangle().fill(.black.opacity(0.18)).frame(height: 35)
            content
        }
        .frame(width: width, height: height)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .padding(1)
    }

    private static func save<Content: View>(_ view: Content, _ name: String, in directory: URL) {
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        guard let image = renderer.nsImage, let tiff = image.tiffRepresentation,
              let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return }
        try? png.write(to: directory.appendingPathComponent("\(name).png"))
    }

    /// A fake desktop screenshot for the "capture saved" card.
    private static func screenshot() -> NSImage {
        let image = NSImage(size: NSSize(width: 480, height: 300))
        image.lockFocus()
        NSGradient(colors: [NSColor.systemTeal, NSColor.systemIndigo])?.draw(in: NSRect(x: 0, y: 0, width: 480, height: 300), angle: -30)
        NSColor.white.withAlphaComponent(0.85).setFill()
        NSBezierPath(roundedRect: NSRect(x: 60, y: 50, width: 300, height: 190), xRadius: 12, yRadius: 12).fill()
        NSColor.black.withAlphaComponent(0.12).setFill()
        NSRect(x: 60, y: 220, width: 300, height: 20).fill()
        image.unlockFocus()
        return image
    }

    private static func artwork() -> NSImage {
        let image = NSImage(size: NSSize(width: 300, height: 300))
        image.lockFocus()
        NSGradient(colors: [NSColor.systemPink, NSColor.systemPurple, NSColor.systemIndigo])?
            .draw(in: NSRect(x: 0, y: 0, width: 300, height: 300), angle: -45)
        NSGradient(colors: [NSColor.white.withAlphaComponent(0.45), NSColor.white.withAlphaComponent(0)])?
            .draw(fromCenter: NSPoint(x: 90, y: 210), radius: 0, toCenter: NSPoint(x: 90, y: 210), radius: 150, options: [])
        image.unlockFocus()
        return image
    }
}
#endif
