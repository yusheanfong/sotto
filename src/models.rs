//! The speech models Sotto offers, and downloading them.
use std::{
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    url: &'static str,
    sha256: &'static str,
    size: u64,
}

pub const MODELS: [Model; 2] = [
    Model {
        id: "parakeet-unified-en-0.6b-Q8_0",
        label: "Parakeet, English",
        url: "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/7e948f21b7bdbac698d3318db9d350f1096f3b6c/parakeet-unified-en-0.6b-Q8_0.gguf",
        sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
        size: 731_357_568,
    },
    Model {
        id: "Qwen3-ASR-0.6B-Q8_0",
        label: "Qwen3, Chinese and English",
        url: "https://huggingface.co/handy-computer/Qwen3-ASR-0.6B-gguf/resolve/e4e16599b900eb0cb36e524514756bb92eb092b7/Qwen3-ASR-0.6B-Q8_0.gguf",
        sha256: "f081b2d5e23bd669d92cc331d722a8a0681943b8e6f34b48996fd5c319b5acd8",
        size: 850_423_456,
    },
];

pub enum Progress {
    Percent(u64),
    Checking,
    Done,
    Failed(String),
}

pub fn find(id: &str) -> &'static Model {
    MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
}

impl Model {
    pub fn path(&self) -> PathBuf {
        crate::store::data_dir()
            .join("models")
            .join(format!("{}.gguf", self.id))
    }

    /// Only looks at the size, so it's quick. `check` looks at the contents.
    pub fn ready(&self) -> bool {
        size_of(&self.path()) == self.size
    }

    /// Downloads on a background thread. A cut-off download resumes next time.
    pub fn download(&'static self, report: impl Fn(Progress) + Send + 'static) {
        thread::spawn(move || {
            report(match self.fetch(&report) {
                Ok(()) => Progress::Done,
                Err(e) => Progress::Failed(e),
            })
        });
    }

    fn fetch(&self, report: &impl Fn(Progress)) -> Result<(), String> {
        let part = self.path().with_extension("part");
        fs::create_dir_all(self.path().parent().unwrap_or(Path::new(".")))
            .map_err(|e| e.to_string())?;
        let mut have = size_of(&part);
        if have != self.size {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&part)
                .map_err(|e| e.to_string())?;
            // macOS ships curl, so Sotto doesn't need its own network code. It
            // writes to us, not to the file, so it stops when Sotto quits.
            let mut curl = Command::new("/usr/bin/curl")
                .args(["-L", "--fail", "-sS"])
                .args(["--proto", "=https", "--proto-redir", "=https"])
                .args(["-C", &have.to_string(), self.url])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let saved = curl.stdout.take().map_or(Ok(()), |mut from| {
                let mut buffer = vec![0; 256 * 1024];
                let mut shown = None;
                loop {
                    let percent = have * 100 / self.size;
                    if shown.replace(percent) != Some(percent) {
                        report(Progress::Percent(percent));
                    }
                    let n = from.read(&mut buffer)?;
                    if n == 0 {
                        return Ok(());
                    }
                    file.write_all(&buffer[..n])?;
                    have += n as u64;
                }
            });
            let status = curl.wait().map_err(|e| e.to_string())?;
            saved.map_err(|e: io::Error| format!("Couldn't save the model: {e}"))?;
            if !status.success() {
                return Err("The download stopped. Check your internet and try again.".into());
            }
        }
        report(Progress::Checking);
        if sha256(&part)? != self.sha256 {
            let _ = fs::remove_file(&part);
            return Err("The download was damaged. Try again.".into());
        }
        fs::rename(&part, self.path()).map_err(|e| e.to_string())
    }
}

/// Whether a saved model is still the exact file we offer. A wrong one is
/// deleted, so it isn't `ready` any more. Takes a moment.
pub fn check(path: &Path) -> Result<(), String> {
    let model = MODELS
        .iter()
        .find(|m| path.file_stem().is_some_and(|name| name == m.id))
        .ok_or("not one of Sotto's models")?;
    if sha256(path)? == model.sha256 {
        return Ok(());
    }
    fs::remove_file(path).map_err(|e| e.to_string())?;
    Err("the saved model was changed or damaged".into())
}

fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// CommonCrypto's CC_SHA256_CTX.
#[repr(C)]
struct Sha256([u32; 26]);

unsafe extern "C" {
    fn CC_SHA256_Init(state: *mut Sha256) -> i32;
    fn CC_SHA256_Update(state: *mut Sha256, data: *const c_void, len: u32) -> i32;
    fn CC_SHA256_Final(digest: *mut u8, state: *mut Sha256) -> i32;
}

/// Done in here, because a helper program could be made to lie about the result.
fn sha256(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut state = Sha256([0; 26]);
    let mut digest = [0u8; 32];
    // SAFETY: `state` and `digest` have the sizes CommonCrypto documents, and
    // `n` never exceeds the buffer.
    unsafe {
        CC_SHA256_Init(&mut state);
        loop {
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            CC_SHA256_Update(&mut state, buffer.as_ptr().cast(), n as u32);
        }
        CC_SHA256_Final(digest.as_mut_ptr(), &mut state);
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fake_model_of_the_right_size_is_refused_and_deleted() {
        let dir = std::env::temp_dir().join(format!("sotto-fake-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let fake = dir.join(format!("{}.gguf", MODELS[0].id));
        // All zeros, which takes no real disk space.
        let file = fs::File::create(&fake).unwrap();
        file.set_len(MODELS[0].size).unwrap();
        assert_eq!(size_of(&fake), MODELS[0].size);
        assert!(check(&fake).is_err());
        assert!(!fake.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_fingerprint_is_real_sha256() {
        let file = std::env::temp_dir().join(format!("sotto-sha-{}", std::process::id()));
        fs::write(&file, "abc").unwrap();
        // The published test value for "abc".
        assert_eq!(
            sha256(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        fs::remove_file(&file).unwrap();
    }
}
