//! Lancement du programme `claude` (Claude Code installé par l'utilisateur) :
//! résolution du binaire dans une liste fixe de dossiers (jamais `$PATH`),
//! argv fixe sans shell, environnement réduit à une liste blanche, dossier
//! courant privé, un seul processus à la fois, délais, taille de réponse
//! plafonnée, fils tué à la demande. Islet ne voit ni ne stocke aucun jeton :
//! c'est `claude` qui utilise la connexion (`~/.claude`) de l'utilisateur.
//!
//! Le texte de la demande est envoyé sur l'entrée standard (pas dans l'argv :
//! pas d'injection d'option, pas visible dans `/proc/*/cmdline`).

use crate::backend::ChildGuard;
use crate::claude_proto::{self, Line, StreamEvent};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Taille maximale d'une demande (caractères).
pub const MAX_PROMPT_CHARS: usize = 8000;
/// Réponse accumulée au plus (caractères) ; au-delà, le processus est tué.
pub const MAX_ANSWER_CHARS: usize = 200_000;
const GENERIC_ERROR: &str = "Claude a signalé une erreur.";
/// Octets de stderr conservés pour le message d'erreur.
const STDERR_KEEP: usize = 2048;

/// Ce que Claude a le droit de faire depuis l'île.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Peut en plus modifier des fichiers (`Edit`, `Write`, mode
    /// `acceptEdits`) ; jamais d'exécution de commande ni d'accès au réseau
    /// par outil.
    Edits,
    /// Lecture seule (défaut, et valeur de repli pour toute valeur inconnue
    /// d'un fichier de réglages) : mode `plan`, outils `Read`, `Grep`,
    /// `Glob` ; toute autre action est refusée automatiquement.
    #[default]
    #[serde(other)]
    ReadOnly,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::ReadOnly => "Lecture seule",
            Mode::Edits => "Peut modifier des fichiers",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub prompt: String,
    /// UUID validé d'une session à reprendre.
    pub resume: Option<String>,
    pub mode: Mode,
    /// Dossier courant du processus.
    pub cwd: PathBuf,
}

/// Arguments fixes de `claude` (la demande n'y figure jamais).
pub fn build_args(req: &Request) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    for s in [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // Aucune invite : ce qui demanderait une autorisation est refusé.
        "--permission-prompts",
        "none",
        // Pas de serveurs MCP (connecteurs du compte, projets).
        "--strict-mcp-config",
        // Seuls les réglages de l'utilisateur : pas de hooks ni de réglages
        // de projet (le dossier de travail d'une session reprise est non fiable).
        "--setting-sources",
        "user",
    ] {
        a.push(s.into());
    }
    match req.mode {
        Mode::ReadOnly => {
            for s in ["--permission-mode", "plan", "--tools", "Read,Grep,Glob"] {
                a.push(s.into());
            }
        }
        Mode::Edits => {
            for s in [
                "--permission-mode",
                "acceptEdits",
                "--tools",
                "Read,Grep,Glob,Edit,Write",
            ] {
                a.push(s.into());
            }
        }
    }
    if let Some(id) = req.resume.as_deref().filter(|i| claude_proto::is_uuid(i)) {
        a.push("--resume".into());
        a.push(id.to_ascii_lowercase().into());
    }
    a
}

const ENV_PASS: [&str; 24] = [
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TZ",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "CLAUDE_CONFIG_DIR",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Environnement transmis au processus : liste blanche, valeurs bornées, plus
/// un `PATH` fixe et `TERM=dumb`. Ni clé d'API, ni jeton, ni socket d'agent
/// (`SSH_AUTH_SOCK`), ni session graphique ne sont transmis.
pub fn scrubbed_env(
    bin_dir: &Path,
    lookup: &dyn Fn(&str) -> Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = Vec::new();
    for k in ENV_PASS {
        if let Some(v) = lookup(k) {
            if v.len() <= 4096 && !v.as_bytes().contains(&0) {
                out.push((k.into(), v));
            }
        }
    }
    let mut path = OsString::new();
    path.push(bin_dir.as_os_str());
    path.push(":/usr/local/bin:/usr/bin:/bin");
    out.push(("PATH".into(), path));
    out.push(("TERM".into(), "dumb".into()));
    out.push(("NO_COLOR".into(), "1".into()));
    out
}

/// Emplacements de `claude` essayés, dans l'ordre (jamais `$PATH`).
pub fn binary_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = home {
        for rel in [
            ".local/bin/claude",
            ".claude/local/claude",
            ".npm-global/bin/claude",
            ".bun/bin/claude",
            ".volta/bin/claude",
        ] {
            v.push(h.join(rel));
        }
    }
    for abs in [
        "/usr/local/bin/claude",
        "/usr/bin/claude",
        "/opt/homebrew/bin/claude",
        "/home/linuxbrew/.linuxbrew/bin/claude",
        "/run/current-system/sw/bin/claude",
    ] {
        v.push(PathBuf::from(abs));
    }
    v
}

/// Dossier de confiance : non inscriptible par le groupe ou les autres.
fn dir_is_closed(d: &Path) -> bool {
    std::fs::metadata(d).is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o022 == 0)
}

/// Chemin réel (liens symboliques résolus) du binaire s'il est digne de
/// confiance : fichier exécutable, appartenant à `uid` ou à root, non
/// inscriptible par le groupe ou les autres ; ni le dossier du lien ni celui
/// de la cible ne sont inscriptibles par le groupe ou les autres (sinon un
/// tiers pourrait remplacer le lien ou la cible). C'est ce chemin réel qui
/// est exécuté : un lien échangé après la vérification ne peut plus rediriger
/// le lancement.
pub fn trusted_real_path(p: &Path, uid: u32) -> Option<PathBuf> {
    let real = std::fs::canonicalize(p).ok()?;
    let md = std::fs::metadata(&real).ok()?;
    if !md.is_file() || md.permissions().mode() & 0o111 == 0 || md.permissions().mode() & 0o022 != 0
    {
        return None;
    }
    if md.uid() != uid && md.uid() != 0 {
        return None;
    }
    let link_dir_ok = p.parent().is_some_and(dir_is_closed);
    let real_dir_ok = real.parent().is_some_and(dir_is_closed);
    (link_dir_ok && real_dir_ok).then_some(real)
}

#[cfg(test)]
fn binary_is_trustworthy(p: &Path, uid: u32) -> bool {
    trusted_real_path(p, uid).is_some()
}

/// Premier candidat de confiance (chemin réel).
pub fn resolve_binary(candidates: &[PathBuf], uid: u32) -> Option<PathBuf> {
    candidates.iter().find_map(|p| trusted_real_path(p, uid))
}

/// Message d'erreur affichable pour une sortie anormale.
fn error_text(stderr: &str, code: Option<i32>) -> String {
    let s = stderr.trim();
    let tail = if s.is_empty() {
        String::new()
    } else {
        format!(" : {}", crate::sanitize::clean_text(s, 300))
    };
    match code {
        Some(c) => format!("claude s'est arrêté (code {c}){tail}"),
        None => format!("claude a été interrompu{tail}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Session(String),
    Delta(String),
    Tool(String),
    Finished { denials: usize },
    Failed(String),
}

/// État de la lecture du flux : déduplique texte partiel / message complet,
/// sépare les messages successifs, plafonne la réponse. Pur et testé.
#[derive(Default)]
pub struct StreamState {
    answer_chars: usize,
    saw_delta: bool,
    need_sep: bool,
    session_sent: bool,
    pub truncated: bool,
    pub got_result: bool,
}

impl StreamState {
    fn push_text(&mut self, text: String, out: &mut Vec<Event>) {
        if self.truncated || text.is_empty() {
            return;
        }
        let mut text = text;
        if self.need_sep && self.answer_chars > 0 {
            text.insert_str(0, "\n\n");
        }
        self.need_sep = false;
        let room = MAX_ANSWER_CHARS.saturating_sub(self.answer_chars);
        let n = text.chars().count();
        if n > room {
            text = text.chars().take(room).collect();
            self.truncated = true;
        }
        self.answer_chars = self.answer_chars.saturating_add(text.chars().count());
        if !text.is_empty() {
            out.push(Event::Delta(text));
        }
    }

    fn session(&mut self, id: Option<String>, out: &mut Vec<Event>) {
        if !self.session_sent {
            if let Some(id) = id {
                self.session_sent = true;
                out.push(Event::Session(id));
            }
        }
    }

    /// Traite un événement du flux ; retourne ce qu'il faut transmettre.
    pub fn feed(&mut self, ev: StreamEvent) -> Vec<Event> {
        let mut out = Vec::new();
        match ev {
            StreamEvent::Init { session_id } => self.session(session_id, &mut out),
            StreamEvent::TextDelta(t) => {
                self.saw_delta = true;
                self.push_text(t, &mut out);
            }
            StreamEvent::ToolStart(n) => out.push(Event::Tool(n)),
            StreamEvent::AssistantText { text, .. } => {
                if !self.saw_delta {
                    self.push_text(text, &mut out);
                }
                // Le message suivant est séparé du précédent.
                self.saw_delta = false;
                self.need_sep = true;
            }
            StreamEvent::Result {
                is_error,
                text,
                session_id,
                denials,
            } => {
                self.got_result = true;
                self.session(session_id, &mut out);
                if is_error {
                    let t = if text.trim().is_empty() {
                        GENERIC_ERROR.to_string()
                    } else {
                        text
                    };
                    out.push(Event::Failed(crate::sanitize::clean_text(&t, 400)));
                } else {
                    if self.answer_chars == 0 {
                        self.push_text(text, &mut out);
                    }
                    out.push(Event::Finished { denials });
                }
            }
            StreamEvent::Other => {}
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Durée totale maximale d'une requête.
    pub total: Duration,
    /// Silence maximal du processus.
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            total: Duration::from_secs(600),
            idle: Duration::from_secs(150),
        }
    }
}

/// Un seul processus `claude` à la fois ; le fils est tué à la demande
/// ([`Runner::stop`]) et à la fermeture ([`Runner::guard`]).
#[derive(Clone, Default)]
pub struct Runner {
    busy: Arc<AtomicBool>,
    guard: ChildGuard,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    Busy,
    Invalid(&'static str),
    Spawn(String),
}

impl Runner {
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn guard(&self) -> ChildGuard {
        self.guard.clone()
    }

    /// Interrompt la requête en cours (idempotent).
    pub fn stop(&self) {
        self.guard.kill();
    }

    /// Démarre une requête. Les événements arrivent sur `tx` étiquetés `gen` ;
    /// le dernier est toujours `Finished` ou `Failed`.
    pub fn start(
        &self,
        req: &Request,
        bin: &Path,
        env: Vec<(OsString, OsString)>,
        limits: Limits,
        gen_id: u64,
        tx: async_channel::Sender<(u64, Event)>,
    ) -> Result<(), StartError> {
        if req.prompt.trim().is_empty() || req.prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(StartError::Invalid("demande vide ou trop longue"));
        }
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(StartError::Busy);
        }
        // Le fils est chef de son propre groupe : l'arrêt tue aussi ce qu'il
        // a lancé (recherche, crochets de l'utilisateur…), sans orphelins.
        let spawned = Command::new(bin)
            .process_group(0)
            .args(build_args(req))
            .env_clear()
            .envs(env)
            .current_dir(&req.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.busy.store(false, Ordering::SeqCst);
                return Err(StartError::Spawn(format!("{:?}", e.kind())));
            }
        };
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        self.guard.set_group_leader(child);
        let prompt = req.prompt.clone();
        let busy = Arc::clone(&self.busy);
        let guard = self.guard.clone();
        let spawn_res = std::thread::Builder::new()
            .name("islet-claude".into())
            .spawn(move || {
                let last = run_io(stdin, stdout, stderr, &prompt, &guard, limits, gen_id, &tx);
                busy.store(false, Ordering::SeqCst);
                let _ = tx.send_blocking((gen_id, last));
            });
        if spawn_res.is_err() {
            self.guard.kill();
            self.busy.store(false, Ordering::SeqCst);
            return Err(StartError::Spawn("thread".into()));
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn run_io(
    stdin: Option<std::process::ChildStdin>,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    prompt: &str,
    guard: &ChildGuard,
    limits: Limits,
    gen_id: u64,
    tx: &async_channel::Sender<(u64, Event)>,
) -> Event {
    let Some(stdout) = stdout else {
        guard.kill();
        return Event::Failed("sortie du processus indisponible".into());
    };
    if let Some(mut si) = stdin {
        // Écriture bornée (≤ 8000 caractères) ; l'entrée est fermée ensuite.
        let _ = si.write_all(prompt.as_bytes());
        let _ = si.flush();
    }
    let start = Instant::now();
    let last_activity = Arc::new(AtomicU64::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let errbuf: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let mut state = StreamState::default();
    let mut terminal: Option<Event> = None;
    let mut status: Option<std::process::ExitStatus> = None;
    let mut aborted = false;

    std::thread::scope(|s| {
        // Surveillant : délai total et silence prolongé.
        {
            let (done, la, to, guard) = (
                Arc::clone(&done),
                Arc::clone(&last_activity),
                Arc::clone(&timed_out),
                guard.clone(),
            );
            s.spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(50));
                    let now = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let idle = now.saturating_sub(la.load(Ordering::SeqCst));
                    if start.elapsed() > limits.total || u128::from(idle) > limits.idle.as_millis()
                    {
                        to.store(true, Ordering::SeqCst);
                        guard.kill();
                        break;
                    }
                }
            });
        }
        // Évacuation de stderr (début conservé, le reste jeté).
        if let Some(mut e) = stderr {
            let eb = Arc::clone(&errbuf);
            s.spawn(move || {
                let mut chunk = [0u8; 1024];
                while let Ok(n) = e.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut b) = eb.lock() {
                        let room = STDERR_KEEP.saturating_sub(b.len());
                        b.extend_from_slice(chunk.get(..n.min(room)).unwrap_or(&[]));
                    }
                }
            });
        }
        let mut r = std::io::BufReader::new(stdout);
        'read: while let Ok(Some(line)) =
            claude_proto::read_bounded_line(&mut r, claude_proto::MAX_LINE_BYTES)
        {
            last_activity.store(
                u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
                Ordering::SeqCst,
            );
            let Line::Text(l) = line else { continue };
            for ev in state.feed(claude_proto::parse_line(&l)) {
                match ev {
                    Event::Failed(_) | Event::Finished { .. } => terminal = Some(ev),
                    other => {
                        if tx.send_blocking((gen_id, other)).is_err() {
                            aborted = true;
                            break 'read;
                        }
                    }
                }
            }
            if state.truncated || state.got_result {
                // Réponse trop grosse : on arrête le processus ;
                // sinon la requête est terminée, on n'attend plus.
                break;
            }
        }
        if state.truncated || aborted {
            guard.kill();
        }
        status = guard.reap(Duration::from_secs(3));
        done.store(true, Ordering::SeqCst);
    });
    if aborted {
        return Event::Failed("interface fermée".into());
    }
    if timed_out.load(Ordering::SeqCst) {
        return Event::Failed(format!(
            "Délai dépassé (Claude n'a pas répondu à temps, {} s au plus).",
            limits.total.as_secs()
        ));
    }
    if state.truncated {
        return Event::Failed(
            "Réponse trop longue : interrompue (texte conservé jusque-là).".into(),
        );
    }
    let err = errbuf
        .lock()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if let Some(t) = terminal {
        // Erreur générique sans détail dans le flux (ex. session introuvable) :
        // le message utile est sur stderr.
        if matches!(&t, Event::Failed(m) if m == GENERIC_ERROR) && !err.trim().is_empty() {
            return Event::Failed(error_text(&err, status.and_then(|s| s.code())));
        }
        return t;
    }
    Event::Failed(error_text(&err, status.and_then(|s| s.code())))
}

/// Dossier de travail privé (0700) pour les nouvelles conversations.
pub fn private_cwd() -> Option<PathBuf> {
    let d = crate::store::data_dir()?.join("claude-cwd");
    crate::store::ensure_private_dir(d.parent()?).ok()?;
    crate::store::ensure_private_dir(&d).ok()?;
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::OpenOptionsExt;

    const SID: &str = "9070fb74-0ab5-49ee-bec4-f14900b5ba64";
    static SERIAL: Mutex<()> = Mutex::new(());

    fn req(mode: Mode, cwd: &Path) -> Request {
        Request {
            prompt: "bonjour".into(),
            resume: None,
            mode,
            cwd: cwd.to_path_buf(),
        }
    }

    fn strs(v: &[OsString]) -> Vec<String> {
        v.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn args_read_only_default() {
        let a = strs(&build_args(&req(Mode::default(), Path::new("/x"))));
        assert_eq!(Mode::default(), Mode::ReadOnly);
        assert!(a.windows(2).any(|w| w == ["--permission-mode", "plan"]));
        assert!(a.windows(2).any(|w| w == ["--tools", "Read,Grep,Glob"]));
        assert!(a.windows(2).any(|w| w == ["--permission-prompts", "none"]));
        assert!(a.contains(&"--strict-mcp-config".to_string()));
        assert!(a.windows(2).any(|w| w == ["--setting-sources", "user"]));
        assert!(a.contains(&"-p".to_string()));
        assert!(!a.iter().any(|x| x.contains("dangerously")));
        assert!(!a.iter().any(|x| x == "bypassPermissions"));
        assert!(!a.iter().any(|x| x.contains("Bash")));
        assert!(!a.contains(&"--resume".to_string()));
        assert!(!a.contains(&"bonjour".to_string()));
    }

    #[test]
    fn args_edits_mode_never_has_bash_or_bypass() {
        let a = strs(&build_args(&req(Mode::Edits, Path::new("/x"))));
        assert!(
            a.windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"])
        );
        let tools = a
            .windows(2)
            .find(|w| w[0] == "--tools")
            .map(|w| w[1].clone())
            .unwrap();
        assert!(tools.contains("Edit") && !tools.contains("Bash") && !tools.contains("Web"));
        assert!(
            !a.iter()
                .any(|x| x.contains("dangerously") || x == "bypassPermissions")
        );
    }

    #[test]
    fn resume_only_with_valid_uuid() {
        let mut r = req(Mode::ReadOnly, Path::new("/x"));
        r.resume = Some(SID.to_ascii_uppercase());
        let a = strs(&build_args(&r));
        assert!(a.windows(2).any(|w| w == ["--resume", SID]));
        for bad in [
            "--help",
            "-x",
            "../x",
            "",
            "9070fb74-0ab5-49ee-bec4-f14900b5ba64 --x",
        ] {
            r.resume = Some(bad.into());
            assert!(
                !strs(&build_args(&r)).contains(&"--resume".to_string()),
                "{bad}"
            );
        }
    }

    #[test]
    fn env_is_allowlisted_and_bounded() {
        let vars: Vec<(&str, OsString)> = vec![
            ("HOME", "/home/u".into()),
            ("LANG", "fr_FR.UTF-8".into()),
            ("ANTHROPIC_API_KEY", "sk-secret".into()),
            ("GITHUB_TOKEN", "t".into()),
            ("SSH_AUTH_SOCK", "/s".into()),
            ("AWS_SECRET_ACCESS_KEY", "x".into()),
            ("PATH", "/evil".into()),
            ("LD_PRELOAD", "/evil.so".into()),
            ("XDG_CONFIG_HOME", OsString::from("x".repeat(5000))),
            ("HTTPS_PROXY", "http://p:3128".into()),
            ("TZ", OsString::from_vec_nul()),
        ];
        let lookup = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        let env = scrubbed_env(Path::new("/home/u/.local/bin"), &lookup);
        let names: Vec<String> = env
            .iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for ok in ["HOME", "LANG", "HTTPS_PROXY", "PATH", "TERM"] {
            assert!(names.contains(&ok.to_string()), "{ok}");
        }
        for bad in [
            "ANTHROPIC_API_KEY",
            "GITHUB_TOKEN",
            "SSH_AUTH_SOCK",
            "AWS_SECRET_ACCESS_KEY",
            "LD_PRELOAD",
            "XDG_CONFIG_HOME",
            "TZ",
        ] {
            assert!(!names.contains(&bad.to_string()), "{bad}");
        }
        let path = env.iter().find(|(k, _)| k == "PATH").unwrap();
        assert_eq!(
            path.1.to_string_lossy(),
            "/home/u/.local/bin:/usr/local/bin:/usr/bin:/bin"
        );
    }

    trait NulExt {
        fn from_vec_nul() -> OsString;
    }
    impl NulExt for OsString {
        fn from_vec_nul() -> OsString {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(b"a\0b".to_vec())
        }
    }

    #[test]
    fn binary_resolution_rules() {
        let t = tempfile::tempdir().unwrap();
        let uid = crate::store::own_uid().unwrap();
        let exe = |name: &str, mode: u32| {
            let p = t.path().join(name);
            let f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(mode)
                .open(&p)
                .unwrap();
            f.set_permissions(std::fs::Permissions::from_mode(mode))
                .unwrap();
            p
        };
        let good = exe("good", 0o755);
        let writable = exe("writable", 0o777);
        let noexec = exe("noexec", 0o644);
        assert!(binary_is_trustworthy(&good, uid));
        assert!(!binary_is_trustworthy(&writable, uid));
        assert!(!binary_is_trustworthy(&noexec, uid));
        assert!(!binary_is_trustworthy(&good, uid.wrapping_add(7)));
        assert!(!binary_is_trustworthy(t.path(), uid));
        assert!(!binary_is_trustworthy(&t.path().join("absent"), uid));
        // Un lien symbolique vers un binaire sûr est accepté (cas de `~/.local/bin/claude`).
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&good, &link).unwrap();
        assert!(binary_is_trustworthy(&link, uid));
        assert_eq!(
            resolve_binary(&[noexec.clone(), writable.clone(), good.clone()], uid),
            std::fs::canonicalize(&good).ok()
        );
        assert_eq!(resolve_binary(&[noexec, writable], uid), None);
        // Le lien est résolu : on exécute la cible, pas le lien.
        assert_eq!(
            resolve_binary(std::slice::from_ref(&link), uid),
            std::fs::canonicalize(&good).ok()
        );
        // Cible dans un dossier inscriptible par le groupe : refusée, même
        // derrière un lien situé dans un dossier sûr.
        let gd = t.path().join("gd");
        std::fs::create_dir(&gd).unwrap();
        let target = gd.join("claude-real");
        std::fs::write(&target, "x").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&gd, std::fs::Permissions::from_mode(0o775)).unwrap();
        let glink = t.path().join("glink");
        std::os::unix::fs::symlink(&target, &glink).unwrap();
        assert!(!binary_is_trustworthy(&glink, uid));
        std::fs::set_permissions(&gd, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(binary_is_trustworthy(&glink, uid));
        // Dossier inscriptible par tous : refusé.
        let wd = t.path().join("wd");
        std::fs::create_dir(&wd).unwrap();
        std::fs::set_permissions(&wd, std::fs::Permissions::from_mode(0o777)).unwrap();
        let p = wd.join("claude");
        std::fs::write(&p, "x").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!binary_is_trustworthy(&p, uid));
    }

    #[test]
    fn stop_kills_the_whole_process_group() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let cwd = t.path().join("cwd");
        std::fs::create_dir(&cwd).unwrap();
        // Le faux claude lance un petit-fils puis attend.
        let bin = script(
            t.path(),
            "claude",
            "sleep 300 &\necho $! > \"$PWD/child.pid\"\nwait",
        );
        let runner = Runner::default();
        let (tx, rx) = async_channel::bounded(64);
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        runner
            .start(&req(Mode::ReadOnly, &cwd), &bin, env, quick(), 7, tx)
            .unwrap();
        let pidf = cwd.join("child.pid");
        let t0 = Instant::now();
        while !pidf.exists() && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        let pid: u32 = std::fs::read_to_string(&pidf)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let alive = |pid: u32| {
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        };
        assert!(alive(pid), "petit-fils non lancé");
        runner.stop();
        let _ = collect(&rx);
        let t0 = Instant::now();
        while alive(pid) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid), "le petit-fils a survécu à l'arrêt");
    }

    #[test]
    fn candidates_are_fixed_dirs_only() {
        let c = binary_candidates(Some(Path::new("/home/u")));
        assert!(c.iter().all(|p| p.is_absolute() && p.ends_with("claude")));
        assert!(c.contains(&PathBuf::from("/home/u/.local/bin/claude")));
        assert!(binary_candidates(None).iter().all(|p| p.starts_with("/")));
    }

    // ---- flux (pur)

    fn run_state(lines: &[&str]) -> (Vec<Event>, StreamState) {
        let mut st = StreamState::default();
        let mut out = Vec::new();
        for l in lines {
            out.extend(st.feed(claude_proto::parse_line(l)));
        }
        (out, st)
    }

    fn delta(t: &str) -> String {
        format!(
            r#"{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"{t}"}}}}}}"#
        )
    }

    #[test]
    fn stream_dedupes_partial_and_full_messages() {
        let init = format!(r#"{{"type":"system","subtype":"init","session_id":"{SID}"}}"#);
        let asst1 = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Bon"}]}}"#;
        let asst2 = r#"{"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"Fin"}]}}"#;
        let res = format!(
            r#"{{"type":"result","subtype":"success","result":"BonFin","session_id":"{SID}","permission_denials":[{{}}]}}"#
        );
        let (ev, st) = run_state(&[&init, &delta("Bon"), asst1, &delta("Fin"), asst2, &res]);
        assert_eq!(
            ev,
            vec![
                Event::Session(SID.into()),
                Event::Delta("Bon".into()),
                Event::Delta("\n\nFin".into()),
                Event::Finished { denials: 1 },
            ]
        );
        assert!(st.got_result);
    }

    #[test]
    fn stream_without_partials_uses_full_messages_and_result_fallback() {
        let asst = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Salut"}]}}"#;
        let (ev, _) = run_state(&[
            asst,
            r#"{"type":"result","subtype":"success","result":"Salut"}"#,
        ]);
        assert_eq!(
            ev,
            vec![Event::Delta("Salut".into()), Event::Finished { denials: 0 }]
        );
        let (ev, _) = run_state(&[r#"{"type":"result","subtype":"success","result":"seul"}"#]);
        assert_eq!(
            ev,
            vec![Event::Delta("seul".into()), Event::Finished { denials: 0 }]
        );
    }

    #[test]
    fn stream_error_result() {
        let (ev, _) = run_state(&[
            r#"{"type":"result","is_error":true,"result":"Not logged in · Please run /login"}"#,
        ]);
        assert_eq!(
            ev,
            vec![Event::Failed("Not logged in · Please run /login".into())]
        );
        let (ev, _) = run_state(&[r#"{"type":"result","is_error":true,"result":""}"#]);
        assert!(matches!(&ev[0], Event::Failed(m) if m.contains("erreur")));
    }

    #[test]
    fn stream_answer_cap() {
        let big = "a".repeat(60_000);
        let mut st = StreamState::default();
        let mut total = 0;
        for _ in 0..10 {
            for e in st.feed(StreamEvent::TextDelta(big.clone())) {
                if let Event::Delta(d) = e {
                    total += d.chars().count();
                }
            }
        }
        assert_eq!(total, MAX_ANSWER_CHARS);
        assert!(st.truncated);
    }

    // ---- processus (faux `claude`)

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o755)
                .open(&p)
                .unwrap();
            f.write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
                .unwrap();
            f.sync_all().unwrap();
        }
        p
    }

    fn collect(rx: &async_channel::Receiver<(u64, Event)>) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            let (g, e) = rx.recv_blocking().unwrap();
            assert_eq!(g, 7);
            let last = matches!(e, Event::Finished { .. } | Event::Failed(_));
            out.push(e);
            if last {
                return out;
            }
        }
    }

    fn go(
        runner: &Runner,
        bin: &Path,
        cwd: &Path,
        limits: Limits,
    ) -> Result<Vec<Event>, StartError> {
        let (tx, rx) = async_channel::bounded(64);
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        runner.start(&req(Mode::ReadOnly, cwd), bin, env, limits, 7, tx)?;
        Ok(collect(&rx))
    }

    fn quick() -> Limits {
        Limits {
            total: Duration::from_secs(20),
            idle: Duration::from_secs(10),
        }
    }

    #[test]
    fn fake_claude_happy_path_and_argv_env_stdin() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let cwd = t.path().join("cwd");
        std::fs::create_dir(&cwd).unwrap();
        let body = format!(
            r#"cat > "$PWD/stdin.txt"
printf '%s\n' "$@" > "$PWD/args.txt"
env > "$PWD/env.txt"
echo '{{"type":"system","subtype":"init","session_id":"{SID}"}}'
echo '{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"type":"text_delta","text":"Bonjour **toi**"}}}}}}'
echo '{{"type":"result","subtype":"success","result":"Bonjour **toi**","session_id":"{SID}"}}'"#
        );
        let bin = script(t.path(), "claude", &body);
        let runner = Runner::default();
        let ev = go(&runner, &bin, &cwd, quick()).unwrap();
        assert_eq!(
            ev,
            vec![
                Event::Session(SID.into()),
                Event::Delta("Bonjour **toi**".into()),
                Event::Finished { denials: 0 }
            ]
        );
        assert!(!runner.is_busy());
        assert_eq!(
            std::fs::read_to_string(cwd.join("stdin.txt")).unwrap(),
            "bonjour"
        );
        let args = std::fs::read_to_string(cwd.join("args.txt")).unwrap();
        assert!(args.contains("--permission-mode\nplan\n"));
        assert!(!args.contains("bonjour"));
        let env = std::fs::read_to_string(cwd.join("env.txt")).unwrap();
        assert!(env.contains("PATH=/usr/bin:/bin"));
        assert!(!env.contains("HOME="), "env : {env}");
        assert!(!env.contains("ISLET"));
    }

    #[test]
    fn fake_claude_nonzero_exit_reports_stderr() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let bin = script(t.path(), "claude", "echo 'boom <b>x</b>' >&2\nexit 3");
        let runner = Runner::default();
        let ev = go(&runner, &bin, t.path(), quick()).unwrap();
        match ev.last().unwrap() {
            Event::Failed(m) => assert!(m.contains("code 3") && m.contains("boom"), "{m}"),
            e => panic!("{e:?}"),
        }
        assert!(!runner.is_busy());
    }

    #[test]
    fn generic_error_result_uses_stderr_detail() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let body = "echo 'No conversation found with session ID: x' >&2\n\
echo '{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true}'\nexit 1";
        let bin = script(t.path(), "claude", body);
        let ev = go(&Runner::default(), &bin, t.path(), quick()).unwrap();
        match ev.last().unwrap() {
            Event::Failed(m) => assert!(m.contains("No conversation found"), "{m}"),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn fake_claude_garbage_and_huge_lines_are_survived() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let body = r#"echo 'not json'
echo '{"type":'
head -c 3000000 /dev/zero | tr '\0' 'x'
echo
printf '\377\376\n'
echo '{"type":"result","subtype":"success","result":"fin"}'"#;
        let bin = script(t.path(), "claude", body);
        let runner = Runner::default();
        let ev = go(&runner, &bin, t.path(), quick()).unwrap();
        assert_eq!(
            ev,
            vec![Event::Delta("fin".into()), Event::Finished { denials: 0 }]
        );
    }

    #[test]
    fn fake_claude_idle_timeout_kills_child() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let bin = script(t.path(), "claude", "exec sleep 30");
        let runner = Runner::default();
        let start = Instant::now();
        let ev = go(
            &runner,
            &bin,
            t.path(),
            Limits {
                total: Duration::from_secs(20),
                idle: Duration::from_millis(300),
            },
        )
        .unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(matches!(ev.last().unwrap(), Event::Failed(m) if m.contains("Délai")));
        assert!(!runner.is_busy());
    }

    #[test]
    fn fake_claude_stop_kills_and_single_flight() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let bin = script(t.path(), "claude", "exec sleep 30");
        let runner = Runner::default();
        let (tx, rx) = async_channel::bounded(64);
        let r = req(Mode::ReadOnly, t.path());
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        runner
            .start(&r, &bin, env.clone(), quick(), 7, tx.clone())
            .unwrap();
        assert!(runner.is_busy());
        assert_eq!(
            runner.start(&r, &bin, env, quick(), 8, tx),
            Err(StartError::Busy)
        );
        let start = Instant::now();
        runner.stop();
        let ev = collect(&rx);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(matches!(ev.last().unwrap(), Event::Failed(_)));
        assert!(!runner.is_busy());
        runner.stop();
    }

    #[test]
    fn fake_claude_flood_is_capped() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let t = tempfile::tempdir().unwrap();
        let line = delta(&"y".repeat(5000));
        let bin = script(t.path(), "claude", &format!("exec yes '{line}'"));
        let runner = Runner::default();
        let (tx, rx) = async_channel::bounded(64);
        let env = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
        runner
            .start(&req(Mode::ReadOnly, t.path()), &bin, env, quick(), 7, tx)
            .unwrap();
        let mut total = 0usize;
        let last = loop {
            let (_, e) = rx.recv_blocking().unwrap();
            match e {
                Event::Delta(d) => total += d.chars().count(),
                other => break other,
            }
        };
        assert_eq!(total, MAX_ANSWER_CHARS);
        assert!(matches!(last, Event::Failed(m) if m.contains("trop longue")));
        assert!(!runner.is_busy());
    }

    #[test]
    fn invalid_requests_and_missing_binary() {
        let runner = Runner::default();
        let (tx, _rx) = async_channel::bounded(4);
        let mut r = req(Mode::ReadOnly, Path::new("/tmp"));
        r.prompt = "  ".into();
        assert!(matches!(
            runner.start(&r, Path::new("/bin/true"), vec![], quick(), 1, tx.clone()),
            Err(StartError::Invalid(_))
        ));
        r.prompt = "x".repeat(MAX_PROMPT_CHARS + 1);
        assert!(matches!(
            runner.start(&r, Path::new("/bin/true"), vec![], quick(), 1, tx.clone()),
            Err(StartError::Invalid(_))
        ));
        r.prompt = "ok".into();
        assert!(matches!(
            runner.start(&r, Path::new("/nonexistent/claude"), vec![], quick(), 1, tx),
            Err(StartError::Spawn(_))
        ));
        assert!(!runner.is_busy());
    }

    #[test]
    fn mode_serde_falls_back_to_read_only() {
        assert_eq!(
            serde_json::from_str::<Mode>("\"edits\"").unwrap(),
            Mode::Edits
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"read_only\"").unwrap(),
            Mode::ReadOnly
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"bypass\"").unwrap(),
            Mode::ReadOnly
        );
    }
}
