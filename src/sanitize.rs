//! Sanitisation de toutes les données non fiables (D-Bus, réseau, fichiers).
//!
//! Les titres, artistes, notifications et URLs de pochette viennent d'autres
//! processus : ils sont considérés comme hostiles.

use std::net::Ipv4Addr;
use std::path::PathBuf;

/// Longueur maximale (en caractères) d'un titre ou d'un artiste.
pub const MAX_TITLE_CHARS: usize = 120;
/// Longueur maximale d'un corps de notification.
pub const MAX_BODY_CHARS: usize = 300;
/// Longueur maximale d'une URL de pochette.
pub const MAX_URL_BYTES: usize = 2048;
/// Taille maximale d'une pochette (octets).
pub const MAX_ART_BYTES: usize = 4 * 1024 * 1024;
/// Dimension maximale d'une pochette (pixels, par côté).
pub const MAX_ART_DIM: u32 = 4096;

/// Caractères invisibles ou de contrôle bidirectionnel à supprimer.
fn is_forbidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
}

/// Nettoie un texte : retours à la ligne et tabulations deviennent des
/// espaces, contrôles et caractères bidi supprimés, tronqué à `max` caractères.
pub fn clean_text(input: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut last_space = true;
    for c in input.chars() {
        let c = if matches!(c, '\n' | '\r' | '\t') {
            ' '
        } else {
            c
        };
        if is_forbidden(c) {
            continue;
        }
        if c == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        if count >= max {
            out.push('…');
            return out.trim_end().to_string();
        }
        out.push(c);
        count += 1;
    }
    out.trim_end().to_string()
}

/// Échappe un texte pour un usage dans du balisage Pango.
pub fn escape_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Source de pochette acceptée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtSource {
    File(PathBuf),
    Https(String),
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Décodage pourcentage strict (None si séquence invalide, NUL ou non UTF-8).
pub fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hi = hex(*bytes.get(i + 1)?)?;
            let lo = hex(*bytes.get(i + 2)?)?;
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    if out.contains(&0) {
        return None;
    }
    String::from_utf8(out).ok()
}

fn ipv4_is_public(ip: Ipv4Addr) -> bool {
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.octets()[0] == 0
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])))
}

fn host_is_acceptable(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".lan")
        || lower.starts_with('.')
        || lower.contains("..")
    {
        return false;
    }
    // Littéral IPv4 (ou forme numérique ambiguë) : doit être public.
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return match host.parse::<Ipv4Addr>() {
            Ok(ip) => ipv4_is_public(ip),
            Err(_) => false,
        };
    }
    // Les littéraux IPv6 contiennent ':' ou '[' et sont déjà refusés ci-dessus.
    host.contains('.')
}

/// Valide une URL de pochette fournie par un lecteur MPRIS.
///
/// Acceptés : `file:///chemin/absolu` et `https://hôte-public[:443]/...`.
pub fn parse_art_url(url: &str) -> Option<ArtSource> {
    if url.len() > MAX_URL_BYTES
        || url.is_empty()
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    if let Some(rest) = url.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if !rest.starts_with('/') || rest.contains(['?', '#']) {
            return None;
        }
        let path = percent_decode(rest)?;
        let pb = PathBuf::from(&path);
        if !pb.is_absolute()
            || pb
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        return Some(ArtSource::File(pb));
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = rest.get(..end)?;
        if authority.contains('@') {
            return None;
        }
        let host = match authority.rsplit_once(':') {
            Some((h, "443")) => h,
            Some(_) => return None,
            None => authority,
        };
        if !host_is_acceptable(host) {
            return None;
        }
        return Some(ArtSource::Https(url.to_string()));
    }
    None
}

/// Inspecte l'en-tête d'une image PNG ou JPEG et renvoie ses dimensions.
/// Tout autre format (ou en-tête invalide) est refusé.
pub fn sniff_image(bytes: &[u8]) -> Option<(u32, u32)> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.starts_with(PNG) {
        let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
        return Some((w, h));
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2usize;
        loop {
            if *bytes.get(i)? != 0xFF {
                return None;
            }
            let marker = *bytes.get(i + 1)?;
            if marker == 0xFF {
                i += 1;
                continue;
            }
            let len = usize::from(u16::from_be_bytes(
                bytes.get(i + 2..i + 4)?.try_into().ok()?,
            ));
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                let h = u32::from(u16::from_be_bytes(
                    bytes.get(i + 5..i + 7)?.try_into().ok()?,
                ));
                let w = u32::from(u16::from_be_bytes(
                    bytes.get(i + 7..i + 9)?.try_into().ok()?,
                ));
                return Some((w, h));
            }
            if len < 2 {
                return None;
            }
            i = i.checked_add(2)?.checked_add(len)?;
        }
    }
    None
}

/// Vrai si l'image est d'un type et d'une taille acceptables.
pub fn image_is_acceptable(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_ART_BYTES
        && matches!(sniff_image(bytes),
            Some((w, h)) if w > 0 && h > 0 && w <= MAX_ART_DIM && h <= MAX_ART_DIM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_removes_controls_and_bidi() {
        assert_eq!(clean_text("a\u{202E}b\u{0}c\nd\te", 50), "abc d e");
        assert_eq!(clean_text("  x   y  ", 50), "x y");
    }

    #[test]
    fn clean_truncates_on_chars() {
        let s = "é".repeat(500);
        let c = clean_text(&s, 10);
        assert_eq!(c.chars().count(), 11);
        assert!(c.ends_with('…'));
        assert_eq!(clean_text("abc", 3), "abc");
    }

    #[test]
    fn markup_escaped() {
        assert_eq!(
            escape_markup("<b>&\"'x</b>"),
            "&lt;b&gt;&amp;&quot;&#39;x&lt;/b&gt;"
        );
    }

    #[test]
    fn file_urls() {
        assert_eq!(
            parse_art_url("file:///tmp/a%20b.png"),
            Some(ArtSource::File("/tmp/a b.png".into()))
        );
        assert!(parse_art_url("file://host/etc/passwd").is_none());
        assert!(parse_art_url("file:///tmp/../etc/passwd").is_none());
        assert!(parse_art_url("file:///tmp/%2e%2e/x").is_none());
        assert!(parse_art_url("file:///tmp/a%00b").is_none());
        assert!(parse_art_url("file:///tmp/a%zz").is_none());
        assert!(parse_art_url("file://relative").is_none());
    }

    #[test]
    fn https_urls() {
        assert!(parse_art_url("https://i.scdn.co/image/abc").is_some());
        assert!(parse_art_url("https://example.com:443/a.jpg").is_some());
        for bad in [
            "http://example.com/a.png",
            "ftp://example.com/a.png",
            "javascript:alert(1)",
            "data:image/png;base64,AAAA",
            "https://localhost/a.png",
            "https://foo.local/a.png",
            "https://127.0.0.1/a.png",
            "https://10.0.0.1/a.png",
            "https://192.168.1.2/a.png",
            "https://169.254.169.254/latest",
            "https://100.64.0.1/",
            "https://0.0.0.0/",
            "https://2130706433/",
            "https://[::1]/a.png",
            "https://user:pw@example.com/",
            "https://example.com:8443/a.png",
            "https://exa mple.com/",
            "https://example/",
            "https://bücher.de/a.png",
            "",
        ] {
            assert!(parse_art_url(bad).is_none(), "{bad}");
        }
        assert!(parse_art_url(&format!("https://a.com/{}", "x".repeat(3000))).is_none());
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        v.extend(w.to_be_bytes());
        v.extend(h.to_be_bytes());
        v
    }

    #[test]
    fn sniff_png_jpeg() {
        assert_eq!(sniff_image(&png(300, 200)), Some((300, 200)));
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00,
            0x64, 0x00, 0xC8, 0x03,
        ];
        assert_eq!(sniff_image(&jpeg), Some((200, 100)));
        assert_eq!(sniff_image(b"GIF89a"), None);
        assert_eq!(sniff_image(&[]), None);
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF]), None);
    }

    #[test]
    fn image_limits() {
        assert!(image_is_acceptable(&png(100, 100)));
        assert!(!image_is_acceptable(&png(100_000, 100)));
        assert!(!image_is_acceptable(&png(0, 10)));
        let mut big = png(10, 10);
        big.resize(MAX_ART_BYTES + 1, 0);
        assert!(!image_is_acceptable(&big));
    }
}
