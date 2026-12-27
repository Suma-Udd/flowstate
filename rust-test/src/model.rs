//! Where the speech model is, and downloading it when it is missing.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const MODEL_NAME: &str = "cohere-transcribe-2.0-nano-int8";
const BASE_URL: &str = "https://huggingface.co/Sporer/sherpa-onnx-cohere-transcribe-2.0-nano-int8/resolve/9bff1a1247b6d156ed361deecbebbc644faeba79";

/// Name, size and SHA-256. Pinned to one revision, same as the Nano branch.
const FILES: [(&str, u64, &str); 5] = [
    (
        "encoder.onnx",
        2_434_985,
        "c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c",
    ),
    (
        "encoder.onnx.data",
        371_791_872,
        "3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece",
    ),
    (
        "decoder.onnx",
        452_998,
        "0550d6079c2e8e8dcf459efc915d31592a711d627bf4e480d1ae7bb74d160a4f",
    ),
    (
        "decoder.onnx.data",
        143_052_800,
        "edcf36a57a2e885e1c1b0af3748481a068bc768226ec23b06d9307e14482a866",
    ),
    (
        "tokens.txt",
        207_432,
        "21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899",
    ),
];

fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// This test's own folder. The uninstaller offers to delete it.
pub fn data_directory() -> PathBuf {
    local_app_data().join("com.sumayer.flowstate.rusttest")
}

fn own_directory() -> PathBuf {
    data_directory().join("models").join(MODEL_NAME)
}

fn complete(directory: &Path) -> bool {
    FILES.iter().all(|(name, bytes, _)| {
        fs::metadata(directory.join(name)).is_ok_and(|details| details.len() == *bytes)
    })
}

/// The model in Flowstate's own folder is only ever read, never changed.
pub fn locate() -> Option<PathBuf> {
    [
        local_app_data().join("flowstate").join("models").join(MODEL_NAME),
        own_directory(),
    ]
    .into_iter()
    .find(|directory| complete(directory))
}

/// Downloads what is missing and continues a download that was cut off.
pub fn download(mut progress: impl FnMut(u32)) -> Result<PathBuf, String> {
    let directory = own_directory();
    fs::create_dir_all(&directory).map_err(|error| format!("Could not create the model folder: {error}"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let total: u64 = FILES.iter().map(|(_, bytes, _)| bytes).sum();
    let mut before = 0;
    let mut last = u32::MAX;
    for (name, bytes, sha256) in FILES {
        let mut report = |received: u64| {
            let percent = ((before + received) * 100 / total) as u32;
            if percent != last {
                last = percent;
                progress(percent);
            }
        };
        fetch(&agent, &directory, name, bytes, sha256, &mut report)?;
        before += bytes;
    }
    Ok(directory)
}

fn fetch(
    agent: &ureq::Agent,
    directory: &Path,
    name: &str,
    bytes: u64,
    sha256: &str,
    report: &mut impl FnMut(u64),
) -> Result<(), String> {
    let destination = directory.join(name);
    if fs::metadata(&destination).is_ok_and(|details| details.len() == bytes) {
        report(bytes);
        return Ok(());
    }
    let partial = directory.join(format!("{name}.partial"));
    let have = fs::metadata(&partial).map_or(0, |details| details.len());

    if have < bytes {
        let failed = |error: &dyn std::fmt::Display| {
            format!("The download stopped: {error}. Press the button again to continue.")
        };
        let mut response = agent
            .get(format!("{BASE_URL}/{name}"))
            .header("Range", format!("bytes={have}-"))
            .call()
            .map_err(|error| failed(&error))?;
        let resumed = response.status().as_u16() == 206;
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&partial)
            .map_err(|error| failed(&error))?;
        let mut received = if resumed { have } else { 0 };
        let mut body = response.body_mut().with_config().limit(bytes + 1).reader();
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            let count = body.read(&mut buffer).map_err(|error| failed(&error))?;
            if count == 0 {
                break;
            }
            file.write_all(&buffer[..count]).map_err(|error| failed(&error))?;
            received += count as u64;
            report(received);
        }
        if received < bytes {
            return Err(failed(&"the connection was cut"));
        }
    }

    if hash(&partial)? != sha256 {
        let _ = fs::remove_file(&partial);
        return Err("A downloaded file was damaged. Press the button again.".into());
    }
    fs::rename(&partial, &destination).map_err(|error| format!("Could not save the model: {error}"))
}

fn hash(path: &Path) -> Result<String, String> {
    let read = |error: std::io::Error| format!("Could not check the download: {error}");
    let mut file = File::open(path).map_err(read)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(read)?;
        if count == 0 {
            return Ok(hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect());
        }
        hasher.update(&buffer[..count]);
    }
}
