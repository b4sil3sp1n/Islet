//! Protocole `claude -p --output-format stream-json` : analyse d'**une ligne**
//! de sortie en événement typé. Module pur et testé : la sortie du programme
//! `claude` est une donnée non fiable (JSON tronqué, géant, profondément
//! imbriqué, types inattendus, caractères de contrôle…). Rien n'est exécuté,
//! rien n'est interprété comme balisage ; seuls quelques champs connus sont
//! lus, assainis et bornés.

use serde_json::Value;

/// Une ligne plus longue est abandonnée sans être analysée (voir
/// [`read_bounded_line`]).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Texte d'un seul événement (extrait) au plus.
pub const MAX_CHUNK_CHARS: usize = 64 * 1024;
/// Longueur d'un nom d'outil / d'un message d'erreur affichés.
const MAX_NAME_CHARS: usize = 40;
const MAX_ERR_CHARS: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// Début de session : identifiant (UUID valide) de la conversation.
    Init { session_id: Option<String> },
    /// Morceau de texte de la réponse (flux partiel).
    TextDelta(String),
    /// Claude commence à utiliser un outil (nom assaini).
    ToolStart(String),
    /// Message d'assistant complet : n'est utilisé que si aucun flux partiel
    /// n'a été reçu pour ce message (`msg_id`).
    AssistantText {
        msg_id: Option<String>,
        text: String,
    },
    /// Fin de la requête.
    Result {
        is_error: bool,
        text: String,
        session_id: Option<String>,
        /// Nombre d'actions refusées par le mode de permission.
        denials: usize,
    },
    /// Tout le reste (ignoré).
    Other,
}

/// UUID textuel canonique (8-4-4-4-12 hexadécimaux), minuscules ou majuscules.
pub fn is_uuid(s: &str) -> bool {
    if s.len() != 36 {
        return false;
    }
    s.bytes().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

/// Retire contrôles et caractères bidi/invisibles, garde `\n` et `\t`, borne
/// à `max` caractères. Ne supprime pas les blancs de bord (morceaux de flux).
pub fn scrub(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !crate::sanitize::is_forbidden(*c))
        .take(max)
        .collect()
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    cur.as_str()
}

fn session_of(v: &Value) -> Option<String> {
    str_at(v, &["session_id"])
        .filter(|s| is_uuid(s))
        .map(str::to_ascii_lowercase)
}

/// Analyse une ligne. Ne panique jamais, quelle que soit l'entrée.
pub fn parse_line(line: &str) -> StreamEvent {
    if line.len() > MAX_LINE_BYTES {
        return StreamEvent::Other;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return StreamEvent::Other;
    };
    match str_at(&v, &["type"]) {
        Some("system") => {
            if str_at(&v, &["subtype"]) == Some("init") {
                StreamEvent::Init {
                    session_id: session_of(&v),
                }
            } else {
                StreamEvent::Other
            }
        }
        Some("stream_event") => parse_stream_event(&v),
        Some("assistant") => {
            // Les messages de sous-agents ne sont pas affichés.
            if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
                return StreamEvent::Other;
            }
            let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else {
                return StreamEvent::Other;
            };
            let mut text = String::new();
            for b in blocks {
                if str_at(b, &["type"]) == Some("text") {
                    if let Some(t) = str_at(b, &["text"]) {
                        text.push_str(&scrub(t, MAX_CHUNK_CHARS));
                    }
                }
                if text.chars().count() >= MAX_CHUNK_CHARS {
                    break;
                }
            }
            if text.is_empty() {
                return StreamEvent::Other;
            }
            StreamEvent::AssistantText {
                msg_id: str_at(&v, &["message", "id"]).map(|s| scrub(s, 80)),
                text,
            }
        }
        Some("result") => {
            let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                || str_at(&v, &["subtype"]).is_some_and(|s| s != "success");
            let text = str_at(&v, &["result"]).unwrap_or("");
            let denials = v
                .get("permission_denials")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            StreamEvent::Result {
                is_error,
                text: scrub(
                    text,
                    if is_error {
                        MAX_ERR_CHARS
                    } else {
                        MAX_CHUNK_CHARS
                    },
                ),
                session_id: session_of(&v),
                denials,
            }
        }
        _ => StreamEvent::Other,
    }
}

fn parse_stream_event(v: &Value) -> StreamEvent {
    // Les flux de sous-agents ne sont pas affichés.
    if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
        return StreamEvent::Other;
    }
    let Some(ev) = v.get("event") else {
        return StreamEvent::Other;
    };
    match str_at(ev, &["type"]) {
        Some("content_block_delta") => {
            if str_at(ev, &["delta", "type"]) == Some("text_delta") {
                if let Some(t) = str_at(ev, &["delta", "text"]) {
                    let t = scrub(t, MAX_CHUNK_CHARS);
                    if !t.is_empty() {
                        return StreamEvent::TextDelta(t);
                    }
                }
            }
            StreamEvent::Other
        }
        Some("content_block_start") => {
            if str_at(ev, &["content_block", "type"]) == Some("tool_use") {
                let name = str_at(ev, &["content_block", "name"]).unwrap_or("outil");
                let name: String = name
                    .chars()
                    .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.' | ' '))
                    .take(MAX_NAME_CHARS)
                    .collect();
                return StreamEvent::ToolStart(if name.is_empty() {
                    "outil".into()
                } else {
                    name
                });
            }
            StreamEvent::Other
        }
        _ => StreamEvent::Other,
    }
}

/// Lit une ligne d'au plus `max` octets. Retourne `Ok(None)` en fin de flux.
/// Une ligne plus longue est **consommée sans être mémorisée** et signalée
/// par `Some(Line::TooLong)` : la mémoire reste bornée quoi que produise le
/// processus.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Text(String),
    TooLong,
}

pub fn read_bounded_line<R: std::io::BufRead>(
    r: &mut R,
    max: usize,
) -> std::io::Result<Option<Line>> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    let mut got_any = false;
    loop {
        let (consumed, done) = {
            let chunk = match r.fill_buf() {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if chunk.is_empty() {
                break;
            }
            got_any = true;
            match chunk.iter().position(|b| *b == b'\n') {
                Some(pos) => {
                    if !too_long {
                        if buf.len() + pos > max {
                            too_long = true;
                            buf.clear();
                        } else {
                            buf.extend_from_slice(chunk.get(..pos).unwrap_or(&[]));
                        }
                    }
                    (pos + 1, true)
                }
                None => {
                    if !too_long {
                        if buf.len() + chunk.len() > max {
                            too_long = true;
                            buf.clear();
                        } else {
                            buf.extend_from_slice(chunk);
                        }
                    }
                    (chunk.len(), false)
                }
            }
        };
        r.consume(consumed);
        if done {
            break;
        }
    }
    if !got_any {
        return Ok(None);
    }
    if too_long {
        return Ok(Some(Line::TooLong));
    }
    Ok(Some(Line::Text(String::from_utf8_lossy(&buf).into_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const SID: &str = "9070fb74-0ab5-49ee-bec4-f14900b5ba64";

    #[test]
    fn uuid_validation() {
        assert!(is_uuid(SID));
        assert!(is_uuid(&SID.to_ascii_uppercase()));
        assert!(!is_uuid(""));
        assert!(!is_uuid("9070fb74-0ab5-49ee-bec4-f14900b5ba6"));
        assert!(!is_uuid("9070fb74-0ab5-49ee-bec4-f14900b5ba64x"));
        assert!(!is_uuid("9070fb74_0ab5_49ee_bec4_f14900b5ba64"));
        assert!(!is_uuid("9070fb74-0ab5-49ee-bec4-f14900b5ba6g"));
        assert!(!is_uuid("--help-0ab5-49ee-bec4-f14900b5ba64"));
        assert!(!is_uuid("../../../etc/passwd-0000000000000000"));
    }

    #[test]
    fn init_event() {
        let l = format!(r#"{{"type":"system","subtype":"init","session_id":"{SID}","tools":[]}}"#);
        assert_eq!(
            parse_line(&l),
            StreamEvent::Init {
                session_id: Some(SID.into())
            }
        );
        let bad = r#"{"type":"system","subtype":"init","session_id":"../x"}"#;
        assert_eq!(parse_line(bad), StreamEvent::Init { session_id: None });
        assert_eq!(
            parse_line(r#"{"type":"system","subtype":"status"}"#),
            StreamEvent::Other
        );
    }

    #[test]
    fn text_delta_and_tool() {
        let d = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Bon\u0007jour\u202e **x**"}}}"#;
        assert_eq!(
            parse_line(d),
            StreamEvent::TextDelta("Bonjour **x**".into())
        );
        let thinking = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"secret"}}}"#;
        assert_eq!(parse_line(thinking), StreamEvent::Other);
        let t = r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"Read<b>\n"}}}"#;
        assert_eq!(parse_line(t), StreamEvent::ToolStart("Readb".into()));
        let t = r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"<>"}}}"#;
        assert_eq!(parse_line(t), StreamEvent::ToolStart("outil".into()));
    }

    #[test]
    fn subagent_streams_are_ignored() {
        let d = r#"{"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}}"#;
        assert_eq!(parse_line(d), StreamEvent::Other);
        let a = r#"{"type":"assistant","parent_tool_use_id":"toolu_1","message":{"content":[{"type":"text","text":"x"}]}}"#;
        assert_eq!(parse_line(a), StreamEvent::Other);
    }

    #[test]
    fn assistant_message_text_only() {
        let a = r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"a"},{"type":"tool_use","name":"Read","input":{}},{"type":"text","text":"b"}]}}"#;
        assert_eq!(
            parse_line(a),
            StreamEvent::AssistantText {
                msg_id: Some("msg_1".into()),
                text: "ab".into()
            }
        );
        let none = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"x"}]}}"#;
        assert_eq!(parse_line(none), StreamEvent::Other);
    }

    #[test]
    fn result_events() {
        let r = format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"{SID}","permission_denials":[{{"tool_name":"Bash"}},1]}}"#
        );
        assert_eq!(
            parse_line(&r),
            StreamEvent::Result {
                is_error: false,
                text: "ok".into(),
                session_id: Some(SID.into()),
                denials: 2
            }
        );
        let e = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Not logged in"}"#;
        assert_eq!(
            parse_line(e),
            StreamEvent::Result {
                is_error: true,
                text: "Not logged in".into(),
                session_id: None,
                denials: 0
            }
        );
        // Sous-type d'erreur sans drapeau : erreur quand même.
        let e = r#"{"type":"result","subtype":"error_max_turns","result":"x"}"#;
        assert!(matches!(
            parse_line(e),
            StreamEvent::Result { is_error: true, .. }
        ));
    }

    #[test]
    fn error_text_is_bounded() {
        let big = "é".repeat(100_000);
        let l = format!(r#"{{"type":"result","is_error":true,"result":"{big}"}}"#);
        match parse_line(&l) {
            StreamEvent::Result { text, .. } => assert_eq!(text.chars().count(), MAX_ERR_CHARS),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn garbage_never_panics() {
        for l in [
            "",
            "{",
            "null",
            "[]",
            "42",
            "\"x\"",
            "{\"type\":5}",
            "{\"type\":\"result\",\"permission_denials\":\"x\"}",
            "{\"type\":\"assistant\",\"message\":{\"content\":3}}",
            "{\"type\":\"stream_event\",\"event\":[]}",
            "\u{0}\u{1}\u{ffff}",
            "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":7}}}",
        ] {
            let _ = parse_line(l);
        }
        // Imbrication profonde : serde_json refuse au-delà de 128 niveaux.
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert_eq!(parse_line(&deep), StreamEvent::Other);
        let deep = format!(
            r#"{{"type":"result","x":{}{}}}"#,
            "[".repeat(5000),
            "]".repeat(5000)
        );
        assert_eq!(parse_line(&deep), StreamEvent::Other);
    }

    #[test]
    fn oversized_line_is_ignored() {
        let l = format!(
            r#"{{"type":"result","result":"{}"}}"#,
            "a".repeat(MAX_LINE_BYTES)
        );
        assert_eq!(parse_line(&l), StreamEvent::Other);
    }

    #[test]
    fn bounded_reader_splits_and_skips() {
        let mut data = Vec::new();
        data.extend_from_slice(b"one\n");
        data.extend_from_slice(&vec![b'x'; 5000]);
        data.extend_from_slice(b"\ntwo\n\nlast");
        let mut r = Cursor::new(data);
        assert_eq!(
            read_bounded_line(&mut r, 100).unwrap(),
            Some(Line::Text("one".into()))
        );
        assert_eq!(read_bounded_line(&mut r, 100).unwrap(), Some(Line::TooLong));
        assert_eq!(
            read_bounded_line(&mut r, 100).unwrap(),
            Some(Line::Text("two".into()))
        );
        assert_eq!(
            read_bounded_line(&mut r, 100).unwrap(),
            Some(Line::Text(String::new()))
        );
        assert_eq!(
            read_bounded_line(&mut r, 100).unwrap(),
            Some(Line::Text("last".into()))
        );
        assert_eq!(read_bounded_line(&mut r, 100).unwrap(), None);
    }

    #[test]
    fn bounded_reader_small_buffers_and_invalid_utf8() {
        let data: Vec<u8> = b"ab\xff\xfecd\n".to_vec();
        let mut r = std::io::BufReader::with_capacity(2, Cursor::new(data));
        match read_bounded_line(&mut r, 100).unwrap() {
            Some(Line::Text(t)) => assert!(t.starts_with("ab") && t.ends_with("cd")),
            o => panic!("{o:?}"),
        }
        let mut r = std::io::BufReader::with_capacity(3, Cursor::new(b"0123456789\nok\n".to_vec()));
        assert_eq!(read_bounded_line(&mut r, 5).unwrap(), Some(Line::TooLong));
        assert_eq!(
            read_bounded_line(&mut r, 5).unwrap(),
            Some(Line::Text("ok".into()))
        );
    }

    #[test]
    fn real_world_sample_lines() {
        // Forme observée avec Claude Code 2.1 (`--include-partial-messages`).
        let lines = [
            format!(r#"{{"type":"system","subtype":"init","cwd":"/x","session_id":"{SID}","tools":["Read"]}}"#),
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m"}},"session_id":"s"}"#.into(),
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}}"#.into(),
            r#"{"type":"rate_limit_event","rate_limit_info":{}}"#.into(),
        ];
        let ev: Vec<_> = lines.iter().map(|l| parse_line(l)).collect();
        assert!(matches!(ev[0], StreamEvent::Init { .. }));
        assert_eq!(ev[1], StreamEvent::Other);
        assert_eq!(ev[2], StreamEvent::TextDelta("ok".into()));
        assert_eq!(ev[3], StreamEvent::Other);
    }

    #[test]
    fn deep_and_wide_json_is_survived() {
        // Imbrication profonde (limite de récursion de serde_json), tableau
        // énorme, clé "type" dupliquée : jamais de panique ni de dépassement de pile.
        let deep = format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":{}1{}}}}}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        assert_eq!(parse_line(&deep), StreamEvent::Other);
        let deep_obj = format!("{}1{}", "{\"a\":".repeat(50_000), "}".repeat(50_000));
        assert_eq!(parse_line(&deep_obj), StreamEvent::Other);
        let wide = format!("{{\"type\":\"x\",\"a\":[{}0]}}", "0,".repeat(400_000));
        assert_eq!(parse_line(&wide), StreamEvent::Other);
        let dup = r#"{"type":"result","type":"system","result":"x"}"#;
        let _ = parse_line(dup);
    }
}
