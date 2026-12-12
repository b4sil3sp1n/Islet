#if DEBUG
import AppKit
import SwiftUI

/// Developer tool (debug builds only): renders every island state to PNG files so the
/// design can be reviewed without screen-recording permission.
///   swift run Islet --snapshot /tmp/islet-shots
@MainActor
enum DebugSnapshot {
    static func run(into directory: URL) {
        Preferences.registerDefaults()
        SnapshotMode.isActive = true
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)

        let vm = NotchViewModel()
        vm.debugSetNotch(NotchMetrics(size: CGSize(width: 185, height: 32), centerX: 0, hasHardwareNotch: true))
        vm.media.debugInject(
            track: .init(id: "demo", title: "Midnight City", artist: "M83", album: "Hurry Up, We're Dreaming", duration: 243),
            artwork: demoArtwork(), accent: NSColor(srgbRed: 0.98, green: 0.45, blue: 0.62, alpha: 1),
            playing: true, position: 96
        )

        let states: [(String, NotchViewModel.Status, NotchViewModel.Compact, NotchViewModel.Tab)] = [
            ("01-closed", .closed, .idle, .home),
            ("02-peeking", .peeking, .idle, .home),
            ("03-media", .closed, .media, .home),
            ("04-media-hover", .peeking, .media, .home),
            ("05-volume", .closed, .volume(level: 0.62, muted: false), .home),
            ("06-battery", .closed, .battery(level: 82, charging: true), .home),
            ("07-lock", .closed, .lock(locked: true), .home),
            ("08-unlock", .closed, .lock(locked: false), .home),
            ("09-audio", .closed, .audioDevice(name: "AirPods Pro de Timothé", symbol: "airpods.pro"), .home),
            ("10-event", .closed, .event(title: "Réunion projet MMI", start: Date().addingTimeInterval(300), color: .systemOrange), .home),
            ("11-open-home", .open, .idle, .home),
            ("12-open-shelf", .open, .idle, .shelf),
            ("13-track-peek", .closed, .trackPeek(title: "Midnight City", artist: "M83"), .home),
            ("14-timer", .closed, .timer, .home),
            ("15-timer-done", .closed, .timerDone, .home),
            ("16-open-timer", .open, .idle, .timer),
            ("17-notification", .closed, .notification(id: UUID(), bundleID: "com.apple.MobileSMS", title: "Léa", body: "On se retrouve à 19 h devant le ciné ?"), .home),
            ("18-open-notifications", .open, .idle, .notifications),
            ("29-capture-countdown", .closed, .captureCountdown(remaining: 3, video: false), .home),
            ("30-recording", .closed, .recording(started: Date().addingTimeInterval(-47)), .home),
            ("31-recording-hover", .peeking, .recording(started: Date().addingTimeInterval(-47)), .home),
            ("32-captured", .closed, .captured(id: demoCapture.id), .home),
            ("33-open-capture", .open, .idle, .capture),
            ("34-open-controls", .open, .idle, .controls),
            ("35-color-picked", .closed, .colorPicked(.init(id: UUID(), red: 0.98, green: 0.45, blue: 0.62)), .home),
        ]
        vm.colorPicker.debugInject([(0.98, 0.45, 0.62), (0.2, 0.55, 0.95), (0.13, 0.78, 0.5), (0.99, 0.8, 0.2), (0.1, 0.1, 0.12)])
        vm.capture.debugInject(demoCapture)
        vm.notifications.debugInject([
            .init(bundleID: "com.apple.MobileSMS", appName: "Messages", title: "Léa", subtitle: "",
                  body: "On se retrouve à 19 h devant le ciné ? J'ai pris les places 🎬", date: Date().addingTimeInterval(-40), isLive: true, canReply: true),
            .init(bundleID: "com.apple.mail", appName: "Mail", title: "Scolarité MMI", subtitle: "Planning S6",
                  body: "Le planning du semestre 6 est disponible sur l'ENT.", date: Date().addingTimeInterval(-900), isLive: false, canReply: false),
            .init(bundleID: "com.apple.iCal", appName: "Calendrier", title: "Soutenance projet", subtitle: "",
                  body: "Demain à 10:00 · Salle B204", date: Date().addingTimeInterval(-3600), isLive: false, canReply: false),
        ])
        vm.debugStartTimer(25 * 60, remaining: 17 * 60 + 42)

        for (name, status, compact, tab) in states {
            vm.debugForce(status: status, compact: compact, tab: tab)
            let view = ZStack(alignment: .top) {
                LinearGradient(colors: [Color(red: 0.36, green: 0.42, blue: 0.62), Color(red: 0.75, green: 0.55, blue: 0.6)],
                               startPoint: .top, endPoint: .bottom)
                Rectangle().fill(.ultraThinMaterial).frame(height: 32)
                NotchRootView(vm: vm)
            }
            .frame(width: 820, height: status == .open ? 300 : 110)

            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            if let image = renderer.nsImage,
               let tiff = image.tiffRepresentation,
               let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
                try? png.write(to: directory.appendingPathComponent("\(name).png"))
            }
        }
        // Calendar on the next week (navigation capsule with "Aujourd'hui", busy-day dots).
        vm.calendar.shiftWeek(1)
        vm.calendar.debugInject([
            .init(id: "a", title: "Soutenance projet", start: Date().addingTimeInterval(7 * 86400), end: Date().addingTimeInterval(7 * 86400 + 3600),
                  isAllDay: false, color: .systemOrange, location: "B204"),
            .init(id: "b", title: "Sport", start: Date().addingTimeInterval(9 * 86400), end: Date().addingTimeInterval(9 * 86400 + 3600),
                  isAllDay: false, color: .systemGreen, location: nil),
        ])
        vm.debugForce(status: .open, compact: .media, tab: .home)
        render(vm, name: "39-calendar-next-week", into: directory)

        // Files dragged over the open island, then handed to Claude.
        for (name, target) in [("36-drop-shelf", NotchViewModel.DropTarget.shelf), ("37-drop-claude", .claude)] {
            vm.debugForce(status: .open, compact: .idle, tab: .home)
            vm.debugSetDrop(targeted: true, target: target, count: 2)
            render(vm, name: name, into: directory)
        }
        vm.debugSetDrop(targeted: false, target: .shelf, count: 0)
        vm.claude.debugInjectAttachments([URL(fileURLWithPath: "/Users/demo/Documents/Rapport de stage.pdf"),
                                          URL(fileURLWithPath: "/Users/demo/Desktop/maquette.png")])
        vm.debugForce(status: .open, compact: .idle, tab: .claude)
        render(vm, name: "38-claude-attachments", into: directory)
        vm.claude.debugInjectAttachments([])

        let cards = ImageRenderer(content: NotificationsView.debugCards(vm.notifications))
        cards.scale = 2
        if let image = cards.nsImage, let tiff = image.tiffRepresentation,
           let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            try? png.write(to: directory.appendingPathComponent("19-cards.png"))
        }
        // Letterboxed 16:9 cover (square with black bars), as Spotify sometimes sends.
        if let data = letterboxedArtwork().tiffRepresentation,
           let png = NSBitmapImageRep(data: data)?.representation(using: .png, properties: [:]),
           let processed = ArtworkProcessor.process(png) {
            vm.media.debugInject(
                track: .init(id: "wide", title: "Épisode 42 · Design & code", artist: "Podcast MMI", album: "", duration: 3600),
                artwork: processed.image, accent: processed.accent, playing: true, position: 600
            )
            for (name, status) in [("20-wide-media", NotchViewModel.Status.closed), ("21-wide-open", .open)] {
                vm.debugForce(status: status, compact: .media, tab: .home)
                let view = ZStack(alignment: .top) {
                    Color(red: 0.4, green: 0.45, blue: 0.62)
                    NotchRootView(vm: vm)
                }
                .frame(width: 820, height: status == .open ? 300 : 90)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                if let image = renderer.nsImage, let tiff = image.tiffRepresentation,
                   let out = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
                    try? out.write(to: directory.appendingPathComponent("\(name).png"))
                }
            }
        }

        // Theme variants of the open island.
        vm.media.debugInject(
            track: .init(id: "demo", title: "Midnight City", artist: "M83", album: "Hurry Up, We're Dreaming", duration: 243),
            artwork: demoArtwork(), accent: NSColor(srgbRed: 0.98, green: 0.45, blue: 0.62, alpha: 1),
            playing: true, position: 96
        )
        func themed(_ edit: (inout IslandTheme) -> Void) -> IslandTheme {
            var theme = IslandTheme()
            edit(&theme)
            return theme
        }
        let variants: [(String, IslandTheme)] = [
            ("22-light", themed { $0.appearance = .light }),
            ("23-glass-dark", themed { $0.material = .glass }),
            ("24-glass-light", themed { $0.material = .glass; $0.appearance = .light; $0.accent = .indigo }),
            ("25-compact-size", themed { $0.size = .compact; $0.accent = .mint }),
            ("26-large-size", themed { $0.size = .large; $0.accent = .orange; $0.glowBorder = true }),
            ("27-light-notifications", themed { $0.appearance = .light; $0.accent = .purple }),
        ]
        for (name, theme) in variants {
            vm.themeStore.debugSet(theme)
            vm.debugForce(status: .open, compact: .media, tab: name.contains("notifications") ? .notifications : .home)
            let view = ZStack(alignment: .top) {
                LinearGradient(colors: [Color(red: 0.36, green: 0.42, blue: 0.62), Color(red: 0.75, green: 0.55, blue: 0.6)],
                               startPoint: .top, endPoint: .bottom)
                NotchRootView(vm: vm)
            }
            .frame(width: 900, height: 300)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            if let image = renderer.nsImage, let tiff = image.tiffRepresentation,
               let out = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
                try? out.write(to: directory.appendingPathComponent("\(name).png"))
            }
        }
        vm.themeStore.debugSet(IslandTheme())

        // Settings preview for a few themes, side by side.
        let previews = HStack(spacing: 12) {
            ForEach(Array(variants.prefix(4).enumerated()), id: \.offset) { _, variant in
                ThemePreview(theme: variant.1).frame(width: 420, height: 190)
            }
        }
        .padding(12)
        .background(Color(white: 0.15))
        let previewRenderer = ImageRenderer(content: previews)
        previewRenderer.scale = 2
        if let image = previewRenderer.nsImage, let tiff = image.tiffRepresentation,
           let out = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            try? out.write(to: directory.appendingPathComponent("28-settings-previews.png"))
        }

        // Notes tab: text, sketch, empty, light theme.
        vm.notes.debugInject(NotesDemo.notes())
        for (name, kind, theme) in [("34-notes-text", Note.Kind.text, IslandTheme()),
                                    ("35-notes-sketch", .sketch, IslandTheme()),
                                    ("37-notes-sketch-light", .sketch, themed { $0.appearance = .light; $0.accent = .indigo })] {
            vm.themeStore.debugSet(theme)
            if let note = vm.notes.notes.first(where: { $0.kind == kind }) { vm.notes.select(note.id) }
            vm.debugForce(status: .open, compact: .idle, tab: .notes)
            let view = ZStack(alignment: .top) {
                LinearGradient(colors: [Color(red: 0.36, green: 0.42, blue: 0.62), Color(red: 0.75, green: 0.55, blue: 0.6)],
                               startPoint: .top, endPoint: .bottom)
                NotchRootView(vm: vm)
            }
            .frame(width: 820, height: 360)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            if let image = renderer.nsImage, let tiff = image.tiffRepresentation,
               let out = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
                try? out.write(to: directory.appendingPathComponent("\(name).png"))
            }
        }
        vm.themeStore.debugSet(IslandTheme())
        vm.notes.debugInject([])
        vm.debugForce(status: .open, compact: .idle, tab: .notes)
        let empty = ImageRenderer(content: ZStack(alignment: .top) {
            Color(red: 0.4, green: 0.45, blue: 0.62)
            NotchRootView(vm: vm)
        }.frame(width: 820, height: 360))
        empty.scale = 2
        if let image = empty.nsImage, let tiff = image.tiffRepresentation,
           let out = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            try? out.write(to: directory.appendingPathComponent("36-notes-empty.png"))
        }

        let kinds: [(String, AudioDeviceKind)] = [("earbuds", .earbuds), ("earbudsPro", .earbudsPro), ("overEar", .overEar),
                                                  ("headphones", .headphones), ("speaker", .speaker), ("laptop", .laptop), ("display", .display)]
        for (name, kind) in kinds {
            let image = DeviceModelView.debugRender(kind, size: 360)
            if let tiff = image.tiffRepresentation,
               let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
                try? png.write(to: directory.appendingPathComponent("3d-\(name).png"))
            }
        }
        print("Snapshots written to \(directory.path)")
    }

    private static let demoCapture = ScreenCaptureService.Capture(
        url: URL(fileURLWithPath: "/tmp/Capture d’écran 2026-12-10 à 14.32.05.png"),
        thumbnail: demoScreenshot(), isVideo: false, date: Date())

    private static func render(_ vm: NotchViewModel, name: String, into directory: URL) {
        let view = ZStack(alignment: .top) {
            LinearGradient(colors: [Color(red: 0.36, green: 0.42, blue: 0.62), Color(red: 0.75, green: 0.55, blue: 0.6)],
                           startPoint: .top, endPoint: .bottom)
            Rectangle().fill(.ultraThinMaterial).frame(height: 32)
            NotchRootView(vm: vm)
        }
        .frame(width: 820, height: vm.status == .open ? 340 : 110)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        if let image = renderer.nsImage, let tiff = image.tiffRepresentation,
           let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            try? png.write(to: directory.appendingPathComponent("\(name).png"))
        }
    }

    private static func demoScreenshot() -> NSImage {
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

    private static func letterboxedArtwork() -> NSImage {
        let image = NSImage(size: NSSize(width: 640, height: 640))
        image.lockFocus()
        NSColor.black.setFill()
        NSRect(x: 0, y: 0, width: 640, height: 640).fill()
        NSGradient(colors: [NSColor.systemTeal, NSColor.systemBlue, NSColor.systemPurple])?
            .draw(in: NSRect(x: 0, y: 140, width: 640, height: 360), angle: 20)
        image.unlockFocus()
        return image
    }

    private static func demoArtwork() -> NSImage {
        let image = NSImage(size: NSSize(width: 300, height: 300))
        image.lockFocus()
        NSGradient(colors: [NSColor.systemPink, NSColor.systemPurple, NSColor.systemIndigo])?
            .draw(in: NSRect(x: 0, y: 0, width: 300, height: 300), angle: -45)
        image.unlockFocus()
        return image
    }
}
#endif
