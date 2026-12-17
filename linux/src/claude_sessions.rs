//! Conversations de Claude Code : lecture **seule** des transcriptions locales
//! `~/.claude/projects/<projet>/<uuid>.jsonl` pour lister les sessions récentes
//! (titre, projet, date) et en afficher l'historique. Les fichiers sont des
//! données non fiables : jamais exécutés, jamais envoyés (seule la reprise via
//! `claude --resume <uuid>` les réutilise, par le programme `claude` lui-même),
//! liens symboliques refusés, tailles / lignes / nombres plafonnés, texte
//! assaini. Un identifiant de session est toujours un UUID valide.

use crate::claude_proto::{Line, is_uuid, read_bounded_line, scrub};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Dossiers de projets examinés au plus.
const MAX_PROJECT_DIRS: usize = 400;
/// Fichiers examinés au plus par dossier.
const MAX_FILES_PER_DIR: usize = 400;
/// Sessions retenues (les plus récentes).
pub const MAX_SESSIONS: usize = 40;
/// Octets lus au début d'un fichier pour trouver la première demande.
const HEAD_BYTES: u64 = 256 * 1024;
/// Lignes examinées au début d'un fichier.
const HEAD_LINES: usize = 400;
/// Octets lus à la fin d'un fichier pour trouver un titre personnalisé.
const TAIL_BYTES: u64 = 128 * 1024;
/// Ligne la plus longue prise en compte pour la liste.
const LIST_LINE_MAX: usize = 64 * 1024;
/// Fenêtre lue à la fin d'un fichier pour afficher l'historique.
pub const HISTORY_BYTES: u64 = 3 * 1024 * 1024;
/// Ligne la plus longue prise en compte pour l'historique.
const HISTORY_LINE_MAX: usize = 512 * 1024;
/// Messages d'historique conservés (les derniers).
pub const HISTORY_MESSAGES: usize = 40;
/// Longueur d'un message d'historique.
pub const HISTORY_MSG_CHARS: usize = 20_000;
const TITLE_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// UUID validé (nom du fichier).
    pub id: String,
    pub title: String,
    /// Dernier élément du dossier de travail (« ~ » pour le dossier personnel).
    pub project: String,
    /// Dossier de travail enregistré (non fiable : à valider avant usage).
    pub cwd: Option<PathBuf>,
    /// Dernière modification (secondes Unix).
    pub modified: i64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistMsg {
    pub role: Role,
    pub text: String,
}

/// `$CLAUDE_CONFIG_DIR/projects` ou `~/.claude/projects` (absolu seulement).
pub fn default_root() -> Option<PathBuf> {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".claude"))
        })?;
    Some(base.join("projects"))
}

/// Ouvre un fichier régulier (jamais un lien symbolique), en vérifiant que ce
/// qui est ouvert est bien ce qui a été examiné.
fn open_regular(path: &Path) -> io::Result<(File, u64)> {
    let before = fs::symlink_metadata(path)?;
    if !before.file_type().is_file() {
        return Err(io::Error::other("pas un fichier régulier"));
    }
    let f = open_nofollow(path)?;
    let after = f.metadata()?;
    if !after.is_file() || after.ino() != before.ino() || after.dev() != before.dev() {
        return Err(io::Error::other("fichier modifié pendant l'ouverture"));
    }
    Ok((f, after.len()))
}

/// Ouverture en lecture sans suivre de lien symbolique (`NOFOLLOW` : un lien
/// posé entre l'examen et l'ouverture est refusé) et sans bloquer (`NONBLOCK` :
/// un tube nommé posé à la place ne bloque pas ; il est rejeté ensuite, car ce
/// n'est pas un fichier régulier).
fn open_nofollow(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits();
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(i32::try_from(flags).unwrap_or(0))
        .open(path)
}

fn user_text(v: &Value) -> Option<String> {
    let c = v.pointer("/message/content")?;
    let raw = match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let mut out = String::new();
            for b in a {
                if b.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(t) = b.get("text").and_then(Value::as_str) {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(t);
                    }
                }
                if out.len() > HISTORY_MSG_CHARS * 4 {
                    break;
                }
            }
            out
        }
        _ => return None,
    };
    let t = raw.trim_start();
    // Contenu injecté par Claude Code (balises système, commandes locales…).
    if t.is_empty() || t.starts_with('<') || t.starts_with("Caveat:") {
        return None;
    }
    Some(raw)
}

fn is_user_record(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("user")
        && !v
            .get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && !v.get("isMeta").and_then(Value::as_bool).unwrap_or(false)
}

fn assistant_text(v: &Value) -> Option<String> {
    if v.get("type").and_then(Value::as_str) != Some("assistant")
        || v.get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return None;
    }
    let blocks = v.pointer("/message/content")?.as_array()?;
    let mut out = String::new();
    for b in blocks {
        if b.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(t) = b.get("text").and_then(Value::as_str) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(t);
            }
        }
        if out.len() > HISTORY_MSG_CHARS * 4 {
            break;
        }
    }
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn short_project(cwd: &Path, dir_name: &str) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if home.as_deref() == Some(cwd) {
        return "~".into();
    }
    match cwd.file_name().and_then(|n| n.to_str()) {
        Some(n) if !n.is_empty() => crate::sanitize::clean_text(n, 40),
        _ => {
            let n: String = dir_name.trim_matches('-').chars().rev().take(30).collect();
            n.chars().rev().collect()
        }
    }
}

/// Informations d'un fichier de session (début + fin du fichier seulement).
fn inspect(path: &Path, dir_name: &str) -> Option<SessionInfo> {
    let id = path.file_stem()?.to_str()?.to_ascii_lowercase();
    if !is_uuid(&id) || path.extension()?.to_str()? != "jsonl" {
        return None;
    }
    let (file, len) = open_regular(path).ok()?;
    let modified = file.metadata().ok().map(|m| m.mtime()).unwrap_or_default();
    let mut cwd: Option<PathBuf> = None;
    let mut prompt: Option<String> = None;
    {
        let mut r = BufReader::new((&file).take(HEAD_BYTES));
        for _ in 0..HEAD_LINES {
            let Ok(Some(l)) = read_bounded_line(&mut r, LIST_LINE_MAX) else {
                break;
            };
            let Line::Text(l) = l else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&l) else {
                continue;
            };
            if cwd.is_none() {
                cwd = v
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute());
            }
            if prompt.is_none() && is_user_record(&v) {
                prompt = user_text(&v);
            }
            if prompt.is_some() && cwd.is_some() {
                break;
            }
        }
    }
    // Titre personnalisé (dernier occurrence dans la fin du fichier).
    let mut custom: Option<String> = None;
    if len > 0 {
        let start = len.saturating_sub(TAIL_BYTES);
        let mut f2 = &file;
        if f2.seek(SeekFrom::Start(start)).is_ok() {
            let mut r = BufReader::new(f2.take(TAIL_BYTES));
            if start > 0 {
                // Première ligne probablement tronquée : ignorée.
                let _ = read_bounded_line(&mut r, LIST_LINE_MAX);
            }
            while let Ok(Some(l)) = read_bounded_line(&mut r, LIST_LINE_MAX) {
                let Line::Text(l) = l else { continue };
                if !l.contains("\"custom-title\"") {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(&l) {
                    if v.get("type").and_then(Value::as_str) == Some("custom-title") {
                        if let Some(t) = v.get("customTitle").and_then(Value::as_str) {
                            let t = crate::sanitize::clean_text(t, TITLE_CHARS);
                            if !t.is_empty() {
                                custom = Some(t);
                            }
                        }
                    }
                }
            }
        }
    }
    let title = custom.or_else(|| {
        prompt
            .as_deref()
            .map(|p| crate::sanitize::clean_text(p, TITLE_CHARS))
            .filter(|t| !t.is_empty())
    })?;
    let project = cwd.as_deref().map_or_else(
        || short_project(Path::new(""), dir_name),
        |c| short_project(c, dir_name),
    );
    Some(SessionInfo {
        id,
        title,
        project,
        cwd,
        modified,
        path: path.to_path_buf(),
    })
}

/// Sessions les plus récentes sous `root` (dossier des projets).
pub fn list_sessions(root: &Path, limit: usize) -> Vec<SessionInfo> {
    let limit = limit.min(MAX_SESSIONS);
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut cands: Vec<(i64, PathBuf, String)> = Vec::new();
    for dir in rd.flatten().take(MAX_PROJECT_DIRS) {
        let p = dir.path();
        // Pas de lien symbolique : un projet doit être un vrai dossier.
        let Ok(md) = fs::symlink_metadata(&p) else {
            continue;
        };
        if !md.file_type().is_dir() {
            continue;
        }
        let name = dir.file_name().to_string_lossy().into_owned();
        let Ok(files) = fs::read_dir(&p) else {
            continue;
        };
        for f in files.flatten().take(MAX_FILES_PER_DIR) {
            let fp = f.path();
            if fp.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(fm) = fs::symlink_metadata(&fp) else {
                continue;
            };
            if !fm.file_type().is_file() || fm.len() == 0 {
                continue;
            }
            cands.push((fm.mtime(), fp, name.clone()));
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    // On examine un peu plus de fichiers que demandé : certains n'ont pas de
    // demande exploitable.
    for (_, path, name) in cands.into_iter().take(limit.saturating_mul(3).max(limit)) {
        if out.len() >= limit {
            break;
        }
        if let Some(info) = inspect(&path, &name) {
            if seen.insert(info.id.clone()) {
                out.push(info);
            }
        }
    }
    out
}

/// Derniers messages (texte seul) d'une session, plus ancien d'abord.
/// Les résultats d'outils, la réflexion, les sous-agents et les balises
/// système sont écartés ; les blocs d'assistant consécutifs sont fusionnés.
pub fn load_history(path: &Path) -> Vec<HistMsg> {
    let Ok((file, len)) = open_regular(path) else {
        return Vec::new();
    };
    let start = len.saturating_sub(HISTORY_BYTES);
    let mut f = &file;
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut r = BufReader::new(f.take(HISTORY_BYTES));
    if start > 0 {
        let _ = read_bounded_line(&mut r, HISTORY_LINE_MAX);
    }
    let mut msgs: Vec<HistMsg> = Vec::new();
    let mut guard = 0usize;
    while let Ok(Some(l)) = read_bounded_line(&mut r, HISTORY_LINE_MAX) {
        guard += 1;
        if guard > 200_000 {
            break;
        }
        let Line::Text(l) = l else { continue };
        if !(l.contains("\"user\"") || l.contains("\"assistant\"")) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&l) else {
            continue;
        };
        if is_user_record(&v) {
            if let Some(t) = user_text(&v) {
                msgs.push(HistMsg {
                    role: Role::User,
                    text: scrub(&t, HISTORY_MSG_CHARS),
                });
            }
        } else if let Some(t) = assistant_text(&v) {
            let t = scrub(&t, HISTORY_MSG_CHARS);
            match msgs.last_mut() {
                Some(m) if m.role == Role::Assistant => {
                    if m.text.chars().count() < HISTORY_MSG_CHARS {
                        m.text.push_str("\n\n");
                        m.text.push_str(&t);
                        m.text = m.text.chars().take(HISTORY_MSG_CHARS).collect();
                    }
                }
                _ => msgs.push(HistMsg {
                    role: Role::Assistant,
                    text: t,
                }),
            }
        }
        if msgs.len() > HISTORY_MESSAGES * 4 {
            let drop = msgs.len() - HISTORY_MESSAGES * 2;
            msgs.drain(..drop);
        }
    }
    if msgs.len() > HISTORY_MESSAGES {
        let drop = msgs.len() - HISTORY_MESSAGES;
        msgs.drain(..drop);
    }
    msgs
}

/// Un dossier de travail enregistré dans une transcription n'est utilisé comme
/// dossier courant de `claude` que s'il existe, est un vrai dossier absolu et
/// appartient à l'utilisateur (la transcription est une donnée non fiable).
pub fn usable_cwd(p: &Path, own_uid: u32) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let md = fs::metadata(p).ok()?;
    (md.is_dir() && md.uid() == own_uid).then(|| p.to_path_buf())
}

/// « à l'instant », « il y a 5 min », « hier », « il y a 3 j »…
pub fn ago(now: i64, ts: i64) -> String {
    let d = now.saturating_sub(ts);
    if d < 0 || d < 60 {
        return "à l'instant".into();
    }
    let (m, h, j) = (d / 60, d / 3600, d / 86_400);
    match () {
        () if m < 60 => format!("il y a {m} min"),
        () if h < 24 => format!("il y a {h} h"),
        () if j == 1 => "hier".into(),
        () if j < 14 => format!("il y a {j} j"),
        () if j < 60 => format!("il y a {} sem", j / 7),
        () if j < 730 => format!("il y a {} mois", j / 30),
        () => "il y a longtemps".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const C: &str = "33333333-3333-4333-8333-333333333333";

    fn write(dir: &Path, proj: &str, id: &str, lines: &[String]) -> PathBuf {
        let d = dir.join(proj);
        fs::create_dir_all(&d).unwrap();
        let p = d.join(format!("{id}.jsonl"));
        let mut f = File::create(&p).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
        p
    }

    fn user(text: &str, cwd: &str) -> String {
        serde_json::json!({"type":"user","isSidechain":false,"cwd":cwd,
            "message":{"role":"user","content":text}})
        .to_string()
    }

    fn asst(blocks: Value) -> String {
        serde_json::json!({"type":"assistant","message":{"role":"assistant","content":blocks}})
            .to_string()
    }

    #[test]
    fn lists_recent_sessions_with_titles() {
        let t = tempfile::tempdir().unwrap();
        let p1 = write(
            t.path(),
            "-home-u-proj",
            A,
            &[
                r#"{"type":"mode","mode":"x"}"#.into(),
                user("<system-reminder>x</system-reminder>", "/home/u/proj"),
                user("Bonjour\u{202e} Claude,\nexplique-moi", "/home/u/proj"),
                asst(serde_json::json!([{"type":"text","text":"Salut"}])),
            ],
        );
        write(
            t.path(),
            "-home-u-autre",
            B,
            &[
                user("Deuxième", "/home/u/autre"),
                r#"{"type":"custom-title","customTitle":"Mon titre\u0007 perso","sessionId":"x"}"#
                    .into(),
            ],
        );
        // Ni UUID, ni .jsonl, ni demande exploitable : ignorés.
        write(t.path(), "-p", "not-a-uuid", &[user("x", "/x")]);
        write(t.path(), "-p", C, &[r#"{"type":"mode"}"#.into()]);
        fs::write(t.path().join("-p").join(format!("{A}.txt")), "x").unwrap();
        let s = list_sessions(t.path(), 10);
        assert_eq!(s.len(), 2);
        let a = s.iter().find(|x| x.id == A).unwrap();
        assert_eq!(a.title, "Bonjour Claude, explique-moi");
        assert_eq!(a.project, "proj");
        assert_eq!(a.cwd.as_deref(), Some(Path::new("/home/u/proj")));
        assert_eq!(a.path, p1);
        let b = s.iter().find(|x| x.id == B).unwrap();
        assert_eq!(b.title, "Mon titre perso");
    }

    #[test]
    fn newest_first_limit_and_dedupe() {
        let t = tempfile::tempdir().unwrap();
        let pa = write(t.path(), "-a", A, &[user("ancienne", "/a")]);
        let pb = write(t.path(), "-b", B, &[user("récente", "/b")]);
        // Même identifiant dans deux dossiers (reprise depuis un autre dossier).
        let pa2 = write(t.path(), "-c", A, &[user("copie", "/c")]);
        let set = |p: &Path, secs: u64| {
            let f = File::options().write(true).open(p).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        set(&pa, 1_000);
        set(&pb, 3_000);
        set(&pa2, 2_000);
        let s = list_sessions(t.path(), 10);
        assert_eq!(s.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), [B, A]);
        assert_eq!(s[1].title, "copie");
        assert_eq!(list_sessions(t.path(), 1).len(), 1);
        assert!(list_sessions(Path::new("/nonexistent-islet"), 10).is_empty());
    }

    #[test]
    fn open_nofollow_refuses_links_and_does_not_block_on_fifo() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("r.jsonl");
        fs::write(&real, "x\n").unwrap();
        let link = t.path().join("l.jsonl");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(open_nofollow(&real).is_ok());
        assert!(open_nofollow(&link).is_err());
        assert!(open_regular(&link).is_err());
        // Tube nommé : ouverture immédiate (non bloquante) puis rejet.
        let fifo = t.path().join("f.jsonl");
        let st = std::process::Command::new("mkfifo").arg(&fifo).status();
        if st.is_ok_and(|s| s.success()) {
            assert!(open_nofollow(&fifo).is_ok());
            assert!(open_regular(&fifo).is_err());
        }
    }

    #[test]
    fn symlinks_are_not_followed() {
        let t = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let real = write(outside.path(), "-x", A, &[user("secret", "/x")]);
        fs::create_dir_all(t.path().join("-p")).unwrap();
        std::os::unix::fs::symlink(&real, t.path().join("-p").join(format!("{A}.jsonl"))).unwrap();
        std::os::unix::fs::symlink(outside.path().join("-x"), t.path().join("-linked")).unwrap();
        assert!(list_sessions(t.path(), 10).is_empty());
        let link = t.path().join("-p").join(format!("{A}.jsonl"));
        assert!(load_history(&link).is_empty());
    }

    #[test]
    fn hostile_lines_are_survivable() {
        let t = tempfile::tempdir().unwrap();
        let p = write(
            t.path(),
            "-h",
            A,
            &[
                "{".into(),
                "x".repeat(70_000),
                "[]".into(),
                r#"{"type":"user","message":{"content":[1,2,{"type":"text"}]}}"#.into(),
                r#"{"type":"user","message":3}"#.into(),
                format!("[{}]", "[".repeat(50_000)),
                user("vraie demande", "relatif/pas/absolu"),
            ],
        );
        let s = list_sessions(t.path(), 5);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].title, "vraie demande");
        assert_eq!(s[0].cwd, None);
        let h = load_history(&p);
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn history_merges_assistant_and_drops_noise() {
        let t = tempfile::tempdir().unwrap();
        let p = write(
            t.path(),
            "-h",
            A,
            &[
                user("<command-name>/x</command-name>", "/x"),
                user("Question 1", "/x"),
                asst(serde_json::json!([{"type":"thinking","thinking":"secret"}])),
                asst(serde_json::json!([{"type":"text","text":"Réponse A"}])),
                asst(serde_json::json!([{"type":"tool_use","name":"Read","input":{}}])),
                serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","content":"zzz"}]}}).to_string(),
                asst(serde_json::json!([{"type":"text","text":"Réponse B"}])),
                serde_json::json!({"type":"user","isSidechain":true,"message":{"content":"agent"}}).to_string(),
                serde_json::json!({"type":"user","isMeta":true,"message":{"content":"meta"}}).to_string(),
                user("Question 2\u{7}", "/x"),
            ],
        );
        let h = load_history(&p);
        assert_eq!(
            h,
            vec![
                HistMsg {
                    role: Role::User,
                    text: "Question 1".into()
                },
                HistMsg {
                    role: Role::Assistant,
                    text: "Réponse A\n\nRéponse B".into()
                },
                HistMsg {
                    role: Role::User,
                    text: "Question 2".into()
                },
            ]
        );
    }

    #[test]
    fn history_keeps_only_last_messages_and_window() {
        let t = tempfile::tempdir().unwrap();
        let mut lines = Vec::new();
        for i in 0..500 {
            lines.push(user(&format!("q{i}"), "/x"));
            lines.push(asst(
                serde_json::json!([{"type":"text","text":format!("a{i}")}]),
            ));
        }
        let p = write(t.path(), "-h", A, &lines);
        let h = load_history(&p);
        assert_eq!(h.len(), HISTORY_MESSAGES);
        assert_eq!(h.last().unwrap().text, "a499");
        // Gros fichier : seule la fin est lue, la première ligne tronquée ignorée.
        let big = "z".repeat(100_000);
        let mut lines = vec![user("début", "/x")];
        for _ in 0..60 {
            lines.push(asst(serde_json::json!([{"type":"text","text":big}])));
            lines.push(user("q", "/x"));
        }
        let p = write(t.path(), "-big", B, &lines);
        assert!(fs::metadata(&p).unwrap().len() > HISTORY_BYTES);
        let h = load_history(&p);
        assert!(
            !h.is_empty()
                && h.iter()
                    .all(|m| m.text.chars().count() <= HISTORY_MSG_CHARS)
        );
    }

    #[test]
    fn usable_cwd_rules() {
        let t = tempfile::tempdir().unwrap();
        let uid = fs::metadata("/proc/self").unwrap().uid();
        assert!(usable_cwd(t.path(), uid).is_some());
        assert!(usable_cwd(t.path(), uid.wrapping_add(1)).is_none());
        assert!(usable_cwd(Path::new("relatif"), uid).is_none());
        assert!(usable_cwd(Path::new("/inexistant/zzz"), uid).is_none());
        let f = t.path().join("f");
        fs::write(&f, "x").unwrap();
        assert!(usable_cwd(&f, uid).is_none());
    }

    #[test]
    fn ago_formats() {
        assert_eq!(ago(1000, 1000), "à l'instant");
        assert_eq!(ago(1000, 2000), "à l'instant");
        assert_eq!(ago(10_000, 10_000 - 300), "il y a 5 min");
        assert_eq!(ago(100_000, 100_000 - 7200), "il y a 2 h");
        assert_eq!(ago(1_000_000, 1_000_000 - 100_000), "hier");
        assert_eq!(ago(10_000_000, 10_000_000 - 86_400 * 5), "il y a 5 j");
        assert_eq!(ago(10_000_000, 10_000_000 - 86_400 * 30), "il y a 4 sem");
        assert_eq!(
            ago(100_000_000, 100_000_000 - 86_400 * 200),
            "il y a 6 mois"
        );
        assert_eq!(ago(i64::MAX, i64::MIN), "il y a longtemps");
        assert_eq!(ago(i64::MIN, i64::MAX), "à l'instant");
    }
}
