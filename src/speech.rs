//! Speech to text on one worker thread that owns the model.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::thread;
use std::time::Duration;

use transcribe_cpp::{Model, RunOptions, Session};

use crate::audio::level_db;

const SAMPLE_RATE: usize = 16_000;
/// The model holds hundreds of MB, so it goes away when nobody is dictating.
const UNLOAD_AFTER: Duration = Duration::from_secs(10 * 60);

type Done = Box<dyn FnOnce(Result<String, String>) + Send>;

enum Job {
    SetModel(PathBuf),
    Warm,
    Transcribe(Vec<f32>, Done),
    Stop(Sender<()>),
}

/// Handle to the worker thread. The thread ends when this is dropped.
pub struct Speech {
    jobs: Sender<Job>,
}

impl Speech {
    /// Starts the worker. The model isn't loaded until `warm` or `transcribe`.
    /// `check` runs on the worker before every load and can refuse the file.
    pub fn new(
        model: PathBuf,
        check: impl FnMut(&Path) -> Result<(), String> + Send + 'static,
    ) -> Speech {
        let (jobs, inbox) = mpsc::channel();
        // If the thread can't start, `inbox` is dropped and `transcribe` reports it.
        let _ = thread::Builder::new()
            .name("speech".into())
            .spawn(move || work(model, check, inbox));
        Speech { jobs }
    }

    /// Switches models. The old one is dropped; the new one loads when needed.
    pub fn set_model(&self, model: PathBuf) {
        let _ = self.jobs.send(Job::SetModel(model));
    }

    /// Loads the model in the background if it isn't loaded yet.
    pub fn warm(&self) {
        let _ = self.jobs.send(Job::Warm);
    }

    /// Unloads the model and ends the worker, waiting for work already sent. Call it
    /// before the app exits: the GPU code aborts if a model is still loaded then.
    pub fn stop(&self) {
        let (done, stopped) = mpsc::channel();
        let _ = self.jobs.send(Job::Stop(done));
        // Also returns if the worker is already gone, because `done` is dropped.
        let _ = stopped.recv();
    }

    /// Turns 16 kHz mono samples into text. No speech gives an empty string.
    /// `done` runs on the worker thread.
    pub fn transcribe(
        &self,
        samples: Vec<f32>,
        done: impl FnOnce(Result<String, String>) + Send + 'static,
    ) {
        let job = Job::Transcribe(samples, Box::new(done));
        if let Err(SendError(Job::Transcribe(_, done))) = self.jobs.send(job) {
            done(Err("the speech thread is not running".into()));
        }
    }
}

fn work(
    mut model: PathBuf,
    mut check: impl FnMut(&Path) -> Result<(), String>,
    inbox: Receiver<Job>,
) {
    let mut session: Option<Session> = None;
    loop {
        let job = if session.is_some() {
            inbox.recv_timeout(UNLOAD_AFTER)
        } else {
            inbox.recv().map_err(RecvTimeoutError::from)
        };
        match job {
            Ok(Job::SetModel(path)) => {
                session = None;
                model = path;
            }
            // A failed load is dropped here: `transcribe` tries again and reports it.
            Ok(Job::Warm) => {
                let _ = loaded(&mut session, &model, &mut check);
            }
            Ok(Job::Transcribe(samples, done)) => {
                done(transcribe(&mut session, &model, &mut check, &samples))
            }
            Ok(Job::Stop(done)) => {
                drop(session);
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => session = None,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn transcribe(
    session: &mut Option<Session>,
    model: &Path,
    check: impl FnMut(&Path) -> Result<(), String>,
    samples: &[f32],
) -> Result<String, String> {
    // These models invent words for silence, so don't even ask.
    if !has_speech(samples) {
        return Ok(String::new());
    }
    let transcript = loaded(session, model, check)?
        .run(samples, &RunOptions::default())
        .map_err(|e| e.to_string())?;
    Ok(transcript.text.trim().to_owned())
}

/// The current session, loading the model first if needed.
fn loaded<'a>(
    session: &'a mut Option<Session>,
    model: &Path,
    mut check: impl FnMut(&Path) -> Result<(), String>,
) -> Result<&'a mut Session, String> {
    if session.is_none() {
        check(model)?;
        let mut new = Model::load(model)
            .and_then(|m| m.session())
            .map_err(|e| e.to_string())?;
        // Metal builds its GPU programs on first use. Spend that time now, on a second
        // of silence, not when the user is waiting. A real problem shows up on the real run.
        let _ = new.run(&[0.0; SAMPLE_RATE], &RunOptions::default());
        *session = Some(new);
    }
    session
        .as_mut()
        .ok_or_else(|| "the model is not loaded".into())
}

/// Whether there is something worth transcribing: at least 0.3 s of audio with a
/// sound that stands out from the background for as long as a short vowel.
pub fn has_speech(samples: &[f32]) -> bool {
    const FRAME: usize = SAMPLE_RATE * 30 / 1000;
    /// A key click fills at most 3 frames.
    const MIN_RUN: usize = 4;

    if samples.len() < SAMPLE_RATE * 3 / 10 {
        return false;
    }
    let frames: Vec<f32> = samples
        .as_chunks::<FRAME>()
        .0
        .iter()
        .map(|f| level_db(f))
        .collect();
    let mut sorted = frames.clone();
    sorted.sort_by(f32::total_cmp);
    // Even fluent speech has dips, so the quietest tenth is the background. The
    // upper limit keeps a clip that is loud from start to end; the lower one
    // ignores the faint hiss of an idle mic.
    let background = sorted[sorted.len() / 10];
    let threshold = (background + 6.0).clamp(-60.0, -35.0);
    frames
        .split(|&db| db < threshold)
        .any(|run| run.len() >= MIN_RUN)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hiss with roughly the given RMS level. A fixed pattern keeps the test repeatable.
    fn noise(seconds: f32, db: f32) -> Vec<f32> {
        let peak = 10f32.powf(db / 20.0) * 3f32.sqrt();
        let mut seed = 1u32;
        (0..(seconds * SAMPLE_RATE as f32) as usize)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                peak * (seed as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect()
    }

    /// Adds a 150 Hz buzz that swells and fades like a syllable.
    fn add_syllable(clip: &mut [f32], at: f32, seconds: f32, db: f32) {
        let start = (at * SAMPLE_RATE as f32) as usize;
        let len = (seconds * SAMPLE_RATE as f32) as usize;
        let peak = 10f32.powf(db / 20.0) * 2f32.sqrt();
        for (i, s) in clip[start..start + len].iter_mut().enumerate() {
            let swell = (std::f32::consts::PI * i as f32 / len as f32).sin();
            let buzz = (std::f32::consts::TAU * 150.0 * i as f32 / SAMPLE_RATE as f32).sin();
            *s += peak * swell * buzz;
        }
    }

    #[test]
    fn silence_and_steady_noise_are_not_speech() {
        assert!(!has_speech(&[]));
        assert!(!has_speech(&[0.0; 48_000]));
        for db in [-70.0, -55.0, -40.0] {
            assert!(!has_speech(&noise(3.0, db)), "{db} dB noise");
        }
    }

    #[test]
    fn key_clicks_are_not_speech() {
        let mut clip = noise(2.0, -58.0);
        for at in [0.1, 1.8] {
            add_syllable(&mut clip, at, 0.05, -15.0);
        }
        assert!(!has_speech(&clip));
    }

    #[test]
    fn loud_and_quiet_speech_is_speech() {
        for db in [-20.0, -35.0, -48.0] {
            let mut clip = noise(2.0, -62.0);
            for at in [0.5, 0.8, 1.2] {
                add_syllable(&mut clip, at, 0.2, db);
            }
            assert!(has_speech(&clip), "{db} dB speech");
        }
    }

    #[test]
    fn speech_without_any_pause_is_speech() {
        let mut clip = noise(0.4, -62.0);
        add_syllable(&mut clip, 0.0, 0.4, -20.0);
        assert!(has_speech(&clip));
    }

    #[test]
    fn very_short_clips_are_skipped() {
        let mut clip = noise(0.29, -62.0);
        add_syllable(&mut clip, 0.0, 0.29, -20.0);
        assert!(!has_speech(&clip));
    }

    #[test]
    fn a_bad_model_is_an_error_and_the_thread_survives() {
        let mut clip = noise(1.0, -62.0);
        add_syllable(&mut clip, 0.3, 0.3, -20.0);
        let speech = Speech::new("no/such/model.gguf".into(), |_| Ok(()));
        speech.warm();
        for _ in 0..2 {
            let (tx, rx) = mpsc::channel();
            speech.transcribe(clip.clone(), move |result| tx.send(result).unwrap());
            assert!(rx.recv().unwrap().is_err());
        }
    }

    #[test]
    fn stopping_returns_and_later_calls_get_an_error() {
        let speech = Speech::new("no/such/model.gguf".into(), |_| Ok(()));
        speech.warm();
        speech.stop();
        speech.stop();
        let (tx, rx) = mpsc::channel();
        speech.transcribe(vec![], move |result| tx.send(result).unwrap());
        assert!(rx.recv().unwrap().is_err());
    }

    #[test]
    fn a_refused_model_is_not_loaded() {
        let mut clip = noise(1.0, -62.0);
        add_syllable(&mut clip, 0.3, 0.3, -20.0);
        let speech = Speech::new("no/such/model.gguf".into(), |_| Err("refused".into()));
        let (tx, rx) = mpsc::channel();
        speech.transcribe(clip, move |result| tx.send(result).unwrap());
        assert_eq!(rx.recv().unwrap(), Err("refused".into()));
    }
}
