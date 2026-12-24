//! Saves the project and settings by themselves, so there is no save button to forget.

use crate::lang::Lang;
use crate::model::Project;
use crate::speech::Spoken;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: Lang,
    /// Language last chosen for making subtitles.
    pub spoken: Spoken,
}

/// A folder with two small JSON files.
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
