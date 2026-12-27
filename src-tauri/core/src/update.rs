//! Is there a newer version, and is it really ours? Nothing in the update
//! information is used before its signature is right.

use std::cmp::Ordering;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;

/// The public half of the key that signs every release. Not a secret.
pub const PUBLIC_KEY: &str = "MCowBQYDK2VwAyEAXRO3U61h3ldkngIpBUbchseuZhuwcdq30WM0Cm0iKhQ=";
pub const MANIFEST_URL: &str = "https://github.com/Suma-Udd/flowstate/releases/latest/download/latest.json";

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    NoNetwork,
    NoRelease,
    Malformed,
    InsecureUrl,
    BadSignature,
    DownloadFailed,
    BadChecksum,
    InstallFailed,
}

impl Failure {
    pub fn code(self) -> &'static str {
        match self {
            Self::NoNetwork => "no-network",
            Self::NoRelease => "no-release",
            Self::Malformed => "malformed",
            Self::InsecureUrl => "insecure-url",
            Self::BadSignature => "bad-signature",
            Self::DownloadFailed => "download-failed",
            Self::BadChecksum => "bad-checksum",
            Self::InstallFailed => "install-failed",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::NoNetwork => "Could not reach the update server. Check your connection and try again.",
            Self::NoRelease => "No release is published yet.",
            Self::Malformed => "The update information was not in the expected format.",
            Self::InsecureUrl => "The update link was not secure, so it was ignored.",
            Self::BadSignature => "The update information failed its signature check, so it was ignored.",
            Self::DownloadFailed => "The download did not finish. Try again in a moment.",
            Self::BadChecksum => "The downloaded file did not match its checksum, so it was discarded.",
            Self::InstallFailed => "The installer could not be started.",
        }
    }
}

struct Version {
    numbers: [u64; 3],
    before_release: Vec<String>,
}

fn parse_version(text: &str) -> Option<Version> {
    let (core, before) = text.split_once('-').map_or((text, None), |(core, before)| (core, Some(before)));
    let mut numbers = core.split('.').map(|part| {
        part.bytes().all(|c| c.is_ascii_digit()).then(|| part.parse::<u64>().ok()).flatten()
    });
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if numbers.next().is_some() || before.is_some_and(|part| part.is_empty() || !part.chars().all(allowed)) {
        return None;
    }
    Some(Version {
        numbers: version,
        before_release: before.map(|part| part.split('.').map(Into::into).collect()).unwrap_or_default(),
    })
}

fn compare(left: &Version, right: &Version) -> Ordering {
    let part = |a: &String, b: &String| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        _ => a.cmp(b),
    };
    left.numbers.cmp(&right.numbers).then_with(|| {
        let (a, b) = (&left.before_release, &right.before_release);
        // A release is newer than any test version of the same number.
        a.is_empty().cmp(&b.is_empty()).then_with(|| {
            a.iter()
                .zip(b)
                .map(|(a, b)| part(a, b))
                .find(|order| order.is_ne())
                .unwrap_or_else(|| a.len().cmp(&b.len()))
        })
    })
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => compare(&candidate, &current).is_gt(),
        _ => false,
    }
}

fn verifying_key(public_key: &str) -> Option<VerifyingKey> {
    let bytes = BASE64.decode(public_key).ok()?;
    VerifyingKey::from_bytes(bytes.get(bytes.len().checked_sub(32)?..)?.try_into().ok()?).ok()
}

pub fn verify(text: &str, public_key: &str) -> Result<Manifest, Failure> {
    let parsed: Value = serde_json::from_str(text).map_err(|_| Failure::Malformed)?;
    let field = |name: &str| parsed[name].as_str().map(String::from).ok_or(Failure::Malformed);
    let manifest = Manifest {
        version: field("version")?,
        notes: field("notes")?,
        url: field("url")?,
        sha256: field("sha256")?,
    };
    let signature = field("signature")?;
    let is_hash = manifest.sha256.len() == 64
        && manifest.sha256.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    if parse_version(&manifest.version).is_none() || !is_hash {
        return Err(Failure::Malformed);
    }
    if !manifest.url.starts_with("https://") {
        return Err(Failure::InsecureUrl);
    }
    let message = ["flowstate-update/1", &manifest.version, &manifest.url, &manifest.sha256, &manifest.notes].join("\n");
    let signed = || {
        let signature = Signature::from_slice(&BASE64.decode(&signature).ok()?).ok()?;
        verifying_key(public_key)?.verify_strict(message.as_bytes(), &signature).ok()
    };
    signed().ok_or(Failure::BadSignature)?;
    Ok(manifest)
}

/// A small batch file that outlives the app: wait until it is closed, install
/// silently, then start the new version.
pub fn install_script(installer: &str, app: &str) -> String {
    let quote = |path: &str| format!("\"{}\"", path.replace('"', ""));
    [
        "@echo off".to_string(),
        "ping -n 4 127.0.0.1 >nul".into(),
        format!("start \"\" /wait {} /S", quote(installer)),
        format!("start \"\" {}", quote(app)),
        format!("del {} >nul 2>&1", quote(installer)),
        "(goto) 2>nul & del \"%~f0\"".into(),
        String::new(),
    ]
    .join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    fn signed(change: impl FnOnce(&mut Value)) -> (String, String) {
        let key = SigningKey::from_bytes(&[7; 32]);
        let (version, url, sha256, notes) = ("1.2.3", "https://example.test/a.exe", "a".repeat(64), "New.");
        let message = format!("flowstate-update/1\n{version}\n{url}\n{sha256}\n{notes}");
        let signature = BASE64.encode(key.sign(message.as_bytes()).to_bytes());
        let mut manifest =
            json!({ "version": version, "notes": notes, "url": url, "sha256": sha256, "signature": signature });
        change(&mut manifest);
        (manifest.to_string(), BASE64.encode(key.verifying_key().to_bytes()))
    }

    #[test]
    fn accepts_only_what_was_signed() {
        let (text, key) = signed(|_| {});
        assert_eq!(verify(&text, &key).unwrap().version, "1.2.3");
        assert_eq!(verify(&text, PUBLIC_KEY), Err(Failure::BadSignature));
        for (name, value, failure) in [
            ("version", "1.2.4", Failure::BadSignature),
            ("notes", "Other.", Failure::BadSignature),
            ("url", "https://example.test/b.exe", Failure::BadSignature),
            ("url", "http://example.test/a.exe", Failure::InsecureUrl),
            ("sha256", "b", Failure::Malformed),
            ("version", "latest", Failure::Malformed),
            ("signature", "AAAA", Failure::BadSignature),
        ] {
            let (text, key) = signed(|manifest| manifest[name] = json!(value));
            assert_eq!(verify(&text, &key), Err(failure), "{name}");
        }
        assert_eq!(verify("[]", &key), Err(Failure::Malformed));
        assert_eq!(verify("not json", &key), Err(Failure::Malformed));
    }

    #[test]
    fn the_real_key_can_be_read() {
        assert!(verifying_key(PUBLIC_KEY).is_some());
        // The release script checks its work against the same two.
        let release = include_str!("../../../src/shared/update-key.js");
        assert!(release.contains(PUBLIC_KEY) && release.contains(MANIFEST_URL));
    }

    #[test]
    fn compares_versions() {
        for (newer, older) in [
            ("0.3.0", "0.2.9"),
            ("0.10.0", "0.9.0"),
            ("1.0.0", "1.0.0-beta.2"),
            ("1.0.0-beta.10", "1.0.0-beta.2"),
            ("1.0.0-beta.1", "1.0.0-beta"),
            ("1.0.0-beta", "1.0.0-1"),
        ] {
            assert!(is_newer(newer, older), "{newer}");
            assert!(!is_newer(older, newer), "{older}");
        }
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0", "0.1.0"));
        assert!(!is_newer("+1.0.0", "0.1.0"));
    }

    #[test]
    fn the_script_waits_installs_and_starts() {
        let script = install_script(r#"C:\a "b"\setup.exe"#, r"C:\App\Flowstate.exe");
        assert!(script.contains("start \"\" /wait \"C:\\a b\\setup.exe\" /S\r\n"));
        assert!(script.contains("start \"\" \"C:\\App\\Flowstate.exe\"\r\n"));
    }
}
