//! Reading what GitHub says about the latest release.

use serde_json::Value;

pub const HOST: &str = "api.github.com";
pub const PATH: &str = "/repos/s-rakim/dock/releases/latest";
/// Where downloads of this project start with, and nowhere else.
const HOME: &str = "https://github.com/s-rakim/dock/releases/download/";

pub type Version = (u64, u64, u64);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    /// The file for this kind of processor.
    pub url: String,
    pub size: usize,
    pub sha256: String,
}

/// `v1.2.0`, `1.2`
pub fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let v = (parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?);
    parts.next().is_none().then_some(v)
}

pub fn show((a, b, c): Version) -> String {
    format!("{a}.{b}.{c}")
}

/// `None` unless there is everything needed to check what gets downloaded.
pub fn parse(json: &str, arm: bool) -> Option<Release> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v["draft"] == true || v["prerelease"] == true {
        return None;
    }
    let name = if arm { "Dock_ARM64.exe" } else { "Dock.exe" };
    let file = v["assets"].as_array()?.iter().find(|a| a["name"] == name && a["state"] == "uploaded")?;
    let url = file["browser_download_url"].as_str().filter(|u| u.starts_with(HOME))?;
    let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?;
    let size = usize::try_from(file["size"].as_u64()?).ok()?;
    let sound = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()) && (1..64 << 20).contains(&size);
    sound.then(|| Some(Release { version: version(v["tag_name"].as_str()?)?, url: url.into(), size, sha256: sha256.to_lowercase() }))?
}

/// Whether these bytes are the program the release promised.
pub fn is_genuine(data: &[u8], r: &Release) -> bool {
    use sha2::{Digest, Sha256};
    let sum: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
    data.len() == r.size && sum == r.sha256 && data.starts_with(b"MZ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[
            {{"name":"Dock.exe","state":"uploaded","size":4,"digest":"{digest}","browser_download_url":"{url}Dock.exe"}},
            {{"name":"Dock_ARM64.exe","state":"uploaded","size":5,"digest":"{digest}","browser_download_url":"{url}Dock_ARM64.exe"}}]}}"#
        )
    }

    // Of "MZab".
    const SUM: &str = "sha256:cf3b9ca4e4d7f7e0ae1a3cd4a9cc12a2ff7b5ed4d8a2a1b94b5a9e6e0d9c0f1e";

    #[test]
    fn reads_a_release() {
        let r = parse(&json("v1.2.0", &format!("{HOME}v1.2.0/"), SUM), true).unwrap();
        assert_eq!((r.version, r.size), ((1, 2, 0), 5));
        assert!(r.url.ends_with("Dock_ARM64.exe"));
    }

    #[test]
    fn wants_everything_to_be_in_order() {
        let home = format!("{HOME}v1.2.0/");
        assert!(parse(&json("v1.2.0", "https://example.com/", SUM), false).is_none(), "from elsewhere");
        assert!(parse(&json("v1.2.0", &home.replace("https", "http"), SUM), false).is_none(), "in the clear");
        assert!(parse(&json("v1.2.0", &home, "sha256:12"), false).is_none(), "no proper checksum");
        assert!(parse(&json("latest", &home, SUM), false).is_none(), "no version");
        assert!(parse(&json("v1.2.0", &home, SUM).replace("\"draft\":false", "\"draft\":true"), false).is_none());
        assert!(parse("{\"message\":\"rate limit\"}", false).is_none() && parse("", false).is_none());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version("v1.10.0") > version("1.9.9"));
        assert_eq!(version("1.2"), Some((1, 2, 0)));
        for bad in ["", "v", "1", "1.x", "1.2.3.4", "1.2.0-beta"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert_eq!(show((1, 2, 3)), "1.2.3");
        assert!(version(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn checks_the_download() {
        use sha2::{Digest, Sha256};
        let sum = |d: &[u8]| Sha256::digest(d).iter().map(|b| format!("{b:02x}")).collect::<String>();
        let r = |sha256, size| Release { version: (1, 0, 0), url: String::new(), size, sha256 };
        assert!(is_genuine(b"MZab", &r(sum(b"MZab"), 4)));
        assert!(!is_genuine(b"MZac", &r(sum(b"MZab"), 4)), "tampered with");
        assert!(!is_genuine(b"MZ", &r(sum(b"MZab"), 4)), "cut short");
        assert!(!is_genuine(b"<htm", &r(sum(b"<htm"), 4)), "not a program");
    }
}
