import SwiftUI

/// Files dragged over the open island: two destinations side by side, the shelf on the
/// left and Claude on the right. The half under the pointer lights up; releasing there
/// sends the files to it.
struct DropChooser: View {
    var target: NotchViewModel.DropTarget
    var count: Int

    @Environment(\.islandTheme) private var theme

    var body: some View {
        VStack(spacing: 8) {
            // Its own row above the cards: it never overlaps their outlines.
            Text(count == 1 ? "1 élément" : "\(max(count, 1)) éléments")
                .font(.system(size: 10, weight: .semibold).monospacedDigit())
                .foregroundStyle(.primary.opacity(0.7))
                .contentTransition(.numericText())
                .padding(.horizontal, 8)
                .frame(height: 18)
                .background(Capsule().fill(.primary.opacity(0.1)))
                .opacity(count > 0 ? 1 : 0)

            HStack(spacing: 12) {
                DropCard(active: target == .shelf, tint: theme.uiAccent,
                         title: "Garder sur l'étagère",
                         detail: "À glisser ailleurs ou envoyer par AirDrop") { active in
                    Image(systemName: active ? "tray.and.arrow.down.fill" : "tray.fill")
                        .font(.system(size: 28, weight: .semibold))
                        .contentTransition(.symbolEffect(.replace))
                        .symbolEffect(.bounce, value: active)
                }
                DropCard(active: target == .claude, tint: ClaudeView.tint,
                         title: "Demander à Claude",
                         detail: count > 1 ? "Claude lit ces \(count) éléments, vous posez la question"
                                           : "Claude lit le fichier, vous posez la question") { active in
                    ClaudeMark(thinking: active, size: 26)
                }
            }
            // Room for the active card's slight lift and glow.
            .padding(.horizontal, 2)
            .padding(.bottom, 2)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Déposer les fichiers : à gauche sur l'étagère, à droite pour Claude")
    }
}

private struct DropCard<Glyph: View>: View {
    var active: Bool
    var tint: Color
    var title: String
    var detail: String
    @ViewBuilder var glyph: (Bool) -> Glyph

    @State private var phase: CGFloat = 0

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        VStack(spacing: 9) {
            glyph(active)
                .foregroundStyle(active ? tint : .primary.opacity(0.55))
                .frame(height: 34)
            Text(title)
                .font(.system(size: 13, weight: .semibold))
            Text(detail)
                .font(.system(size: 10.5))
                .foregroundStyle(.primary.opacity(0.5))
                .multilineTextAlignment(.center)
                .lineLimit(2)
                .padding(.horizontal, 14)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(shape.fill(active ? tint.opacity(0.16) : Color.primary.opacity(0.05)))
        .overlay {
            // "Marching ants" around the destination that will receive the drop.
            shape.strokeBorder(active ? tint.opacity(0.9) : Color.primary.opacity(0.15),
                               style: StrokeStyle(lineWidth: active ? 1.6 : 1, dash: [6, 5], dashPhase: phase))
        }
        .shadow(color: tint.opacity(active ? 0.35 : 0), radius: 14)
        .scaleEffect(active ? 1 : 0.95)
        .opacity(active ? 1 : 0.62)
        .animation(.spring(response: 0.32, dampingFraction: 0.7), value: active)
        .onAppear {
            guard !AnimationTuning.reduceMotion else { return }
            withAnimation(.linear(duration: 0.9).repeatForever(autoreverses: false)) { phase = -22 }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}
