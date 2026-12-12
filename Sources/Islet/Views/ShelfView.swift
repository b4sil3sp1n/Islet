import SwiftUI

struct ShelfView: View {
    @ObservedObject var shelf: ShelfStore
    var isTargeted: Bool
    /// Hands files to Claude (nil when the Claude tab is hidden).
    var askClaude: (([URL]) -> Void)?

    var body: some View {
        if shelf.items.isEmpty {
            dropZone
        } else {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text(shelf.items.count == 1 ? "1 élément" : "\(shelf.items.count) éléments")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(.primary.opacity(0.7))
                        .contentTransition(.numericText())
                    Spacer()
                    if let askClaude {
                        Button {
                            askClaude(shelf.items.map(\.url))
                        } label: {
                            Label("Demander à Claude", systemImage: "sparkle")
                                .labelStyle(.titleAndIcon)
                        }
                        .buttonStyle(PillButtonStyle())
                        .help("Confier ces éléments à Claude et lui poser une question")
                    }
                    Button {
                        shelf.airDrop(shelf.items)
                    } label: {
                        Label("AirDrop", systemImage: "dot.radiowaves.up.forward")
                            .labelStyle(.titleAndIcon)
                    }
                    .buttonStyle(PillButtonStyle())
                    Button {
                        withAnimation(.spring(response: 0.35, dampingFraction: 0.8)) { shelf.clear() }
                    } label: {
                        Label("Vider", systemImage: "xmark")
                    }
                    .buttonStyle(PillButtonStyle())
                }

                ScrollView(.horizontal, showsIndicators: false) {
                    LazyHStack(spacing: 8) {
                        ForEach(shelf.items) { item in
                            ShelfItemView(item: item, shelf: shelf, askClaude: askClaude)
                                .transition(.scale(scale: 0.6).combined(with: .opacity))
                        }
                    }
                    .padding(.vertical, 2)
                }
                .overlay {
                    if isTargeted {
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .strokeBorder(.primary.opacity(0.5), style: StrokeStyle(lineWidth: 1.5, dash: [6, 5]))
                            .allowsHitTesting(false)
                    }
                }
            }
            .animation(.spring(response: 0.4, dampingFraction: 0.78), value: shelf.items)
        }
    }

    private var dropZone: some View {
        RoundedRectangle(cornerRadius: 18, style: .continuous)
            .strokeBorder(.primary.opacity(isTargeted ? 0.65 : 0.2),
                          style: StrokeStyle(lineWidth: 1.5, dash: [7, 6]))
            .background(
                RoundedRectangle(cornerRadius: 18, style: .continuous)
                    .fill(.primary.opacity(isTargeted ? 0.08 : 0.02))
            )
            .overlay {
                VStack(spacing: 6) {
                    Image(systemName: "tray.and.arrow.down.fill")
                        .font(.system(size: 22, weight: .semibold))
                        .symbolEffect(.bounce, value: isTargeted)
                        .foregroundStyle(.primary.opacity(isTargeted ? 0.95 : 0.55))
                    Text(isTargeted ? "Relâchez pour déposer" : "Glissez des fichiers ici")
                        .font(.system(size: 13, weight: .semibold))
                        .contentTransition(.opacity)
                    Text("Ils restent ici jusqu'à ce que vous les retiriez. Rien n'est copié ni envoyé.")
                        .font(.system(size: 10))
                        .foregroundStyle(.primary.opacity(0.4))
                }
            }
            .scaleEffect(isTargeted ? 1.02 : 1)
            .animation(.spring(response: 0.3, dampingFraction: 0.7), value: isTargeted)
    }
}

private struct ShelfItemView: View {
    let item: ShelfStore.Item
    @ObservedObject var shelf: ShelfStore
    var askClaude: (([URL]) -> Void)?
    @State private var hovering = false
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(spacing: 4) {
            Image(nsImage: item.icon)
                .resizable()
                .interpolation(.high)
                .frame(width: 46, height: 46)
                .shadow(color: .black.opacity(0.4), radius: 4, y: 2)
            Text(item.name)
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(.primary.opacity(0.85))
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .truncationMode(.middle)
                .frame(width: 76, height: 26, alignment: .top)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(.primary.opacity(hovering ? 0.1 : 0))
        )
        .overlay(alignment: .topTrailing) {
            if hovering {
                Button {
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.8)) { shelf.remove(item) }
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 14))
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(scheme == .dark ? Color.black : .white, .primary.opacity(0.85))
                }
                .buttonStyle(PressScaleButtonStyle())
                .help("Retirer de l'étagère")
                .transition(.scale.combined(with: .opacity))
            }
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .animation(.spring(response: 0.25, dampingFraction: 0.75), value: hovering)
        .onTapGesture(count: 2) { shelf.open(item) }
        .onDrag { NSItemProvider(contentsOf: item.url) ?? NSItemProvider() }
        .contextMenu {
            Button("Ouvrir") { shelf.open(item) }
            Button("Afficher dans le Finder") { shelf.reveal(item) }
            Button("Envoyer avec AirDrop") { shelf.airDrop([item]) }
            if let askClaude {
                Button("Demander à Claude") { askClaude([item.url]) }
            }
            Divider()
            Button("Retirer de l'étagère", role: .destructive) { shelf.remove(item) }
        }
        .help(item.url.path)
    }
}
