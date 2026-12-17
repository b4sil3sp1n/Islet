//! Markdown « léger » pour les bulles de discussion : titres, listes, citations,
//! blocs de code, gras / italique / code en ligne. Module pur : il produit un
//! arbre de blocs et de segments de **texte brut** ; l'échappement du balisage
//! (Pango) est fait à l'affichage, jamais ici. Pas de HTML, pas d'image, pas de
//! lien cliquable (le lien est rendu « texte (adresse) »). Entrée hostile
//! bornée : taille d'entrée, nombre de blocs et portée de recherche des
//! délimiteurs plafonnés (temps linéaire en pratique).

/// Entrée analysée au plus (le surplus est ignoré).
pub const MAX_INPUT_BYTES: usize = 128 * 1024;
/// Blocs produits au plus.
pub const MAX_BLOCKS: usize = 600;
/// Distance maximale entre un délimiteur ouvrant et son fermant.
const MAX_SPAN_LOOKAHEAD: usize = 200;
/// Au-delà, une ligne n'est pas analysée (texte brut).
const MAX_LINE_CHARS: usize = 4000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Para(Vec<Span>),
    Heading(u8, Vec<Span>),
    Bullet(Vec<Span>),
    Numbered(u32, Vec<Span>),
    Quote(Vec<Span>),
    Code { lang: String, text: String },
}

fn char_boundary_cap(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or("")
}

/// Cherche `pat` (suite de caractères) dans `cs` à partir de `from`, dans la
/// limite de portée.
fn find_close(cs: &[char], from: usize, pat: &[char]) -> Option<usize> {
    let end = cs.len().min(from.saturating_add(MAX_SPAN_LOOKAHEAD));
    let mut i = from;
    while i < end {
        if cs.get(i..i + pat.len()).is_some_and(|w| w == pat) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn collect(cs: &[char], a: usize, b: usize) -> String {
    cs.get(a..b).map(|x| x.iter().collect()).unwrap_or_default()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// `**`code`**` : un gras ou italique qui n'est qu'un code en ligne reste du code.
fn lone_code(s: &str) -> Option<String> {
    let inner = s.strip_prefix('`')?.strip_suffix('`')?;
    (!inner.is_empty() && !inner.contains('`')).then(|| inner.to_string())
}

/// Segments en ligne d'une ligne de texte.
pub fn parse_inline(line: &str) -> Vec<Span> {
    let cs: Vec<char> = line.chars().collect();
    if cs.len() > MAX_LINE_CHARS {
        return vec![Span::Text(line.to_string())];
    }
    let mut out: Vec<Span> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Span>| {
        if !buf.is_empty() {
            out.push(Span::Text(std::mem::take(buf)));
        }
    };
    let mut i = 0;
    while let Some(&c) = cs.get(i) {
        let next = cs.get(i + 1).copied();
        let prev = i.checked_sub(1).and_then(|p| cs.get(p)).copied();
        // Code en ligne.
        if c == '`' {
            if let Some(j) = find_close(&cs, i + 1, &['`']) {
                if j > i + 1 {
                    flush(&mut buf, &mut out);
                    out.push(Span::Code(collect(&cs, i + 1, j)));
                    i = j + 1;
                    continue;
                }
            }
        }
        // Gras.
        if (c == '*' || c == '_') && next == Some(c) {
            let content_start = i + 2;
            let opens = cs.get(content_start).is_some_and(|x| !x.is_whitespace());
            let boundary_ok = c == '*' || !prev.is_some_and(is_word);
            if opens && boundary_ok {
                if let Some(j) = find_close(&cs, content_start, &[c, c]) {
                    if j > content_start && cs.get(j - 1).is_some_and(|x| !x.is_whitespace()) {
                        flush(&mut buf, &mut out);
                        let inner = collect(&cs, content_start, j);
                        match lone_code(&inner) {
                            Some(c) => out.push(Span::Code(c)),
                            None => out.push(Span::Bold(inner)),
                        }
                        i = j + 2;
                        continue;
                    }
                }
            }
        }
        // Italique.
        if c == '*' || c == '_' {
            let opens = next.is_some_and(|x| !x.is_whitespace() && x != c);
            let boundary_ok = c == '*' || !prev.is_some_and(is_word);
            if opens && boundary_ok {
                if let Some(j) = find_close(&cs, i + 1, &[c]) {
                    let closes = j > i + 1 && cs.get(j - 1).is_some_and(|x| !x.is_whitespace());
                    let after_ok = c == '*' || !cs.get(j + 1).copied().is_some_and(is_word);
                    if closes && after_ok {
                        flush(&mut buf, &mut out);
                        let inner = collect(&cs, i + 1, j);
                        match lone_code(&inner) {
                            Some(c) => out.push(Span::Code(c)),
                            None => out.push(Span::Italic(inner)),
                        }
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        // Lien [texte](adresse) : rendu « texte (adresse) », non cliquable.
        if c == '[' {
            if let Some(j) = find_close(&cs, i + 1, &[']']) {
                if cs.get(j + 1) == Some(&'(') {
                    if let Some(k) = find_close(&cs, j + 2, &[')']) {
                        let text: String = collect(&cs, i + 1, j);
                        let url: String = collect(&cs, j + 2, k);
                        if !text.is_empty() && !url.contains(char::is_whitespace) {
                            if text == url {
                                buf.push_str(&text);
                            } else {
                                buf.push_str(&format!("{text} ({url})"));
                            }
                            i = k + 1;
                            continue;
                        }
                    }
                }
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}

fn fence_of(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start();
    // Retrait de plus de 3 espaces : pas une clôture.
    if line.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let rest = t.get(n..)?;
    // Une clôture à backticks ne contient pas de backtick dans son info.
    if c == '`' && rest.contains('`') {
        return None;
    }
    Some((c, n, rest.trim()))
}

fn heading_of(line: &str) -> Option<(u8, &str)> {
    let t = line.trim_start();
    let n = t.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&n) {
        return None;
    }
    let rest = t.get(n..)?;
    if !rest.starts_with(' ') && !rest.is_empty() {
        return None;
    }
    u8::try_from(n).ok().map(|n| (n, rest.trim()))
}

fn list_item_of(line: &str) -> Option<Block> {
    let t = line.trim_start();
    for p in ["- ", "* ", "+ "] {
        if let Some(r) = t.strip_prefix(p) {
            return Some(Block::Bullet(parse_inline(r.trim())));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = t.get(digits..)?;
        let r = rest
            .strip_prefix(". ")
            .or_else(|| rest.strip_prefix(") "))?;
        let n = t.get(..digits)?.parse::<u32>().ok()?;
        return Some(Block::Numbered(n, parse_inline(r.trim())));
    }
    None
}

fn join_lines(lines: &[&str]) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        if k > 0 {
            out.push(Span::Text("\n".into()));
        }
        out.extend(parse_inline(l.trim()));
    }
    out
}

/// Analyse un texte entier en blocs.
pub fn parse(input: &str) -> Vec<Block> {
    let input = char_boundary_cap(input, MAX_INPUT_BYTES);
    let mut blocks: Vec<Block> = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut code: Option<(char, usize, String, String)> = None;
    let flush_para = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Para(join_lines(para)));
            para.clear();
        }
    };
    for line in input.lines() {
        if blocks.len() >= MAX_BLOCKS {
            break;
        }
        if let Some((fc, fnum, lang, text)) = code.as_mut() {
            let closes = fence_of(line)
                .is_some_and(|(c, n, rest)| c == *fc && n >= *fnum && rest.is_empty());
            if closes {
                blocks.push(Block::Code {
                    lang: std::mem::take(lang),
                    text: std::mem::take(text),
                });
                code = None;
            } else {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(line);
            }
            continue;
        }
        if let Some((c, n, info)) = fence_of(line) {
            flush_para(&mut para, &mut blocks);
            let lang: String = info
                .split_whitespace()
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '+' | '-' | '_' | '#' | '.'))
                .take(20)
                .collect();
            code = Some((c, n, lang, String::new()));
            continue;
        }
        if line.trim().is_empty() {
            flush_para(&mut para, &mut blocks);
            continue;
        }
        if let Some((n, t)) = heading_of(line) {
            flush_para(&mut para, &mut blocks);
            blocks.push(Block::Heading(n, parse_inline(t)));
            continue;
        }
        if let Some(b) = list_item_of(line) {
            flush_para(&mut para, &mut blocks);
            blocks.push(b);
            continue;
        }
        if let Some(q) = line.trim_start().strip_prefix('>') {
            flush_para(&mut para, &mut blocks);
            blocks.push(Block::Quote(parse_inline(q.trim())));
            continue;
        }
        para.push(line);
    }
    if let Some((_, _, lang, text)) = code {
        // Bloc non refermé (réponse interrompue) : affiché tel quel.
        blocks.push(Block::Code { lang, text });
    }
    flush_para(&mut para, &mut blocks);
    blocks.truncate(MAX_BLOCKS);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Span {
        Span::Text(s.into())
    }

    #[test]
    fn inline_basics() {
        assert_eq!(
            parse_inline("a **b** c *d* `e`"),
            vec![
                t("a "),
                Span::Bold("b".into()),
                t(" c "),
                Span::Italic("d".into()),
                t(" "),
                Span::Code("e".into())
            ]
        );
    }

    #[test]
    fn bold_code_is_code() {
        assert_eq!(parse_inline("**`ls`**"), vec![Span::Code("ls".into())]);
        assert_eq!(
            parse_inline("**`a` et `b`**"),
            vec![Span::Bold("`a` et `b`".into())]
        );
    }

    #[test]
    fn unclosed_markers_are_literal() {
        assert_eq!(
            parse_inline("2 * 3 = 6 et **x"),
            vec![t("2 * 3 = 6 et **x")]
        );
        assert_eq!(parse_inline("`abc"), vec![t("`abc")]);
        assert_eq!(parse_inline("snake_case_name"), vec![t("snake_case_name")]);
    }

    #[test]
    fn markup_is_not_interpreted() {
        // Le balisage Pango / HTML reste du texte brut (échappé à l'affichage).
        let s = parse_inline("<b>x</b> &amp; <span foreground=\"red\">y</span>");
        assert_eq!(s.len(), 1);
        assert!(matches!(&s[0], Span::Text(x) if x.contains("<b>")));
    }

    #[test]
    fn link_is_text_with_address() {
        assert_eq!(
            parse_inline("[doc](https://a.b/c)"),
            vec![t("doc (https://a.b/c)")]
        );
        assert_eq!(parse_inline("[https://x](https://x)"), vec![t("https://x")]);
        assert_eq!(parse_inline("[a](b c)"), vec![t("[a](b c)")]);
    }

    #[test]
    fn blocks() {
        let md = "# Titre\n\ntexte **gras**\nsuite\n\n- un\n- deux\n1. a\n2) b\n> cité\n\n```rust\nlet x = 1;\n\nfn y() {}\n```\nfin";
        let b = parse(md);
        assert!(matches!(&b[0], Block::Heading(1, _)));
        assert!(matches!(&b[1], Block::Para(s) if s.contains(&t("\n"))));
        assert!(matches!(&b[2], Block::Bullet(_)));
        assert!(matches!(&b[3], Block::Bullet(_)));
        assert!(matches!(&b[4], Block::Numbered(1, _)));
        assert!(matches!(&b[5], Block::Numbered(2, _)));
        assert!(matches!(&b[6], Block::Quote(_)));
        assert_eq!(
            b[7],
            Block::Code {
                lang: "rust".into(),
                text: "let x = 1;\n\nfn y() {}".into()
            }
        );
        assert!(matches!(&b[8], Block::Para(_)));
    }

    #[test]
    fn unterminated_fence_is_code() {
        let b = parse("```\nabc\ndef");
        assert_eq!(
            b,
            vec![Block::Code {
                lang: String::new(),
                text: "abc\ndef".into()
            }]
        );
    }

    #[test]
    fn longer_fence_needs_matching_close() {
        let b = parse("````\n```\nx\n```\n````");
        assert_eq!(
            b,
            vec![Block::Code {
                lang: String::new(),
                text: "```\nx\n```".into()
            }]
        );
    }

    #[test]
    fn hostile_lang_is_filtered() {
        let b = parse("```<b>rust&;\"x\nz\n```");
        assert!(
            matches!(&b[0], Block::Code { lang, .. } if !lang.contains('<') && !lang.contains('&'))
        );
    }

    #[test]
    fn hash_without_space_is_not_heading() {
        assert!(matches!(&parse("#hashtag")[0], Block::Para(_)));
        assert!(matches!(&parse("####### x")[0], Block::Para(_)));
    }

    #[test]
    fn blocks_are_capped() {
        let md = "- x\n".repeat(50_000);
        assert!(parse(&md).len() <= MAX_BLOCKS);
    }

    #[test]
    fn input_is_capped_and_utf8_safe() {
        let md = "é".repeat(MAX_INPUT_BYTES);
        let b = parse(&md);
        assert_eq!(b.len(), 1);
        let md2 = format!("{}\u{202e}x", "a".repeat(MAX_INPUT_BYTES - 1));
        let _ = parse(&md2);
    }

    #[test]
    fn pathological_inline_is_fast() {
        let start = std::time::Instant::now();
        let md = "*a ".repeat(40_000) + &"**_`[".repeat(20_000);
        let _ = parse(&md);
        let md = "[".repeat(100_000) + &"\n".repeat(10);
        let _ = parse(&md);
        assert!(start.elapsed().as_secs() < 5, "trop lent");
    }

    #[test]
    fn very_long_line_is_plain() {
        let s = "*".repeat(MAX_LINE_CHARS + 1);
        assert_eq!(parse_inline(&s), vec![t(&s)]);
    }

    #[test]
    fn empty_and_garbage() {
        assert!(parse("").is_empty());
        assert!(parse("\n\n   \n").is_empty());
        let _ = parse("\0\u{1}\u{7f}```\0~~~\0>\0#\0-\0");
    }
}
