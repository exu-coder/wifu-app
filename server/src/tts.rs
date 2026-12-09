use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;

use once_cell::sync::Lazy;
use piper_rs::Piper;

use crate::wav;

static PIPER: Lazy<Mutex<Option<Piper>>> = Lazy::new(|| Mutex::new(None));
static CACHE: Lazy<Mutex<Cache>> = Lazy::new(|| Mutex::new(Cache::new()));

const MAX_CACHE_BYTES: usize = 12 * 1024 * 1024;
const MAX_CACHE_ITEMS: usize = 48;
const MAX_TEXT_CHARS: usize = 900;

/// Initialize Piper in the background so first playback starts without
/// loading the ONNX voice model on the first spoken reply.
pub fn warmup(dir: &Path) -> Result<(), String> {
    let model = dir.join("models").join("amy.onnx");
    let config = dir.join("models").join("amy.onnx.json");
    if !model.is_file() || !config.is_file() {
        return Err("the bundled Piper voice model or its config is missing".to_string());
    }
    let mut guard = PIPER.lock().map_err(|_| "voice engine is busy")?;
    if guard.is_none() {
        let piper = Piper::new(&model, &config).map_err(|err| {
            log::error!("could not load the voice model: {err}");
            format!("Piper could not load the bundled voice model: {err}")
        })?;
        *guard = Some(piper);
    }
    Ok(())
}

struct Cache {
    entries: HashMap<u64, Vec<u8>>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl Cache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, key: u64) -> Option<Vec<u8>> {
        let value = self.entries.get(&key)?.clone();
        self.order.retain(|item| *item != key);
        self.order.push_back(key);
        Some(value)
    }

    fn put(&mut self, key: u64, value: Vec<u8>) {
        if let Some(old) = self.entries.insert(key, value) {
            self.bytes = self.bytes.saturating_sub(old.len());
            self.order.retain(|item| *item != key);
        }
        self.bytes += self.entries.get(&key).map(Vec::len).unwrap_or(0);
        self.order.push_back(key);

        while self.bytes > MAX_CACHE_BYTES || self.order.len() > MAX_CACHE_ITEMS {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.len());
            }
        }
    }
}

pub fn synthesize(dir: &Path, text: &str) -> Result<Vec<u8>, String> {
    let clean = sanitize(text);
    if clean.is_empty() {
        return Err("there was nothing to say".to_string());
    }

    let key = hash(&clean);
    if let Some(cached) = CACHE.lock().map_err(|_| "voice is busy")?.get(key) {
        return Ok(cached);
    }

    let model = dir.join("models").join("amy.onnx");
    let config = dir.join("models").join("amy.onnx.json");
    if !model.exists() || !config.exists() {
        return Err("the bundled Piper voice model or its config is missing".to_string());
    }

    let mut guard = PIPER.lock().map_err(|_| "voice is busy")?;
    if guard.is_none() {
        let piper = Piper::new(&model, &config).map_err(|err| {
            log::error!("could not load the voice model: {err}");
            format!("Piper could not load the bundled voice model: {err}")
        })?;
        *guard = Some(piper);
    }
    let piper = guard.as_mut().expect("voice model was just loaded");

    let (samples, sample_rate) = piper
        .create(&clean, false, None, None, None, None)
        .map_err(|err| {
            log::error!("speech synthesis failed: {err}");
            "speech synthesis failed".to_string()
        })?;

    if samples.is_empty() {
        return Err("the voice produced no audio".to_string());
    }

    let wav = wav::encode_wav(&samples, sample_rate)?;
    if let Ok(mut cache) = CACHE.lock() {
        cache.put(key, wav.clone());
    }
    Ok(wav)
}

fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        let mapped = match character {
            '\u{2018}' | '\u{2019}' | '\u{2032}' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{2033}' => '"',
            '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\u{2026}' => '.',
            '\n' | '\r' | '\t' => ' ',
            c if c.is_ascii() && !c.is_ascii_control() => c,
            _ => ' ',
        };
        out.push(mapped);
        if out.chars().count() >= MAX_TEXT_CHARS {
            break;
        }
    }

    let mut collapsed = String::with_capacity(out.len());
    let mut last_space = false;
    for character in out.chars() {
        if character == ' ' {
            if !last_space {
                collapsed.push(' ');
            }
            last_space = true;
        } else {
            collapsed.push(character);
            last_space = false;
        }
    }
    collapsed.trim().to_string()
}

fn hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
