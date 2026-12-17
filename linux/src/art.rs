//! Chargement des pochettes : `file://` local ou `https://` borné.
//!
//! - HTTPS uniquement, aucune redirection suivie, délai global de 8 s ;
//! - corps limité à 4 Mio, format PNG/JPEG vérifié par signature + dimensions.

use crate::sanitize::{ArtSource, MAX_ART_BYTES, image_is_acceptable, ip_is_public};
use std::fs::File;
use std::io::Read;
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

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

/// Résolveur anti-SSRF / anti-DNS-rebinding : les adresses retournées par le
/// DNS sont filtrées *avant* la connexion (et ce sont elles qui sont utilisées
/// pour se connecter), donc un nom public qui pointe vers 127.0.0.1, le LAN ou
/// les métadonnées cloud (169.254.169.254) est refusé.
#[derive(Debug, Default)]
struct PublicOnlyResolver {
    inner: DefaultResolver,
}

impl Resolver for PublicOnlyResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.inner.resolve(uri, config, timeout)?;
        let mut out = self.empty();
        for a in all.iter().filter(|a| ip_is_public(a.ip())) {
            out.push(*a);
        }
        if out.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(out)
    }
}

fn load_https(url: &str) -> Option<Vec<u8>> {
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent("islet-linux")
        .build();
    let agent = ureq::Agent::with_parts(
        config,
        DefaultConnector::default(),
        PublicOnlyResolver::default(),
    );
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

    #[test]
    fn resolver_refuses_loopback_and_private_names() {
        // `localhost` et les littéraux sont résolus sans réseau externe.
        let r = PublicOnlyResolver::default();
        let cfg = Config::default();
        for u in [
            "https://localhost/a.png",
            "https://127.0.0.1/a.png",
            "https://[::1]/a.png",
            "https://169.254.169.254/a.png",
            "https://10.0.0.1/a.png",
        ] {
            let uri: Uri = u.parse().unwrap();
            use ureq::unversioned::transport::time::Duration as D;
            const ND: D = D::NotHappening;
            let t = NextTimeout {
                after: ND,
                reason: ureq::Timeout::Global,
                per_read: None,
                per_write: None,
            };
            assert!(r.resolve(&uri, &cfg, t).is_err(), "{u}");
        }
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
