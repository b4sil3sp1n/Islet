import AppKit
import SwiftUI

// MARK: - Equalizer

/// Animated music bars. Driven by Core Animation, so the animation runs in the
/// render server and costs no main-thread CPU while music plays.
///
/// Visibility is faded here with Core Animation: AppKit-backed views don't take part in
/// SwiftUI transitions, so they would otherwise pop in/out before the rest of the content.
struct EqualizerView: NSViewRepresentable {
    var color: NSColor
    var isAnimating: Bool
    var barCount = 4
    var visible = true
    var showDelay: CFTimeInterval = 0

    func makeNSView(context: Context) -> EqualizerLayerView {
        let view = EqualizerLayerView(barCount: barCount)
        view.setVisible(visible, delay: 0, animated: false)
        return view
    }

    func updateNSView(_ view: EqualizerLayerView, context: Context) {
        view.update(color: color, animating: isAnimating && visible)
        view.setVisible(visible, delay: showDelay, animated: true)
    }
}

final class EqualizerLayerView: NSView {
    private var bars: [CALayer] = []
    private var color: NSColor = .white
    private var animating = false
    private var visible = true
    private let minScale: CGFloat = 0.28

    init(barCount: Int) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = false
        for _ in 0..<barCount {
            let bar = CALayer()
            bar.cornerCurve = .continuous
            layer?.addSublayer(bar)
            bars.append(bar)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let count = CGFloat(bars.count)
        let gap: CGFloat = 2.2
        let width = max(1.5, (bounds.width - gap * (count - 1)) / count)
        for (index, bar) in bars.enumerated() {
            bar.bounds = CGRect(x: 0, y: 0, width: width, height: bounds.height)
            bar.position = CGPoint(x: CGFloat(index) * (width + gap) + width / 2, y: bounds.midY)
            bar.cornerRadius = width / 2
        }
        CATransaction.commit()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Animations are dropped when a layer leaves a window; restart them.
        if window != nil { applyAnimations() }
    }

    func update(color: NSColor, animating: Bool) {
        let colorChanged = color != self.color
        let animationChanged = animating != self.animating
        self.color = color
        self.animating = animating
        if colorChanged || bars.first?.backgroundColor == nil {
            CATransaction.begin()
            CATransaction.setAnimationDuration(0.6)
            bars.forEach { $0.backgroundColor = color.cgColor }
            CATransaction.commit()
        }
        if animationChanged { applyAnimations() }
    }

    func setVisible(_ visible: Bool, delay: CFTimeInterval, animated: Bool) {
        guard let layer, visible != self.visible || !animated else { return }
        self.visible = visible
        let target: Float = visible ? 1 : 0
        let from = layer.presentation()?.opacity ?? layer.opacity
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.opacity = target
        CATransaction.commit()
        guard animated else { return }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = target
        fade.duration = visible ? 0.3 : 0.1
        fade.beginTime = CACurrentMediaTime() + (visible ? delay : 0)
        fade.fillMode = .backwards
        fade.timingFunction = CAMediaTimingFunction(name: visible ? .easeOut : .easeIn)
        layer.add(fade, forKey: "fade")
    }

    // MARK: Procedural mode

    private func applyAnimations() {
        // Each bar loops over its own irregular sequence (different lengths, so the
        // pattern never visibly repeats in sync), interpolated with a smooth curve.
        let sequences: [[CGFloat]] = [
            [0.35, 0.9, 0.55, 1.0, 0.4, 0.75],
            [0.6, 0.3, 0.85, 0.45, 0.95],
            [0.45, 1.0, 0.35, 0.7, 0.5, 0.9, 0.3],
            [0.8, 0.4, 0.65, 0.3, 0.9],
            [0.3, 0.7, 0.95, 0.5, 0.8, 0.4],
        ]
        for (index, bar) in bars.enumerated() {
            let current = bar.presentation()?.value(forKeyPath: "transform.scale.y") as? CGFloat
            bar.removeAnimation(forKey: "eq")
            if animating {
                var values = sequences[index % sequences.count]
                values.append(values[0])
                let animation = CAKeyframeAnimation(keyPath: "transform.scale.y")
                animation.values = values
                animation.calculationMode = .cubic
                animation.duration = Double(values.count - 1) * 0.24
                animation.repeatCount = .infinity
                animation.beginTime = CACurrentMediaTime() - Double(index) * 0.17
                bar.add(animation, forKey: "eq")
            } else {
                // Settle down smoothly from wherever the bar was.
                let settle = CABasicAnimation(keyPath: "transform.scale.y")
                settle.fromValue = current ?? minScale
                settle.toValue = minScale
                settle.duration = 0.35
                settle.timingFunction = CAMediaTimingFunction(name: .easeOut)
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                bar.transform = CATransform3DMakeScale(1, minScale, 1)
                CATransaction.commit()
                bar.add(settle, forKey: "settle")
            }
        }
    }
}

// MARK: - Artwork

struct ArtworkView: View {
    var image: NSImage?
    var cornerRadius: CGFloat
    /// 1 / -1: after a skip, the new cover slides in from the right / left like a card
    /// (the old one leaves the other way); 0: covers cross-fade.
    var slide: Int = 0

    var body: some View {
        ZStack {
            Group {
                if let image {
                    Image(nsImage: image)
                        .resizable()
                        .interpolation(.high)
                        .aspectRatio(contentMode: .fill)
                } else {
                    ZStack {
                        LinearGradient(colors: [Color(white: 0.24), Color(white: 0.12)],
                                       startPoint: .topLeading, endPoint: .bottomTrailing)
                        Image(systemName: "music.note")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(.primary.opacity(0.5))
                    }
                }
            }
            .id(image.map(ObjectIdentifier.init))
            .transition(transition)
        }
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .strokeBorder(.primary.opacity(0.08), lineWidth: 0.5)
        )
        .animation(slide == 0 ? .easeInOut(duration: 0.35) : .spring(response: 0.42, dampingFraction: 0.88), value: image)
        .accessibilityHidden(true)
    }

    private var transition: AnyTransition {
        guard slide != 0, !AnimationTuning.reduceMotion else { return .opacity }
        let incoming: Edge = slide > 0 ? .trailing : .leading
        let outgoing: Edge = slide > 0 ? .leading : .trailing
        return .asymmetric(insertion: .move(edge: incoming).combined(with: .opacity.animation(.easeOut(duration: 0.2))),
                           removal: .move(edge: outgoing).combined(with: .opacity.animation(.easeIn(duration: 0.25))))
    }
}

/// Follows the fingers during a two-finger swipe on the player (rubber-banded), then
/// springs back: the skip feels physical.
struct SwipeNudge<Content: View>: View {
    @ObservedObject var swipe: SwipeOffset
    @ViewBuilder var content: Content

    var body: some View {
        content.offset(x: swipe.offset)
    }
}

/// Live offset of a two-finger swipe in progress (music, calendar weeks; see
/// NotchWindowController.handleScroll), or of a mouse drag doing the same.
@MainActor
final class SwipeOffset: ObservableObject {
    @Published private(set) var offset: CGFloat = 0
    private var limit: CGFloat = 14

    /// `distance`: accumulated horizontal travel of the fingers, in points.
    func track(_ distance: CGFloat, limit: CGFloat) {
        self.limit = limit
        guard !AnimationTuning.reduceMotion else { return }
        // Resists more and more, like a rubber band.
        offset = limit * CGFloat(tanh(Double(distance / (limit * 3))))
    }

    func release() {
        guard offset != 0 else { return }
        withAnimation(.spring(response: 0.38, dampingFraction: 0.72)) { offset = 0 }
    }
}

// MARK: - Slider

/// Capsule slider that thickens on hover, à la macOS Control Center.
struct CapsuleSlider: View {
    var value: Double
    var tint: Color = .primary
    var onChange: (Double) -> Void = { _ in }
    var onCommit: (Double) -> Void = { _ in }

    @State private var dragValue: Double?
    @State private var hovering = false

    var body: some View {
        GeometryReader { geometry in
            let shown = min(max(dragValue ?? value, 0), 1)
            let active = hovering || dragValue != nil
            ZStack(alignment: .leading) {
                Capsule().fill(.primary.opacity(0.16))
                Capsule()
                    .fill(tint)
                    .frame(width: max(active ? 8 : 5, shown * geometry.size.width))
                    .shadow(color: tint.opacity(active ? 0.45 : 0), radius: 6)
            }
            .frame(height: active ? 8 : 5)
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { gesture in
                        let next = min(max(gesture.location.x / max(geometry.size.width, 1), 0), 1)
                        dragValue = next
                        onChange(next)
                    }
                    .onEnded { gesture in
                        let next = min(max(gesture.location.x / max(geometry.size.width, 1), 0), 1)
                        onCommit(next)
                        dragValue = nil
                    }
            )
            .onHover { hovering = $0 }
            .animation(.spring(response: 0.25, dampingFraction: 0.75), value: active)
        }
        .frame(height: 16)
    }
}

// MARK: - Buttons

/// Icon button with a hover halo and a springy press.
struct IslandIconButton: View {
    var symbol: String
    var size: CGFloat = 15
    var frame: CGFloat = 32
    var help: String
    var action: () -> Void

    @State private var hovering = false
    @State private var bounce = 0

    var body: some View {
        Button {
            bounce += 1
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: size, weight: .semibold))
                .symbolEffect(.bounce.down, value: bounce)
                .frame(width: frame, height: frame)
                .background(Circle().fill(.primary.opacity(hovering ? 0.12 : 0)))
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .foregroundStyle(.primary)
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(help)
        .accessibilityLabel(help)
    }
}

/// Play / pause toggle. The outgoing glyph collapses quickly while the incoming one
/// springs in slightly later, so the two never overlap (SF Symbols' `.replace` on a
/// state that flips twice in a row, optimistic then confirmed, could stack them).
struct PlayPauseButton: View {
    var isPlaying: Bool
    var size: CGFloat = 20
    var frame: CGFloat = 36
    var action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            ZStack {
                glyph("play.fill", visible: !isPlaying)
                glyph("pause.fill", visible: isPlaying)
            }
            .frame(width: frame, height: frame)
            .background(Circle().fill(.primary.opacity(hovering ? 0.12 : 0)))
            .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .foregroundStyle(.primary)
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(isPlaying ? "Pause" : "Lecture")
        .accessibilityLabel(isPlaying ? "Pause" : "Lecture")
    }

    private func glyph(_ name: String, visible: Bool) -> some View {
        Image(systemName: name)
            .font(.system(size: size, weight: .semibold))
            .scaleEffect(visible ? 1 : 0.4)
            .blur(radius: visible ? 0 : 3)
            .opacity(visible ? 1 : 0)
            .animation(visible ? .spring(response: 0.32, dampingFraction: 0.62).delay(0.07)
                               : .easeOut(duration: 0.1),
                       value: visible)
    }
}

struct PressScaleButtonStyle: ButtonStyle {
    var scale: CGFloat = 0.86

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? scale : 1)
            .animation(.spring(response: 0.22, dampingFraction: 0.6), value: configuration.isPressed)
    }
}

struct PillButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 11, weight: .semibold))
            .padding(.horizontal, 10)
            .frame(height: 22)
            .foregroundStyle(.primary)
            .islandGlass(Capsule())
            .scaleEffect(configuration.isPressed ? 0.92 : 1)
            .animation(.spring(response: 0.22, dampingFraction: 0.6), value: configuration.isPressed)
    }
}

// MARK: - Battery

struct BatteryGlyph: View {
    var level: Int
    var charging: Bool

    private var fillColor: Color {
        if charging { return .green }
        if level <= 20 { return .red }
        return .primary
    }

    var body: some View {
        HStack(spacing: 1) {
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3.5, style: .continuous)
                    .strokeBorder(.primary.opacity(0.45), lineWidth: 1)
                RoundedRectangle(cornerRadius: 2, style: .continuous)
                    .fill(fillColor)
                    .padding(2)
                    .frame(width: max(5, 24 * CGFloat(min(max(level, 0), 100)) / 100))
                if charging {
                    Image(systemName: "bolt.fill")
                        .font(.system(size: 7, weight: .black))
                        .foregroundStyle(.black)
                        .frame(maxWidth: .infinity)
                }
            }
            .frame(width: 24, height: 12)
            RoundedRectangle(cornerRadius: 1)
                .fill(.primary.opacity(0.45))
                .frame(width: 1.5, height: 4)
        }
        .animation(.spring(response: 0.5, dampingFraction: 0.8), value: level)
    }
}

// MARK: - Glass

extension View {
    /// Liquid Glass on macOS 26+, a subtle translucent fill on earlier systems.
    @ViewBuilder
    func islandGlass<S: Shape>(_ shape: S, interactive: Bool = true) -> some View {
        if #available(macOS 26.0, *), !SnapshotMode.isActive {
            self.glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
        } else {
            self.background(shape.fill(.primary.opacity(0.1)))
        }
    }
}

/// Set by the debug `--snapshot` renderer. ImageRenderer can't draw Liquid Glass, AppKit
/// or SceneKit views, scroll views or drop targets: views swap in drawable equivalents.
enum SnapshotMode {
    nonisolated(unsafe) static var isActive = false
}

/// Music bars: the Core Animation view, or static SwiftUI bars for snapshots.
struct Equalizer: View {
    var color: NSColor
    var isAnimating: Bool
    var barCount = 4
    var visible = true
    var showDelay: CFTimeInterval = 0

    var body: some View {
        if SnapshotMode.isActive {
            GeometryReader { geometry in
                let heights: [CGFloat] = [0.55, 0.95, 0.7, 0.85, 0.5]
                HStack(alignment: .center, spacing: 2.2) {
                    ForEach(0..<barCount, id: \.self) { index in
                        Capsule()
                            .fill(Color(nsColor: color))
                            .frame(height: geometry.size.height * heights[index % heights.count])
                    }
                }
                .frame(maxHeight: .infinity)
            }
        } else {
            EqualizerView(color: color, isAnimating: isAnimating, barCount: barCount, visible: visible, showDelay: showDelay)
        }
    }
}

/// Horizontal scrolling, laid out flat for snapshots.
struct HorizontalScroll<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        if SnapshotMode.isActive {
            // Zero-width frame: the row overflows to the right without widening its parent.
            content
                .fixedSize(horizontal: true, vertical: false)
                .frame(width: 0, alignment: .leading)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            ScrollView(.horizontal, showsIndicators: false) { content }
                .scrollClipDisabled()
        }
    }
}

/// Vertical scrolling, laid out flat for snapshots.
struct VerticalScroll<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        if SnapshotMode.isActive {
            content.frame(maxHeight: .infinity, alignment: .top)
        } else {
            ScrollView(.vertical, showsIndicators: false) { content }
        }
    }
}

/// Groups Liquid Glass shapes so they blend and morph into each other (macOS 26+).
struct IslandGlassGroup<Content: View>: View {
    var spacing: CGFloat
    @ViewBuilder var content: Content

    var body: some View {
        if #available(macOS 26.0, *), !SnapshotMode.isActive {
            GlassEffectContainer(spacing: spacing) { content }
        } else {
            content
        }
    }
}

extension View {
    /// Identity for glass morphing between two layouts (macOS 26+; no-op before).
    @ViewBuilder
    func islandGlassID(_ id: String, in namespace: Namespace.ID) -> some View {
        if #available(macOS 26.0, *), !SnapshotMode.isActive {
            self.glassEffectID(id, in: namespace)
        } else {
            self
        }
    }
}

// MARK: - Transitions

private struct BlurScaleModifier: ViewModifier {
    var progress: CGFloat
    var anchor: UnitPoint
    var scaleFrom: CGFloat
    var blur: CGFloat
    var offset: CGSize

    func body(content: Content) -> some View {
        content
            .blur(radius: (1 - progress) * blur)
            .scaleEffect(scaleFrom + (1 - scaleFrom) * progress, anchor: anchor)
            .offset(x: offset.width * (1 - progress), y: offset.height * (1 - progress))
            .opacity(Double(progress))
    }
}

extension AnyTransition {
    /// Compact activities "condense" in and out of the camera.
    static func islandContent(anchor: UnitPoint = .top) -> AnyTransition {
        .modifier(active: BlurScaleModifier(progress: 0, anchor: anchor, scaleFrom: 0.86, blur: 8, offset: .zero),
                  identity: BlurScaleModifier(progress: 1, anchor: anchor, scaleFrom: 0.86, blur: 8, offset: .zero))
    }

    /// An activity drawn back into the camera: shrinks toward the notch's centre (the
    /// ears fold inward), blurs and fades, while the island settles back to rest.
    static var islandAbsorb: AnyTransition {
        .modifier(active: BlurScaleModifier(progress: 0, anchor: .top, scaleFrom: 0.5, blur: 7, offset: CGSize(width: 0, height: -3)),
                  identity: BlurScaleModifier(progress: 1, anchor: .top, scaleFrom: 0.5, blur: 7, offset: CGSize(width: 0, height: -3)))
    }

    /// Short slide + fade, used between tabs. No blur: Liquid Glass and AppKit-backed
    /// views ignore it, which made them look out of step with the text around them.
    static func islandSlide(_ edge: HorizontalEdge) -> AnyTransition {
        let dx: CGFloat = edge == .leading ? -28 : 28
        return .modifier(active: BlurScaleModifier(progress: 0, anchor: .center, scaleFrom: 1, blur: 0, offset: CGSize(width: dx, height: 0)),
                         identity: BlurScaleModifier(progress: 1, anchor: .center, scaleFrom: 1, blur: 0, offset: .zero))
    }
}
