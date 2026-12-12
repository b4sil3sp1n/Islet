import SwiftUI

/// The island's mini Control Center: sound, display and keyboard brightness as big
/// vertical sliders (dragged like on the iPhone), and the eyedropper.
struct ControlsView: View {
    @ObservedObject var vm: NotchViewModel
    @ObservedObject var volume: VolumeService
    @ObservedObject var brightness: BrightnessService
    @ObservedObject var picker: ColorPickerService

    var body: some View {
        HStack(alignment: .top, spacing: 18) {
            HStack(spacing: 10) {
                ControlSlider(title: "Son", value: volume.isMuted ? 0 : Double(volume.level), enabled: volume.isAvailable,
                              icon: { level in
                                  SliderIcon(symbol: volume.isMuted ? "speaker.slash.fill" : "speaker.wave.3.fill",
                                             variable: level)
                              },
                              onChange: { level in
                                  if volume.isMuted && level > 0 { volume.setMuted(false) }
                                  volume.setLevel(Float(level))
                              })
                if brightness.display != nil {
                    ControlSlider(title: "Écran", value: Double(brightness.display ?? 0),
                                  icon: { level in
                                      SliderIcon(symbol: level < 0.45 ? "sun.min.fill" : "sun.max.fill", grow: level)
                                  },
                                  onChange: { brightness.setDisplay(Float($0)) })
                        .transition(.scale(scale: 0.9).combined(with: .opacity))
                }
                if brightness.keyboard != nil {
                    ControlSlider(title: "Clavier", value: Double(brightness.keyboard ?? 0),
                                  icon: { level in
                                      SliderIcon(symbol: level < 0.45 ? "light.min" : "light.max", grow: level)
                                  },
                                  onChange: { brightness.setKeyboard(Float($0)) })
                        .transition(.scale(scale: 0.9).combined(with: .opacity))
                }
            }
            .animation(.spring(response: 0.4, dampingFraction: 0.8), value: brightness.display != nil)
            .animation(.spring(response: 0.4, dampingFraction: 0.8), value: brightness.keyboard != nil)

            Rectangle()
                .fill(.primary.opacity(0.08))
                .frame(width: 1)
                .padding(.vertical, 6)

            ColorPickerPanel(picker: picker) { vm.pickColor() }
        }
        .task {
            // Follows the brightness keys while the page shows (and only then).
            while !Task.isCancelled {
                brightness.refresh()
                try? await Task.sleep(for: .milliseconds(700))
            }
        }
    }
}

// MARK: - Slider

/// A tall rounded slider that fills from the bottom. It moves relative to where the drag
/// started (it never jumps under the pointer), stretches like rubber past either end and
/// springs back, ticks once at 0 and 100 %, and shows its percentage while dragged.
private struct ControlSlider<Icon: View>: View {
    var title: String
    var value: Double
    var enabled = true
    @ViewBuilder var icon: (Double) -> Icon
    var onChange: (Double) -> Void

    @State private var dragStart: Double?
    @State private var live: Double?
    @State private var overshoot: CGFloat = 0
    @State private var hovering = false
    @State private var pinnedAtEnd = false
    @Environment(\.colorScheme) private var scheme

    private static var cornerRadius: CGFloat { 17 }
    private var dragging: Bool { dragStart != nil }

    var body: some View {
        VStack(spacing: 6) {
            GeometryReader { geometry in
                let height = geometry.size.height
                let shown = min(max(live ?? value, 0), 1)
                let shape = RoundedRectangle(cornerRadius: Self.cornerRadius, style: .continuous)
                let stretch = Self.stretch(overshoot)

                ZStack(alignment: .bottom) {
                    shape.fill(.primary.opacity(hovering || dragging ? 0.17 : 0.11))
                    Rectangle()
                        .fill(.primary)
                        .frame(height: height * shown)
                    // The icon is drawn twice: plain over the track, and cut out of the
                    // fill (inverted) where the fill covers it, like Control Center.
                    iconLayer(shown, height: height)
                        .foregroundStyle(.primary)
                    iconLayer(shown, height: height)
                        .foregroundStyle(scheme == .dark ? Color.black : Color.white)
                        .mask(alignment: .bottom) {
                            Rectangle().frame(height: height * shown)
                        }
                }
                .clipShape(shape)
                .animation(dragging ? nil : .spring(response: 0.32, dampingFraction: 0.86), value: value)
                .scaleEffect(x: 1 - abs(stretch) / height * 0.6 + (dragging ? 0.025 : 0),
                             y: 1 + abs(stretch) / height,
                             anchor: overshoot > 0 ? .bottom : .top)
                .contentShape(shape)
                .gesture(drag(height: height))
                .onHover { hovering = $0 }
                .animation(.spring(response: 0.3, dampingFraction: 0.7), value: dragging)
                .animation(.easeOut(duration: 0.15), value: hovering)
            }
            .frame(width: 58)

            labels
                // Pulled down past 0, the slider grows downward: its label is pushed along
                // instead of being run over.
                .offset(y: max(-Self.stretch(overshoot), 0))
        }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.4)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue("\(Int((value * 100).rounded())) %")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: onChange(min(value + 1.0 / 16, 1))
            case .decrement: onChange(max(value - 1.0 / 16, 0))
            @unknown default: break
            }
        }
    }

    private var labels: some View {
            ZStack {
                Text(title)
                    .opacity(dragging ? 0 : 1)
                Text("\(Int((min(max(live ?? value, 0), 1) * 100).rounded())) %")
                    .monospacedDigit()
                    .contentTransition(.numericText())
                    .opacity(dragging ? 1 : 0)
            }
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(.primary.opacity(dragging ? 0.85 : 0.55))
            .animation(.easeOut(duration: 0.15), value: dragging)
            .frame(height: 13)
    }

    private func iconLayer(_ level: Double, height: CGFloat) -> some View {
        icon(level)
            .frame(maxWidth: .infinity)
            .padding(.bottom, 13)
            .frame(height: height, alignment: .bottom)
    }

    private func drag(height: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { gesture in
                if dragStart == nil {
                    dragStart = value
                    live = value
                }
                let raw = (dragStart ?? value) - gesture.translation.height / max(height, 1)
                let clamped = min(max(raw, 0), 1)
                overshoot = (raw - clamped) * height
                let atEnd = clamped == 0 || clamped == 1
                if atEnd && !pinnedAtEnd && live != clamped, Preferences.bool(Preferences.Key.hapticFeedback) {
                    NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
                }
                pinnedAtEnd = atEnd
                if live != clamped {
                    live = clamped
                    onChange(clamped)
                }
            }
            .onEnded { _ in
                withAnimation(.spring(response: 0.42, dampingFraction: 0.62)) {
                    overshoot = 0
                }
                dragStart = nil
                pinnedAtEnd = false
                // Let the bound value catch up before handing the display back to it.
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { live = nil }
            }
    }

    /// How far the slider stretches past an end: ever harder to pull, never past 9 pt
    /// (signed like `overshoot`: positive above the top, negative below the bottom).
    private static func stretch(_ overshoot: CGFloat) -> CGFloat {
        guard !AnimationTuning.reduceMotion else { return 0 }
        let limit: CGFloat = 9
        return limit * CGFloat(tanh(Double(overshoot / (limit * 4))))
    }
}

/// A slider's glyph: brightens and grows with the level.
private struct SliderIcon: View {
    var symbol: String
    var variable: Double?
    var grow: Double?

    init(symbol: String, variable: Double) {
        self.symbol = symbol
        self.variable = variable
    }

    init(symbol: String, grow: Double) {
        self.symbol = symbol
        self.grow = grow
    }

    private static let box = CGSize(width: 30, height: 22)

    var body: some View {
        // A fixed box, centred in the slider: glyphs of different widths (sun min / max,
        // muted speaker) swap inside it and the growth scales the box itself, so the icon
        // never slides sideways while the level changes.
        ZStack {
            Image(systemName: symbol, variableValue: variable)
                .font(.system(size: 15, weight: .semibold))
                .contentTransition(.symbolEffect(.replace.downUp))
                .fixedSize()
        }
        .frame(width: Self.box.width, height: Self.box.height)
        .scaleEffect(grow.map { 0.86 + 0.22 * $0 } ?? 1, anchor: .center)
    }
}

// MARK: - Eyedropper

private struct ColorPickerPanel: View {
    @ObservedObject var picker: ColorPickerService
    var onPick: () -> Void

    @State private var copiedID: UUID?
    @State private var copyTask: Task<Void, Never>?
    @Namespace private var formatSelection

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 14) {
                PipetteTile(current: picker.recents.first, picking: picker.isPicking, action: onPick)

                VStack(alignment: .leading, spacing: 7) {
                    if let current = picker.recents.first {
                        Button { copy(current) } label: {
                            HStack(spacing: 6) {
                                Text(current.string(picker.format))
                                    .font(.system(size: 16, weight: .semibold, design: .monospaced))
                                    .lineLimit(1)
                                    .minimumScaleFactor(0.7)
                                    .contentTransition(.numericText())
                                Image(systemName: copiedID == current.id ? "checkmark.circle.fill" : "doc.on.doc")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(copiedID == current.id ? AnyShapeStyle(.green) : AnyShapeStyle(.primary.opacity(0.45)))
                                    .contentTransition(.symbolEffect(.replace))
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(PressScaleButtonStyle(scale: 0.96))
                        .help("Copier")
                        .accessibilityLabel("Copier \(current.string(picker.format))")
                        formatSwitcher
                    } else {
                        Text("Pipette")
                            .font(.system(size: 14, weight: .semibold))
                        Text("Visez n'importe quel pixel de l'écran : sa couleur est copiée.")
                            .font(.system(size: 11))
                            .foregroundStyle(.primary.opacity(0.55))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .animation(.spring(response: 0.35, dampingFraction: 0.82), value: picker.recents.first?.id)
                .animation(.spring(response: 0.35, dampingFraction: 0.82), value: picker.format)
                Spacer(minLength: 0)
            }

            if picker.recents.count > 1 {
                recentsRow
                    .transition(.opacity.combined(with: .offset(y: 6)))
            }
            Spacer(minLength: 0)
            Text("Raccourci ⌃⌥C depuis n'importe quelle app · Échap pour annuler")
                .font(.system(size: 10))
                .foregroundStyle(.primary.opacity(0.35))
        }
        .animation(.spring(response: 0.4, dampingFraction: 0.85), value: picker.recents.count > 1)
        .onDisappear { copyTask?.cancel() }
    }

    private var formatSwitcher: some View {
        HStack(spacing: 2) {
            ForEach(ColorPickerService.Format.allCases) { format in
                let selected = picker.format == format
                Button { picker.format = format } label: {
                    Text(format.title)
                        .font(.system(size: 9.5, weight: .bold))
                        .padding(.horizontal, 7)
                        .frame(height: 18)
                        .foregroundStyle(selected ? AnyShapeStyle(.background) : AnyShapeStyle(.primary.opacity(0.6)))
                        .background {
                            if selected {
                                Capsule().fill(.primary).matchedGeometryEffect(id: "format", in: formatSelection)
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.92))
                .accessibilityLabel("Format \(format.title)")
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Capsule().fill(.primary.opacity(0.08)))
    }

    private var recentsRow: some View {
        HStack(spacing: 7) {
            ForEach(Array(picker.recents.dropFirst().prefix(10))) { color in
                Swatch(color: color, copied: copiedID == color.id, format: picker.format) { copy(color) }
                    .contextMenu {
                        ForEach(ColorPickerService.Format.allCases) { format in
                            Button("Copier \(color.string(format))") { picker.copy(color, format: format) }
                        }
                        Divider()
                        Button("Retirer", role: .destructive) { withAnimation(.snappy) { picker.remove(color) } }
                        Button("Tout effacer", role: .destructive) { withAnimation(.snappy) { picker.clear() } }
                    }
                    .transition(.scale(scale: 0.3).combined(with: .opacity))
            }
        }
        .animation(.spring(response: 0.38, dampingFraction: 0.75), value: picker.recents.map(\.id))
    }

    private func copy(_ color: ColorPickerService.Picked) {
        picker.copy(color)
        if Preferences.bool(Preferences.Key.hapticFeedback) {
            NSHapticFeedbackManager.defaultPerformer.perform(.generic, performanceTime: .now)
        }
        withAnimation(.spring(response: 0.3, dampingFraction: 0.7)) { copiedID = color.id }
        copyTask?.cancel()
        copyTask = Task {
            try? await Task.sleep(for: .seconds(1.4))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.25)) { copiedID = nil }
        }
    }
}

/// The eyedropper button, filled with the last colour picked. A new colour floods in
/// from the dropper's tip.
private struct PipetteTile: View {
    var current: ColorPickerService.Picked?
    var picking: Bool
    var action: () -> Void

    @State private var hovering = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        Button(action: action) {
            ZStack {
                shape.fill(.primary.opacity(0.1))
                if let current {
                    Circle()
                        .fill(current.color)
                        .frame(width: 190, height: 190)
                        .position(x: 18, y: 58)
                        .id(current.id)
                        .transition(.asymmetric(
                            insertion: .scale(scale: 0.02, anchor: .center),
                            removal: .opacity.animation(.linear(duration: 0.01).delay(0.6))))
                }
                Image(systemName: "eyedropper.halffull")
                    .font(.system(size: 22, weight: .semibold))
                    .foregroundStyle(glyphColor)
                    .rotationEffect(.degrees(hovering ? -12 : 0), anchor: .bottomLeading)
                    .scaleEffect(picking ? 0.85 : 1)
                    .shadow(color: .black.opacity(current == nil ? 0 : 0.15), radius: 2, y: 1)
            }
            .frame(width: 76, height: 76)
            .clipShape(shape)
            .overlay(shape.strokeBorder(.primary.opacity(hovering ? 0.25 : 0.1), lineWidth: 1))
            .contentShape(shape)
        }
        .buttonStyle(PressScaleButtonStyle(scale: 0.92))
        .onHover { hovering = $0 }
        .animation(.spring(response: 0.3, dampingFraction: 0.6), value: hovering)
        .animation(.spring(response: 0.55, dampingFraction: 0.9), value: current?.id)
        .help("Choisir une couleur à l'écran (⌃⌥C)")
        .accessibilityLabel("Pipette : choisir une couleur à l'écran")
    }

    private var glyphColor: Color {
        guard let current else { return .primary }
        return current.isLight ? .black.opacity(0.8) : .white
    }
}

private struct Swatch: View {
    var color: ColorPickerService.Picked
    var copied: Bool
    var format: ColorPickerService.Format
    var action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Circle()
                .fill(color.color)
                .frame(width: 22, height: 22)
                .overlay(Circle().strokeBorder(.primary.opacity(0.18), lineWidth: 0.5))
                .overlay {
                    if copied {
                        Image(systemName: "checkmark")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(color.isLight ? Color.black : Color.white)
                            .transition(.scale(scale: 0.4).combined(with: .opacity))
                    }
                }
                .scaleEffect(hovering ? 1.15 : 1)
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle(scale: 0.85))
        .onHover { hovering = $0 }
        .animation(.spring(response: 0.25, dampingFraction: 0.6), value: hovering)
        .help("Copier \(color.string(format))")
        .accessibilityLabel("Copier \(color.string(format))")
    }
}

