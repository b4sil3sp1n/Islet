import AppKit
import Combine
import OSLog
import SwiftUI

/// Claude in the island, through the Claude Code command-line tool and the account the
/// user is signed in with on this Mac (or signs in with from the island).
///
/// Claude can answer, read files, search and read the web, and — only once the user has
/// allowed it in the island — edit files and run commands, in a working folder the user
/// picks (their home folder by default).
///
/// - One Claude Code process per conversation, kept while the conversation lasts (and
///   stopped after a while without questions, when it's cleared, or when Islet quits).
/// - No API key is stored by Islet; questions and answers stay in memory. Sessions are not
///   saved by the tool (`--no-session-persistence`).
/// - Questions go to the tool's standard input, never on its command line (which other
///   processes can read).
/// - Every action that changes something (editing or creating a file, running a command
///   the tool doesn't consider read-only) is asked for in the island first, unless the user
///   chose otherwise in Settings or "always" for the current conversation.
@MainActor
final class ClaudeService: ObservableObject {
    fileprivate nonisolated static let log = Logger(subsystem: "io.github.islet.Islet", category: "claude")

    enum Model: String, CaseIterable, Identifiable {
        case opus = "claude-opus-5-5"
        case sonnet = "claude-sonnet-5-5"
        case haiku = "claude-haiku-5-5"
        var id: Self { self }
        var title: String {
            switch self {
            case .opus: "Opus 5.5"
            case .sonnet: "Sonnet 5.5"
            case .haiku: "Haiku 5.5"
            }
        }
        var detail: String {
            switch self {
            case .opus: "Le plus capable"
            case .sonnet: "Équilibré"
            case .haiku: "Le plus rapide"
            }
        }
    }

    enum Effort: String, CaseIterable, Identifiable {
        case low, medium, high
        var id: Self { self }
        var title: String {
            switch self {
            case .low: "Rapides"
            case .medium: "Équilibrées"
            case .high: "Approfondies"
            }
        }
    }

    /// What Claude may do without asking.
    enum Autonomy: String, CaseIterable, Identifiable {
        /// Asks before every edit and every command that changes something.
        case ask
        /// Edits files in the working folder without asking; still asks for commands.
        case acceptEdits
        var id: Self { self }
        var title: String {
            switch self {
            case .ask: "Demander avant chaque action"
            case .acceptEdits: "Modifier les fichiers sans demander"
            }
        }
    }

    enum Account: Equatable {
        case unknown
        case checking
        /// The Claude Code tool isn't installed.
        case notInstalled
        case signedOut
        /// Browser sign-in in progress (`claude auth login`).
        case signingIn
        case ready
        case failed(String)
    }

    /// An action Claude took (or is taking) while answering.
    struct Step: Equatable {
        enum State: Equatable { case running, done, failed, denied }
        var tool: String
        var symbol: String
        var title: String
        var detail: String
        /// Present tense, for the header while it runs ("Lit main.swift").
        var activity: String
        var state: State = .running
        /// First lines of a command's output, shown when the step is expanded.
        var output: String?
    }

    struct Block: Identifiable, Equatable {
        enum Content: Equatable {
            case text(String)
            case step(Step)
        }
        let id: String
        var content: Content
    }

    struct Exchange: Identifiable, Equatable {
        enum State: Equatable {
            case waiting, streaming, done, cancelled
            case failed(String)
        }
        let id = UUID()
        let question: String
        /// Shown instead of the question when it carries a long text (clipboard actions).
        var label: String?
        /// Files the user handed Claude with this question.
        var attachments: [URL] = []
        var blocks: [Block] = []
        var state: State = .waiting
        /// Pages Claude read on the web to answer.
        var sources: [URL] = []
        /// Claude is thinking (between two outputs).
        var thinking = false
        var isRunning: Bool { state == .waiting || state == .streaming }

        /// The answer's text, without the actions.
        var answer: String {
            blocks.compactMap { if case .text(let text) = $0.content { text } else { nil } }
                .joined(separator: "\n\n")
        }

        var steps: [Step] {
            blocks.compactMap { if case .step(let step) = $0.content { step } else { nil } }
        }
    }

    /// Claude wants to do something that needs the user's go-ahead.
    struct PermissionRequest: Identifiable, Equatable {
        let id: String
        let tool: String
        let symbol: String
        let title: String
        let detail: String
        /// Extra context: the change for an edit, the first lines for a new file.
        let preview: String?
        /// Claude's one-line explanation of the command, when it gave one.
        let reason: String?
        fileprivate let input: Data
    }

    @Published private(set) var account: Account = .unknown
    @Published private(set) var exchanges: [Exchange] = []
    @Published private(set) var permission: PermissionRequest?
    /// Files waiting to go with the next question (dropped on the island, or chosen).
    @Published private(set) var attachments: [URL] = []
    static let maxAttachments = 10
    /// Sign-in page, in case the browser didn't open by itself.
    @Published private(set) var loginURL: URL?
    /// Where Claude works: files are read and written relative to this folder.
    @Published private(set) var folder: URL

    var isBusy: Bool { exchanges.last?.isRunning ?? false }

    /// What Claude is doing right now, for the header ("Lit main.swift…").
    var activity: String? {
        guard let last = exchanges.last, last.isRunning else { return nil }
        if permission != nil { return "Attend votre accord" }
        if case .step(let step) = last.blocks.last?.content, step.state == .running { return step.activity }
        if last.thinking || last.state == .waiting { return "Réfléchit" }
        return "Écrit"
    }

    /// The island reacts to these while it's closed: a permission to grant, an answer ready.
    var onAttention: ((Attention) -> Void)?
    enum Attention { case permission(PermissionRequest), finished(Exchange) }

    private var executable: URL?
    private var environment: [String: String]?
    private var lastStatusCheck = Date.distantPast
    private var loginProcess: Process?
    private var session: AgentSession?
    private var currentID: UUID?
    /// Tools the user allowed for the rest of this conversation.
    private var alwaysAllowed = Set<String>()
    private var idleTask: Task<Void, Never>?
    private var interruptTask: Task<Void, Never>?
    private var startedAt = Date()

    static let tools = ["Bash", "Read", "Edit", "Write", "Glob", "Grep", "WebSearch", "WebFetch"]
    /// Never asked for: they only read.
    static let readOnlyTools = ["Read", "Glob", "Grep", "WebSearch", "WebFetch"]

    init() {
        // A write to the tool's input after it quit must not kill Islet.
        signal(SIGPIPE, SIG_IGN)
        let saved = UserDefaults.standard.string(forKey: Preferences.Key.claudeFolder).map { URL(fileURLWithPath: $0) }
        var isDirectory: ObjCBool = false
        if let saved, FileManager.default.fileExists(atPath: saved.path, isDirectory: &isDirectory), isDirectory.boolValue {
            folder = saved
        } else {
            folder = FileManager.default.homeDirectoryForCurrentUser
        }
    }

    // MARK: - Account

    /// Checks the tool and the sign-in state (cheap; skipped if done recently).
    func refreshStatus(force: Bool = false) {
        guard account != .signingIn, account != .checking else { return }
        if !force, account != .unknown, Date().timeIntervalSince(lastStatusCheck) < 60 { return }
        lastStatusCheck = Date()
        if account == .unknown { account = .checking }
        Task {
            guard let tool = await locateTool() else {
                setAccount(.notInstalled)
                return
            }
            let result = await Self.run(tool, ["auth", "status", "--json"], environment: environment ?? [:])
            if let data = result.stdout.data(using: .utf8),
               let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let loggedIn = json["loggedIn"] as? Bool {
                setAccount(loggedIn ? .ready : .signedOut)
            } else if result.status == 0 {
                setAccount(.ready)
            } else {
                setAccount(.signedOut)
            }
        }
    }

    private func setAccount(_ value: Account) {
        guard account != .signingIn || value == .ready else { return }
        withAnimation(ClaudeView.spring) { account = value }
    }

    /// Signs in with the user's Claude account: the tool opens the browser and waits for
    /// the sign-in to come back on a local port.
    func signIn() {
        guard loginProcess == nil else { return }
        Task {
            guard let tool = await locateTool() else { return setAccount(.notInstalled) }
            let process = Process()
            process.executableURL = tool
            process.arguments = ["auth", "login", "--claudeai"]
            process.environment = environment
            process.currentDirectoryURL = Self.scratchDirectory
            let output = Pipe()
            process.standardOutput = output
            process.standardError = output
            process.standardInput = Pipe()
            output.fileHandleForReading.readabilityHandler = { [weak self] handle in
                let data = handle.availableData
                guard !data.isEmpty, let text = String(data: data, encoding: .utf8),
                      let url = Self.firstURL(in: text) else { return }
                Task { @MainActor in self?.loginURL = url }
            }
            process.terminationHandler = { [weak self] process in
                output.fileHandleForReading.readabilityHandler = nil
                let status = process.terminationStatus
                Task { @MainActor in self?.loginFinished(status: status) }
            }
            do {
                try process.run()
                loginProcess = process
                loginURL = nil
                withAnimation(ClaudeView.spring) { account = .signingIn }
                Self.log.notice("Sign-in started")
                // Give up after a while (browser closed, sign-in abandoned).
                Task { [weak self] in
                    try? await Task.sleep(for: .seconds(300))
                    guard let self, self.loginProcess === process else { return }
                    process.terminate()
                }
            } catch {
                setAccount(.failed("Impossible de lancer Claude Code."))
            }
        }
    }

    func cancelSignIn() {
        loginProcess?.terminate()
    }

    private func loginFinished(status: Int32) {
        loginProcess = nil
        loginURL = nil
        Self.log.notice("Sign-in ended: \(status, privacy: .public)")
        // Through `.unknown` so the check below runs (and shows its spinner).
        account = .unknown
        refreshStatus(force: true)
    }

    func openLoginPage() {
        if let loginURL { NSWorkspace.shared.open(loginURL) }
    }

    static let installPage = URL(string: "https://code.claude.com/docs")!

    // MARK: - Working folder

    func setFolder(_ url: URL) {
        guard url.standardizedFileURL != folder.standardizedFileURL else { return }
        withAnimation(ClaudeView.spring) { folder = url }
        UserDefaults.standard.set(url.path, forKey: Preferences.Key.claudeFolder)
        // The tool's folder is fixed for its lifetime: the next question starts a new one
        // (with the conversation so far as context).
        if !isBusy { endSession() }
    }

    /// "~/Documents/Projet" for display.
    nonisolated static func displayPath(_ url: URL) -> String {
        let home = FileManager.default.homeDirectoryForCurrentUser.standardizedFileURL.path
        let path = url.standardizedFileURL.path
        if path == home { return "~" }
        return path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
    }

    // MARK: - Attachments

    /// Adds files (or folders) for the next question. Returns how many were new.
    @discardableResult
    func attach(_ urls: [URL]) -> Int {
        let fresh = urls.map(\.standardizedFileURL).filter { url in
            !attachments.contains(url) && FileManager.default.fileExists(atPath: url.path)
        }
        let room = max(Self.maxAttachments - attachments.count, 0)
        let added = Array(fresh.prefix(room))
        guard !added.isEmpty else { return 0 }
        withAnimation(ClaudeView.spring) { attachments += added }
        return added.count
    }

    func detach(_ url: URL) {
        withAnimation(ClaudeView.spring) { attachments.removeAll { $0 == url } }
    }

    // MARK: - Questions

    func ask(_ rawQuestion: String, label: String? = nil) {
        var question = rawQuestion.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = label == nil ? attachments : []
        // Files alone are a question too.
        if question.isEmpty && !files.isEmpty {
            question = files.count == 1 ? "Qu'est-ce que c'est ? Résume ce fichier." : "Qu'est-ce que c'est ? Résume ces fichiers."
        }
        guard !question.isEmpty, !isBusy, account == .ready, let tool = executable else { return }
        idleTask?.cancel()

        var prompt = Self.withAttachments(question, files)
        // A stopped answer still settling in the tool, or other settings (model, actions):
        // start afresh, with the conversation so far as context.
        if session?.awaitingResult == true || session?.settings != Self.currentSettings() { endSession() }
        if session == nil || session?.isRunning != true {
            // A new tool process: it doesn't know the conversation so far.
            prompt = Self.prompt(for: Self.withAttachments(question, files), after: exchanges.filter { $0.state == .done }.suffix(4))
            guard startSession(tool) else {
                var failed = Exchange(question: question, label: label)
                failed.state = .failed("Impossible de lancer Claude Code.")
                withAnimation(ClaudeView.spring) { exchanges.append(failed) }
                return
            }
        }
        let exchange = Exchange(question: question, label: label, attachments: files)
        if !files.isEmpty { withAnimation(ClaudeView.spring) { attachments.removeAll() } }
        currentID = exchange.id
        startedAt = Date()
        withAnimation(ClaudeView.spring) { exchanges.append(exchange) }
        session?.send(["type": "user", "message": ["role": "user", "content": prompt],
                       "parent_tool_use_id": NSNull(), "session_id": "default"])
    }

    /// Stops the current answer (what arrived so far stays). The tool stays up for the
    /// next question.
    func stop() {
        guard let id = currentID, isBusy else { return }
        if let permission { respond(to: permission, allow: false, message: "L'utilisateur a arrêté la tâche.") }
        update(id) { $0.state = .cancelled; $0.thinking = false; Self.settleSteps(&$0, as: .failed) }
        currentID = nil
        session?.send(["type": "control_request", "request_id": UUID().uuidString, "request": ["subtype": "interrupt"]])
        // If the tool doesn't settle quickly, start afresh next time.
        interruptTask?.cancel()
        interruptTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            guard let self, !Task.isCancelled, self.session?.awaitingResult == true else { return }
            self.endSession()
        }
    }

    func clear() {
        endSession()
        alwaysAllowed.removeAll()
        withAnimation(ClaudeView.spring) {
            permission = nil
            exchanges.removeAll()
        }
    }

    func retry(_ exchange: Exchange) {
        guard exchange.id == exchanges.last?.id, !exchange.isRunning else { return }
        exchanges.removeLast()
        ask(exchange.question, label: exchange.label)
    }

    /// Ends the tool process (app quitting, conversation cleared).
    func shutdown() {
        endSession()
        loginProcess?.terminate()
    }

    // MARK: - Permissions

    func allow(always: Bool = false) {
        guard let permission else { return }
        if always { alwaysAllowed.insert(Self.permissionGroup(permission.tool)) }
        respond(to: permission, allow: true)
    }

    func deny() {
        guard let permission else { return }
        respond(to: permission, allow: false, message: "L'utilisateur a refusé cette action. Ne la retente pas autrement ; demande-lui comment continuer si besoin.")
    }

    /// Tools allowed together by "always": edits and file creation go hand in hand.
    private static func permissionGroup(_ tool: String) -> String {
        ["Edit", "Write", "MultiEdit", "NotebookEdit"].contains(tool) ? "edits" : tool
    }

    private func respond(to request: PermissionRequest, allow: Bool, message: String = "") {
        var response: [String: Any]
        if allow {
            let input = (try? JSONSerialization.jsonObject(with: request.input)) ?? [String: Any]()
            response = ["behavior": "allow", "updatedInput": input]
        } else {
            response = ["behavior": "deny", "message": message]
        }
        session?.send(["type": "control_response",
                       "response": ["subtype": "success", "request_id": request.id, "response": response]])
        if !allow, let id = currentID {
            update(id) { exchange in
                if let index = exchange.blocks.lastIndex(where: { block in
                    if case .step(let step) = block.content { step.state == .running } else { false }
                }), case .step(var step) = exchange.blocks[index].content {
                    step.state = .denied
                    exchange.blocks[index].content = .step(step)
                }
            }
        }
        if permission?.id == request.id {
            withAnimation(ClaudeView.spring) { permission = nil }
        }
    }

    // MARK: - Session

    private static func currentSettings() -> String {
        let defaults = UserDefaults.standard
        return [Preferences.Key.claudeModel, Preferences.Key.claudeEffort, Preferences.Key.claudeAutonomy]
            .map { defaults.string(forKey: $0) ?? "" }.joined(separator: "|")
    }

    private func startSession(_ tool: URL) -> Bool {
        endSession()
        let model = UserDefaults.standard.string(forKey: Preferences.Key.claudeModel).flatMap(Model.init) ?? .opus
        let effort = UserDefaults.standard.string(forKey: Preferences.Key.claudeEffort).flatMap(Effort.init) ?? .low
        let autonomy = UserDefaults.standard.string(forKey: Preferences.Key.claudeAutonomy).flatMap(Autonomy.init) ?? .ask
        let arguments = [
            "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
            "--include-partial-messages", "--no-session-persistence",
            "--tools", Self.tools.joined(separator: ","),
            "--allowedTools", Self.readOnlyTools.joined(separator: ","),
            "--permission-prompt-tool", "stdio",
            "--permission-mode", autonomy == .acceptEdits ? "acceptEdits" : "default",
            "--strict-mcp-config", "--disable-slash-commands", "--setting-sources", "",
            "--model", model.rawValue, "--effort", effort.rawValue,
            "--append-system-prompt", Self.systemPrompt,
        ]
        let session = AgentSession(tool: tool, arguments: arguments, environment: environment, folder: folder) { [weak self] event in
            self?.handle(event)
        } onExit: { [weak self] session, status, stderr in
            self?.sessionEnded(session, status: status, stderr: stderr)
        }
        guard session.start() else { return false }
        session.settings = Self.currentSettings()
        self.session = session
        Self.log.notice("Session started in \(Self.displayPath(self.folder), privacy: .private)")
        return true
    }

    private func endSession() {
        idleTask?.cancel()
        interruptTask?.cancel()
        session?.terminate()
        session = nil
        if permission != nil { withAnimation(ClaudeView.spring) { permission = nil } }
    }

    private func sessionEnded(_ ended: AgentSession, status: Int32, stderr: String) {
        guard session === ended else { return }
        session = nil
        if permission != nil { withAnimation(ClaudeView.spring) { permission = nil } }
        guard let id = currentID else { return }
        currentID = nil
        update(id) {
            guard $0.isRunning else { return }
            $0.thinking = false
            if status == 0 && !$0.answer.isEmpty {
                $0.state = .done
                Self.settleSteps(&$0, as: .done)
            } else {
                let message = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
                if Self.looksLikeAuthError(message) { self.account = .signedOut }
                $0.state = .failed(message.isEmpty ? "Claude n'a pas répondu." : Self.describe(error: message))
                Self.settleSteps(&$0, as: .failed)
                Self.log.error("Claude exited \(status, privacy: .public)")
            }
        }
    }

    /// Steps still marked running when the answer ends.
    private static func settleSteps(_ exchange: inout Exchange, as state: Step.State) {
        for index in exchange.blocks.indices {
            if case .step(var step) = exchange.blocks[index].content, step.state == .running {
                step.state = state
                exchange.blocks[index].content = .step(step)
            }
        }
    }

    /// Frees the tool after a while without questions (the conversation stays; the next
    /// question starts a new process with it as context).
    private func scheduleIdleStop() {
        idleTask?.cancel()
        idleTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(15 * 60))
            guard let self, !Task.isCancelled, !self.isBusy else { return }
            self.endSession()
        }
    }

    // MARK: - Events

    private func handle(_ event: AgentSession.Event) {
        switch event {
        case .result(let text, let isError):
            interruptTask?.cancel()
            defer { scheduleIdleStop() }
            guard let id = currentID else { return }
            currentID = nil
            update(id) {
                guard $0.isRunning else { return }
                $0.thinking = false
                if isError {
                    $0.state = .failed(Self.describe(error: text))
                    if Self.looksLikeAuthError(text) { self.account = .signedOut }
                    Self.settleSteps(&$0, as: .failed)
                } else {
                    if $0.answer.isEmpty && !text.isEmpty {
                        $0.blocks.append(Block(id: UUID().uuidString, content: .text(text)))
                    }
                    for url in Self.links(in: $0.answer) where !$0.sources.contains(where: { $0.host() == url.host() }) {
                        $0.sources.append(url)
                    }
                    $0.state = .done
                    Self.settleSteps(&$0, as: .done)
                }
            }
            if permission != nil { withAnimation(ClaudeView.spring) { permission = nil } }
            if let finished = exchanges.first(where: { $0.id == id }), finished.state == .done,
               Date().timeIntervalSince(startedAt) > 8 || !finished.steps.isEmpty {
                onAttention?(.finished(finished))
            }
            return
        case .rateLimited(let resetsAt):
            guard let id = currentID else { return }
            update(id) {
                guard $0.isRunning else { return }
                let when = resetsAt.map { " Réessayez " + Self.relative($0) + "." } ?? ""
                $0.state = .failed("Limite d'utilisation de votre forfait Claude atteinte." + when)
                Self.settleSteps(&$0, as: .failed)
            }
            return
        case .permission(let request):
            // A question cancelled meanwhile: refuse at once.
            guard currentID != nil else {
                respond(to: request, allow: false, message: "Tâche arrêtée.")
                return
            }
            if alwaysAllowed.contains(Self.permissionGroup(request.tool)) {
                respond(to: request, allow: true)
                return
            }
            if Preferences.bool(Preferences.Key.hapticFeedback) {
                NSHapticFeedbackManager.defaultPerformer.perform(.levelChange, performanceTime: .now)
            }
            withAnimation(ClaudeView.spring) { permission = request }
            onAttention?(.permission(request))
            return
        default:
            break
        }

        guard let id = currentID else { return }
        update(id) { exchange in
            guard exchange.isRunning else { return }
            switch event {
            case .thinking:
                exchange.thinking = true
            case .textStart:
                exchange.thinking = false
                if case .text(let text) = exchange.blocks.last?.content, !text.isEmpty,
                   !text.hasSuffix("\n\n") {
                    exchange.blocks[exchange.blocks.count - 1].content = .text(text + "\n\n")
                }
            case .text(let chunk):
                exchange.thinking = false
                exchange.state = .streaming
                if case .text(let text) = exchange.blocks.last?.content {
                    exchange.blocks[exchange.blocks.count - 1].content = .text(text + chunk)
                } else {
                    let trimmed = chunk.drop(while: \.isNewline)
                    guard !trimmed.isEmpty else { return }
                    exchange.blocks.append(Block(id: UUID().uuidString, content: .text(String(trimmed))))
                }
            case .toolStart(let toolID, let name):
                exchange.thinking = false
                exchange.state = .streaming
                guard !exchange.blocks.contains(where: { $0.id == toolID }) else { return }
                let info = ToolDescription(tool: name, input: [:])
                exchange.blocks.append(Block(id: toolID, content: .step(info.step)))
            case .toolInput(let toolID, let info):
                exchange.state = .streaming
                if let url = info.source, !exchange.sources.contains(url) { exchange.sources.append(url) }
                if let index = exchange.blocks.firstIndex(where: { $0.id == toolID }),
                   case .step(let old) = exchange.blocks[index].content {
                    var step = info.step
                    step.state = old.state
                    exchange.blocks[index].content = .step(step)
                } else {
                    exchange.blocks.append(Block(id: toolID, content: .step(info.step)))
                }
            case .toolResult(let toolID, let isError, let output):
                guard let index = exchange.blocks.firstIndex(where: { $0.id == toolID }),
                      case .step(var step) = exchange.blocks[index].content else { return }
                if step.state == .running { step.state = isError ? .failed : .done }
                if step.tool == "Bash", !output.isEmpty { step.output = output }
                exchange.blocks[index].content = .step(step)
            case .assistantText(let text):
                // Only when no partial text arrived for that message.
                exchange.state = .streaming
                exchange.blocks.append(Block(id: UUID().uuidString, content: .text(text)))
            default:
                break
            }
        }
    }

    private func update(_ id: UUID?, _ change: (inout Exchange) -> Void) {
        guard let id, let index = exchanges.firstIndex(where: { $0.id == id }) else { return }
        var exchange = exchanges[index]
        change(&exchange)
        guard exchange != exchanges[index] else { return }
        let old = exchanges[index]
        // Structure changes (a new step, a state) animate; streamed text doesn't (it has
        // its own reveal).
        if exchange.state != old.state || exchange.blocks.count != old.blocks.count
            || exchange.steps.map(\.state) != old.steps.map(\.state) || exchange.thinking != old.thinking {
            withAnimation(ClaudeView.spring) { exchanges[index] = exchange }
        } else {
            exchanges[index] = exchange
        }
    }

    // MARK: - Prompt

    private static let systemPrompt = """
    Tu es ouvert depuis l'encoche du Mac de l'utilisateur (l'app Islet), dans un petit panneau : \
    réponds dans la langue de l'utilisateur, directement et brièvement, sans préambule ni formule de politesse. \
    Mise en forme : Markdown simple (gras, italique, `code`, listes à puces, courts blocs de code si utiles) ; \
    pas de tableaux ni de titres.
    Tu peux lire des fichiers, chercher et lire des pages web, exécuter des commandes et modifier des fichiers. \
    Ne modifie, ne crée ou ne supprime des fichiers, et n'exécute de commande qui change quelque chose, \
    que si l'utilisateur te le demande explicitement ; chaque action de ce type lui est d'abord soumise dans l'île. \
    Pour une simple question, réponds sans outil quand c'est possible. Quand tu t'appuies sur le web, \
    cite tes sources sous forme de liens Markdown. Après une action, résume en une ou deux phrases ce que tu as fait.
    """

    /// The question, preceded by the paths of the files that come with it.
    private static func withAttachments(_ question: String, _ files: [URL]) -> String {
        guard !files.isEmpty else { return question }
        let list = files.map { url -> String in
            var isFolder: ObjCBool = false
            FileManager.default.fileExists(atPath: url.path, isDirectory: &isFolder)
            return "- \(url.path)\(isFolder.boolValue ? " (dossier)" : "")"
        }.joined(separator: "\n")
        return """
        L'utilisateur t'a confié ces fichiers (lis-les avec tes outils avant de répondre ; ne les modifie que s'il le demande) :
        \(list)

        \(question)
        """
    }

    private static func prompt(for question: String, after history: ArraySlice<Exchange>) -> String {
        guard !history.isEmpty else { return question }
        var text = "Échanges précédents de cette conversation (pour contexte) :\n\n"
        for exchange in history {
            text += "Utilisateur : \(exchange.question.prefix(3000))\n"
            if !exchange.attachments.isEmpty {
                text += "Fichiers joints : \(exchange.attachments.map(\.path).joined(separator: ", ").prefix(1000))\n"
            }
            let steps = exchange.steps.map { "[\($0.title) \($0.detail)]" }.joined(separator: " ")
            if !steps.isEmpty { text += "Actions de Claude : \(steps.prefix(600))\n" }
            text += "Claude : \(exchange.answer.prefix(3000))\n\n"
        }
        return text + "Nouvelle demande de l'utilisateur :\n\(question)"
    }

    // MARK: - Locating the tool

    /// The `claude` executable, looked up in the usual install places, then in the user's
    /// login shell PATH (apps don't inherit it). Cached once found.
    private func locateTool() async -> URL? {
        if let executable, FileManager.default.isExecutableFile(atPath: executable.path) { return executable }
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let shell = await Self.loginShellPath()
        var directories = ["\(home)/.local/bin", "/opt/homebrew/bin", "/usr/local/bin", "\(home)/.claude/local",
                           "\(home)/.npm-global/bin", "\(home)/.bun/bin", "\(home)/.volta/bin"]
        directories += shell.split(separator: ":").map(String.init)
        var seen = Set<String>()
        let found = directories.filter { seen.insert($0).inserted }
            .map { URL(fileURLWithPath: $0).appendingPathComponent("claude") }
            .first { FileManager.default.isExecutableFile(atPath: $0.path) }

        var env = ProcessInfo.processInfo.environment
        env.removeValue(forKey: "CLAUDECODE")
        let path = ([found?.deletingLastPathComponent().path, shell.isEmpty ? nil : shell,
                     "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"] as [String?]).compactMap { $0 }
        env["PATH"] = path.joined(separator: ":")
        environment = env
        executable = found
        return found
    }

    private static func loginShellPath() async -> String {
        let shell = ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh"
        let result = await run(URL(fileURLWithPath: shell), ["-lc", "printf %s \"$PATH\""], environment: [:], timeout: 3)
        return result.status == 0 ? result.stdout.trimmingCharacters(in: .whitespacesAndNewlines) : ""
    }

    /// An empty private folder for the tool's own commands (status, sign-in).
    private nonisolated static let scratchDirectory: URL = {
        let base = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("io.github.islet.Islet/claude", isDirectory: true)
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        return base
    }()

    // MARK: - Helpers

    private nonisolated static func run(_ tool: URL, _ arguments: [String], environment: [String: String],
                                        timeout: TimeInterval = 15) async -> (status: Int32, stdout: String) {
        await withCheckedContinuation { continuation in
            let process = Process()
            process.executableURL = tool
            process.arguments = arguments
            if !environment.isEmpty { process.environment = environment }
            process.currentDirectoryURL = scratchDirectory
            let output = Pipe()
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            process.standardInput = FileHandle.nullDevice
            process.terminationHandler = { process in
                let data = output.fileHandleForReading.readDataToEndOfFile()
                continuation.resume(returning: (process.terminationStatus, String(data: data, encoding: .utf8) ?? ""))
            }
            do {
                try process.run()
                DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                    if process.isRunning { process.terminate() }
                }
            } catch {
                continuation.resume(returning: (-1, ""))
            }
        }
    }

    private nonisolated static func firstURL(in text: String) -> URL? {
        guard let range = text.range(of: #"https://[^\s\u{1b}\u{07}]+"#, options: .regularExpression) else { return nil }
        return URL(string: String(text[range]))
    }

    private static func looksLikeAuthError(_ text: String) -> Bool {
        let lower = text.lowercased()
        return lower.contains("/login") || lower.contains("not logged in") || lower.contains("invalid api key")
            || lower.contains("oauth") && lower.contains("expired") || lower.contains("authentication")
    }

    private static func describe(error text: String) -> String {
        if looksLikeAuthError(text) { return "Votre session Claude a expiré. Reconnectez-vous." }
        let line = text.split(separator: "\n").last.map(String.init) ?? text
        return line.isEmpty ? "Claude n'a pas pu terminer." : String(line.prefix(160))
    }

    /// Web links in Markdown text ("[texte](https://…)").
    private static func links(in text: String) -> [URL] {
        guard let regex = try? NSRegularExpression(pattern: #"\]\((https?://[^)\s]+)\)"#) else { return [] }
        let range = NSRange(text.startIndex..., in: text)
        return regex.matches(in: text, range: range).compactMap { match in
            Range(match.range(at: 1), in: text).flatMap { URL(string: String(text[$0])) }
        }
    }

    /// One plain line from Markdown (links reduced to their text), for previews.
    nonisolated static func plainLine(_ markdown: String) -> String {
        markdown
            .replacingOccurrences(of: #"\[([^\]]+)\]\([^)]+\)"#, with: "$1", options: .regularExpression)
            .replacingOccurrences(of: #"[*_`#>]+"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
    }

    private static func relative(_ date: Date) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.locale = Locale(identifier: "fr_FR")
        return formatter.localizedString(for: date, relativeTo: Date())
    }
}

// MARK: - Tool descriptions

/// How an action reads in the island, from the tool's name and input.
struct ToolDescription {
    var step: ClaudeService.Step
    /// A web page Claude read (listed as a source).
    var source: URL?

    init(tool: String, input: [String: Any]) {
        func string(_ key: String) -> String { (input[key] as? String) ?? "" }
        func file(_ key: String = "file_path") -> String {
            let path = string(key)
            return path.isEmpty ? "" : (path as NSString).lastPathComponent
        }
        var symbol = "wrench.and.screwdriver"
        var title = tool
        var detail = ""
        var activity = "Travaille"
        switch tool {
        case "Read":
            symbol = "doc.text"; title = "Lecture"; detail = file()
            activity = detail.isEmpty ? "Lit un fichier" : "Lit \(detail)"
        case "Edit", "MultiEdit":
            symbol = "pencil"; title = "Modification"; detail = file()
            activity = detail.isEmpty ? "Modifie un fichier" : "Modifie \(detail)"
        case "Write":
            symbol = "doc.badge.plus"; title = "Écriture"; detail = file()
            activity = detail.isEmpty ? "Écrit un fichier" : "Écrit \(detail)"
        case "Bash":
            symbol = "terminal"; title = "Commande"
            detail = string("command").replacingOccurrences(of: "\n", with: " ")
            let description = string("description")
            activity = description.isEmpty ? "Exécute une commande" : description
        case "Glob":
            symbol = "folder"; title = "Fichiers"; detail = string("pattern")
            activity = "Cherche des fichiers"
        case "Grep":
            symbol = "text.magnifyingglass"; title = "Recherche"; detail = string("pattern")
            activity = "Cherche dans les fichiers"
        case "WebSearch":
            symbol = "globe"; title = "Recherche web"; detail = string("query")
            activity = "Cherche sur le web"
        case "WebFetch":
            symbol = "safari"; title = "Page web"
            let url = URL(string: string("url"))
            detail = url?.host().map { $0.replacingOccurrences(of: "www.", with: "") } ?? string("url")
            activity = detail.isEmpty ? "Lit une page web" : "Lit \(detail)"
            if let url, url.scheme == "https" || url.scheme == "http" { source = url }
        default:
            break
        }
        step = ClaudeService.Step(tool: tool, symbol: symbol, title: title, detail: detail, activity: activity)
    }

    /// The card asking for the user's go-ahead.
    static func permission(id: String, tool: String, input: [String: Any], data: Data, folder: URL? = nil) -> ClaudeService.PermissionRequest {
        func string(_ key: String) -> String { (input[key] as? String) ?? "" }
        let path = string("file_path")
        var shortPath = path.isEmpty ? "" : ClaudeService.displayPath(URL(fileURLWithPath: path))
        // Inside the working folder: relative to it.
        if let folder, !path.isEmpty {
            let base = folder.standardizedFileURL.resolvingSymlinksInPath().path + "/"
            // The file may not exist yet: resolve its folder (/tmp → /private/tmp alike).
            let file = URL(fileURLWithPath: path).standardizedFileURL
            let full = file.deletingLastPathComponent().resolvingSymlinksInPath().appendingPathComponent(file.lastPathComponent).path
            if full.hasPrefix(base) { shortPath = String(full.dropFirst(base.count)) }
        }
        let name = (path as NSString).lastPathComponent
        switch tool {
        case "Bash":
            let reason = string("description")
            return .init(id: id, tool: tool, symbol: "terminal", title: "Exécuter une commande",
                         detail: string("command"), preview: nil, reason: reason.isEmpty ? nil : reason, input: data)
        case "Edit", "MultiEdit":
            var preview: String?
            let old = string("old_string"), new = string("new_string")
            if !old.isEmpty || !new.isEmpty {
                func lines(_ text: String, _ mark: String) -> String {
                    text.split(separator: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.prefix(2)
                        .map { "\(mark) \($0.trimmingCharacters(in: .whitespaces))" }.joined(separator: "\n")
                }
                preview = [old.isEmpty ? nil : lines(old, "−"), new.isEmpty ? nil : lines(new, "+")]
                    .compactMap { $0 }.joined(separator: "\n")
            }
            return .init(id: id, tool: tool, symbol: "pencil", title: "Modifier \(name)", detail: shortPath,
                         preview: preview, reason: nil, input: data)
        case "Write":
            let exists = FileManager.default.fileExists(atPath: path)
            let content = string("content")
            let lines = content.split(separator: "\n", omittingEmptySubsequences: false)
            let preview = lines.prefix(2).joined(separator: "\n") + (lines.count > 2 ? "\n… \(lines.count) lignes" : "")
            return .init(id: id, tool: tool, symbol: "doc.badge.plus",
                         title: exists ? "Remplacer \(name)" : "Créer \(name)", detail: shortPath,
                         preview: content.isEmpty ? nil : preview, reason: nil, input: data)
        case "WebFetch":
            return .init(id: id, tool: tool, symbol: "safari", title: "Ouvrir une page web", detail: string("url"),
                         preview: nil, reason: nil, input: data)
        case "Read", "Glob", "Grep":
            let target = path.isEmpty ? string("path") : path
            return .init(id: id, tool: tool, symbol: "doc.text", title: "Lire hors du dossier de travail",
                         detail: target.isEmpty ? string("pattern") : ClaudeService.displayPath(URL(fileURLWithPath: target)),
                         preview: nil, reason: nil, input: data)
        default:
            // Another tool (an MCP server's, a newer one): a readable name, and its most
            // telling text field rather than a dump of its input.
            var name = tool
            if tool.hasPrefix("mcp__") {
                let parts = tool.dropFirst(5).components(separatedBy: "__")
                name = parts.count >= 2 ? "\(parts.dropFirst().joined(separator: " ")) (\(parts[0]))" : String(tool.dropFirst(5))
            }
            name = name.replacingOccurrences(of: "_", with: " ")
            let keys = ["description", "command", "query", "url", "path", "file_path", "prompt", "pattern", "title", "name"]
            let detail = keys.lazy.compactMap { input[$0] as? String }.first { !$0.isEmpty }
                ?? input.compactMap { key, value in
                    (value as? String).map { "\(key) : \($0)" } ?? (value as? NSNumber).map { "\(key) : \($0)" }
                }.sorted().joined(separator: " · ")
            return .init(id: id, tool: tool, symbol: "wrench.and.screwdriver", title: "Utiliser \(name)",
                         detail: String(detail.replacingOccurrences(of: "\n", with: " ").prefix(200)),
                         preview: nil, reason: nil, input: data)
        }
    }
}

// MARK: - Tool process

/// One Claude Code process in streaming mode: questions in as JSON lines, events out.
/// Events are parsed off the main thread and delivered on it, in order. Text is coalesced
/// and handed over at most ~25 times a second.
private final class AgentSession: @unchecked Sendable {
    enum Event {
        case thinking
        case textStart
        case text(String)
        case assistantText(String)
        case toolStart(id: String, name: String)
        case toolInput(id: String, ToolDescription)
        case toolResult(id: String, isError: Bool, output: String)
        case permission(ClaudeService.PermissionRequest)
        case result(String, isError: Bool)
        case rateLimited(Date?)
    }

    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let errors = Pipe()
    private let emit: @MainActor (Event) -> Void
    private let onExit: @MainActor (AgentSession, Int32, String) -> Void
    private let folder: URL

    private let lock = NSLock()
    private var buffer = Data()
    private var pendingText = ""
    private var flushScheduled = false
    /// Messages whose text arrived in pieces (their full copy is then skipped).
    private var streamedMessages = Set<String>()
    private var currentMessage = ""
    private var errorText = ""
    /// A question was sent and its result hasn't come back yet.
    private(set) var awaitingResult = false
    /// Model, effort and actions it was started with.
    var settings = ""

    var isRunning: Bool { process.isRunning }

    init(tool: URL, arguments: [String], environment: [String: String]?, folder: URL,
         emit: @escaping @MainActor (Event) -> Void,
         onExit: @escaping @MainActor (AgentSession, Int32, String) -> Void) {
        self.emit = emit
        self.onExit = onExit
        self.folder = folder
        process.executableURL = tool
        process.arguments = arguments
        process.environment = environment
        process.currentDirectoryURL = folder
        process.standardInput = input
        process.standardOutput = output
        process.standardError = errors
    }

    func start() -> Bool {
        output.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard let self else { return }
            if data.isEmpty {
                handle.readabilityHandler = nil
                self.finishReading()
            } else {
                self.feed(data)
            }
        }
        errors.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard let self else { return }
            if data.isEmpty { handle.readabilityHandler = nil; return }
            self.lock.lock()
            if self.errorText.count < 4000 { self.errorText += String(data: data, encoding: .utf8) ?? "" }
            self.lock.unlock()
        }
        process.terminationHandler = { [weak self] process in
            guard let self else { return }
            let status = process.terminationStatus
            // After the last output events.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
                self.lock.lock()
                let stderr = self.errorText
                self.lock.unlock()
                MainActor.assumeIsolated { self.onExit(self, status, stderr) }
            }
        }
        do {
            try process.run()
        } catch {
            ClaudeService.log.error("Launch failed: \(error.localizedDescription, privacy: .public)")
            return false
        }
        send(["type": "control_request", "request_id": UUID().uuidString, "request": ["subtype": "initialize"]])
        return true
    }

    func send(_ message: [String: Any]) {
        guard process.isRunning, var data = try? JSONSerialization.data(withJSONObject: message) else { return }
        if message["type"] as? String == "user" {
            lock.lock(); awaitingResult = true; lock.unlock()
        }
        data.append(0x0A)
        do {
            try input.fileHandleForWriting.write(contentsOf: data)
        } catch {
            ClaudeService.log.error("Write to Claude failed")
        }
    }

    func terminate() {
        try? input.fileHandleForWriting.close()
        if process.isRunning { process.terminate() }
    }

    // MARK: Parsing

    private func feed(_ data: Data) {
        lock.lock()
        buffer.append(data)
        var lines: [Data] = []
        while let newline = buffer.firstIndex(of: 0x0A) {
            lines.append(buffer[buffer.startIndex..<newline])
            buffer.removeSubrange(buffer.startIndex...newline)
        }
        lock.unlock()
        lines.forEach(parse)
    }

    private func finishReading() {
        lock.lock()
        let rest = buffer
        buffer.removeAll()
        lock.unlock()
        if !rest.isEmpty { parse(rest) }
        flush()
    }

    private func deliver(_ event: Event) {
        DispatchQueue.main.async { [emit] in MainActor.assumeIsolated { emit(event) } }
    }

    private func parse(_ line: Data) {
        guard let json = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let type = json["type"] as? String else { return }
        switch type {
        case "stream_event":
            guard let event = json["event"] as? [String: Any], let kind = event["type"] as? String else { return }
            switch kind {
            case "message_start":
                currentMessage = (event["message"] as? [String: Any])?["id"] as? String ?? ""
            case "content_block_start":
                guard let block = event["content_block"] as? [String: Any] else { return }
                switch block["type"] as? String {
                case "thinking", "redacted_thinking":
                    flush(); deliver(.thinking)
                case "text":
                    flush(); deliver(.textStart)
                case "tool_use":
                    guard let id = block["id"] as? String, let name = block["name"] as? String else { return }
                    flush(); deliver(.toolStart(id: id, name: name))
                default:
                    break
                }
            case "content_block_delta":
                guard let delta = event["delta"] as? [String: Any], delta["type"] as? String == "text_delta",
                      let text = delta["text"] as? String else { return }
                lock.lock()
                streamedMessages.insert(currentMessage)
                pendingText += text
                let schedule = !flushScheduled
                flushScheduled = true
                lock.unlock()
                if schedule {
                    DispatchQueue.global().asyncAfter(deadline: .now() + 0.04) { [weak self] in self?.flush() }
                }
            default:
                break
            }
        case "assistant":
            guard let message = json["message"] as? [String: Any],
                  let content = message["content"] as? [[String: Any]] else { return }
            let messageID = message["id"] as? String ?? ""
            flush()
            for item in content {
                switch item["type"] as? String {
                case "tool_use":
                    guard let id = item["id"] as? String, let name = item["name"] as? String else { continue }
                    let input = item["input"] as? [String: Any] ?? [:]
                    deliver(.toolInput(id: id, ToolDescription(tool: name, input: input)))
                case "text":
                    lock.lock()
                    let streamed = streamedMessages.contains(messageID)
                    lock.unlock()
                    if !streamed, let text = item["text"] as? String, !text.isEmpty { deliver(.assistantText(text)) }
                default:
                    break
                }
            }
        case "user":
            guard let message = json["message"] as? [String: Any],
                  let content = message["content"] as? [[String: Any]] else { return }
            for item in content where item["type"] as? String == "tool_result" {
                guard let id = item["tool_use_id"] as? String else { continue }
                let isError = item["is_error"] as? Bool ?? false
                var text = ""
                if let string = item["content"] as? String {
                    text = string
                } else if let parts = item["content"] as? [[String: Any]] {
                    text = parts.compactMap { $0["text"] as? String }.joined(separator: "\n")
                }
                let lines = text.split(separator: "\n", omittingEmptySubsequences: false).prefix(6)
                deliver(.toolResult(id: id, isError: isError, output: String(lines.joined(separator: "\n").prefix(600))))
            }
        case "control_request":
            guard let requestID = json["request_id"] as? String,
                  let request = json["request"] as? [String: Any],
                  request["subtype"] as? String == "can_use_tool",
                  let tool = request["tool_name"] as? String else { return }
            let input = request["input"] as? [String: Any] ?? [:]
            let data = (try? JSONSerialization.data(withJSONObject: input)) ?? Data("{}".utf8)
            flush()
            deliver(.permission(ToolDescription.permission(id: requestID, tool: tool, input: input, data: data, folder: folder)))
        case "rate_limit_event":
            guard let info = json["rate_limit_info"] as? [String: Any], let status = info["status"] as? String,
                  status == "rejected" else { return }
            let resets = (info["resetsAt"] as? Double).map { Date(timeIntervalSince1970: $0) }
            flush()
            deliver(.rateLimited(resets))
        case "result":
            flush()
            lock.lock()
            awaitingResult = false
            streamedMessages.removeAll()
            lock.unlock()
            let isError = json["is_error"] as? Bool ?? false
            let text = json["result"] as? String ?? (json["subtype"] as? String ?? "")
            deliver(.result(text, isError: isError))
        default:
            break
        }
    }

    private func flush() {
        lock.lock()
        let text = pendingText
        pendingText = ""
        flushScheduled = false
        lock.unlock()
        if !text.isEmpty { deliver(.text(text)) }
    }
}

#if DEBUG
extension ClaudeService {
    /// README / snapshot helper: a signed-in account and a finished conversation.
    func debugInjectAttachments(_ urls: [URL]) {
        account = .ready
        attachments = urls
    }

    func debugInject(_ exchanges: [(question: String, label: String?, answer: String)]) {
        account = .ready
        self.exchanges = exchanges.map {
            Exchange(question: $0.question, label: $0.label,
                     blocks: [Block(id: UUID().uuidString, content: .text($0.answer))], state: .done)
        }
    }

    /// Snapshot helper: an answer with actions, and optionally a pending permission.
    func debugInjectAgent(permission withPermission: Bool) {
        account = .ready
        var read = ToolDescription(tool: "Read", input: ["file_path": "/Users/me/Projet/README.md"]).step
        read.state = .done
        var search = ToolDescription(tool: "WebSearch", input: ["query": "SwiftUI TextRenderer"]).step
        search.state = .done
        var edit = ToolDescription(tool: "Edit", input: ["file_path": "/Users/me/Projet/README.md"]).step
        edit.state = withPermission ? .running : .done
        exchanges = [Exchange(question: "Ajoute une section Installation au README", label: nil, blocks: [
            Block(id: "r", content: .step(read)), Block(id: "s", content: .step(search)),
            Block(id: "t", content: .text("Le README n'a pas encore de section **Installation**. Je l'ajoute après l'introduction.")),
            Block(id: "e", content: .step(edit)),
        ], state: withPermission ? .streaming : .done)]
        if withPermission {
            permission = ToolDescription.permission(id: "p", tool: "Edit", input: [
                "file_path": FileManager.default.homeDirectoryForCurrentUser.path + "/Projet/README.md",
                "old_string": "## Utilisation", "new_string": "## Installation\n\n`brew install islet`",
            ], data: Data("{}".utf8))
        }
    }
}
#endif
