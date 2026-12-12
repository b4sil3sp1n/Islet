import SwiftUI

struct NotchRootView: View {
    @ObservedObject var vm: NotchViewModel

    var body: some View {
        let size = vm.islandFrameSize
        let radii = vm.radii
        let shape = NotchShape(topRadius: radii.top, bottomRadius: radii.bottom)
        let theme = vm.themeStore.theme
        let open = vm.status == .open

        ZStack(alignment: .top) {
            IslandSurface(shape: shape, open: open, theme: theme)
                .shadow(color: .black.opacity(theme.shadow ? shadowOpacity : 0), radius: shadowRadius, y: shadowRadius / 3)

            content
                .padding(.horizontal, radii.top)
                .frame(width: size.width, height: size.height, alignment: .top)
                .clipShape(shape)

            if theme.glowBorder {
                GlowBorder(media: vm.media, shape: NotchShape(topRadius: radii.top, bottomRadius: radii.bottom, closesTop: false),
                           theme: theme, visible: open)
            }
        }
        .frame(width: size.width, height: size.height)
        .contentShape(shape)
        .gesture(TapGesture().onEnded { vm.islandTapped() }, including: vm.status == .open ? .subviews : .all)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .environment(\.islandTheme, theme)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Islet")
    }

    private var shadowOpacity: Double {
        switch vm.status {
        case .open: 0.55
        case .peeking: 0.3
        case .closed: 0
        }
    }

    private var shadowRadius: CGFloat {
        switch vm.status {
        case .open: 22
        case .peeking: 8
        case .closed: 0
        }
    }

    /// Both layouts are driven by explicit opacity on a single curve each, instead of
    /// SwiftUI transitions: AppKit-backed views and Liquid Glass don't follow transition
    /// modifiers (blur, removal snapshots), which made some elements arrive or leave
    /// before the others.
    private var content: some View {
        let compactVisible = vm.status != .open
        let theme = vm.themeStore.theme
        // The closed island is always black (it extends the hardware notch): its content
        // always uses the dark palette, whatever the theme.
        var closedTheme = theme
        closedTheme.appearance = .dark
        return ZStack(alignment: .top) {
            CompactView(vm: vm, media: vm.media, timer: vm.timer, notifications: vm.notifications, capture: vm.capture,
                    visible: compactVisible)
                .opacity(compactVisible ? 1 : 0)
                .scaleEffect(compactVisible ? 1 : 0.96, anchor: .top)
                // Appears once the shape has nearly landed; disappears at once.
                .animation(compactVisible ? .smooth(duration: 0.28).delay(0.14) : .easeOut(duration: 0.08),
                           value: compactVisible)
                .allowsHitTesting(compactVisible)
                .environment(\.colorScheme, .dark)
                .environment(\.islandTheme, closedTheme)

            if vm.expandedMounted {
                IslandGrowth(from: vm.openOriginScale, grown: vm.expandedGrown) {
                    ExpandedView(vm: vm)
                }
                    // 0.001 rather than 0 while pre-warmed: fully transparent views may be
                    // skipped by the renderer, which would defeat the warm-up.
                    .opacity(vm.expandedVisible ? 1 : 0.001)
                    .allowsHitTesting(vm.status == .open)
                    .environment(\.colorScheme, theme.scheme)
                    .transition(.identity)
            }
        }
    }
}

/// The island's body. Closed: always solid black, to extend the hardware notch. Open:
/// black, light, or Liquid Glass per the theme; the colours cross-fade with the shape.
private struct IslandSurface: View {
    var shape: NotchShape
    var open: Bool
    var theme: IslandTheme

    var body: some View {
        let glass = open && theme.usesGlass
        ZStack {
            // macOS lets clicks through a window's fully transparent pixels, to whatever
            // app is below. Liquid Glass and the pages' faint fills can leave the island
            // nearly transparent: an invisible veil keeps every click inside it ours (it
            // would otherwise reach the app below and count as a click outside).
            shape.fill(Color.black.opacity(0.012))
            if theme.usesGlass {
                glassLayer
                    .opacity(glass ? 1 : 0)
            }
            shape
                .fill(open ? theme.openSurface : .black)
                .opacity(glass ? 0 : 1)
        }
    }

    @ViewBuilder
    private var glassLayer: some View {
        // A light tint keeps text legible over any wallpaper.
        let tint = theme.scheme == .dark ? Color.black.opacity(0.38) : Color.white.opacity(0.3)
        if #available(macOS 26.0, *), !SnapshotMode.isActive {
            Color.clear.glassEffect(.regular.tint(tint), in: shape)
        } else {
            shape.fill(theme.scheme == .dark ? Color(white: 0.16, opacity: 0.9) : Color(white: 0.9, opacity: 0.9))
        }
    }
}

/// Optional hairline outlining the open island, lit from below in the accent colour.
private struct GlowBorder: View {
    @ObservedObject var media: NowPlayingService
    var shape: NotchShape
    var theme: IslandTheme
    var visible: Bool

    var body: some View {
        let accent = theme.accent(artwork: media.accent)
        shape
            .stroke(LinearGradient(colors: [accent.opacity(0), accent.opacity(0.55), accent.opacity(0.9)],
                                   startPoint: .top, endPoint: .bottom),
                    lineWidth: 1.2)
            .opacity(visible ? 1 : 0)
            .allowsHitTesting(false)
    }
}

/// Grows the open content from the island's starting width to full size, anchored on the
/// camera, with the same spring as the shape: the content's width equals the island's at
/// every frame, so the layout seems to be poured out of the notch. Only opening animates
/// this; on close the content keeps its size and simply fades (the shape covers it).
private struct IslandGrowth<Content: View>: View {
    var from: CGFloat
    /// Driven by the view model, inside the same transaction as the shape.
    var grown: Bool
    @ViewBuilder var content: Content
    @State private var shown = false

    var body: some View {
        content
            .scaleEffect(shown ? 1 : from, anchor: .top)
            .onAppear {
                // Mounted at the moment of opening (not pre-warmed): animate from here.
                if grown { withAnimation(.islandOpen) { shown = true } }
            }
            .onChange(of: grown) { _, value in
                if value {
                    withAnimation(.islandOpen) { shown = true }
                } else {
                    shown = false
                }
            }
    }
}

// MARK: - Compact (closed) island

struct CompactView: View {
    @ObservedObject var vm: NotchViewModel
    @ObservedObject var media: NowPlayingService
    @ObservedObject var timer: TimerService
    @ObservedObject var notifications: NotificationService
    @ObservedObject var capture: ScreenCaptureService
    var visible: Bool

    var body: some View {
        let height = vm.notch.size.height
        let side = vm.sideWidth(for: vm.compact)

        VStack(spacing: 0) {
            HStack(spacing: 0) {
                leading
                    .frame(width: side, height: height, alignment: .leading)
                Color.clear
                    .frame(width: vm.notch.size.width, height: height)
                trailing
                    .frame(width: side, height: height, alignment: .trailing)
            }
            if let peek = peekText {
                PeekRow(primary: peek.0, secondary: peek.1)
                    .frame(width: vm.notch.size.width + side * 2 - 28, height: NotchViewModel.peekRowHeight, alignment: .center)
                    .padding(.bottom, 2)
                    .transition(.asymmetric(
                        insertion: .islandContent(anchor: .top).animation(.smooth(duration: 0.32).delay(0.08)),
                        removal: .islandContent(anchor: .top).animation(.easeOut(duration: 0.12))
                    ))
            }
        }
        .overlay(alignment: .top) {
            if case .audioDevice(let name, let symbol) = vm.compact {
                DeviceConnectedCard(name: name, kind: AudioDeviceKind(symbol: symbol, name: name))
                    .padding(.top, height - 6)
                    .frame(width: vm.notch.size.width + side * 2)
            }
            if case .claudeCard(let card) = vm.compact {
                // Clear of the camera: its first line (and the project pill) sits a few
                // points under the notch's bottom edge, never behind it.
                ClaudeCardView(card: card, hovering: vm.status == .peeking)
                    .padding(.top, height + 5)
                    .frame(width: vm.notch.size.width + side * 2)
            }
            if case .captured(let id) = vm.compact, let shot = capture.recents.first(where: { $0.id == id }) {
                CaptureLandedCard(capture: shot, directory: ScreenCaptureService.saveDirectoryName)
                    .padding(.top, height - 2)
                    .frame(width: vm.notch.size.width + side * 2)
            }
        }
        .modifier(LockFade(active: vm.lockFadingOut && vm.compact.kind == "lock"))
        .id(vm.compact.kind)
        .transition(transition)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    @Environment(\.islandTheme) private var theme
    private var accent: Color { theme.accent(artwork: media.accent) }

    /// Locked: no transition at all (see `lockChanged`). The padlock, once open, is drawn
    /// into the camera (shrinks toward it, blurs and fades) while the island settles back;
    /// other activities fade out at once rather than being cut by the shrinking outline.
    private var transition: AnyTransition {
        if vm.lock.isLocked { return .identity }
        // After the padlock: wait until it has been drawn into the camera, so the two
        // never overlap.
        let delay = vm.previousCompact.kind == "lock" ? 0.16 : 0.08
        var insertion = AnyTransition.islandContent(anchor: .center).animation(.smooth(duration: 0.3).delay(delay))
        if case .claudeCard = vm.compact {
            // The card stages its own entrance (mark, then title, then text): the whole only
            // fades in from the camera, with no blur on top of theirs.
            insertion = AnyTransition.opacity.combined(with: .scale(scale: 0.97, anchor: .top))
                .animation(.smooth(duration: 0.26).delay(0.05))
        }
        switch vm.compact {
        case .lock, .captured, .claudeCard:
            return .asymmetric(insertion: insertion,
                               removal: .islandAbsorb.animation(.timingCurve(0.4, 0, 0.2, 1, duration: 0.46)))
        default:
            return .asymmetric(insertion: insertion, removal: .opacity.animation(.easeOut(duration: 0.12)))
        }
    }

    private var peekText: (String, String)? {
        switch vm.compact {
        case .trackPeek(let title, let artist): (title, artist)
        case .update(let version): ("Islet \(version) est disponible", "Cliquez pour mettre à jour")
        case .notification(_, _, let title, let body): (title, body)
        default: nil
        }
    }

    private func equalizer(bars: Int = 4) -> some View {
        Equalizer(color: theme.accentNSColor(artwork: media.accent), isAnimating: media.isPlaying, barCount: bars,
                      visible: visible, showDelay: 0.14)
    }

    private static func countdown(to date: Date) -> String {
        let minutes = Int((date.timeIntervalSinceNow / 60).rounded(.up))
        return minutes <= 0 ? "Maint." : "\(minutes) min"
    }

    @ViewBuilder
    private var leading: some View {
        let height = vm.notch.size.height
        switch vm.compact {
        case .idle:
            EmptyView()
        case .media, .skip, .trackPeek:
            SwipeNudge(swipe: vm.mediaSwipe) {
                ArtworkView(image: media.artwork, cornerRadius: 6, slide: media.artworkSlide)
                    .frame(width: (height - 12) * media.artworkAspect, height: height - 12)
            }
            .padding(.leading, 8)
        case .lock(let locked):
            // Slightly left of the ear's centre, clear of the camera.
            Image(systemName: locked ? "lock.fill" : "lock.open.fill")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(.white)
                .contentTransition(.symbolEffect(.replace))
                .frame(width: 18)
                .padding(.leading, 3)
        case .volume(let level, let muted):
            Image(systemName: muted ? "speaker.slash.fill" : "speaker.wave.3.fill", variableValue: Double(level))
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(.white)
                .contentTransition(.symbolEffect(.replace))
                .padding(.leading, 14)
        case .battery(_, let charging):
            Image(systemName: charging ? "bolt.fill" : "battery.25percent")
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(charging ? .green : .red)
                .symbolEffect(.pulse, options: .repeating, isActive: charging)
                .padding(.leading, 14)
        case .audioDevice:
            EmptyView()
        case .timer:
            TimerRing(timer: timer, lineWidth: 2.6)
                .frame(width: 17, height: 17)
                .padding(.leading, 11)
        case .timerDone:
            RingingBell(color: .orange)
                .padding(.leading, 13)
        case .notification(_, let bundleID, _, _):
            AppIconView(icon: notifications.icon(for: bundleID), size: height - 10)
                .padding(.leading, 7)
        case .update:
            Image(systemName: "arrow.down.circle.fill")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(theme.uiAccent)
                .symbolEffect(.bounce, options: .repeat(2), value: vm.compact)
                .padding(.leading, 12)
        case .captureCountdown(_, let video):
            Image(systemName: video ? "record.circle" : "camera.fill")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(video ? .red : .white)
                .padding(.leading, 12)
        case .recording:
            RecordingDot(stop: vm.status == .peeking)
                .padding(.leading, 12)
        case .captured:
            EmptyView()
        case .claudeCard(let card):
            ClaudeCardMark(kind: card.kind)
                .padding(.leading, 12)
        case .claudeWorking:
            ClaudeMark(thinking: true, size: 12)
                .padding(.leading, 11)
        case .colorPicked(let picked):
            ColorDrop(color: picked.color, size: height - 14)
                .padding(.leading, 11)
        case .fileDrag:
            Image(systemName: "tray.and.arrow.down.fill")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(.white)
                .symbolEffect(.pulse, options: .repeating)
                .padding(.leading, 12)
        case .event(_, let start, let color):
            HStack(spacing: 6) {
                Image(systemName: "calendar")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Color(nsColor: color))
                Text(Self.countdown(to: start))
                    .font(.system(size: 11, weight: .semibold).monospacedDigit())
                    .foregroundStyle(.white.opacity(0.85))
                    .lineLimit(1)
            }
            .padding(.leading, 12)
        }
    }

    @ViewBuilder
    private var trailing: some View {
        switch vm.compact {
        case .idle:
            EmptyView()
        case .media, .trackPeek:
            equalizer()
                .frame(width: 16, height: 13)
                .padding(.trailing, 10)
        case .skip(let forward):
            Image(systemName: forward ? "forward.fill" : "backward.fill")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(accent)
                .symbolEffect(.bounce, value: forward)
                .padding(.trailing, 10)
        case .audioDevice:
            EmptyView()
        case .timer:
            TimerLabel(timer: timer, size: 12)
                .padding(.trailing, 12)
        case .notification:
            RingingBell(color: .white)
                .padding(.trailing, 13)
        case .update:
            EmptyView()
        case .timerDone:
            Text("Terminé")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.orange)
                .padding(.trailing, 13)
        case .lock:
            if media.isPlaying {
                equalizer()
                    .frame(width: 16, height: 13)
                    .padding(.trailing, 10)
            }
        case .volume(let level, let muted):
            ZStack(alignment: .leading) {
                Capsule().fill(.white.opacity(0.18))
                Capsule()
                    .fill(.white)
                    .frame(width: max(6, 64 * CGFloat(muted ? 0 : level)))
            }
            .frame(width: 64, height: 6)
            .padding(.trailing, 16)
            .animation(.spring(response: 0.3, dampingFraction: 0.8), value: level)
        case .battery(let level, let charging):
            HStack(spacing: 6) {
                Text("\(level) %")
                    .font(.system(size: 11, weight: .semibold).monospacedDigit())
                    .foregroundStyle(charging ? .green : .red)
                BatteryGlyph(level: level, charging: charging)
            }
            .padding(.trailing, 12)
        case .captureCountdown(let remaining, let video):
            CountdownDigits(remaining: remaining, tint: video ? .red : .white)
                .padding(.trailing, 11)
        case .recording(let started):
            RecordingClock(started: started)
                .padding(.trailing, 12)
        case .colorPicked(let picked):
            HStack(spacing: 4) {
                Text(picked.string(.hex))
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundStyle(.white)
                Image(systemName: "checkmark")
                    .font(.system(size: 8, weight: .heavy))
                    .foregroundStyle(.white.opacity(0.55))
            }
            .padding(.trailing, 11)
            .accessibilityLabel("Couleur \(picked.string(.hex)) copiée")
        case .captured:
            EmptyView()
        case .claudeCard(let card):
            ClaudeCardStatus(kind: card.kind, queued: card.queued)
                .padding(.trailing, 12)
        case .claudeWorking:
            ThinkingDots(color: .white, size: 4)
                .padding(.trailing, 12)
        case .fileDrag:
            Text("Déposer")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.white.opacity(0.85))
                .fixedSize()
                .padding(.trailing, 11)
        case .event(let title, _, _):
            Text(title)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.white.opacity(0.85))
                .lineLimit(1)
                .truncationMode(.tail)
                .padding(.trailing, 12)
                .padding(.leading, 6)
        }
    }
}

/// The open padlock drawn into the camera: shrinks toward the notch's centre, blurs, fades.
private struct LockFade: ViewModifier {
    var active: Bool

    func body(content: Content) -> some View {
        content
            .scaleEffect(active ? 0.55 : 1, anchor: .top)
            .blur(radius: active ? 6 : 0)
            .opacity(active ? 0 : 1)
    }
}

/// Second row under the camera: track title · artist, or sender · message.
private struct PeekRow: View {
    var primary: String
    var secondary: String

    var body: some View {
        HStack(spacing: 5) {
            Text(primary)
                .foregroundStyle(.white)
                .layoutPriority(1)
            if !secondary.isEmpty {
                Text("·").foregroundStyle(.white.opacity(0.35))
                Text(secondary).foregroundStyle(.white.opacity(0.6))
            }
        }
        .font(.system(size: 12, weight: .semibold))
        .lineLimit(1)
        .truncationMode(.tail)
    }
}

private struct RingingBell: View {
    var color: Color
    @State private var ring = 0

    var body: some View {
        Image(systemName: "bell.fill")
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(color)
            .symbolEffect(.bounce, options: .repeat(3), value: ring)
            .onAppear { ring += 1 }
    }
}

/// Audio device connection card: a live 3D model of the device on the left (rising into
/// the ear of the island), name and a "Connecté" check that land just after it.
private struct DeviceConnectedCard: View {
    var name: String
    var kind: AudioDeviceKind
    @State private var appeared = false

    var body: some View {
        HStack(spacing: 10) {
            model
                .frame(width: 112, height: 112)
                .padding(.top, -34)
                .padding(.leading, 4)
            VStack(alignment: .leading, spacing: 5) {
                Text(name)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .offset(x: appeared ? 0 : 14)
                    .blur(radius: appeared ? 0 : 6)
                    .opacity(appeared ? 1 : 0)
                    .animation(.spring(response: 0.5, dampingFraction: 0.82).delay(0.28), value: appeared)
                HStack(spacing: 6) {
                    ConnectedCheck()
                    Text("Connecté")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.white.opacity(0.6))
                }
                .offset(x: appeared ? 0 : 14)
                .blur(radius: appeared ? 0 : 6)
                .opacity(appeared ? 1 : 0)
                .animation(.spring(response: 0.5, dampingFraction: 0.82).delay(0.4), value: appeared)
            }
            Spacer(minLength: 12)
        }
        .padding(.horizontal, 10)
        .onAppear { appeared = true }
    }

    @ViewBuilder
    private var model: some View {
        #if DEBUG
        if SnapshotMode.isActive {
            Image(nsImage: DeviceModelView.debugRender(kind, size: 224)).resizable()
        } else {
            DeviceModelView(kind: kind, duration: NotchViewModel.deviceCardDuration)
        }
        #else
        DeviceModelView(kind: kind, duration: NotchViewModel.deviceCardDuration)
        #endif
    }
}

/// A ring that draws itself, then fills green with a checkmark.
private struct ConnectedCheck: View {
    @State private var progress: CGFloat = 0
    @State private var checked = false

    var body: some View {
        ZStack {
            Circle()
                .stroke(.white.opacity(0.14), lineWidth: 2)
            Circle()
                .trim(from: 0, to: progress)
                .stroke(Color.green, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Circle()
                .fill(Color.green)
                .scaleEffect(checked ? 1 : 0.4)
                .opacity(checked ? 1 : 0)
            Image(systemName: "checkmark")
                .font(.system(size: 8.5, weight: .black))
                .foregroundStyle(.black)
                .scaleEffect(checked ? 1 : 0.2)
                .opacity(checked ? 1 : 0)
        }
        .frame(width: 16, height: 16)
        .scaleEffect(checked ? 1 : 0.9)
        .onAppear {
            withAnimation(.easeInOut(duration: 0.5).delay(0.5)) { progress = 1 }
            withAnimation(.spring(response: 0.34, dampingFraction: 0.5).delay(1.0)) { checked = true }
        }
    }
}

/// The colour just picked: a drop that lands with a little splash ring.
private struct ColorDrop: View {
    var color: Color
    var size: CGFloat
    @State private var landed = false

    var body: some View {
        ZStack {
            Circle()
                .stroke(color, lineWidth: 1.5)
                .scaleEffect(landed ? 1.9 : 0.6)
                .opacity(landed ? 0 : 0.9)
            Circle()
                .fill(color)
                .overlay(Circle().strokeBorder(.white.opacity(0.35), lineWidth: 1))
                .scaleEffect(landed ? 1 : 0.2)
        }
        .frame(width: size, height: size)
        .onAppear {
            guard !AnimationTuning.reduceMotion else { landed = true; return }
            withAnimation(.spring(response: 0.42, dampingFraction: 0.55).delay(0.12)) { landed = true }
        }
    }
}
