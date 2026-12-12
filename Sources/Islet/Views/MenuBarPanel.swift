import CoreAudio
import SwiftUI

/// Timing shared by the device lists and the panel's own resize (see AppDelegate), so the
/// window and its content move as one.
enum PanelMotion {
    static let duration: Double = 0.3
    static let animation = Animation.timingCurve(0.42, 0, 0.58, 1, duration: duration)   // ease in-out
}

/// The panel opened from Islet's menu bar icon: an audio control center (now playing,
/// output and input devices and levels, per-app volume, alert volume) plus app actions.
struct MenuBarPanel: View {
    @ObservedObject var vm: NotchViewModel
    @ObservedObject var media: NowPlayingService
    @ObservedObject var volume: VolumeService
    @ObservedObject var devices: AudioDeviceStore
    @ObservedObject var apps: AppVolumeService
    @ObservedObject var themeStore: ThemeStore
    var openSettings: () -> Void
    var openIsland: () -> Void = {}
    var quit: () -> Void
    /// Reports the content height, so the popover can follow it smoothly.
    var onHeightChange: (CGFloat) -> Void = { _ in }

    private var accent: Color { themeStore.theme.uiAccent }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            if media.track != nil {
                NowPlayingCard(media: media, accent: themeStore.theme.accent(artwork: media.accent))
            }

            PanelSection(title: "Sortie", symbol: "hifispeaker.2.fill") {
                LevelRow(symbol: outputSymbol, level: Double(volume.isMuted ? 0 : volume.level), muted: volume.isMuted,
                         enabled: volume.isAvailable, tint: accent,
                         onMute: { volume.toggleMute() },
                         onChange: { volume.setLevel(Float($0)) })
                DevicePicker(devices: devices.outputs, selected: devices.defaultOutput, accent: accent) {
                    devices.setDefaultOutput($0)
                }
            }

            PanelSection(title: "Entrée", symbol: "mic.fill") {
                if devices.inputAdjustable {
                    LevelRow(symbol: devices.inputMuted ? "mic.slash.fill" : "mic.fill",
                             level: Double(devices.inputMuted ? 0 : devices.inputLevel), muted: devices.inputMuted,
                             enabled: true, tint: accent,
                             onMute: { devices.toggleInputMute() },
                             onChange: { devices.setInputLevel(Float($0)) })
                }
                DevicePicker(devices: devices.inputs, selected: devices.defaultInput, accent: accent) {
                    devices.setDefaultInput($0)
                }
            }

            if !apps.apps.isEmpty {
                PanelSection(title: "Applications", symbol: "square.stack.3d.up.fill") {
                    ForEach(apps.apps) { app in
                        AppLevelRow(app: app, tint: accent,
                                    onMute: { apps.toggleMute(app.id) },
                                    onChange: { apps.setLevel($0, for: app.id) })
                    }
                }
            }

            PanelSection(title: "Sons système", symbol: "bell.fill") {
                LevelRow(symbol: "bell.fill", level: apps.alertVolume, muted: false, enabled: true, tint: accent,
                         onMute: nil,
                         onChange: { apps.setAlertVolume($0) },
                         onCommit: { _ in apps.previewAlert() })
            }

            footer
        }
        .padding(14)
        .frame(width: MenuBarPanelController.width)
        .fixedSize(horizontal: false, vertical: true)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { onHeightChange($0) }
        // Pinned to the top while the popover resizes around it.
        .frame(maxHeight: .infinity, alignment: .top)
        .environment(\.islandTheme, themeStore.theme)
        .animation(.spring(response: 0.35, dampingFraction: 0.85), value: apps.apps)
        .animation(.spring(response: 0.35, dampingFraction: 0.85), value: media.track?.id)
    }

    /// Snapshots run outside the app bundle: read the icon and version from the sources.
    private var appIcon: NSImage {
        if SnapshotMode.isActive, let icon = NSImage(contentsOfFile: "Resources/AppIcon.icns") { return icon }
        return NSApp.applicationIconImage
    }

    private var version: String {
        if SnapshotMode.isActive,
           let info = NSDictionary(contentsOfFile: "Resources/Info.plist"),
           let value = info["CFBundleShortVersionString"] as? String { return value }
        return vm.updater.currentVersion
    }

    private var outputSymbol: String {
        if volume.isMuted || volume.level == 0 { return "speaker.slash.fill" }
        return "speaker.wave.3.fill"
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(nsImage: appIcon)
                .resizable()
                .frame(width: 30, height: 30)
            VStack(alignment: .leading, spacing: 0) {
                Text("Islet").font(.system(size: 14, weight: .semibold))
                Text("Centre audio").font(.system(size: 11)).foregroundStyle(.secondary)
            }
            Spacer()
            PanelIconButton(symbol: "rectangle.topthird.inset.filled", help: "Ouvrir l'île") { openIsland() }
            PanelIconButton(symbol: "gearshape.fill", help: "Réglages") { openSettings() }
        }
    }

    private var footer: some View {
        HStack {
            if let release = vm.updater.availableRelease {
                Button {
                    Task { await vm.updater.install() }
                } label: {
                    Label("Mettre à jour (\(release.version))", systemImage: "arrow.down.circle.fill")
                }
                .buttonStyle(.borderless)
                .foregroundStyle(accent)
            } else {
                Text("Version \(version)")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
            }
            Spacer()
            if SnapshotMode.isActive {
                Text("Quitter Islet")
            } else {
                Button("Quitter Islet", action: quit)
                    .buttonStyle(.borderless)
                    .keyboardShortcut("q")
            }
        }
        .font(.system(size: 12, weight: .medium))
        .padding(.horizontal, 4)
        .padding(.top, 2)
    }
}

// MARK: - Building blocks

private struct PanelSection<Content: View>: View {
    var title: String
    var symbol: String
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(title, systemImage: symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.secondary)
                .labelStyle(.titleAndIcon)
            VStack(alignment: .leading, spacing: 6) { content }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(.primary.opacity(0.05)))
    }
}

/// Mute button + slider + percentage.
private struct LevelRow: View {
    var symbol: String
    var level: Double
    var muted: Bool
    var enabled: Bool
    var tint: Color
    var onMute: (() -> Void)?
    var onChange: (Double) -> Void
    var onCommit: (Double) -> Void = { _ in }

    @State private var shownPercent = 0
    private var percent: Int { Int((level * 100).rounded()) }

    var body: some View {
        HStack(spacing: 10) {
            Button { onMute?() } label: {
                Image(systemName: symbol)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(muted ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
                    .contentTransition(.symbolEffect(.replace))
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(PressScaleButtonStyle())
            .disabled(onMute == nil)
            .help(onMute == nil ? "" : (muted ? "Réactiver" : "Couper"))

            CapsuleSlider(value: level, tint: tint, onChange: onChange, onCommit: onCommit)

            Text("\(shownPercent) %")
                .font(.system(size: 11, weight: .medium).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 38, alignment: .trailing)
                .contentTransition(.numericText(value: Double(shownPercent)))
        }
        // Same rolling digits on every row: the change is wrapped in an explicit animation,
        // whatever transaction the level arrived in (app rows used to get one from the list).
        .onChange(of: percent) { _, new in
            withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) { shownPercent = new }
        }
        .onAppear { shownPercent = percent }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.45)
        .animation(.easeOut(duration: 0.15), value: muted)
    }
}

private struct AppLevelRow: View {
    var app: AppVolumeService.AppVolume
    var tint: Color
    var onMute: () -> Void
    var onChange: (Double) -> Void

    private var icon: NSImage? {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: app.id).map { NSWorkspace.shared.icon(forFile: $0.path) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                AppIconView(icon: icon, size: 16)
                Text(app.name).font(.system(size: 12, weight: .medium))
                Spacer()
            }
            LevelRow(symbol: app.muted ? "speaker.slash.fill" : "speaker.wave.2.fill",
                     level: app.muted ? 0 : app.level, muted: app.muted, enabled: true, tint: tint,
                     onMute: onMute, onChange: onChange)
        }
    }
}

/// The current device, unfolding into the list of available ones.
private struct DevicePicker: View {
    var devices: [AudioDeviceStore.Device]
    var selected: AudioObjectID
    var accent: Color
    var onSelect: (AudioObjectID) -> Void

    @State private var expanded = false

    private static let rowHeight: CGFloat = 26
    private static let rowSpacing: CGFloat = 1

    var body: some View {
        let current = devices.first { $0.id == selected }
        let listHeight = CGFloat(devices.count) * Self.rowHeight + CGFloat(max(devices.count - 1, 0)) * Self.rowSpacing
        VStack(spacing: 2) {
            Button {
                withAnimation(PanelMotion.animation) { expanded.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: current?.symbol ?? "questionmark")
                        .font(.system(size: 12, weight: .medium))
                        .frame(width: 22)
                    Text(current?.name ?? "Aucun appareil")
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                    Spacer()
                    if devices.count > 1 {
                        Image(systemName: "chevron.down")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(.secondary)
                            .rotationEffect(.degrees(expanded ? 180 : 0))
                    }
                }
                .padding(.vertical, 5)
                .padding(.horizontal, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(devices.count < 2)

            // Always laid out; only its visible height animates (0 ↔ exact height), which
            // interpolates continuously instead of inserting / removing rows.
            VStack(spacing: Self.rowSpacing) {
                ForEach(devices) { device in
                    DeviceRow(device: device, selected: device.id == selected, accent: accent) {
                        onSelect(device.id)
                        withAnimation(PanelMotion.animation) { expanded = false }
                    }
                    .frame(height: Self.rowHeight)
                }
            }
            .frame(height: expanded ? listHeight : 0, alignment: .top)
            .clipped()
            .opacity(expanded ? 1 : 0)
            .allowsHitTesting(expanded)
            .accessibilityHidden(!expanded)
        }
    }
}

private struct DeviceRow: View {
    var device: AudioDeviceStore.Device
    var selected: Bool
    var accent: Color
    var action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: device.symbol)
                    .font(.system(size: 11, weight: .medium))
                    .frame(width: 22)
                Text(device.name)
                    .font(.system(size: 12))
                    .lineLimit(1)
                Spacer()
                if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(accent)
                }
            }
            .padding(.vertical, 5)
            .padding(.horizontal, 6)
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(.primary.opacity(hovering ? 0.08 : 0)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}

private struct NowPlayingCard: View {
    @ObservedObject var media: NowPlayingService
    var accent: Color

    var body: some View {
        if let track = media.track {
            HStack(spacing: 10) {
                ArtworkView(image: media.artwork, cornerRadius: 8)
                    .frame(width: 42 * media.artworkAspect, height: 42)
                    .shadow(color: accent.opacity(0.25), radius: 6, y: 2)
                VStack(alignment: .leading, spacing: 1) {
                    Text(track.title.isEmpty ? "Sans titre" : track.title)
                        .font(.system(size: 12.5, weight: .semibold))
                    Text(track.artist.isEmpty ? (media.playerName ?? "") : track.artist)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                .lineLimit(1)
                Spacer(minLength: 4)
                HStack(spacing: 2) {
                    PanelIconButton(symbol: "backward.fill", help: "Précédent") { media.previous() }
                    PanelIconButton(symbol: media.isPlaying ? "pause.fill" : "play.fill",
                                    help: media.isPlaying ? "Pause" : "Lecture") { media.togglePlayPause() }
                    PanelIconButton(symbol: "forward.fill", help: "Suivant") { media.next() }
                }
            }
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(.primary.opacity(0.05)))
            .transition(.opacity.combined(with: .scale(scale: 0.96, anchor: .top)))
        }
    }
}

private struct PanelIconButton: View {
    var symbol: String
    var help: String
    var action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 12, weight: .semibold))
                .contentTransition(.symbolEffect(.replace))
                .frame(width: 26, height: 26)
                .background(Circle().fill(.primary.opacity(hovering ? 0.1 : 0)))
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.12), value: hovering)
        .help(help)
        .accessibilityLabel(help)
    }
}
