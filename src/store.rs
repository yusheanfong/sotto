//! Where Sotto keeps its files, and the saved settings.
use crate::hotkey::{Combo, OPTION};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::OnceLock};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub shortcut: Combo,
    /// Off by default: it needs a permission that lets an app control the Mac.
    pub auto_paste: bool,
    pub mic: Option<String>,
    pub model: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            shortcut: Combo {
                key: 49,
                mods: OPTION,
            }, // Option+Space
            auto_paste: false,
            mic: None,
            model: crate::models::MODELS[0].id.into(),
        }
    }
}

/// A folder called "Sotto Data" next to the app makes it portable: everything
/// stays there. Otherwise the usual per-user app folder.
pub fn data_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let beside_app = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.ancestors().nth(4)?.join("Sotto Data")));
        match beside_app {
            Some(dir) if dir.is_dir() => dir,
            _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Sotto"),
        }
    })
}

pub fn load() -> Config {
    let Ok(text) = fs::read_to_string(data_dir().join("settings.json")) else {
        return Config::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("settings.json is unreadable, using defaults: {e}");
        Config::default()
    })
}

pub fn save(config: &Config) {
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(data_dir())?;
        let tmp = data_dir().join("settings.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(config)?)?;
        fs::rename(tmp, data_dir().join("settings.json"))
    };
    if let Err(e) = write() {
        eprintln!("could not save settings: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_or_partial_settings_keep_defaults() {
        let c: Config = serde_json::from_str(r#"{"mic":"abc","hold_ms":300}"#).unwrap();
        assert_eq!(c.shortcut.name(), "Option+Space");
        assert_eq!((c.mic.as_deref(), c.auto_paste), (Some("abc"), false));
        assert_eq!(c.model, crate::models::MODELS[0].id);
    }
}
