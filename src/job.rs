//! Long work in the background, with progress and a way to stop it, and downloads of what it
//! needs the first time.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    /// Nobody speaks, or there is nothing to read aloud.
    NoSpeech,
    Download(String),
    Other(String),
}

pub fn other(error: impl std::fmt::Display) -> Failure {
    Failure::Other(error.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Downloading,
    Working,
}

/// What a worker and the window both see.
#[derive(Default)]
pub struct Shared {
    is_working: AtomicBool,
    /// Tenths of a percent of the current phase.
    progress: AtomicU32,
    cancel: AtomicBool,
}

impl Shared {
    pub fn report(&self, share: f64) {
        self.progress.store((share.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

type Outcome<T> = Arc<Mutex<Option<Result<T, Failure>>>>;

/// Dropping it stops the work.
pub struct Job<T> {
    shared: Arc<Shared>,
    outcome: Outcome<T>,
    leaves_files: bool,
}

impl<T: Send + 'static> Job<T> {
    /// Downloads the kit if it is not there yet, and then does the work.
    pub fn start(
        kit: Option<Kit>,
        work: impl FnOnce(&Shared) -> Result<T, Failure> + Send + 'static,
    ) -> Job<T> {
        let job = Job { shared: Arc::default(), outcome: Arc::default(), leaves_files: true };
        let missing = kit.filter(|kit| !kit.is_installed());
        job.shared.is_working.store(missing.is_none(), Relaxed);
        let (shared, outcome) = (job.shared.clone(), job.outcome.clone());
        std::thread::spawn(move || {
            let result = missing.map_or(Ok(()), |kit| kit.install(&shared)).and_then(|()| {
                shared.report(0.0);
                shared.is_working.store(true, Relaxed);
                work(&shared)
            });
            *outcome.lock().unwrap() = Some(result);
        });
        job
    }
}

impl<T> Job<T> {
    /// For work without anything to clean up. Then nobody has to wait for that.
    pub fn without_files(mut self) -> Job<T> {
        self.leaves_files = false;
        self
    }

    pub fn phase(&self) -> Phase {
        let is_working = self.shared.is_working.load(Relaxed);
        if is_working { Phase::Working } else { Phase::Downloading }
    }

    pub fn progress(&self) -> f32 {
        self.shared.progress.load(Relaxed) as f32 / 1000.0
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Relaxed);
    }

    /// Available once.
    pub fn take_outcome(&self) -> Option<Result<T, Failure>> {
        self.outcome.lock().unwrap().take()
    }
}

impl<T> Drop for Job<T> {
    /// Gives the worker a moment to stop its program and remove its files.
    fn drop(&mut self) {
        self.cancel();
        for _ in 0..20 {
            // The worker holds the only other reference.
            if !self.leaves_files || Arc::strong_count(&self.shared) == 1 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

// ---- Downloads ----

/// A file to download. Exact versions with checksums, so nothing else can ever be run or loaded.
pub struct Item {
    pub url: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    /// What to take out, if it is an archive.
    pub contents: Option<Contents>,
}

pub struct Contents {
    pub is_wanted: fn(&str) -> bool,
    /// Taken out last. Once it is there, everything is.
    pub last: &'static str,
}

impl Item {
    /// The file that is there once this is installed.
    fn result(&self) -> &'static str {
        self.contents.as_ref().map_or(self.file, |contents| contents.last)
    }
}

/// Files that are downloaded once, together, into one folder.
#[derive(Clone)]
pub struct Kit {
    pub dir: PathBuf,
    pub items: &'static [Item],
}

impl Kit {
    /// The usual place for a kit.
    pub fn default_dir(name: &str) -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(base).join("CutDesk").join(name))
    }

    pub fn is_installed(&self) -> bool {
        self.items.iter().all(|item| self.dir.join(item.result()).is_file())
    }

    pub fn megabytes(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum::<u64>() / 1_000_000
    }

    /// Loads everything that is missing, all at once, as one of the servers can be slow.
    fn install(&self, shared: &Shared) -> Result<(), Failure> {
        std::fs::create_dir_all(&self.dir).map_err(other)?;
        let total: u64 = self.items.iter().map(|item| item.size).sum();
        let loaded: Vec<AtomicU64> = self.items.iter().map(|_| AtomicU64::new(0)).collect();
        let has_failed = AtomicBool::new(false);
        let must_stop = || shared.is_cancelled() || has_failed.load(Relaxed);
        let outcomes = std::thread::scope(|scope| {
            let (loaded, has_failed, must_stop) = (&loaded, &has_failed, &must_stop);
            let workers: Vec<_> = self
                .items
                .iter()
                .zip(loaded)
                .map(|(item, own)| {
                    scope.spawn(move || {
                        let on_progress = |bytes| {
                            own.store(bytes, Relaxed);
                            let sum: u64 = loaded.iter().map(|bytes| bytes.load(Relaxed)).sum();
                            shared.report(sum as f64 / total as f64);
                        };
                        let outcome = self.install_item(item, must_stop, &on_progress);
                        has_failed.fetch_or(outcome.is_err(), Relaxed);
                        outcome
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().expect("no panics")).collect::<Vec<_>>()
        });
        // A failure also stops the others. Report the one that caused it.
        let mut failures: Vec<Failure> = outcomes.into_iter().filter_map(Result::err).collect();
        failures.sort_by_key(|failure| *failure == Failure::Cancelled);
        failures.into_iter().next().map_or(Ok(()), Err)
    }

    fn install_item(
        &self,
        item: &Item,
        must_stop: &dyn Fn() -> bool,
        on_progress: &dyn Fn(u64),
    ) -> Result<(), Failure> {
        if !self.dir.join(item.result()).is_file() {
            let mut outcome = self.download(item, must_stop, on_progress);
            for _ in 0..3 {
                if !matches!(outcome, Err(Failure::Download(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                outcome = self.download(item, must_stop, on_progress);
            }
            outcome?;
            if let Some(contents) = &item.contents {
                self.unpack(item.file, contents)?;
            }
        }
        on_progress(item.size);
        Ok(())
    }

    /// Continues where an earlier try stopped, and checks the result.
    fn download(
        &self,
        item: &Item,
        must_stop: &dyn Fn() -> bool,
        on_progress: &dyn Fn(u64),
    ) -> Result<(), Failure> {
        let failed = |error: &dyn std::fmt::Display| Failure::Download(error.to_string());
        let part = self.dir.join(format!("{}.part", item.file));
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)
            .map_err(other)?;
        let mut buffer = vec![0; 1 << 18];
        let mut hash = Sha256::new();
        let mut have = 0u64;
        loop {
            let count = file.read(&mut buffer).map_err(other)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            have += count as u64;
        }

        if have < item.size {
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build();
            let agent = ureq::Agent::config_builder()
                .tls_config(tls)
                .timeout_connect(Some(Duration::from_secs(20)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .build()
                .new_agent();
            let mut request = agent.get(item.url);
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let response = request.call().map_err(|e| failed(&e))?;
            if have > 0 && response.status().as_u16() != 206 {
                // The server sends everything again.
                file.set_len(0).map_err(other)?;
                file.rewind().map_err(other)?;
                hash = Sha256::new();
                have = 0;
            }
            let mut body = response.into_body().into_reader();
            loop {
                if must_stop() {
                    return Err(Failure::Cancelled);
                }
                let count = body.read(&mut buffer).map_err(|e| failed(&e))?;
                if count == 0 {
                    break;
                }
                file.write_all(&buffer[..count]).map_err(other)?;
                hash.update(&buffer[..count]);
                have += count as u64;
                on_progress(have);
            }
        }
        drop(file);
        if have < item.size {
            return Err(failed(&"connection closed early"));
        }
        let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if sum != item.sha256 {
            let _ = std::fs::remove_file(&part);
            return Err(failed(&"the file arrived damaged"));
        }
        std::fs::rename(&part, self.dir.join(item.file)).map_err(other)
    }

    /// Takes only what is needed out of the archive.
    fn unpack(&self, archive: &str, contents: &Contents) -> Result<(), Failure> {
        let archive = self.dir.join(archive);
        let mut zip = zip::ZipArchive::new(File::open(&archive).map_err(other)?).map_err(other)?;
        let mut names: Vec<String> =
            zip.file_names().filter_map(|name| Some(name.ok()?.into_owned())).collect();
        names.sort_by_key(|name| name.ends_with(contents.last));
        for name in names {
            let Some(file) = Path::new(&name).file_name().and_then(|f| f.to_str()) else { continue };
            if (contents.is_wanted)(file) {
                let mut from = zip.by_name(&name).map_err(other)?;
                // Under its real name only when complete.
                let part = self.dir.join(format!("{file}.part"));
                let mut to = File::create(&part).map_err(other)?;
                std::io::copy(&mut from, &mut to).map_err(other)?;
                drop(to);
                std::fs::rename(&part, self.dir.join(file)).map_err(other)?;
            }
        }
        drop(zip);
        let _ = std::fs::remove_file(archive);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_downloads_are_thrown_away() {
        let item = Item {
            url: "https://example.com/",
            file: "voice.bin",
            size: 100_000,
            sha256: "0000",
            contents: None,
        };
        let dir = std::env::temp_dir().join(format!("cutdesk-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("voice.bin.part");
        std::fs::write(&part, vec![7; item.size as usize]).unwrap();
        let kit = Kit { dir: dir.clone(), items: &[] };
        let outcome = kit.download(&item, &|| false, &|_| {});
        assert!(matches!(outcome, Err(Failure::Download(_))), "{outcome:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(&dir).unwrap();
    }
}
