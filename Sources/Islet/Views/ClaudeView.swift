import AppKit
import SwiftUI

/// "Claude" tab: ask, or have Claude do something (read files, search the web, edit files,
/// run commands — the latter two once allowed right here).
struct ClaudeView: View {
    @ObservedObject var vm: NotchViewModel
    @ObservedObject var claude: ClaudeService
    /// Claude Code in a terminal or an IDE: its permission requests come first.
    @ObservedObject var code: ClaudeCodeBridge
    @AppStorage(Preferences.Key.claudeModel) private var model = ClaudeService.Model.opus

    @State private var draft = ""
    @FocusState private var fieldFocused: Bool
    @Namespace private var glass

    static let spring = Animation.spring(response: 0.42, dampingFraction: 0.84)
    /// Snappier, for small pieces (buttons, glyphs).
    static let quick = Animation.spring(response: 0.3, dampingFraction: 0.78)
    /// Claude's warm orange, for its mark and its accents.
    static let tint = Color(red: 0.85, green: 0.47, blue: 0.34)

    var body: some View {
        VStack(spacing: 10) {
            if let request = code.pending.first {
                ClaudeCodePermissionView(permission: request, queued: code.pending.count - 1, glass: glass, code: code)
                    .transition(.islandContent(anchor: .center))
            } else {
            switch claude.account {
            case .ready:
                header
                if claude.exchanges.isEmpty {
                    WelcomeView(model: model, folder: claude.folder, ask: ask)
                        .transition(.islandContent(anchor: .center))
                } else {
                    ConversationView(claude: claude)
                        .transition(.opacity)
                }
                bottom
            default:
                AccountCard(claude: claude)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .transition(.islandContent(anchor: .center))
            }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .animation(Self.spring, value: code.pending.first?.id)
        .animation(Self.spring, value: claude.account)
        .animation(Self.spring, value: claude.exchanges.isEmpty)
        .onAppear {
            claude.refreshStatus()
            focusIfAsked()
        }
        .onChange(of: vm.claudeComposerPending) { _, _ in focusIfAsked() }
        .onDisappear { stopTyping() }
        .onChange(of: vm.isComposing) { _, composing in
            if !composing { fieldFocused = false }
        }
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: 8) {
            ClaudeMark(thinking: claude.isBusy, size: 13)
            Text("Claude")
                .font(.system(size: 13, weight: .semibold))
            ActivityLabel(text: claude.activity)
            Spacer(minLength: 4)
            FolderMenu(claude: claude)
            modelMenu
            if !claude.exchanges.isEmpty {
                Button {
                    claude.clear()
                    draft = ""
                } label: {
                    Image(systemName: "square.and.pencil")
                        .font(.system(size: 11, weight: .semibold))
                }
                .buttonStyle(PillButtonStyle())
                .help("Nouvelle conversation (efface celle-ci)")
                .transition(.scale(scale: 0.6).combined(with: .opacity))
            }
        }
        .frame(height: 22)
    }

    private var modelMenu: some View {
        Menu {
            Picker("Modèle", selection: $model) {
                ForEach(ClaudeService.Model.allCases) { model in
                    Text("\(model.title) · \(model.detail)").tag(model)
                }
            }
            .pickerStyle(.inline)
        } label: {
            HStack(spacing: 3) {
                Text(model.title)
                Image(systemName: "chevron.down").font(.system(size: 7, weight: .bold))
            }
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(.primary.opacity(0.6))
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Capsule().fill(.primary.opacity(0.07)))
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Modèle utilisé pour les prochaines demandes")
    }

    // MARK: - Composer / permission

    @ViewBuilder
    private var bottom: some View {
        if let request = claude.permission {
            PermissionCard(request: request, glass: glass,
                           allow: { claude.allow() }, always: { claude.allow(always: true) }, deny: { claude.deny() })
                .transition(.asymmetric(insertion: .modifier(active: RiseModifier(progress: 0), identity: RiseModifier(progress: 1)),
                                        removal: .opacity.combined(with: .scale(scale: 0.97, anchor: .bottom))))
        } else {
            composer
                .transition(.asymmetric(insertion: .opacity.combined(with: .scale(scale: 0.97, anchor: .bottom)),
                                        removal: .opacity))
        }
    }

    private var composer: some View {
        let hasFiles = !claude.attachments.isEmpty
        let canSend = !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || hasFiles
        let placeholder = hasFiles
            ? (claude.attachments.count == 1 ? "Que voulez-vous savoir sur ce fichier ?" : "Que voulez-vous savoir sur ces fichiers ?")
            : (claude.exchanges.isEmpty ? "Demandez, ou faites faire quelque chose à Claude…" : "Une autre demande…")
        return VStack(alignment: .leading, spacing: 7) {
            if hasFiles {
                AttachmentTray(claude: claude)
                    .transition(.asymmetric(insertion: .opacity.combined(with: .offset(y: 8)),
                                            removal: .opacity.combined(with: .scale(scale: 0.96, anchor: .bottom))))
            }
            IslandGlassGroup(spacing: 8) {
            HStack(spacing: 8) {
                AttachButton(enabled: claude.attachments.count < ClaudeService.maxAttachments) { chooseFiles() }
                    .islandGlassID("attach", in: glass)

                if SnapshotMode.isActive {
                    // ImageRenderer can't draw a text field.
                    Text(placeholder)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.primary.opacity(0.35))
                        .padding(.horizontal, 14)
                        .frame(height: 36)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .islandGlass(RoundedRectangle(cornerRadius: 18, style: .continuous), interactive: false)
                        .islandGlassID("field", in: glass)
                } else {
                    TextField(placeholder, text: $draft, axis: .vertical)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12.5))
                        .lineLimit(1...3)
                        .focused($fieldFocused)
                        .onSubmit(send)
                        .onExitCommand(perform: stopTyping)
                        .allowsHitTesting(vm.isComposing)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 9)
                        .frame(minHeight: 36)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        // The panel only takes the keyboard on purpose: a click on the field asks for it.
                        .contentShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                        .onTapGesture { if !vm.isComposing { startTyping() } }
                        .islandGlass(RoundedRectangle(cornerRadius: 18, style: .continuous), interactive: false)
                        .overlay {
                            RoundedRectangle(cornerRadius: 18, style: .continuous)
                                .strokeBorder(Self.tint.opacity(fieldFocused ? 0.55 : 0), lineWidth: 1)
                                .animation(.easeOut(duration: 0.2), value: fieldFocused)
                        }
                        .islandGlassID("field", in: glass)
                }

                ZStack {
                    if claude.isBusy {
                        ComposerButton(symbol: "stop.fill", tint: Self.tint, enabled: true, help: "Arrêter") { claude.stop() }
                            .transition(.scale(scale: 0.5).combined(with: .opacity))
                    } else {
                        ComposerButton(symbol: "arrow.up", tint: Self.tint, enabled: canSend, help: "Envoyer (Entrée)", action: send)
                            .transition(.scale(scale: 0.5).combined(with: .opacity))
                    }
                }
                .frame(width: 36, height: 36)
                .islandGlassID("action", in: glass)
            }
            }
        }
        .animation(Self.quick, value: claude.isBusy)
        .animation(Self.spring, value: hasFiles)
    }

    /// The paperclip: the keyboard- and VoiceOver-friendly way to hand Claude files.
    private func chooseFiles() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.prompt = "Joindre"
        panel.message = "Fichiers à confier à Claude"
        NSApp.activate(ignoringOtherApps: true)
        panel.begin { response in
            guard response == .OK else { return }
            let urls = panel.urls
            Task { @MainActor in
                claude.attach(urls)
                startTyping()
            }
        }
    }

    /// Files were just dropped for Claude: the field takes the keyboard for the question.
    private func focusIfAsked() {
        guard vm.claudeComposerPending else { return }
        vm.claudeComposerPending = false
        guard claude.account == .ready else { return }
        Task { @MainActor in
            // After the tab's entrance and the island's stretch.
            try? await Task.sleep(for: .milliseconds(380))
            startTyping()
        }
    }

    private func startTyping() {
        vm.beginComposing()
        Task { @MainActor in
            // Focus once the panel has become key.
            try? await Task.sleep(for: .milliseconds(90))
            fieldFocused = true
        }
    }

    private func stopTyping() {
        fieldFocused = false
        vm.endComposing()
    }

    private func send() {
        let question = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !question.isEmpty || !claude.attachments.isEmpty, !claude.isBusy else { return }
        draft = ""
        claude.ask(question)
    }

    private func ask(_ question: String, _ label: String?) {
        claude.ask(question, label: label)
    }
}

/// The permission card rises from where the composer was.
private struct RiseModifier: ViewModifier {
    var progress: CGFloat
    func body(content: Content) -> some View {
        content
            .scaleEffect(0.94 + 0.06 * progress, anchor: .bottom)
            .offset(y: 14 * (1 - progress))
            .blur(radius: 6 * (1 - progress))
            .opacity(Double(progress))
    }
}

// MARK: - Header pieces

/// "Lit main.swift…", sliding up as it changes, with a soft shimmer while Claude works.
private struct ActivityLabel: View {
    var text: String?

    var body: some View {
        ZStack(alignment: .leading) {
            if let text {
                Text(text + "…")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(.primary.opacity(0.5))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .shimmering(active: true)
                    .id(text)
                    .transition(.asymmetric(
                        insertion: .offset(y: 9).combined(with: .opacity),
                        removal: .offset(y: -9).combined(with: .opacity)))
            }
        }
        .frame(height: 22)
        .clipped()
        .animation(ClaudeView.quick, value: text)
    }
}

/// The working folder, and a way to change it.
private struct FolderMenu: View {
    @ObservedObject var claude: ClaudeService

    private static var places: [(String, URL)] {
        let home = FileManager.default.homeDirectoryForCurrentUser
        return [("Dossier personnel", home),
                ("Bureau", home.appendingPathComponent("Desktop")),
                ("Documents", home.appendingPathComponent("Documents")),
                ("Téléchargements", home.appendingPathComponent("Downloads"))]
    }

    var body: some View {
        Menu {
            Section("Claude travaille dans") {
                ForEach(Self.places, id: \.1) { name, url in
                    Button {
                        claude.setFolder(url)
                    } label: {
                        if url.standardizedFileURL == claude.folder.standardizedFileURL {
                            Label(name, systemImage: "checkmark")
                        } else {
                            Text(name)
                        }
                    }
                }
            }
            Divider()
            Button("Choisir un dossier…", action: choose)
            Button("Afficher dans le Finder") { NSWorkspace.shared.activateFileViewerSelecting([claude.folder]) }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "folder.fill")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(ClaudeView.tint)
                Text(name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: 110)
                    .contentTransition(.opacity)
            }
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(.primary.opacity(0.6))
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Capsule().fill(.primary.opacity(0.07)))
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Dossier de travail : \(ClaudeService.displayPath(claude.folder))")
    }

    private var name: String {
        let path = ClaudeService.displayPath(claude.folder)
        return path == "~" ? "~" : claude.folder.lastPathComponent
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.directoryURL = claude.folder
        panel.prompt = "Choisir"
        panel.message = "Dossier dans lequel Claude lit et modifie des fichiers"
        NSApp.activate()
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            Task { @MainActor in claude.setFolder(url) }
        }
    }
}

// MARK: - Welcome

private struct WelcomeView: View {
    var model: ClaudeService.Model
    var folder: URL
    var ask: (String, String?) -> Void
    @State private var clipboardHint = false
    @State private var appeared = SnapshotMode.isActive

    private struct Action: Identifiable {
        let id: String
        let symbol: String
        let instruction: String
    }

    private static let actions = [
        Action(id: "Résumer", symbol: "text.append", instruction: "Résume ce texte en quelques points."),
        Action(id: "Expliquer", symbol: "lightbulb", instruction: "Explique simplement ce texte."),
        Action(id: "Corriger", symbol: "checkmark.seal", instruction: "Corrige l'orthographe et la grammaire de ce texte, et donne uniquement la version corrigée."),
        Action(id: "Traduire", symbol: "character.bubble", instruction: "Traduis ce texte (en anglais s'il est en français, sinon en français)."),
    ]

    private static let abilities: [(String, String)] = [
        ("doc.text", "Lit vos fichiers"), ("globe", "Cherche sur le web"),
        ("pencil", "Modifie"), ("terminal", "Exécute"),
    ]

    var body: some View {
        VStack(spacing: 12) {
            Spacer(minLength: 0)
            HStack(spacing: 12) {
                ClaudeMark(thinking: false, size: 22)
                    .frame(width: 40, height: 40)
                    .background(Circle().fill(ClaudeView.tint.opacity(0.14)))
                    .scaleEffect(appeared ? 1 : 0.6)
                    .rotationEffect(.degrees(appeared ? 0 : -60))
                VStack(alignment: .leading, spacing: 4) {
                    Text("Que voulez-vous faire ?")
                        .font(.system(size: 14, weight: .semibold))
                    HStack(spacing: 10) {
                        ForEach(Array(Self.abilities.enumerated()), id: \.offset) { index, ability in
                            Label(ability.1, systemImage: ability.0)
                                .font(.system(size: 10.5, weight: .medium))
                                .foregroundStyle(.primary.opacity(0.5))
                                .offset(y: appeared ? 0 : 6)
                                .opacity(appeared ? 1 : 0)
                                .animation(ClaudeView.spring.delay(0.08 + Double(index) * 0.05), value: appeared)
                        }
                    }
                    .labelStyle(CompactLabelStyle())
                }
            }
            HStack(spacing: 6) {
                Image(systemName: "doc.on.clipboard")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.primary.opacity(0.4))
                ForEach(Array(Self.actions.enumerated()), id: \.element.id) { index, action in
                    Button {
                        useClipboard(action)
                    } label: {
                        Label(action.id, systemImage: action.symbol)
                    }
                    .buttonStyle(PillButtonStyle())
                    .help("\(action.id) le texte copié")
                    .scaleEffect(appeared ? 1 : 0.85)
                    .opacity(appeared ? 1 : 0)
                    .animation(ClaudeView.spring.delay(0.2 + Double(index) * 0.04), value: appeared)
                }
            }
            .overlay(alignment: .bottom) {
                if clipboardHint {
                    Text("Copiez d'abord un texte (⌘C).")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(.orange)
                        .offset(y: 18)
                        .transition(.opacity.combined(with: .offset(y: -4)))
                }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
        .animation(.spring(response: 0.55, dampingFraction: 0.7), value: appeared)
        .onAppear { appeared = true }
    }

    /// The clipboard is read only now, on the user's click.
    private func useClipboard(_ action: Action) {
        let text = NSPasteboard.general.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !text.isEmpty else {
            withAnimation(ClaudeView.spring) { clipboardHint = true }
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(2))
                withAnimation(.easeOut(duration: 0.3)) { clipboardHint = false }
            }
            return
        }
        let clipped = String(text.prefix(20_000))
        let preview = clipped.replacingOccurrences(of: "\n", with: " ").prefix(60)
        ask("\(action.instruction)\n\n\"\"\"\n\(clipped)\n\"\"\"", "\(action.id) : « \(preview)\(clipped.count > 60 ? "…" : "") »")
    }
}

private struct CompactLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 3) {
            configuration.icon.font(.system(size: 9, weight: .semibold))
            configuration.title
        }
    }
}

// MARK: - Conversation

private struct ConversationView: View {
    @ObservedObject var claude: ClaudeService
    private static let bottom = "bottom"

    var body: some View {
        if SnapshotMode.isActive {
            // ImageRenderer can't draw a scroll view: the conversation, bottom-aligned.
            Color.clear
                .overlay(alignment: .bottom) {
                    VStack(alignment: .leading, spacing: 14) {
                        ForEach(claude.exchanges) { exchange in
                            ExchangeView(exchange: exchange, isLast: exchange.id == claude.exchanges.last?.id, claude: claude)
                        }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }
                .clipped()
        } else {
            scroller
        }
    }

    private var scroller: some View {
        Group {
            if #available(macOS 15.0, *) {
                FollowingScroll(claude: claude) { rows }
            } else {
                LegacyScroll(claude: claude) { rows }
            }
        }
        .mask(
            LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: .black, location: 0.07),
                                   .init(color: .black, location: 0.95), .init(color: .clear, location: 1)],
                           startPoint: .top, endPoint: .bottom)
        )
    }

    /// A plain stack (a lazy one estimates heights it hasn't laid out, which made the scroll
    /// jump when rows came and went): conversations are short.
    private var rows: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(claude.exchanges) { exchange in
                ExchangeView(exchange: exchange, isLast: exchange.id == claude.exchanges.last?.id, claude: claude)
                    .id(exchange.id)
                    .transition(.opacity)
            }
        }
        .padding(.vertical, 8)
    }
}

/// Keeps the conversation's last line in view, with one rule instead of several competing
/// scrolls: while the user is at the bottom, any change of the content's height keeps the
/// bottom in place — instantly for text being written (it grows a few points a frame),
/// on the island's spring for bigger changes (a question sent, actions folding up). Once
/// the user scrolls up to read, nothing moves until they come back down or ask again.
@available(macOS 15.0, *)
private struct FollowingScroll<Content: View>: View {
    @ObservedObject var claude: ClaudeService
    @ViewBuilder var content: Content
    @State private var position = ScrollPosition(edge: .bottom)
    @State private var following = true
    @State private var userScrolling = false

    var body: some View {
        ScrollView(.vertical, showsIndicators: false) {
            content
        }
        .scrollPosition($position)
        .defaultScrollAnchor(.bottom)
        .defaultScrollAnchor(.bottom, for: .sizeChanges)
        .onScrollPhaseChange { _, phase in
            userScrolling = phase == .interacting || phase == .decelerating
        }
        .onScrollGeometryChange(for: Bool.self) { geometry in
            geometry.contentOffset.y + geometry.containerSize.height >= geometry.contentSize.height - 24
        } action: { _, atBottom in
            // Only the user's own scrolling decides to stop or resume following.
            if userScrolling { following = atBottom }
        }
        .onScrollGeometryChange(for: CGFloat.self) { geometry in
            geometry.contentSize.height - geometry.containerSize.height
        } action: { old, new in
            guard following, !userScrolling else { return }
            if abs(new - old) > 28 {
                withAnimation(ClaudeView.spring) { position.scrollTo(edge: .bottom) }
            } else {
                position.scrollTo(edge: .bottom)
            }
        }
        .onChange(of: claude.exchanges.count) { _, _ in
            // A new question: back to the bottom, whatever was being read.
            following = true
            withAnimation(ClaudeView.spring) { position.scrollTo(edge: .bottom) }
        }
    }
}

private struct LegacyScroll<Content: View>: View {
    @ObservedObject var claude: ClaudeService
    @ViewBuilder var content: Content
    private static var bottom: String { "bottom" }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: 0) {
                    content
                    Color.clear.frame(height: 1).id(Self.bottom)
                }
            }
            .defaultScrollAnchor(.bottom)
            .onChange(of: claude.exchanges.count) { _, _ in
                withAnimation(ClaudeView.spring) { proxy.scrollTo(Self.bottom, anchor: .bottom) }
            }
            .onChange(of: claude.exchanges.last?.answer.count) { _, _ in
                proxy.scrollTo(Self.bottom, anchor: .bottom)
            }
            .onChange(of: claude.exchanges.last?.blocks.count) { _, _ in
                withAnimation(ClaudeView.spring) { proxy.scrollTo(Self.bottom, anchor: .bottom) }
            }
        }
    }
}

private struct ExchangeView: View {
    var exchange: ClaudeService.Exchange
    var isLast: Bool
    var claude: ClaudeService
    @State private var copied = false
    @State private var appeared = SnapshotMode.isActive

    /// Text and runs of consecutive actions, in order.
    private enum Segment: Identifiable {
        case text(id: String, String)
        case steps(id: String, [(String, ClaudeService.Step)])
        var id: String {
            switch self {
            case .text(let id, _), .steps(let id, _): id
            }
        }
    }

    private var segments: [Segment] {
        var result: [Segment] = []
        for block in exchange.blocks {
            switch block.content {
            case .text(let text):
                result.append(.text(id: block.id, text))
            case .step(let step):
                if case .steps(let id, var steps) = result.last {
                    steps.append((block.id, step))
                    result[result.count - 1] = .steps(id: id, steps)
                } else {
                    result.append(.steps(id: block.id, [(block.id, step)]))
                }
            }
        }
        return result
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            // The question, on the right: rises from the composer.
            HStack {
                Spacer(minLength: 80)
                Text(exchange.label ?? exchange.question)
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(4)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(.primary.opacity(0.08)))
                    .textSelection(.enabled)
                    .scaleEffect(appeared ? 1 : 0.88, anchor: .bottomTrailing)
                    .offset(y: appeared ? 0 : 18)
                    .blur(radius: appeared ? 0 : 4)
                    .opacity(appeared ? 1 : 0)
            }
            if !exchange.attachments.isEmpty {
                HStack(spacing: 5) {
                    Spacer(minLength: 80)
                    ForEach(exchange.attachments.prefix(4), id: \.self) { url in
                        AttachmentChip(url: url, compact: true)
                    }
                    if exchange.attachments.count > 4 {
                        Text("+\(exchange.attachments.count - 4)")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(.primary.opacity(0.5))
                    }
                }
                .opacity(appeared ? 1 : 0)
                .offset(y: appeared ? 0 : 12)
            }

            // The answer, on the left.
            HStack(alignment: .top, spacing: 10) {
                ClaudeMark(thinking: exchange.isRunning, size: 12)
                    .frame(width: 22, height: 22)
                    .background(Circle().fill(ClaudeView.tint.opacity(0.14)))
                    .scaleEffect(appeared ? 1 : 0.4)
                    .opacity(appeared ? 1 : 0)
                    .animation(.spring(response: 0.45, dampingFraction: 0.62).delay(0.12), value: appeared)
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(segments) { segment in
                        switch segment {
                        case .text(_, let text):
                            StreamingMarkdown(text: text, live: exchange.isRunning)
                                .transition(.opacity)
                        case .steps(_, let steps):
                            StepGroupView(steps: steps, live: exchange.isRunning)
                                .transition(.asymmetric(insertion: .modifier(active: SlideInModifier(progress: 0), identity: SlideInModifier(progress: 1)),
                                                        removal: .opacity))
                        }
                    }
                    if exchange.isRunning && (exchange.blocks.isEmpty || exchange.thinking) {
                        ThinkingDots()
                            .frame(height: 18)
                            .transition(.opacity.combined(with: .scale(scale: 0.6, anchor: .leading)))
                    }
                    footer
                }
                .padding(.top, 2)
                Spacer(minLength: 16)
            }
        }
        .onAppear {
            if exchange.isRunning {
                withAnimation(.spring(response: 0.5, dampingFraction: 0.78)) { appeared = true }
            } else {
                appeared = true
            }
        }
    }

    @ViewBuilder
    private var footer: some View {
        switch exchange.state {
        case .done, .cancelled:
            VStack(alignment: .leading, spacing: 6) {
                if !exchange.sources.isEmpty {
                    SourcesRow(sources: exchange.sources)
                }
                HStack(spacing: 4) {
                    if exchange.state == .cancelled {
                        Label("Interrompu", systemImage: "stop.circle")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(.primary.opacity(0.4))
                            .padding(.trailing, 4)
                    }
                    if !exchange.answer.isEmpty {
                        MiniButton(symbol: copied ? "checkmark" : "doc.on.doc", help: "Copier la réponse") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(exchange.answer, forType: .string)
                            withAnimation(ClaudeView.quick) { copied = true }
                            Task { @MainActor in
                                try? await Task.sleep(for: .seconds(1.4))
                                withAnimation(ClaudeView.quick) { copied = false }
                            }
                        }
                    }
                    if isLast {
                        MiniButton(symbol: "arrow.clockwise", help: "Refaire") { claude.retry(exchange) }
                    }
                }
            }
            .transition(.opacity.combined(with: .offset(y: -4)))
        case .failed(let message):
            HStack(spacing: 8) {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(.orange)
                    .lineLimit(2)
                if isLast {
                    if claude.account == .signedOut {
                        Button("Se reconnecter") { claude.signIn() }
                            .buttonStyle(PillButtonStyle())
                    } else {
                        Button("Réessayer") { claude.retry(exchange) }
                            .buttonStyle(PillButtonStyle())
                    }
                }
            }
            .padding(.top, 3)
            .transition(.opacity.combined(with: .offset(y: -4)))
        default:
            EmptyView()
        }
    }
}

private struct SlideInModifier: ViewModifier {
    var progress: CGFloat
    func body(content: Content) -> some View {
        content
            .offset(x: -10 * (1 - progress))
            .blur(radius: 4 * (1 - progress))
            .opacity(Double(progress))
    }
}

/// Web pages Claude read, as small chips.
private struct SourcesRow: View {
    var sources: [URL]

    var body: some View {
        HorizontalScroll {
            HStack(spacing: 5) {
                Image(systemName: "link")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(.primary.opacity(0.4))
                ForEach(Array(sources.prefix(6).enumerated()), id: \.element) { index, url in
                    SourceChip(url: url, index: index)
                }
            }
        }
        .frame(height: 20)
    }
}

private struct SourceChip: View {
    var url: URL
    var index: Int
    @State private var hovering = false
    @State private var shown = false

    var body: some View {
        Button {
            NSWorkspace.shared.open(url)
        } label: {
            Text(url.host()?.replacingOccurrences(of: "www.", with: "") ?? url.absoluteString)
                .font(.system(size: 10, weight: .semibold))
                .lineLimit(1)
                .padding(.horizontal, 7)
                .frame(height: 18)
                .foregroundStyle(hovering ? ClaudeView.tint : .primary.opacity(0.6))
                .background(Capsule().fill(hovering ? ClaudeView.tint.opacity(0.14) : .primary.opacity(0.07)))
        }
        .buttonStyle(PressScaleButtonStyle(scale: 0.9))
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(url.absoluteString)
        .scaleEffect(shown ? 1 : 0.7)
        .opacity(shown ? 1 : 0)
        .onAppear {
            withAnimation(ClaudeView.quick.delay(0.05 * Double(index))) { shown = true }
        }
    }
}

// MARK: - Actions

/// A run of actions. Unfolded while Claude works; folded into a one-line summary once
/// the answer is done (a click unfolds it again).
private struct StepGroupView: View {
    var steps: [(String, ClaudeService.Step)]
    var live: Bool
    @State private var expanded: Bool?

    private var isExpanded: Bool { expanded ?? live }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if !live {
                Button {
                    withAnimation(ClaudeView.spring) { expanded = !isExpanded }
                } label: {
                    summary
                }
                .buttonStyle(.plain)
                .transition(.opacity)
            }
            if isExpanded {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(steps, id: \.0) { id, step in
                        StepRow(step: step)
                            .transition(.asymmetric(
                                insertion: .modifier(active: SlideInModifier(progress: 0), identity: SlideInModifier(progress: 1)),
                                removal: .opacity))
                    }
                }
                .transition(.opacity.combined(with: .scale(scale: 0.98, anchor: .top)))
            }
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 11, style: .continuous)
                .fill(.primary.opacity(0.045))
                .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous).strokeBorder(.primary.opacity(0.06), lineWidth: 0.5))
        )
        .animation(ClaudeView.spring, value: live)
    }

    private var summary: some View {
        let failed = steps.contains { $0.1.state == .failed || $0.1.state == .denied }
        let symbols = Array(NSOrderedSet(array: steps.map(\.1.symbol)).array.compactMap { $0 as? String }.prefix(4))
        return HStack(spacing: 6) {
            HStack(spacing: -3) {
                ForEach(symbols, id: \.self) { symbol in
                    Image(systemName: symbol)
                        .font(.system(size: 8.5, weight: .semibold))
                        .frame(width: 16, height: 16)
                        .background(Circle().fill(.background.opacity(0.9)))
                        .background(Circle().fill(.primary.opacity(0.1)))
                }
            }
            .foregroundStyle(.primary.opacity(0.6))
            Text(steps.count == 1 ? "1 action" : "\(steps.count) actions")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.primary.opacity(0.65))
            if failed {
                Image(systemName: "exclamationmark.circle.fill")
                    .font(.system(size: 10))
                    .foregroundStyle(.orange)
            }
            Spacer(minLength: 4)
            Image(systemName: "chevron.right")
                .font(.system(size: 8.5, weight: .bold))
                .foregroundStyle(.primary.opacity(0.4))
                .rotationEffect(.degrees(isExpanded ? 90 : 0))
        }
        .contentShape(Rectangle())
    }
}

private struct StepRow: View {
    var step: ClaudeService.Step
    @State private var showOutput = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 7) {
                StepGlyph(symbol: step.symbol, state: step.state)
                Text(step.title)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.primary.opacity(step.state == .running ? 0.85 : 0.65))
                    .fixedSize()
                if !step.detail.isEmpty {
                    Text(step.detail)
                        .font(.system(size: 10.5, design: step.tool == "Bash" || step.tool == "Glob" || step.tool == "Grep" ? .monospaced : .default))
                        .foregroundStyle(.primary.opacity(0.5))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 0)
                if step.output != nil {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 8, weight: .bold))
                        .foregroundStyle(.primary.opacity(0.35))
                        .rotationEffect(.degrees(showOutput ? 180 : 0))
                }
            }
            .contentShape(Rectangle())
            .onTapGesture {
                guard step.output != nil else { return }
                withAnimation(ClaudeView.spring) { showOutput.toggle() }
            }
            if showOutput, let output = step.output {
                Text(output)
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundStyle(.primary.opacity(0.6))
                    .lineLimit(6)
                    .textSelection(.enabled)
                    .padding(7)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(.primary.opacity(0.06)))
                    .transition(.opacity.combined(with: .scale(scale: 0.97, anchor: .top)))
            }
        }
    }
}

/// The action's icon; a ring turns around it while it runs, then it settles with a
/// small bounce (or turns into a warning).
private struct StepGlyph: View {
    var symbol: String
    var state: ClaudeService.Step.State

    var body: some View {
        ZStack {
            if state == .running {
                SpinningArc(lineWidth: 1.4)
                    .frame(width: 16, height: 16)
                    .transition(.opacity.combined(with: .scale(scale: 1.3)))
            }
            Image(systemName: glyph)
                .font(.system(size: state == .running ? 7.5 : 9.5, weight: .semibold))
                .foregroundStyle(color)
                .contentTransition(.symbolEffect(.replace))
                .symbolEffect(.bounce, value: state == .done)
        }
        .frame(width: 16, height: 16)
        .animation(ClaudeView.quick, value: state)
    }

    private var glyph: String {
        switch state {
        case .running, .done: symbol
        case .failed: "exclamationmark.triangle.fill"
        case .denied: "hand.raised.fill"
        }
    }

    private var color: Color {
        switch state {
        case .running: ClaudeView.tint
        case .done: .primary.opacity(0.55)
        case .failed, .denied: .orange
        }
    }
}

// MARK: - Permission

private struct PermissionCard: View {
    var request: ClaudeService.PermissionRequest
    var glass: Namespace.ID
    var allow: () -> Void
    var always: () -> Void
    var deny: () -> Void
    @State private var appeared = SnapshotMode.isActive

    var body: some View {
        IslandGlassGroup(spacing: 8) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .center, spacing: 9) {
                    ZStack {
                        Circle().fill(ClaudeView.tint.opacity(0.16))
                        PulseRing()
                        Image(systemName: request.symbol)
                            .font(.system(size: 11, weight: .bold))
                            .foregroundStyle(ClaudeView.tint)
                            .symbolEffect(.bounce, value: appeared)
                    }
                    .frame(width: 28, height: 28)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(request.title)
                            .font(.system(size: 12.5, weight: .semibold))
                            .lineLimit(1)
                        Text(request.reason ?? "Claude demande votre accord")
                            .font(.system(size: 10.5))
                            .foregroundStyle(.primary.opacity(0.5))
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }

                detailBox
                    .offset(y: appeared ? 0 : 6)
                    .opacity(appeared ? 1 : 0)
                    .animation(ClaudeView.spring.delay(0.08), value: appeared)

                HStack(spacing: 6) {
                    Spacer(minLength: 0)
                    Button("Refuser", action: deny)
                        .buttonStyle(PillButtonStyle())
                    Button(alwaysTitle, action: always)
                        .buttonStyle(PillButtonStyle())
                        .help("Ne plus demander pour ce type d'action dans cette conversation")
                    Button(action: allow) {
                        Label("Autoriser", systemImage: "checkmark")
                    }
                    .buttonStyle(AccentPillStyle())
                }
                .offset(y: appeared ? 0 : 6)
                .opacity(appeared ? 1 : 0)
                .animation(ClaudeView.spring.delay(0.14), value: appeared)
            }
            .padding(11)
            // Full height: the conversation above gives way, not the card.
            .fixedSize(horizontal: false, vertical: true)
            .islandGlass(RoundedRectangle(cornerRadius: 18, style: .continuous), interactive: false)
            .overlay { GlowingBorder(cornerRadius: 18) }
            .islandGlassID("field", in: glass)
        }
        .onAppear { appeared = true }
        .id(request.id)
    }

    private var alwaysTitle: String {
        switch request.tool {
        case "Bash": "Toujours (commandes)"
        case "Edit", "Write", "MultiEdit": "Toujours (fichiers)"
        default: "Toujours"
        }
    }

    private var detailBox: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(request.detail)
                .font(.system(size: 11, weight: .medium, design: request.tool == "Bash" ? .monospaced : .default))
                .foregroundStyle(.primary.opacity(0.8))
                .lineLimit(request.preview == nil ? 3 : 1)
                .truncationMode(.middle)
                .textSelection(.enabled)
            if let preview = request.preview {
                Text(Self.colored(preview))
                    .font(.system(size: 10.5, design: .monospaced))
                    .lineLimit(3)
            }
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(.primary.opacity(0.07)))
    }

    /// "−" lines in red, "+" lines in green.
    private static func colored(_ text: String) -> AttributedString {
        var result = AttributedString()
        for (index, line) in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
            var part = AttributedString((index > 0 ? "\n" : "") + line)
            if line.hasPrefix("−") { part.foregroundColor = .red.opacity(0.85) }
            else if line.hasPrefix("+") { part.foregroundColor = .green.opacity(0.85) }
            else { part.foregroundColor = .secondary }
            result += part
        }
        return result
    }
}

/// A light that travels around the card's edge, to draw the eye without flashing.
private struct GlowingBorder: View {
    var cornerRadius: CGFloat

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30)) { context in
            let angle = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 3) / 3 * 360
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .strokeBorder(
                    AngularGradient(colors: [ClaudeView.tint.opacity(0.1), ClaudeView.tint.opacity(0.9),
                                             ClaudeView.tint.opacity(0.1), ClaudeView.tint.opacity(0.1)],
                                    center: .center, angle: .degrees(angle)),
                    lineWidth: 1.2)
        }
        .allowsHitTesting(false)
    }
}

/// A ring that breathes out of the icon.
private struct PulseRing: View {
    @State private var on = false

    var body: some View {
        Circle()
            .stroke(ClaudeView.tint.opacity(0.6), lineWidth: 1.5)
            .scaleEffect(on ? 1.45 : 0.9)
            .opacity(on ? 0 : 0.9)
            .animation(.easeOut(duration: 1.4).repeatForever(autoreverses: false), value: on)
            .onAppear { on = true }
    }
}

// MARK: - Answer text

/// Markdown that writes itself: new text is revealed at a steady pace (instead of in
/// bursts as it arrives), its last characters fading in.
private struct StreamingMarkdown: View {
    var text: String
    var live: Bool
    @StateObject private var revealer = TextRevealer()

    var body: some View {
        let shown = SnapshotMode.isActive ? text : revealer.shown
        let blocks = MarkdownBlock.parse(shown)
        VStack(alignment: .leading, spacing: 7) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                MarkdownBlockView(block: block, fading: index == blocks.count - 1 && revealer.revealing && !SnapshotMode.isActive)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .onAppear { revealer.set(text, animated: live) }
        .onChange(of: text) { _, value in revealer.set(value, animated: true) }
        .onChange(of: live) { _, isLive in if !isLive { revealer.finishSoon() } }
    }
}

@MainActor
private final class TextRevealer: ObservableObject {
    @Published private(set) var shown = ""
    @Published private(set) var revealing = false
    private var target = ""
    private var count = 0
    private var timer: Timer?

    func set(_ text: String, animated: Bool) {
        target = text
        let total = text.count
        if !animated || count > total {
            count = total
            shown = text
            stop()
            return
        }
        if count < total { start() }
    }

    /// The answer is complete: catch up quickly.
    func finishSoon() {
        if count < target.count { start() }
    }

    private func start() {
        guard timer == nil else { return }
        if !revealing { revealing = true }
        let timer = Timer(timeInterval: 1.0 / 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func tick() {
        let backlog = target.count - count
        guard backlog > 0 else { return stop() }
        // ~75 characters a second at least, faster when text piles up (caught up in ~⅙ s).
        count += max(1, Int((Double(backlog) / 10).rounded(.up)))
        count = min(count, target.count)
        shown = String(target.prefix(count))
        if count >= target.count { stop() }
    }

    private func stop() {
        timer?.invalidate()
        timer = nil
        if revealing {
            withAnimation(.easeOut(duration: 0.35)) { revealing = false }
        }
    }
}

enum MarkdownBlock: Equatable {
    case paragraph(String)
    case heading(String)
    case code(String)

    static func parse(_ text: String) -> [MarkdownBlock] {
        var blocks: [MarkdownBlock] = []
        var paragraph: [Substring] = []
        var code: [Substring]?
        func flushParagraph() {
            while paragraph.last?.trimmingCharacters(in: .whitespaces).isEmpty == true { paragraph.removeLast() }
            while paragraph.first?.trimmingCharacters(in: .whitespaces).isEmpty == true { paragraph.removeFirst() }
            if !paragraph.isEmpty { blocks.append(.paragraph(paragraph.joined(separator: "\n"))) }
            paragraph.removeAll()
        }
        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            if line.trimmingCharacters(in: .whitespaces).hasPrefix("```") {
                if let lines = code {
                    blocks.append(.code(lines.joined(separator: "\n")))
                    code = nil
                } else {
                    flushParagraph()
                    code = []
                }
                continue
            }
            if code != nil {
                code?.append(line)
                continue
            }
            if line.hasPrefix("#") {
                let title = line.drop(while: { $0 == "#" }).trimmingCharacters(in: .whitespaces)
                if !title.isEmpty {
                    flushParagraph()
                    blocks.append(.heading(title))
                    continue
                }
            }
            paragraph.append(line)
        }
        if let lines = code { blocks.append(.code(lines.joined(separator: "\n"))) }
        flushParagraph()
        return blocks
    }

    /// Inline Markdown (bold, italics, code, links); line breaks and list markers kept as typed.
    static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace,
                                                              failurePolicy: .returnPartiallyParsedIfPossible)
        // "- item" / "* item" → "• item", which reads better in a short answer.
        let source = text.replacingOccurrences(of: #"(?m)^(\s*)[-*] "#, with: "$1• ", options: .regularExpression)
        return (try? AttributedString(markdown: source, options: options)) ?? AttributedString(text)
    }
}

private struct MarkdownBlockView: View {
    var block: MarkdownBlock
    var fading: Bool

    var body: some View {
        switch block {
        case .paragraph(let text):
            Text(MarkdownBlock.inline(text))
                .font(.system(size: 12.5))
                .lineSpacing(2.5)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .modifier(TrailingFade(active: fading))
        case .heading(let text):
            Text(MarkdownBlock.inline(text))
                .font(.system(size: 12.5, weight: .bold))
                .modifier(TrailingFade(active: fading))
        case .code(let text):
            CodeBlock(text: text, fading: fading)
        }
    }
}

private struct CodeBlock: View {
    var text: String
    var fading: Bool
    @State private var copied = false

    var body: some View {
        Text(text)
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(.primary.opacity(0.85))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .modifier(TrailingFade(active: fading))
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(.primary.opacity(0.07)))
            .overlay(alignment: .topTrailing) {
                MiniButton(symbol: copied ? "checkmark" : "doc.on.doc", help: "Copier le code") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    withAnimation(ClaudeView.quick) { copied = true }
                    Task { @MainActor in
                        try? await Task.sleep(for: .seconds(1.4))
                        withAnimation(ClaudeView.quick) { copied = false }
                    }
                }
                .padding(3)
            }
    }
}

/// The last characters of a growing text fade in (macOS 15+; plain reveal before).
private struct TrailingFade: ViewModifier {
    var active: Bool

    func body(content: Content) -> some View {
        if #available(macOS 15.0, *) {
            content
                .textRenderer(TrailingFadeRenderer(length: active ? 22 : 0))
                .animation(.easeOut(duration: 0.35), value: active)
        } else {
            content
        }
    }
}

@available(macOS 15.0, *)
private struct TrailingFadeRenderer: TextRenderer, Animatable {
    var length: Double
    var animatableData: Double {
        get { length }
        set { length = newValue }
    }

    func draw(layout: Text.Layout, in context: inout GraphicsContext) {
        guard length > 0.5 else {
            for line in layout { context.draw(line) }
            return
        }
        var total = 0
        for line in layout { for run in line { total += run.count } }
        var index = 0
        for line in layout {
            for run in line {
                // Whole runs well before the end are drawn at once.
                if Double(total - (index + run.count)) >= length {
                    context.draw(run)
                    index += run.count
                    continue
                }
                for glyph in run {
                    let remaining = Double(total - index)
                    var copy = context
                    copy.opacity = min(1, max(0.05, remaining / length))
                    copy.draw(glyph)
                    index += 1
                }
            }
        }
    }
}

// MARK: - Account states

private struct AccountCard: View {
    @ObservedObject var claude: ClaudeService

    var body: some View {
        HStack(spacing: 18) {
            ZStack {
                Circle().fill(ClaudeView.tint.opacity(0.14))
                if claude.account == .signingIn || claude.account == .checking || claude.account == .unknown {
                    SpinningArc(lineWidth: 2)
                        .padding(3)
                        .transition(.opacity)
                }
                ClaudeMark(thinking: claude.account == .signingIn, size: 24)
            }
            .frame(width: 58, height: 58)

            VStack(alignment: .leading, spacing: 6) {
                Text(title)
                    .font(.system(size: 14, weight: .semibold))
                    .contentTransition(.opacity)
                Text(message)
                    .font(.system(size: 11))
                    .foregroundStyle(.primary.opacity(0.55))
                    .fixedSize(horizontal: false, vertical: true)
                    .contentTransition(.opacity)
                buttons
                    .padding(.top, 2)
            }
            .frame(maxWidth: 390, alignment: .leading)
        }
    }

    private var title: String {
        switch claude.account {
        case .unknown, .checking: "Connexion à Claude…"
        case .notInstalled: "Installez Claude Code pour commencer"
        case .signedOut: "Connectez votre compte Claude"
        case .signingIn: "Terminez la connexion dans votre navigateur"
        case .failed: "Claude est injoignable"
        case .ready: ""
        }
    }

    private var message: String {
        switch claude.account {
        case .unknown, .checking: "Vérification de votre compte sur ce Mac."
        case .notInstalled: "Cet onglet passe par l'outil Claude Code et votre compte Claude, sans clé API. Installez-le, puis revenez ici."
        case .signedOut: "Vos demandes utiliseront votre abonnement Claude. Islet ne stocke ni identifiants ni conversations."
        case .signingIn: "Une page claude.ai s'est ouverte : validez l'accès, puis revenez ici. Islet détecte la connexion tout seul."
        case .failed(let message): message
        case .ready: ""
        }
    }

    @ViewBuilder
    private var buttons: some View {
        HStack(spacing: 8) {
            switch claude.account {
            case .notInstalled:
                Button("Instructions d'installation") { NSWorkspace.shared.open(ClaudeService.installPage) }
                    .buttonStyle(AccentPillStyle())
                Button("Vérifier à nouveau") { claude.refreshStatus(force: true) }
                    .buttonStyle(PillButtonStyle())
            case .signedOut:
                Button {
                    claude.signIn()
                } label: {
                    Label("Se connecter avec Claude", systemImage: "person.crop.circle.badge.checkmark")
                }
                .buttonStyle(AccentPillStyle())
            case .signingIn:
                if claude.loginURL != nil {
                    Button("Rouvrir la page") { claude.openLoginPage() }
                        .buttonStyle(PillButtonStyle())
                        .transition(.scale(scale: 0.8).combined(with: .opacity))
                }
                Button("Annuler") { claude.cancelSignIn() }
                    .buttonStyle(PillButtonStyle())
            case .failed:
                Button("Réessayer") { claude.refreshStatus(force: true) }
                    .buttonStyle(PillButtonStyle())
            default:
                EmptyView()
            }
        }
        .animation(ClaudeView.spring, value: claude.loginURL)
    }
}

// MARK: - Pieces

/// Claude's mark. While Claude works it turns and breathes; when it stops, it eases to the
/// next quarter turn (the four-point star looks the same there), so it never jumps back.
struct ClaudeMark: View {
    var thinking: Bool
    var size: CGFloat
    var color: Color = ClaudeView.tint
    @State private var start = Date()
    @State private var rest: Double = 0

    private static let speed: Double = 150 // degrees per second

    var body: some View {
        TimelineView(.animation(paused: !thinking)) { context in
            let elapsed = context.date.timeIntervalSince(start)
            let angle = thinking ? rest + elapsed * Self.speed : rest
            Image(systemName: "sparkle")
                .font(.system(size: size, weight: .semibold))
                .foregroundStyle(color)
                .rotationEffect(.degrees(angle))
                .scaleEffect(thinking ? 1 + 0.08 * sin(elapsed * 4.2) : 1)
        }
        .onChange(of: thinking) { _, isThinking in
            if isThinking {
                rest = rest.truncatingRemainder(dividingBy: 360)
                start = Date()
            } else {
                let current = rest + Date().timeIntervalSince(start) * Self.speed
                rest = current
                withAnimation(.spring(response: 0.6, dampingFraction: 0.72)) { rest = (current / 90).rounded(.up) * 90 }
            }
        }
    }
}

/// Three dots rising one after the other while the answer is on its way.
struct ThinkingDots: View {
    var color: Color = .primary
    var size: CGFloat = 5

    var body: some View {
        TimelineView(.animation) { context in
            let t = context.date.timeIntervalSinceReferenceDate
            HStack(spacing: size * 0.8) {
                ForEach(0..<3) { index in
                    let phase = sin(t * 5.5 - Double(index) * 0.75)
                    Circle()
                        .fill(color.opacity(0.35 + 0.3 * (phase + 1) / 2))
                        .frame(width: size, height: size)
                        .offset(y: -2.5 * phase)
                }
            }
        }
    }
}

/// Indeterminate ring (signing in, an action running).
struct SpinningArc: View {
    var lineWidth: CGFloat = 2
    var color: Color = ClaudeView.tint

    var body: some View {
        TimelineView(.animation) { context in
            let angle = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1) * 360
            Circle()
                .trim(from: 0, to: 0.3)
                .stroke(color, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(angle))
        }
    }
}

extension View {
    /// A soft band of light sweeping across (status text while Claude works).
    func shimmering(active: Bool) -> some View {
        modifier(Shimmer(active: active))
    }
}

private struct Shimmer: ViewModifier {
    var active: Bool

    func body(content: Content) -> some View {
        if active && !SnapshotMode.isActive {
            content.overlay {
                TimelineView(.animation(minimumInterval: 1 / 40)) { context in
                    let phase = context.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.8) / 1.8
                    GeometryReader { geometry in
                        let width = geometry.size.width
                        LinearGradient(colors: [.clear, .white.opacity(0.75), .clear], startPoint: .leading, endPoint: .trailing)
                            .frame(width: max(30, width * 0.4))
                            .offset(x: -width * 0.4 + (width * 1.8) * phase)
                    }
                }
                .mask(content)
                .blendMode(.plusLighter)
                .allowsHitTesting(false)
            }
        } else {
            content
        }
    }
}

private struct ComposerButton: View {
    var symbol: String
    var tint: Color
    var enabled: Bool
    var help: String
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(enabled ? Color.white : Color.primary.opacity(0.35))
                .frame(width: 36, height: 36)
                .background(Circle().fill(enabled ? tint : Color.primary.opacity(0.08)))
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .disabled(!enabled)
        .animation(.easeOut(duration: 0.18), value: enabled)
        .help(help)
        .accessibilityLabel(help)
    }
}

private struct MiniButton: View {
    var symbol: String
    var help: String
    var action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 10, weight: .semibold))
                .contentTransition(.symbolEffect(.replace))
                .frame(width: 22, height: 20)
                .foregroundStyle(.primary.opacity(hovering ? 0.85 : 0.45))
                .background(RoundedRectangle(cornerRadius: 6).fill(.primary.opacity(hovering ? 0.08 : 0)))
                .contentShape(Rectangle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(help)
        .accessibilityLabel(help)
    }
}

private struct AccentPillStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 11, weight: .semibold))
            .padding(.horizontal, 11)
            .frame(height: 24)
            .foregroundStyle(.white)
            .background(Capsule().fill(ClaudeView.tint))
            .scaleEffect(configuration.isPressed ? 0.93 : 1)
            .animation(.spring(response: 0.22, dampingFraction: 0.6), value: configuration.isPressed)
    }
}

// MARK: - Attachments

/// Files waiting to go with the next question. They drop in from the notch.
private struct AttachmentTray: View {
    @ObservedObject var claude: ClaudeService

    var body: some View {
        HorizontalScroll {
            HStack(spacing: 6) {
                ForEach(claude.attachments, id: \.self) { url in
                    AttachmentChip(url: url) { claude.detach(url) }
                        .transition(.asymmetric(
                            insertion: .modifier(active: DropInModifier(progress: 0), identity: DropInModifier(progress: 1)),
                            removal: .scale(scale: 0.6).combined(with: .opacity)))
                }
            }
            .padding(.horizontal, 2)
            .padding(.vertical, 1)
        }
        .frame(height: 28)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(claude.attachments.count == 1 ? "1 fichier joint" : "\(claude.attachments.count) fichiers joints")
    }
}

/// Falls a little and lands with a bounce.
private struct DropInModifier: ViewModifier {
    var progress: CGFloat

    func body(content: Content) -> some View {
        content
            .scaleEffect(0.7 + 0.3 * progress)
            .offset(y: -22 * (1 - progress))
            .blur(radius: 3 * (1 - progress))
            .opacity(Double(progress))
    }
}

struct AttachmentChip: View {
    var url: URL
    var compact = false
    var onRemove: (() -> Void)?
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 5) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                .resizable()
                .frame(width: compact ? 13 : 16, height: compact ? 13 : 16)
            Text(url.lastPathComponent)
                .font(.system(size: compact ? 10 : 11, weight: .medium))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: compact ? 110 : 150, alignment: .leading)
            if let onRemove {
                Button(action: onRemove) {
                    Image(systemName: "xmark")
                        .font(.system(size: 8, weight: .bold))
                        .frame(width: 15, height: 15)
                        .background(Circle().fill(.primary.opacity(hovering ? 0.16 : 0.08)))
                        .contentShape(Circle())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.8))
                .help("Retirer")
                .accessibilityLabel("Retirer \(url.lastPathComponent)")
            }
        }
        .padding(.leading, 7)
        .padding(.trailing, onRemove == nil ? 8 : 4)
        .frame(height: compact ? 20 : 26)
        .background(Capsule().fill(.primary.opacity(compact ? 0.06 : 0.09)))
        .overlay(Capsule().strokeBorder(ClaudeView.tint.opacity(compact ? 0 : 0.35), lineWidth: 0.75))
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(ClaudeService.displayPath(url))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Fichier \(url.lastPathComponent)")
        .onDrag { NSItemProvider(object: url as NSURL) }
    }
}

/// Paperclip, beside the field.
private struct AttachButton: View {
    var enabled: Bool
    var action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: "paperclip")
                .font(.system(size: 13, weight: .semibold))
                .rotationEffect(.degrees(hovering ? -12 : 0))
                .foregroundStyle(.primary.opacity(enabled ? 0.75 : 0.3))
                .frame(width: 36, height: 36)
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle())
        .islandGlass(Circle())
        .disabled(!enabled)
        .onHover { hovering = $0 }
        .animation(.spring(response: 0.3, dampingFraction: 0.55), value: hovering)
        .help("Joindre des fichiers")
        .accessibilityLabel("Joindre des fichiers")
    }
}

// MARK: - Claude Code (terminal, IDE)

/// A permission asked by Claude Code in a terminal or an IDE, answered from the island.
private struct ClaudeCodePermissionView: View {
    var permission: ClaudeCodeBridge.Permission
    var queued: Int
    var glass: Namespace.ID
    var code: ClaudeCodeBridge

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: "terminal.fill")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundStyle(ClaudeView.tint)
                    .frame(width: 22, height: 22)
                    .background(Circle().fill(ClaudeView.tint.opacity(0.14)))
                Text("Claude Code")
                    .font(.system(size: 13, weight: .semibold))
                Text(permission.project)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.primary.opacity(0.6))
                    .lineLimit(1)
                    .padding(.horizontal, 7)
                    .frame(height: 18)
                    .background(Capsule().fill(.primary.opacity(0.08)))
                if let app = appName {
                    Text("dans \(app)")
                        .font(.system(size: 10.5))
                        .foregroundStyle(.primary.opacity(0.4))
                        .lineLimit(1)
                }
                if queued > 0 {
                    Text("+\(queued)")
                        .font(.system(size: 10, weight: .bold).monospacedDigit())
                        .foregroundStyle(.white)
                        .padding(.horizontal, 5)
                        .frame(height: 16)
                        .background(Capsule().fill(ClaudeView.tint))
                        .help(queued == 1 ? "1 autre demande en attente" : "\(queued) autres demandes en attente")
                }
                Spacer(minLength: 4)
                Button {
                    code.answerInTerminal(permission)
                } label: {
                    Label("Répondre dans le terminal", systemImage: "arrow.up.forward.app")
                        .labelStyle(.titleAndIcon)
                }
                .buttonStyle(PillButtonStyle())
                .help("Afficher la question de Claude Code dans le terminal")
            }
            .frame(height: 22)

            Spacer(minLength: 0)

            PermissionCard(request: permission.request, glass: glass,
                           allow: { code.allow(permission) },
                           always: { code.allow(permission, always: true) },
                           deny: { code.deny(permission) })
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Claude Code demande votre accord : \(permission.request.title)")
    }

    private var appName: String? {
        guard let path = permission.terminal.bundlePath else { return nil }
        return FileManager.default.displayName(atPath: path).replacingOccurrences(of: ".app", with: "")
    }
}
