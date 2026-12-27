//! Speech recognition with Cohere Transcribe 2 Nano through sherpa-onnx.
//!
//! It runs in a separate process (`--speech-worker`), so that ending it gives
//! all of the model's memory back.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Instant;

use flowstate_core::language;
use serde::{Deserialize, Serialize};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig};

/// Shown on the About page. The same as in Cargo.toml.
pub const SHERPA_VERSION: &str = "2.0.4";
/// The order of the bits that say which languages are on.
pub const LANGUAGES: [&str; 3] = ["en", "de", "el"];

/// Marks our own lines on the worker's stdout, in case the engine prints too.
pub const LINE_PREFIX: &str = "@flowstate ";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Transcript {
    pub text: String,
    pub lang: String,
    pub infer_ms: f64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ready,
    Failed(String),
    Done(Transcript),
}

const TARGET_LEVEL: f32 = 0.5;
const LEVEL_PERCENTILE: f32 = 0.995;
const MAX_GAIN: f32 = 30.0;

/// Makes quiet speech and whispering louder. The 99.5th percentile is used
/// instead of the peak so one click does not decide the volume.
fn boost(samples: &mut [f32]) {
    if samples.is_empty() {
        return;
    }
    let mut levels: Vec<f32> = samples.iter().map(|sample| sample.abs()).collect();
    let at = ((levels.len() as f32 * LEVEL_PERCENTILE) as usize).min(levels.len() - 1);
    let (_, level, _) = levels.select_nth_unstable_by(at, f32::total_cmp);
    let gain = (TARGET_LEVEL / level.max(1e-6)).min(MAX_GAIN);
    if gain > 1.0 {
        for sample in samples {
            *sample = (*sample * gain).clamp(-1.0, 1.0);
        }
    }
}

const MAX_CHUNK_SECONDS: usize = 30;
const SPLIT_SEARCH_SECONDS: usize = 10;

/// The model takes about 35 s at a time. Longer audio is cut at the quietest
/// moment of the last ten seconds before the limit.
fn split(samples: &[f32], rate: usize) -> Vec<&[f32]> {
    let (limit, search, frame) = (MAX_CHUNK_SECONDS * rate, SPLIT_SEARCH_SECONDS * rate, rate / 10);
    let mut chunks = Vec::new();
    let mut rest = samples;
    while rest.len() > limit {
        let window = &rest[limit - search..limit];
        let energy = |part: &[f32]| part.iter().map(|sample| sample * sample).sum::<f32>();
        let quietest = window
            .chunks_exact(frame)
            .enumerate()
            .min_by(|(_, a), (_, b)| energy(a).total_cmp(&energy(b)))
            .map_or(search, |(index, _)| index * frame + frame / 2);
        let (chunk, after) = rest.split_at(limit - search + quietest);
        chunks.push(chunk);
        rest = after;
    }
    if !rest.is_empty() {
        chunks.push(rest);
    }
    chunks
}

pub struct Engine {
    recognizer: OfflineRecognizer,
}

impl Engine {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let file = |name: &str| Some(directory.join(name).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.feat_config.feature_dim = 128;
        config.model_config.cohere_transcribe.encoder = file("encoder.onnx");
        config.model_config.cohere_transcribe.decoder = file("decoder.onnx");
        config.model_config.cohere_transcribe.language = Some("en".into());
        config.model_config.cohere_transcribe.use_punct = true;
        config.model_config.cohere_transcribe.use_itn = false;
        config.model_config.tokens = file("tokens.txt");
        config.model_config.provider = Some("cpu".into());
        config.model_config.num_threads =
            std::thread::available_parallelism().map_or(4, |count| count.get().min(4)) as i32;
        config.decoding_method = Some("greedy_search".into());
        OfflineRecognizer::create(&config)
            .map(|recognizer| Self { recognizer })
            .ok_or_else(|| "The speech model could not be loaded.".into())
    }

    pub fn transcribe(&self, rate: u32, languages: &[&str], mut samples: Vec<f32>) -> Transcript {
        let started = Instant::now();
        boost(&mut samples);
        let mut parts: Vec<(String, &str)> = Vec::new();
        for chunk in split(&samples, rate as usize) {
            // sherpa-onnx stops after 6 tokens per second of audio, which cuts
            // off a short, fast sentence. Silence at the end raises that limit.
            let mut padded = chunk.to_vec();
            padded.resize(chunk.len() + chunk.len() / 2, 0.0);
            let part = language::decode_best(languages, |language| {
                let stream = self.recognizer.create_stream();
                stream.set_option("language", language);
                stream.accept_waveform(rate as i32, &padded);
                self.recognizer.decode(&stream);
                stream
                    .get_result()
                    .map_or(String::new(), |result| result.text.trim().to_string())
            });
            if !part.0.is_empty() {
                parts.push(part);
            }
        }
        let text = parts
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let lang = if parts.len() == 1 {
            parts[0].1
        } else {
            language::infer(&text)
        };
        Transcript {
            lang: lang.into(),
            text,
            infer_ms: (started.elapsed().as_secs_f64() * 10_000.0).round() / 10.0,
        }
    }
}

fn reply(message: &Reply) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(
        out,
        "{LINE_PREFIX}{}",
        serde_json::to_string(message).unwrap_or_default()
    );
    let _ = out.flush();
}

/// Each request is the sample rate, the languages that are on and the sample
/// count (u32), then the samples (f32), all little-endian. Ends when stdin
/// closes, so it can never outlive the app.
pub fn run_worker(directory: &str) {
    let engine = match Engine::load(Path::new(directory)) {
        Ok(engine) => engine,
        Err(error) => return reply(&Reply::Failed(error)),
    };
    reply(&Reply::Ready);

    let mut input = std::io::stdin().lock();
    let mut header = [0u8; 12];
    while input.read_exact(&mut header).is_ok() {
        let number = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
        let (rate, bits, count) = (number(0), number(4), number(8));
        let languages: Vec<&str> = (0..LANGUAGES.len())
            .filter(|index| bits >> index & 1 == 1)
            .map(|index| LANGUAGES[index])
            .collect();
        let mut bytes = vec![0u8; count as usize * 4];
        if input.read_exact(&mut bytes).is_err() {
            return;
        }
        let samples = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        reply(&Reply::Done(engine.transcribe(rate, &languages, samples)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whispering_gets_louder_and_loud_speech_is_left_alone() {
        let mut quiet: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.1).sin() * 0.02).collect();
        boost(&mut quiet);
        let peak = quiet.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
        assert!((0.45..0.55).contains(&peak), "peak {peak}");

        let mut loud: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.1).sin() * 0.9).collect();
        let before = loud.clone();
        boost(&mut loud);
        assert_eq!(loud, before);
    }

    #[test]
    fn long_audio_is_cut_in_the_pause_and_nothing_is_lost() {
        let rate = 1_000;
        let mut samples = vec![0.5f32; 45 * rate];
        samples[25 * rate..26 * rate].fill(0.0);
        let chunks = split(&samples, rate);
        assert_eq!(chunks.len(), 2);
        assert!((25 * rate..26 * rate).contains(&chunks[0].len()));
        assert_eq!(
            chunks.iter().map(|chunk| chunk.len()).sum::<usize>(),
            samples.len()
        );
        assert!(split(&[], rate).is_empty());
    }
}
