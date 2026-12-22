//! Microphone capture: 16 kHz mono samples, plus a live loudness for the pill.

use handy_recorder::{AudioChunk, Recorder, RecorderConfig, Sink};

/// A recording in progress.
pub struct Mic {
    recorder: Recorder<Capture>,
}

struct Capture {
    samples: Vec<f32>,
    on_level: Box<dyn Fn(f32) + Send>,
}

impl Sink for Capture {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        // The last chunk is padded with zeros; keep only the real audio.
        let real = &chunk.samples[..chunk.valid_frames];
        self.samples.extend_from_slice(real);
        (self.on_level)(loudness(real));
    }
}

impl Mic {
    /// Opens the device (None = system default) and starts recording.
    ///
    /// Blocks while macOS opens the device, so don't call it on the main thread.
    /// `on_level` gets a 0..1 loudness every 30 ms. `on_fail` runs at most once, if
    /// the device dies while recording; `finish` still returns what was captured.
    pub fn start(
        device: Option<String>,
        on_level: impl Fn(f32) + Send + 'static,
        on_fail: impl FnOnce(String) + Send + 'static,
    ) -> Result<Mic, String> {
        // speech() is 16 kHz mono in 30 ms chunks.
        let config = RecorderConfig {
            device,
            ..RecorderConfig::speech()
        };
        let recorder = Recorder::open_with_failure_handler(config, |e| on_fail(e.to_string()))
            .map_err(|e| e.to_string())?;
        recorder
            .start(Capture {
                samples: Vec::new(),
                on_level: Box::new(on_level),
            })
            .map_err(|e| e.error.to_string())?;
        Ok(Mic { recorder })
    }

    /// Stops, closes the mic (so macOS's orange dot goes away) and returns the samples.
    pub fn finish(self) -> Result<Vec<f32>, String> {
        // `stop` hands the audio back even if the device failed midway. Dropping
        // `self` afterwards closes the mic, also when `stop` returns an error.
        let stopped = self.recorder.stop().map_err(|e| e.to_string())?;
        Ok(stopped.sink.samples)
    }
}

/// Every input device as (id, name). Empty if the list can't be read.
pub fn devices() -> Vec<(String, String)> {
    handy_recorder::list_input_devices()
        .unwrap_or_default()
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    NotAsked,
}

/// Reads the microphone permission. Never shows the prompt.
pub fn permission() -> Permission {
    use handy_recorder::Permission as P;
    match handy_recorder::permission_status() {
        P::Granted => Permission::Granted,
        P::Denied => Permission::Denied,
        // An unreadable status is treated as "not asked": opening the mic settles it.
        _ => Permission::NotAsked,
    }
}

/// RMS level in dB, where 0 is full scale and digital silence is about -100.
pub fn level_db(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    10.0 * (power + 1e-10).log10()
}

/// Loudness from 0 to 1 for the level meter.
pub fn loudness(samples: &[f32]) -> f32 {
    // Ears hear in dB, so the meter moves in dB. Everything under the floor is 0,
    // which keeps a quiet room a flat line. Speech is roughly -34..-14 dB.
    const FLOOR_DB: f32 = -50.0;
    const FULL_DB: f32 = -10.0;
    ((level_db(samples) - FLOOR_DB) / (FULL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 ms of a 200 Hz tone with the given RMS level.
    fn tone(db: f32) -> Vec<f32> {
        let peak = 10f32.powf(db / 20.0) * 2f32.sqrt();
        (0..480)
            .map(|i| peak * (i as f32 * 200.0 * std::f32::consts::TAU / 16_000.0).sin())
            .collect()
    }

    #[test]
    fn quiet_room_is_flat() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0.0; 480]), 0.0);
        assert_eq!(loudness(&tone(-55.0)), 0.0);
    }

    #[test]
    fn speech_fills_the_meter() {
        for db in [-33.0, -25.0, -15.0] {
            let level = loudness(&tone(db));
            assert!((0.4..=0.9).contains(&level), "{db} dB gave {level}");
        }
        assert_eq!(loudness(&[1.0; 480]), 1.0);
    }

    #[test]
    fn capture_drops_the_padding() {
        let mut capture = Capture {
            samples: Vec::new(),
            on_level: Box::new(|_| {}),
        };
        let samples = [0.5; 480];
        for valid_frames in [480, 100] {
            capture.process_chunk(AudioChunk {
                samples: &samples,
                sample_rate: 16_000,
                channels: 1,
                valid_frames,
            });
        }
        assert_eq!(capture.samples.len(), 580);
    }
}
