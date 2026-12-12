import SwiftUI

// The closed island's Claude moments: a task finished in Claude Desktop (or in the
// island's Claude tab), Claude waiting for an answer or a permission.

/// Card under the camera: what finished, and its last words. Text slides in after the
/// shape has opened; successive cards swap in place.
struct ClaudeCardView: View {
    var card: ClaudeCard
    /// The pointer is on the island: hint that a click opens the conversation.
    var hovering: Bool

    var body: some View {
        ZStack {
            CardContent(card: card, hovering: hovering)
                .id(card.id)
                .transition(.asymmetric(
                    insertion: .modifier(active: SwapModifier(progress: 0, direction: 1), identity: SwapModifier(progress: 1, direction: 1)),
                    removal: .modifier(active: SwapModifier(progress: 0, direction: -1), identity: SwapModifier(progress: 1, direction: -1))))
        }
        .animation(.spring(response: 0.45, dampingFraction: 0.82), value: card.id)
    }
}

private struct SwapModifier: ViewModifier {
    var progress: CGFloat
    var direction: CGFloat

    func body(content: Content) -> some View {
        content
            .offset(y: 14 * direction * (1 - progress))
            .blur(radius: 3 * (1 - progress))
            .opacity(Double(progress))
    }
}

private struct CardContent: View {
    var card: ClaudeCard
    var hovering: Bool
    @State private var appeared = SnapshotMode.isActive

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(card.title)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.white)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .shimmerOnce(delay: 0.65)
                    if let project = card.project, !project.isEmpty {
                        Text(project)
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(.white.opacity(0.55))
                            .lineLimit(1)
                            .padding(.horizontal, 6)
                            .frame(height: 15)
                            .background(Capsule().fill(.white.opacity(0.1)))
                            .layoutPriority(-1)
                    }
                }
                .offset(x: appeared ? 0 : 10)
                .opacity(appeared ? 1 : 0)
                .animation(.spring(response: 0.48, dampingFraction: 0.86).delay(0.14), value: appeared)

                Text(detail)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.white.opacity(0.62))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .offset(x: appeared ? 0 : 14)
                        .opacity(appeared ? 1 : 0)
                    .animation(.spring(response: 0.5, dampingFraction: 0.82).delay(0.26), value: appeared)
            }
            Spacer(minLength: 4)
            Image(systemName: card.opensClaudeTab ? "arrow.up.forward.app" : "arrow.up.forward")
                .font(.system(size: 11, weight: .bold))
                .foregroundStyle(.white.opacity(0.75))
                .frame(width: 24, height: 24)
                .background(Circle().fill(.white.opacity(0.12)))
                .scaleEffect(hovering ? 1 : 0.5)
                .opacity(hovering ? 1 : 0)
                .animation(.spring(response: 0.3, dampingFraction: 0.7), value: hovering)
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 4)
        .onAppear { appeared = true }
        .help(help)
    }

    private var help: String {
        if card.opensClaudeTab { return "Ouvrir l'onglet Claude" }
        if case .terminal = card.source { return "Revenir au terminal" }
        return "Ouvrir la conversation dans Claude"
    }

    private var detail: String {
        if !card.detail.isEmpty { return card.detail }
        switch card.kind {
        case .finished: return "Claude a terminé."
        case .needsInput: return "Claude attend votre réponse."
        case .permission: return "Claude demande votre accord."
        }
    }
}

/// Claude's mark arriving: spins in from small, with a ring of light bursting out of it.
struct ClaudeCardMark: View {
    var kind: ClaudeCard.Kind
    @State private var appeared = SnapshotMode.isActive
    @State private var burst = SnapshotMode.isActive

    var body: some View {
        ZStack {
            Circle()
                .stroke(ClaudeView.tint, lineWidth: 1.5)
                .frame(width: 18, height: 18)
                .scaleEffect(burst ? 2.1 : 0.6)
                .opacity(burst ? 0 : 0.9)
            ClaudeMark(thinking: false, size: 14, color: ClaudeView.tint)
                .scaleEffect(appeared ? 1 : 0.2)
                .rotationEffect(.degrees(appeared ? 0 : -135))
                .opacity(appeared ? 1 : 0)
        }
        .frame(width: 20, height: 20)
        .onAppear {
            withAnimation(.spring(response: 0.55, dampingFraction: 0.58).delay(0.08)) { appeared = true }
            withAnimation(.easeOut(duration: 0.7).delay(0.2)) { burst = true }
        }
    }
}

/// Right ear: a check that draws itself (finished), or what Claude waits for, and how
/// many more cards follow.
struct ClaudeCardStatus: View {
    var kind: ClaudeCard.Kind
    var queued: Int

    var body: some View {
        HStack(spacing: 6) {
            if queued > 0 {
                Text("+\(queued)")
                    .font(.system(size: 10, weight: .bold).monospacedDigit())
                    .foregroundStyle(.white.opacity(0.8))
                    .contentTransition(.numericText(value: Double(queued)))
                    .padding(.horizontal, 5)
                    .frame(height: 15)
                    .background(Capsule().fill(.white.opacity(0.16)))
                    .transition(.scale(scale: 0.5).combined(with: .opacity))
            }
            switch kind {
            case .finished:
                DrawnCheck(color: .green)
            case .needsInput:
                WaitingGlyph(symbol: "ellipsis.bubble.fill")
            case .permission:
                WaitingGlyph(symbol: "hand.raised.fill")
            }
        }
        .animation(.spring(response: 0.35, dampingFraction: 0.7), value: queued)
    }
}

/// A ring that draws itself, then fills with a checkmark.
private struct DrawnCheck: View {
    var color: Color
    @State private var progress: CGFloat = SnapshotMode.isActive ? 1 : 0
    @State private var checked = SnapshotMode.isActive

    var body: some View {
        ZStack {
            Circle()
                .stroke(.white.opacity(0.14), lineWidth: 2)
            Circle()
                .trim(from: 0, to: progress)
                .stroke(color, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Circle()
                .fill(color)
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
            withAnimation(.easeInOut(duration: 0.45).delay(0.3)) { progress = 1 }
            withAnimation(.spring(response: 0.34, dampingFraction: 0.5).delay(0.72)) { checked = true }
        }
    }
}

/// Claude waits for the user: the glyph pops in, then nudges now and then.
private struct WaitingGlyph: View {
    var symbol: String
    @State private var appeared = SnapshotMode.isActive
    @State private var nudge = 0

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(ClaudeView.tint)
            .symbolEffect(.bounce, value: nudge)
            .scaleEffect(appeared ? 1 : 0.3)
            .opacity(appeared ? 1 : 0)
            .task {
                withAnimation(.spring(response: 0.4, dampingFraction: 0.55).delay(0.25)) { appeared = true }
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(2.2))
                    nudge += 1
                }
            }
    }
}

extension View {
    /// One sweep of light across the view, after a delay (a card's title as it lands).
    func shimmerOnce(delay: Double) -> some View {
        modifier(ShimmerOnce(delay: delay))
    }
}

private struct ShimmerOnce: ViewModifier {
    var delay: Double
    @State private var phase: CGFloat = 0

    func body(content: Content) -> some View {
        content.overlay {
            GeometryReader { geometry in
                let width = geometry.size.width
                LinearGradient(colors: [.clear, .white.opacity(0.85), .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: max(40, width * 0.35))
                    .offset(x: -width * 0.4 + width * 1.8 * phase)
            }
            .mask(content)
            .blendMode(.plusLighter)
            .opacity(phase > 0 && phase < 1 ? 1 : 0)
            .allowsHitTesting(false)
        }
        .onAppear {
            guard !SnapshotMode.isActive else { return }
            withAnimation(.easeInOut(duration: 0.9).delay(delay)) { phase = 1 }
        }
    }
}
