//! Transcribes a 16 kHz mono 16-bit WAV and prints the text and timings.
//!
//!     cargo run --release --example speech_demo -- clip.wav [model.gguf]

// The demo uses only part of each module.
#[allow(dead_code)]
#[path = "../src/audio.rs"]
mod audio;
#[allow(dead_code)]
#[path = "../src/speech.rs"]
mod speech;

use std::sync::mpsc;
use std::time::Instant;

const MODEL: &str = "models/parakeet-unified-en-0.6b-Q8_0.gguf";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let wav = args
        .next()
        .ok_or("usage: speech_demo clip.wav [model.gguf]")?;
    let model = args.next().unwrap_or_else(|| MODEL.into());
    let samples = read_wav(&std::fs::read(wav)?)?;
    println!(
        "audio: {:.1} s, has speech: {}",
        samples.len() as f32 / 16_000.0,
        speech::has_speech(&samples)
    );

    let speech = speech::Speech::new(model.into(), |_| Ok(()));
    speech.warm();
    // Jobs run in order and silence skips the model, so this returns once it's loaded.
    timed("load", &speech, &[]);
    timed("cold", &speech, &samples);
    timed("warm", &speech, &samples);
    Ok(())
}

fn timed(label: &str, speech: &speech::Speech, samples: &[f32]) {
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    speech.transcribe(samples.to_vec(), move |text| {
        let _ = tx.send(text);
    });
    println!(
        "{label}: {:?}, {} ms",
        rx.recv(),
        start.elapsed().as_millis()
    );
}

/// Finds the "data" chunk; the format is taken on trust.
fn read_wav(bytes: &[u8]) -> Result<Vec<f32>, &'static str> {
    let mut rest = bytes.get(12..).ok_or("not a WAV file")?;
    while let Some((header, body)) = rest.split_at_checked(8) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let data = body.get(..size).ok_or("truncated WAV file")?;
        if &header[..4] == b"data" {
            return Ok(data
                .as_chunks()
                .0
                .iter()
                .map(|&b| f32::from(i16::from_le_bytes(b)) / 32_768.0)
                .collect());
        }
        rest = &body[size..];
    }
    Err("no audio in the WAV file")
}
