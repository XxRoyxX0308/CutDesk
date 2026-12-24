//! Saves the project and settings by themselves, so there is no save button to forget.

use crate::lang::Lang;
use crate::model::Project;
use crate::speech::Spoken;
use crate::voice::Speaker;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: Lang,
    /// Language last chosen for making subtitles.
    pub spoken: Spoken,
    /// Voice last chosen for reading text aloud, and how fast it speaks.
    pub speaker: Option<Speaker>,
    pub voice_speed: f32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            lang: Lang::default(),
            spoken: Spoken::default(),
            speaker: None,
            voice_speed: 1.0,
        }
    }
}

/// A folder with two small JSON files, and the voices made from text.
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir }
    }

    pub fn default_dir() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(base).join("CutDesk"))
    }

    pub fn load_project(&self) -> Project {
        self.load("project.json")
    }

    pub fn save_project(&self, project: &Project) -> io::Result<()> {
        self.save("project.json", project)
    }

    pub fn load_settings(&self) -> Settings {
        self.load("settings.json")
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        self.save("settings.json", settings)
    }

    /// Where the voices for the project are kept.
    pub fn voice_folder(&self) -> PathBuf {
        self.dir.join("voices")
    }

    /// Deletes voices that the saved project does not use. Only call this when starting, as
    /// they are needed again when something is undone.
    pub fn remove_unused_voices(&self, project: &Project) {
        // Without a readable project there is no telling what is in use.
        if !self.dir.join("project.json").is_file() {
            return;
        }
        let used: Vec<_> = project.clips().filter_map(|c| c.media()).map(|m| &m.path).collect();
        let Ok(files) = std::fs::read_dir(self.voice_folder()) else { return };
        for path in files.flatten().map(|file| file.path()) {
            if path.extension().is_some_and(|e| e == "wav") && !used.contains(&&path) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.dir.join(name);
        let Ok(bytes) = std::fs::read(&path) else { return T::default() };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            // Keep an unreadable file instead of overwriting it with an empty one.
            let _ = std::fs::rename(&path, path.with_extension("broken.json"));
            T::default()
        })
    }

    /// Writes to a second file first, so a crash halfway never damages the saved one.
    fn save<T: Serialize>(&self, name: &str, value: &T) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(name);
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(value)?)?;
        std::fs::rename(temp, path)
    }
}
