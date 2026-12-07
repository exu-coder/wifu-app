use std::path::Path;
use std::sync::Mutex;

use once_cell::sync::Lazy;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::wav;

static CONTEXT: Lazy<Mutex<Option<WhisperContext>>> = Lazy::new(|| Mutex::new(None));

/// Load Whisper in the background during app startup so the first voice turn
/// does not pay the model initialization cost.
pub fn warmup(dir: &Path) -> Result<(), String> {
    let model = dir.join("models").join("ggml-tiny-q5_1.bin");
    if !model.is_file() {
        return Err("the speech recognition model is missing".to_string());
    }
    let mut guard = CONTEXT.lock().map_err(|_| "speech recognition is busy")?;
    if guard.is_none() {
        let context = WhisperContext::new_with_params(&model, WhisperContextParameters::default())
            .map_err(|err| {
                log::error!("could not load the speech recognition model: {err}");
                "the speech recognition model could not be loaded".to_string()
            })?;
        *guard = Some(context);
    }
    Ok(())
}

pub fn transcribe(dir: &Path, bytes: &[u8]) -> Result<String, String> {
    let samples = wav::decode_wav_16k_mono(bytes)?;
    if samples.len() < 3_200 {
        return Err("the recording was too short".to_string());
    }

    let model = dir.join("models").join("ggml-tiny-q5_1.bin");
    if !model.exists() {
        return Err("the speech recognition model is missing".to_string());
    }

    let mut guard = CONTEXT.lock().map_err(|_| "speech recognition is busy")?;
    if guard.is_none() {
        let context = WhisperContext::new_with_params(&model, WhisperContextParameters::default())
            .map_err(|err| {
                log::error!("could not load the speech recognition model: {err}");
                "the speech recognition model could not be loaded".to_string()
            })?;
        *guard = Some(context);
    }
    let context = guard.as_ref().expect("context was just loaded");

    let mut state = context
        .create_state()
        .map_err(|_| "could not start speech recognition".to_string())?;

    let threads = std::thread::available_parallelism()
        .map(|count| count.get().min(4) as i32)
        .unwrap_or(4);

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(threads);
    params.set_translate(false);
    params.set_language(None); // auto-detect English, Bangla, and other supported languages
    params.set_no_context(true);
    params.set_no_timestamps(true);
    params.set_single_segment(true);
    params.set_suppress_blank(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_temperature(0.0);

    state
        .full(params, &samples)
        .map_err(|_| "speech recognition failed".to_string())?;

    let mut text = String::new();
    for index in 0..state.full_n_segments() {
        if let Some(segment) = state.get_segment(index) {
            if let Ok(part) = segment.to_str_lossy() {
                text.push_str(part.trim());
                text.push(' ');
            }
        }
    }

    let text = clean(&text);
    if text.is_empty() {
        return Err("I could not make out any words".to_string());
    }
    Ok(text)
}

fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for character in text.chars() {
        match character {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(character),
            _ => {}
        }
    }

    let mut collapsed = String::with_capacity(out.len());
    let mut last_space = false;
    for character in out.chars() {
        if character.is_whitespace() {
            if !last_space {
                collapsed.push(' ');
            }
            last_space = true;
        } else {
            collapsed.push(character);
            last_space = false;
        }
    }

    let text = collapsed.trim().trim_matches('"').trim().to_string();
    let lower = text.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "" | "you" | "thank you" | "thanks for watching" | "bye" | "."
    ) {
        return String::new();
    }
    text
}
