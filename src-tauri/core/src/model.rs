//! The speech model on the disk: is it there, and downloading it.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{files, time};

pub const NAME: &str = "cohere-transcribe-2.0-nano-int8";
const MANIFEST: &str = ".flowstate-model.json";

/// Pinned to one revision: with the SHA-256 of every file, a later change
/// there can never reach anyone's PC.
const BASE_URL: &str = "https://huggingface.co/Sporer/sherpa-onnx-cohere-transcribe-2.0-nano-int8/resolve/9bff1a1247b6d156ed361deecbebbc644faeba79";

struct Part<'a> {
    name: &'a str,
    bytes: u64,
    sha256: &'a str,
}

const PARTS: [Part; 5] = [
    Part {
        name: "encoder.onnx",
        bytes: 2_434_985,
        sha256: "c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c",
    },
    Part {
        name: "encoder.onnx.data",
        bytes: 371_791_872,
        sha256: "3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece",
    },
    Part {
        name: "decoder.onnx",
        bytes: 452_998,
        sha256: "0550d6079c2e8e8dcf459efc915d31592a711d627bf4e480d1ae7bb74d160a4f",
    },
    Part {
        name: "decoder.onnx.data",
        bytes: 143_052_800,
        sha256: "edcf36a57a2e885e1c1b0af3748481a068bc768226ec23b06d9307e14482a866",
    },
    Part {
        name: "tokens.txt",
        bytes: 207_432,
        sha256: "21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899",
    },
];

/// What Flowstate 0.1.0 used.
const OLD: [&str; 6] = [
    "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
    "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
    "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2.partial",
    "silero_vad.onnx",
    "silero_vad.onnx.partial",
    "hotwords",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Checking,
    Missing,
    Corrupt,
    Downloading,
    Verifying,
    Installing,
    Cancelled,
    Error,
    Ready,
}

#[derive(Clone, Debug)]
pub struct State {
    pub phase: Phase,
    pub received: u64,
    pub error: Option<String>,
}

pub enum Stop {
    Cancelled,
    Failed(String),
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// An answer to a request for a file from some byte on.
pub struct Answer {
    /// False when the server starts from the beginning anyway.
    pub resumed: bool,
    pub body: Box<dyn Read>,
}

pub struct Store {
    directory: PathBuf,
}

fn total() -> u64 {
    PARTS.iter().map(|part| part.bytes).sum()
}

impl State {
    pub fn new(phase: Phase, received: u64, error: Option<String>) -> Self {
        Self { phase, received, error }
    }

    pub fn json(&self, directory: &Path) -> Value {
        let phase = match self.phase {
            Phase::Checking => "checking",
            Phase::Missing => "missing",
            Phase::Corrupt => "corrupt",
            Phase::Downloading => "downloading",
            Phase::Verifying => "verifying",
            Phase::Installing => "installing",
            Phase::Cancelled => "cancelled",
            Phase::Error => "error",
            Phase::Ready => "ready",
        };
        let received = self.received.min(total());
        json!({
            "phase": phase,
            "receivedBytes": received,
            "totalBytes": total(),
            "percent": (received as f64 / total() as f64 * 1000.0).round() / 10.0,
            "error": self.error,
            "modelsDirectory": directory,
        })
    }
}

fn size(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().filter(|details| details.is_file()).map(|details| details.len())
}

fn sha256(path: &Path) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("The download could not be checked: {error}");
    let mut file = File::open(path).map_err(failed)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut buffer).map_err(failed)? {
            0 => return Ok(hex(&hasher.finalize())),
            count => hasher.update(&buffer[..count]),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hashes(parts: &[Part]) -> Value {
    let map: Map<String, Value> = parts.iter().map(|part| (part.name.into(), json!(part.sha256))).collect();
    Value::Object(map)
}

impl Store {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn model(&self) -> PathBuf {
        self.directory.join(NAME)
    }

    pub fn inspect(&self) -> State {
        self.inspect_parts(&PARTS)
    }

    // Sizes only: every file passed its SHA-256 before it got its final name,
    // and hashing the model on every start would cost seconds.
    fn inspect_parts(&self, parts: &[Part]) -> State {
        let manifest = files::read_json(&self.directory.join(MANIFEST)).ok().flatten().unwrap_or_default();
        let ours = manifest["modelName"] == NAME;
        let complete = parts.iter().all(|part| size(&self.model().join(part.name)) == Some(part.bytes));
        if ours && manifest["version"] == 2 && complete && manifest["files"] == hashes(parts) {
            return State::new(Phase::Ready, total(), None);
        }
        // Only a finished install can be damaged. Anything else just still has
        // to be downloaded.
        if ours && self.model().is_dir() {
            let error = "The local speech model is incomplete or failed its integrity check.";
            return State::new(Phase::Corrupt, 0, Some(error.into()));
        }
        State::new(Phase::Missing, 0, None)
    }

    /// `fetch` gets an address and the byte to start from. `report` says
    /// whether to go on.
    pub fn download(
        &self,
        fetch: impl FnMut(&str, u64) -> Result<Answer, String>,
        report: impl FnMut(Phase, u64) -> bool,
    ) -> Result<(), Stop> {
        self.download_parts(&PARTS, fetch, report)
    }

    fn download_parts(
        &self,
        parts: &[Part],
        mut fetch: impl FnMut(&str, u64) -> Result<Answer, String>,
        mut report: impl FnMut(Phase, u64) -> bool,
    ) -> Result<(), Stop> {
        fs::create_dir_all(self.model()).map_err(|error| format!("The model folder could not be made: {error}"))?;
        let mut before = 0;
        for part in parts {
            self.download_part(part, before, &mut fetch, &mut report)?;
            before += part.bytes;
        }
        report(Phase::Installing, before);
        files::write_json(
            &self.directory.join(MANIFEST),
            &json!({
                "version": 2,
                "modelName": NAME,
                "files": hashes(parts),
                "installedAt": time::iso(time::now_ms()),
            }),
        )?;
        // What an earlier version left. If one can't be removed it only
        // wastes space.
        for name in OLD {
            let path = self.directory.join(name);
            let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        }
        Ok(())
    }

    fn download_part(
        &self,
        part: &Part,
        before: u64,
        fetch: &mut impl FnMut(&str, u64) -> Result<Answer, String>,
        report: &mut impl FnMut(Phase, u64) -> bool,
    ) -> Result<(), Stop> {
        let failed = |error: std::io::Error| Stop::Failed(format!("The download stopped: {error}. Try again to continue."));
        let destination = self.model().join(part.name);
        if size(&destination) == Some(part.bytes) && sha256(&destination)? == part.sha256 {
            report(Phase::Downloading, before + part.bytes);
            return Ok(());
        }
        let partial = self.model().join(format!("{}.partial", part.name));
        let mut have = size(&partial).filter(|have| *have <= part.bytes).unwrap_or(0);
        if have < part.bytes {
            let mut answer = fetch(&format!("{BASE_URL}/{}", part.name), have)?;
            if !answer.resumed {
                have = 0;
            }
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(have > 0)
                .truncate(have == 0)
                .open(&partial)
                .map_err(failed)?;
            let mut buffer = vec![0u8; 256 * 1024];
            loop {
                if !report(Phase::Downloading, before + have) {
                    return Err(Stop::Cancelled);
                }
                let count = answer.body.read(&mut buffer).map_err(failed)?;
                if count == 0 {
                    break;
                }
                have += count as u64;
                if have > part.bytes {
                    drop(file);
                    let _ = fs::remove_file(&partial);
                    return Err(Stop::Failed("The download was larger than expected.".into()));
                }
                file.write_all(&buffer[..count]).map_err(failed)?;
            }
            if have < part.bytes {
                return Err(Stop::Failed("The connection was cut. Try again to continue the download.".into()));
            }
        }
        report(Phase::Verifying, before + part.bytes);
        if sha256(&partial)? != part.sha256 {
            let _ = fs::remove_file(&partial);
            return Err(Stop::Failed("A downloaded file was damaged, so it was removed. Try again.".into()));
        }
        fs::rename(&partial, &destination).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARTS: [Part; 2] = [
        Part {
            name: "a.txt",
            bytes: 5,
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
        },
        Part {
            name: "b.txt",
            bytes: 5,
            sha256: "486ea46224d1bb4fb680f34f7c9ad96a8f24ec88be73ea8e5a6c65260e9cb8a7",
        },
    ];

    fn content(url: &str) -> &'static [u8] {
        if url.ends_with("a.txt") { b"hello" } else { b"world" }
    }

    fn answer(bytes: &'static [u8], resumed: bool) -> Result<Answer, String> {
        Ok(Answer { resumed, body: Box::new(bytes) })
    }

    fn store() -> Store {
        Store::new(files::test_folder())
    }

    #[test]
    fn downloads_checks_and_removes_the_old_model() {
        let store = store();
        fs::write(store.directory().join("silero_vad.onnx"), "old").unwrap();
        fs::create_dir(store.directory().join("hotwords")).unwrap();
        assert_eq!(store.inspect_parts(&PARTS).phase, Phase::Missing);
        assert!(store.download_parts(&PARTS, |url, _| answer(content(url), false), |_, _| true).is_ok());
        assert_eq!(store.inspect_parts(&PARTS).phase, Phase::Ready);
        assert!(!store.directory().join("silero_vad.onnx").exists());
        assert!(!store.directory().join("hotwords").exists());
        fs::write(store.model().join("a.txt"), "he").unwrap();
        assert_eq!(store.inspect_parts(&PARTS).phase, Phase::Corrupt);
    }

    #[test]
    fn continues_where_it_stopped() {
        let store = store();
        let cut = store.download_parts(&PARTS, |_, _| answer(b"he", false), |_, _| true);
        assert!(matches!(cut, Err(Stop::Failed(_))));
        let mut asked = Vec::new();
        let done = store.download_parts(
            &PARTS,
            |url, from| {
                asked.push(from);
                answer(&content(url)[from as usize..], from > 0)
            },
            |_, _| true,
        );
        assert!(done.is_ok());
        assert_eq!(asked, [2, 0]);
    }

    #[test]
    fn stops_and_never_keeps_a_damaged_file() {
        let store = store();
        let stopped = store.download_parts(&PARTS, |url, _| answer(content(url), false), |_, _| false);
        assert!(matches!(stopped, Err(Stop::Cancelled)));
        let damaged = store.download_parts(&PARTS, |_, _| answer(b"jello", false), |_, _| true);
        assert!(matches!(damaged, Err(Stop::Failed(_))));
        assert_eq!(fs::read_dir(store.model()).unwrap().count(), 0);
    }

    #[test]
    fn describes_itself_to_the_window() {
        let state = State::new(Phase::Ready, u64::MAX, None).json(Path::new("m"));
        assert_eq!((state["percent"].as_f64(), state["phase"].as_str()), (Some(100.0), Some("ready")));
    }
}
