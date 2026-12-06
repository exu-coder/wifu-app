use std::io::{self, Cursor, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

/// A seekable cursor whose contents remain accessible after WavWriter is finalized.
#[derive(Clone)]
struct SharedCursor(Arc<Mutex<Cursor<Vec<u8>>>>);

impl Write for SharedCursor {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::new(io::ErrorKind::Other, "audio buffer lock poisoned"))?
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .map_err(|_| io::Error::new(io::ErrorKind::Other, "audio buffer lock poisoned"))?
            .flush()
    }
}

impl Seek for SharedCursor {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0
            .lock()
            .map_err(|_| io::Error::new(io::ErrorKind::Other, "audio buffer lock poisoned"))?
            .seek(pos)
    }
}

/// Decode a WAV file into 16 kHz mono f32 samples.
pub fn decode_wav_16k_mono(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|_| "that recording was not a valid WAV file".to_string())?;
    let spec = reader.spec();
    if spec.channels == 0 {
        return Err("that recording had no audio channels".to_string());
    }

    let channels = spec.channels as usize;
    let mut interleaved: Vec<f32> = Vec::new();

    match spec.sample_format {
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                interleaved.push(sample.map_err(|_| "could not read the recording".to_string())?);
            }
        }
        hound::SampleFormat::Int => {
            let bits = spec.bits_per_sample;
            if bits <= 16 {
                for sample in reader.samples::<i16>() {
                    let value = sample.map_err(|_| "could not read the recording".to_string())?;
                    interleaved.push(value as f32 / 32768.0);
                }
            } else {
                let scale = (1i64 << (bits.saturating_sub(1).min(31))) as f32;
                for sample in reader.samples::<i32>() {
                    let value = sample.map_err(|_| "could not read the recording".to_string())?;
                    interleaved.push(value as f32 / scale);
                }
            }
        }
    }

    if interleaved.is_empty() {
        return Err("that recording was empty".to_string());
    }

    let mono = if channels == 1 {
        interleaved
    } else {
        let frames = interleaved.len() / channels;
        let mut mono = Vec::with_capacity(frames);
        for frame in 0..frames {
            let mut sum = 0.0f32;
            for channel in 0..channels {
                sum += interleaved[frame * channels + channel];
            }
            mono.push(sum / channels as f32);
        }
        mono
    };

    Ok(resample(&mono, spec.sample_rate, 16_000))
}

/// Encode mono f32 samples as a 16-bit PCM WAV file.
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let shared = Arc::new(Mutex::new(Cursor::new(Vec::new())));
    let mut writer = hound::WavWriter::new(SharedCursor(shared.clone()), spec)
        .map_err(|_| "could not create the audio file".to_string())?;

    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let value = (clamped * 32767.0) as i16;
        writer
            .write_sample(value)
            .map_err(|_| "could not write the audio file".to_string())?;
    }

    // hound finalizes the WAV header here. Its WavWriter API does not expose
    // into_inner(), so the shared cursor lets us retrieve the finalized bytes.
    writer
        .finalize()
        .map_err(|_| "could not finish the audio file".to_string())?;

    let cursor = shared
        .lock()
        .map_err(|_| "could not finish the audio file".to_string())?;
    Ok(cursor.get_ref().clone())
}

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == 0 || from == to {
        return input.to_vec();
    }
    let ratio = to as f64 / from as f64;
    let out_len = ((input.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 / ratio;
        let left = position.floor() as usize;
        let fraction = (position - left as f64) as f32;
        let a = input.get(left).copied().unwrap_or(0.0);
        let b = input.get(left + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * fraction);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode_wav_16k_mono, encode_wav};

    #[test]
    fn encoded_wav_has_finalized_header_and_decodes() {
        let samples = [-0.75, -0.25, 0.0, 0.25, 0.75];
        let bytes = encode_wav(&samples, 16_000).expect("WAV encoding should succeed");

        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");

        let decoded =
            decode_wav_16k_mono(&bytes).expect("the encoded WAV should be readable");
        assert_eq!(decoded.len(), samples.len());
        for (actual, expected) in decoded.iter().zip(samples) {
            assert!((actual - expected).abs() < 0.001);
        }
    }
}
