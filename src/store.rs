//! Where Sotto keeps its files, and the saved settings.
use crate::{
    hotkey::{Combo, OPTION},
    words::Entry,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub shortcut: Combo,
    /// Off by default: it needs a permission that lets an app control the Mac.
    pub auto_paste: bool,
    pub mic: Option<String>,
    pub model: String,
    pub tidy: bool,
    pub dictionary: Vec<Entry>,
    pub snippets: Vec<Entry>,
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
            tidy: false,
            dictionary: Vec::new(),
            snippets: Vec::new(),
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
            Some(dir) if portable(&dir, &["/Applications", "/Volumes"].map(Path::new)) => dir,
            _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Sotto"),
        }
    })
}

unsafe extern "C" {
    safe fn getuid() -> u32;
}

/// Only a real folder that is ours alone counts, so nobody else on this Mac can
/// feed Sotto their settings. Installed apps never use one, and on other drives
/// macOS usually says that everything is ours.
fn portable(dir: &Path, never: &[&Path]) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    let ours = meta.is_dir() && meta.uid() == getuid() && meta.mode() & 0o022 == 0;
    let ok = ours
        && !never.iter().any(|n| dir.starts_with(n))
        && !has_link(dir)
        && !has_link(&dir.join("models"));
    if !ok {
        eprintln!("ignoring {}", dir.display());
    }
    ok
}

/// A link in there could make Sotto overwrite a file somewhere else. If we can't
/// look, assume there is one. A folder that doesn't exist yet is fine.
fn has_link(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut files) => files.any(|f| {
            f.and_then(|f| f.file_type())
                .map_or(true, |t| t.is_symlink())
        }),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// For writing a file that must not be a link to another one.
pub fn no_link() -> fs::OpenOptions {
    const O_NOFOLLOW: i32 = 0x100;
    let mut options = fs::OpenOptions::new();
    options.create(true).custom_flags(O_NOFOLLOW);
    options
}

pub fn load() -> Config {
    load_from(data_dir())
}

fn load_from(dir: &Path) -> Config {
    let file = dir.join("settings.json");
    let Ok(text) = fs::read(&file) else {
        return Config::default();
    };
    serde_json::from_slice(&text).unwrap_or_else(|e| {
        eprintln!("settings.json is unreadable, using defaults: {e}");
        if let Err(e) = fs::rename(&file, dir.join("settings.unreadable.json")) {
            eprintln!("could not keep the unreadable settings: {e}");
        }
        Config::default()
    })
}

pub fn save(config: &Config) {
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(data_dir())?;
        let tmp = data_dir().join("settings.json.tmp");
        let mut file = no_link().write(true).truncate(true).open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(config)?)?;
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
    fn only_a_private_folder_outside_applications_is_portable() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = std::env::temp_dir().join(format!("sotto-portable-{}", std::process::id()));
        let (dir, link) = (root.join("Sotto Data"), root.join("link"));
        let elsewhere: &[&Path] = &[Path::new("/Applications")];
        let mode = |m| fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
        fs::create_dir_all(&dir).unwrap();
        symlink(&dir, &link).unwrap();

        mode(0o755);
        assert!(portable(&dir, elsewhere));
        assert!(!portable(&dir, &[&root]), "installed");
        assert!(!portable(&link, elsewhere), "a link");
        assert!(!portable(Path::new("/usr"), elsewhere), "someone else's");
        assert!(!portable(&root.join("none"), elsewhere), "missing");
        fs::create_dir(dir.join("models")).unwrap();
        assert!(portable(&dir, elsewhere));
        for name in ["settings.json.tmp", "models/x.part"] {
            symlink("/tmp/elsewhere", dir.join(name)).unwrap();
            assert!(!portable(&dir, elsewhere), "a link inside: {name}");
            fs::remove_file(dir.join(name)).unwrap();
        }
        mode(0o300);
        assert!(!portable(&dir, elsewhere), "can't be looked into");
        mode(0o775);
        assert!(!portable(&dir, elsewhere), "group can write");
        mode(0o757);
        assert!(!portable(&dir, elsewhere), "everyone can write");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn writing_never_follows_a_link() {
        let root = std::env::temp_dir().join(format!("sotto-link-{}", std::process::id()));
        let (mine, link) = (root.join("mine"), root.join("link"));
        fs::create_dir_all(&root).unwrap();
        fs::write(&mine, "keep").unwrap();
        std::os::unix::fs::symlink(&mine, &link).unwrap();
        assert!(no_link().write(true).truncate(true).open(&link).is_err());
        assert!(no_link().append(true).open(&link).is_err());
        assert_eq!(fs::read_to_string(&mine).unwrap(), "keep");
        assert!(no_link().append(true).open(root.join("new")).is_ok());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unreadable_settings_are_kept_aside() {
        let dir = std::env::temp_dir().join(format!("sotto-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for broken in [
            br#"{"snippets":[{"from":"my link"}]}"#.as_slice(),
            b"\xff\xfe{\0}\0",
        ] {
            fs::write(dir.join("settings.json"), broken).unwrap();
            assert!(load_from(&dir).snippets.is_empty());
            let kept = fs::read(dir.join("settings.unreadable.json"));
            assert_eq!(kept.ok().as_deref(), Some(broken));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_or_partial_settings_keep_defaults() {
        let c: Config = serde_json::from_str(r#"{"mic":"abc","hold_ms":300}"#).unwrap();
        assert_eq!(c.shortcut.name(), "Option+Space");
        assert_eq!((c.mic.as_deref(), c.auto_paste), (Some("abc"), false));
        assert_eq!(c.model, crate::models::MODELS[0].id);
        assert!(!c.tidy && c.dictionary.is_empty() && c.snippets.is_empty());
    }
}
