//! Chargement des pochettes : `file://` local ou `https://` borné.
//!
//! - HTTPS uniquement, aucune redirection suivie, délai global de 8 s ;
//! - corps limité à 4 Mio, format PNG/JPEG vérifié par signature + dimensions.

use crate::sanitize::{ArtSource, MAX_ART_BYTES, image_is_acceptable};
use std::fs::File;
use std::io::Read;
use std::time::Duration;

fn load_file(path: &std::path::Path) -> Option<Vec<u8>> {
    // Refus des non-fichiers (FIFO, périphériques) avant ouverture.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let md = file.metadata().ok()?;
    if !md.is_file() || md.len() > MAX_ART_BYTES as u64 {
        return None;
    }
    let mut buf = Vec::new();
    file.take(MAX_ART_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

fn load_https(url: &str) -> Option<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent("islet-linux")
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .header("Accept", "image/png, image/jpeg")
        .call()
        .ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    resp.body_mut()
        .with_config()
        .limit(MAX_ART_BYTES as u64 + 1)
        .read_to_vec()
        .ok()
}

/// Charge et valide une pochette ; `None` au moindre doute.
pub fn load(src: &ArtSource) -> Option<Vec<u8>> {
    let bytes = match src {
        ArtSource::File(p) => load_file(p)?,
        ArtSource::Https(u) => load_https(u)?,
    };
    image_is_acceptable(&bytes).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_image_and_missing_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.png");
        std::fs::write(&p, b"not an image").unwrap();
        assert!(load(&ArtSource::File(p)).is_none());
        assert!(load(&ArtSource::File(d.path().join("none.png"))).is_none());
        assert!(load(&ArtSource::File(d.path().to_path_buf())).is_none());
    }

    #[test]
    fn accepts_valid_png_header() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.png");
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        v.extend(64u32.to_be_bytes());
        v.extend(64u32.to_be_bytes());
        std::fs::write(&p, &v).unwrap();
        assert_eq!(load(&ArtSource::File(p)), Some(v));
    }

    /// Test réseau manuel : `cargo test -- --ignored`.
    #[test]
    #[ignore = "nécessite l'accès réseau"]
    fn https_fetch_and_redirect_refusal() {
        let ok = ArtSource::Https("https://www.gstatic.com/webp/gallery/1.jpg".into());
        assert!(load(&ok).is_some(), "JPEG HTTPS attendu");
        let http = ArtSource::Https("http://example.com/a.png".into());
        assert!(load(&http).is_none());
    }
}
