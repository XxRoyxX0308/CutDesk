//! Saves the project and settings by themselves, so there is no save button to forget.

use crate::lang::Lang;
use crate::model::{Content, Project};
use crate::speech::Spoken;
use crate::voice::Speaker;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

const FOLDER: &str = "QuickCut";
/// The name of the app in version 0.1.0.
const OLD_FOLDER: &str = "CutDesk";

fn base(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// The folder for the app's own files, inside the one that an environment variable names.
pub fn app_folder(variable: &str) -> Option<PathBuf> {
    Some(folder_in(&base(variable)?))
}

fn folder_in(base: &Path) -> PathBuf {
    let (folder, old) = (base.join(FOLDER), base.join(OLD_FOLDER));
    // The old one is still there if it could not be moved.
    if old.is_dir() && !folder.exists() { old } else { folder }
}

/// Brings the files of version 0.1.0 along, as some were large downloads. Only for the start of
/// the real app, so that tests leave the files of whoever runs them alone.
pub fn move_old_files() {
    for base in ["APPDATA", "LOCALAPPDATA"].into_iter().filter_map(base) {
        move_old_folder(&base);
    }
}

fn move_old_folder(base: &Path) {
    let (folder, old) = (base.join(FOLDER), base.join(OLD_FOLDER));
    if old.is_dir() && !folder.exists() {
        // Fails while something uses it. Then the next start tries again.
        let _ = std::fs::rename(old, folder);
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
        app_folder("APPDATA")
    }

    pub fn load_project(&self) -> Project {
        let mut project: Project = self.load("project.json");
        // The voices are found even if the folder has been moved since.
        for clip in project.sound.iter_mut().flatten().filter(|clip| clip.voice.is_some()) {
            if let Content::Media(media) = &mut clip.content
                && let Some(name) = media.path.file_name()
            {
                let path = self.voice_folder().join(name);
                if media.path != path && path.is_file() {
                    Arc::make_mut(media).path = path;
                }
            }
        }
        project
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Fps, Kind, Media};
    use crate::voice::Voice;

    fn voice(path: PathBuf) -> (Media, Voice) {
        let media = Media {
            path,
            kind: Kind::Sound,
            duration: 1.0,
            width: 0,
            height: 0,
            fps: Fps::PREVIEW,
            has_audio: true,
            hdr: false,
            untagged_color: false,
        };
        let speaker = Speaker::Natural(1);
        (media, Voice { text: "Hi".to_owned(), speaker, speed: 1.0, reads: None })
    }

    #[test]
    fn files_from_before_the_new_name_are_kept() {
        let base = std::env::temp_dir().join(format!("quickcut-renamed-{}", std::process::id()));
        let old = Store::new(base.join("CutDesk"));
        std::fs::create_dir_all(old.voice_folder()).unwrap();
        for name in ["used.wav", "unused.wav"] {
            std::fs::write(old.voice_folder().join(name), "sound").unwrap();
        }
        let mut project = Project::default();
        let (media, words) = voice(old.voice_folder().join("used.wav"));
        project.add_voice(media, 1.0, words);
        // A file of the user's own stays where it is.
        let (own, _) = voice(base.join("music.wav"));
        project.add_sound(own, 5.0);
        old.save_project(&project).unwrap();

        // Asking for the folder changes nothing.
        assert_eq!(folder_in(&base), base.join("CutDesk"));
        assert!(!base.join("QuickCut").exists());
        move_old_folder(&base);
        let folder = folder_in(&base);
        assert_eq!(folder, base.join("QuickCut"));
        assert!(!base.join("CutDesk").exists());
        let new = Store::new(folder);
        let project = new.load_project();
        let paths: Vec<_> = project.clips().map(|c| c.media().unwrap().path.clone()).collect();
        assert_eq!(paths, [new.voice_folder().join("used.wav"), base.join("music.wav")]);
        new.remove_unused_voices(&project);
        assert!(paths[0].is_file());
        assert!(!new.voice_folder().join("unused.wav").exists());

        // Once there are new files, old ones are left alone.
        std::fs::create_dir(base.join("CutDesk")).unwrap();
        move_old_folder(&base);
        assert_eq!(folder_in(&base), base.join("QuickCut"));
        assert!(base.join("CutDesk").is_dir());
        std::fs::remove_dir_all(base).unwrap();
    }
}
