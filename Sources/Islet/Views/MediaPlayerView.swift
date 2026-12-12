import SwiftUI

struct MediaPlayerView: View {
    @ObservedObject var media: NowPlayingService
    @ObservedObject var volume: VolumeService
    var swipe: SwipeOffset
    var visible: Bool

    @Environment(\.islandTheme) private var theme
    private var accent: Color { theme.accent(artwork: media.accent) }

    var body: some View {
        if let track = media.track {
            player(track)
        } else {
            emptyState
        }
    }

    private func player(_ track: NowPlayingService.Track) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            // A two-finger swipe on the player skips the track: this row follows the fingers.
            SwipeNudge(swipe: swipe) { header(track) }

            PlaybackProgress(media: media, accent: accent)
                .disabled(!media.canSeek)

            HStack(spacing: 0) {
                HStack(spacing: 6) {
                    IslandIconButton(symbol: "backward.fill", size: 14, frame: 30, help: "Précédent") { media.previous() }
                    PlayPauseButton(isPlaying: media.isPlaying) { media.togglePlayPause() }
                    IslandIconButton(symbol: "forward.fill", size: 14, frame: 30, help: "Suivant") { media.next() }
                }
                Spacer(minLength: 12)
                VolumeControl(volume: volume)
                    .frame(width: 120)
            }
        }
        .background(alignment: .topLeading) {
            // Soft glow tinted by the artwork.
            Circle()
                .fill(accent)
                .frame(width: 120, height: 120)
                .blur(radius: 46)
                .opacity(0.13)
                .offset(x: -50, y: -50)
                .allowsHitTesting(false)
                .animation(.easeInOut(duration: 0.8), value: media.accent)
        }
        .accessibilityAction(named: "Morceau suivant") { media.next() }
        .accessibilityAction(named: "Morceau précédent") { media.previous() }
    }

    private func header(_ track: NowPlayingService.Track) -> some View {
        HStack(spacing: 12) {
            // Follows the cover's real shape (square, 16:9 video, portrait…).
            ArtworkView(image: media.artwork, cornerRadius: 13, slide: media.artworkSlide)
                .frame(width: 62 * media.artworkAspect, height: 62)
                .shadow(color: accent.opacity(0.28), radius: 9, y: 2)
                .overlay(alignment: .bottomTrailing) {
                    if let icon = media.playerIcon {
                        Image(nsImage: icon)
                            .resizable()
                            .frame(width: 20, height: 20)
                            .shadow(color: .black.opacity(0.5), radius: 2)
                            .offset(x: 6, y: 6)
                            .transition(.scale(scale: 0.6).combined(with: .opacity))
                            .id(media.source?.bundleID)
                    }
                }
                .animation(.spring(response: 0.35, dampingFraction: 0.75), value: media.source)
                .onTapGesture { media.openPlayer() }
                .help("Ouvrir \(media.playerName ?? "le lecteur")")

            VStack(alignment: .leading, spacing: 2) {
                Text(track.title.isEmpty ? "Sans titre" : track.title)
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(.primary)
                Text(track.artist.isEmpty ? (media.playerName ?? "") : track.artist)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(.primary.opacity(0.6))
                if !track.album.isEmpty {
                    Text(track.album)
                        .font(.system(size: 11))
                        .foregroundStyle(.primary.opacity(0.38))
                }
            }
            .lineLimit(1)
            .truncationMode(.tail)
            .contentTransition(.opacity)
            .animation(.easeInOut(duration: 0.3), value: track.id)

            Spacer(minLength: 0)

            Equalizer(color: theme.accentNSColor(artwork: media.accent), isAnimating: media.isPlaying, barCount: 5,
                      visible: visible, showDelay: 0.08)
                .frame(width: 22, height: 16)
                .opacity(media.isPlaying ? 1 : 0.35)
                .padding(.trailing, 2)
        }
    }

    private var emptyState: some View {
        HStack(spacing: 14) {
            ZStack {
                RoundedRectangle(cornerRadius: 13, style: .continuous)
                    .fill(LinearGradient(colors: [Color(white: 0.2), Color(white: 0.1)],
                                         startPoint: .topLeading, endPoint: .bottomTrailing))
                Image(systemName: "music.note")
                    .font(.system(size: 22, weight: .semibold))
                    .foregroundStyle(.primary.opacity(0.45))
            }
            .frame(width: 62, height: 62)

            VStack(alignment: .leading, spacing: 6) {
                Text("Aucune lecture")
                    .font(.system(size: 14, weight: .semibold))
                Text("Lancez un morceau dans Musique, Spotify, Deezer ou sur YouTube.")
                    .font(.system(size: 11))
                    .foregroundStyle(.primary.opacity(0.5))
                    .fixedSize(horizontal: false, vertical: true)
                Button("Ouvrir Musique") { media.openPlayer() }
                    .buttonStyle(PillButtonStyle())
            }
            Spacer(minLength: 0)
        }
        .frame(maxHeight: .infinity, alignment: .center)
    }
}

private struct PlaybackProgress: View {
    @ObservedObject var media: NowPlayingService
    var accent: Color

    @State private var scrubbing: Double?

    var body: some View {
        // Ticks only while playing and while the island is open (this view exists only then).
        TimelineView(.animation(minimumInterval: 0.5, paused: !media.isPlaying || scrubbing != nil)) { context in
            let duration = media.track?.duration ?? 0
            let elapsed = scrubbing.map { $0 * duration } ?? media.elapsed(at: context.date)
            let progress = duration > 0 ? elapsed / duration : 0

            HStack(spacing: 8) {
                Text(Self.format(elapsed))
                    .frame(width: 34, alignment: .leading)
                CapsuleSlider(value: progress, tint: accent,
                              onChange: { scrubbing = $0 },
                              onCommit: { value in
                                  media.seek(to: value * duration)
                                  scrubbing = nil
                              })
                Text("-" + Self.format(max(duration - elapsed, 0)))
                    .frame(width: 38, alignment: .trailing)
            }
            .font(.system(size: 10, weight: .medium).monospacedDigit())
            .foregroundStyle(.primary.opacity(0.5))
        }
    }

    static func format(_ seconds: TimeInterval) -> String {
        guard seconds.isFinite else { return "0:00" }
        let total = Int(seconds.rounded(.down))
        let hours = total / 3600, minutes = (total % 3600) / 60, secs = total % 60
        return hours > 0
            ? String(format: "%d:%02d:%02d", hours, minutes, secs)
            : String(format: "%d:%02d", minutes, secs)
    }
}

private struct VolumeControl: View {
    @ObservedObject var volume: VolumeService

    var body: some View {
        HStack(spacing: 8) {
            Button { volume.toggleMute() } label: {
                Image(systemName: volume.isMuted ? "speaker.slash.fill" : "speaker.wave.3.fill",
                      variableValue: Double(volume.level))
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.primary.opacity(0.75))
                    .contentTransition(.symbolEffect(.replace))
                    .frame(width: 18)
            }
            .buttonStyle(PressScaleButtonStyle())
            .help(volume.isMuted ? "Réactiver le son" : "Couper le son")

            CapsuleSlider(value: volume.isMuted ? 0 : Double(volume.level),
                          onChange: { volume.setLevel(Float($0)) })
        }
        .disabled(!volume.isAvailable)
        .opacity(volume.isAvailable ? 1 : 0.4)
    }
}
