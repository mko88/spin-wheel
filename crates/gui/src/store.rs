//! The saved wheel on disk.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use spin_wheel_core::{LoadError, Loaded, SpinWheel};

const FILE: &str = "wheel.json";

/// Tries to open a file that another program holds, or to replace it.
const TRIES: u32 = 10;
const TRY_AGAIN: Duration = Duration::from_millis(100);

enum Found {
    /// A good file, or none yet.
    Fine,
    Repaired,
    Damaged,
    Newer,
    Unopened(io::Error),
}

/// The file as it was found. Nothing on disk changes before
/// [`settle`](Self::settle).
pub struct Stored {
    /// `None` without a folder.
    path: Option<PathBuf>,
    found: Found,
}

/// How to go on after reading.
#[derive(Default)]
pub struct Settled {
    /// For the user, empty if all is well.
    pub notice: String,
    /// Where to save, `None` not to.
    pub path: Option<PathBuf>,
    /// The file does not match the wheel yet.
    pub changed: bool,
}

/// Reads the wheel saved in `folder`; no wheel stands for the sample items.
/// Takes a second if the file cannot be opened.
pub fn read(folder: Option<PathBuf>) -> (Option<SpinWheel>, Stored) {
    let path = folder.map(|f| f.join(FILE));
    let (wheel, found) = match &path {
        None => (None, Found::Fine),
        Some(path) => match retry(TRIES, || read_if_any(path)) {
            Ok(None) => (None, Found::Fine),
            Ok(Some(content)) => parse(content),
            Err(e) => (None, Found::Unopened(e)),
        },
    };
    (wheel, Stored { path, found })
}

fn read_if_any(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        content => content.map(Some),
    }
}

fn parse(content: Vec<u8>) -> (Option<SpinWheel>, Found) {
    let Ok(text) = String::from_utf8(content) else {
        return (None, Found::Damaged);
    };
    match SpinWheel::from_json(&text) {
        Ok(Loaded { wheel, repaired }) => {
            let found = if repaired {
                Found::Repaired
            } else {
                Found::Fine
            };
            (Some(wheel), found)
        }
        Err(LoadError::NewerVersion) => (None, Found::Newer),
        Err(LoadError::Broken) => (None, Found::Damaged),
    }
}

fn retry<T>(tries: u32, mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..tries {
        if let Ok(done) = act() {
            return Ok(done);
        }
        std::thread::sleep(TRY_AGAIN);
    }
    act()
}

impl Stored {
    /// Keeps a copy of a file that is not fully usable. Call it once the user
    /// can see the notice.
    pub fn settle(self) -> Settled {
        let Some(path) = self.path else {
            return Settled {
                notice: "Windows did not name a folder for saved data. Changes will not be saved."
                    .into(),
                ..Settled::default()
            };
        };
        let file = path.display();
        let (notice, save) = match self.found {
            Found::Fine => (String::new(), true),
            Found::Repaired => match copy_aside(&path) {
                Ok(copy) => (
                    format!(
                        "Parts of your saved wheel could not be read. They were left out or set \
                         to defaults. The original file is kept as {}",
                        copy.display()
                    ),
                    true,
                ),
                Err(e) => (
                    format!(
                        "Parts of your saved wheel could not be read, and the file could not be \
                         copied ({e}). It stays as it is, so changes will not be saved: {file}"
                    ),
                    false,
                ),
            },
            Found::Damaged => match move_aside(&path) {
                Ok(old) => (
                    format!(
                        "Your saved wheel could not be read, so here are the sample items. The \
                         old file is kept as {}",
                        old.display()
                    ),
                    true,
                ),
                Err(e) => (
                    format!(
                        "Your saved wheel could not be read or renamed ({e}). It stays as it is, \
                         so changes will not be saved: {file}"
                    ),
                    false,
                ),
            },
            Found::Newer => (
                format!(
                    "Your wheel was saved by a newer version of Spin Wheel. The file stays as it \
                     is, so changes will not be saved: {file}"
                ),
                false,
            ),
            Found::Unopened(ref e) => (
                format!(
                    "Your saved wheel could not be opened ({e}), so here are the sample items. \
                     The file stays as it is, so changes will not be saved. Close other programs \
                     that use it, then start the app again: {file}"
                ),
                false,
            ),
        };
        Settled {
            notice,
            changed: save && matches!(self.found, Found::Repaired),
            path: save.then_some(path),
        }
    }
}

/// An unused name beside `path`.
fn spare_name(path: &Path) -> io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let spare = path.with_file_name(format!("wheel-damaged-{n}.json"));
        match fs::symlink_metadata(&spare) {
            Ok(_) => n += 1,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(spare),
            Err(e) => return Err(e),
        }
    }
}

fn move_aside(path: &Path) -> io::Result<PathBuf> {
    let spare = spare_name(path)?;
    fs::rename(path, &spare)?;
    Ok(spare)
}

fn copy_aside(path: &Path) -> io::Result<PathBuf> {
    let content = fs::read(path)?;
    let spare = spare_name(path)?;
    create(&spare, |file| file.write_all(&content))?;
    Ok(spare)
}

/// A new file, complete on disk or not there at all.
fn create(path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let filled = fill(&mut file).and_then(|()| file.sync_all());
    drop(file);
    filled.inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

/// Replaces the file in one step.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let temp = write_temp(path, text)?;
    retry(TRIES, || fs::rename(&temp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// The new content beside `path`, complete on disk.
fn write_temp(path: &Path, text: &str) -> io::Result<PathBuf> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    // Two running copies must not share it.
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = File::create(&temp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    Ok(temp)
}

/// Writes on its own thread, so that a slow disk does not hold up the window.
pub struct Saver {
    texts: Sender<String>,
    results: Receiver<io::Result<()>>,
    thread: JoinHandle<()>,
    #[cfg(test)]
    requests: std::cell::Cell<u32>,
}

impl Saver {
    /// `current` is the text that needs no saving. `done` runs on the thread
    /// after each save, when its result is ready.
    pub fn start(
        path: PathBuf,
        mut current: Option<String>,
        done: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (texts, queue) = channel::<String>();
        let (sender, results) = channel();
        let work = move || {
            while let Ok(text) = queue.recv() {
                let text = queue.try_iter().last().unwrap_or(text);
                let result = if current.as_ref() == Some(&text) {
                    Ok(())
                } else {
                    write(&path, &text).inspect(|()| current = Some(text))
                };
                let _ = sender.send(result);
                done();
            }
        };
        Ok(Self {
            texts,
            results,
            thread: std::thread::Builder::new().spawn(work)?,
            #[cfg(test)]
            requests: std::cell::Cell::default(),
        })
    }

    #[cfg(test)]
    pub fn requests(&self) -> u32 {
        self.requests.get()
    }

    pub fn save(&self, text: String) {
        #[cfg(test)]
        self.requests.update(|n| n + 1);
        let _ = self.texts.send(text);
    }

    /// Outcome of the latest save since the last call.
    pub fn result(&self) -> Option<io::Result<()>> {
        self.results.try_iter().last()
    }

    /// Waits for the saves to end. Outcome of the last one, if not yet seen.
    pub fn finish(self) -> Option<io::Result<()>> {
        drop(self.texts);
        if self.thread.join().is_err() {
            return Some(Err(io::Error::other("saving stopped unexpectedly")));
        }
        self.results.try_iter().last()
    }
}

/// The app's own folder in the user's roaming data.
#[cfg(windows)]
pub fn folder() -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };

    // SAFETY: the returned string is NUL-terminated and freed once.
    let data = unsafe {
        let name = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, None).ok()?;
        let data = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.as_ptr().cast_const().cast()));
        data
    };
    Some(PathBuf::from(data).join("spin-wheel"))
}

#[cfg(not(windows))]
pub fn folder() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tempfile::{TempDir, tempdir};

    use super::*;

    fn wheel() -> SpinWheel {
        SpinWheel::with_names(["a", "b"])
    }

    fn files(dir: &TempDir) -> Vec<String> {
        let each = fs::read_dir(dir).unwrap();
        let mut names: Vec<String> = each
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    struct Start {
        wheel: Option<SpinWheel>,
        notice: String,
        path: Option<PathBuf>,
        changed: bool,
    }

    fn load(folder: Option<PathBuf>) -> Start {
        let (wheel, stored) = read(folder);
        let Settled {
            notice,
            path,
            changed,
        } = stored.settle();
        Start {
            wheel,
            notice,
            path,
            changed,
        }
    }

    fn load_in(dir: &TempDir) -> Start {
        load(Some(dir.path().into()))
    }

    #[test]
    fn first_run_has_samples_and_no_file() {
        let dir = tempdir().unwrap();
        let start = load(Some(dir.path().join("new")));
        assert!(start.wheel.is_none() && start.notice.is_empty() && !start.changed);
        assert_eq!(start.path, Some(dir.path().join("new").join(FILE)));
        assert!(files(&dir).is_empty());
    }

    #[test]
    fn a_saved_wheel_is_loaded() {
        let dir = tempdir().unwrap();
        for wheel in [wheel(), SpinWheel::default()] {
            write(&dir.path().join(FILE), &wheel.to_json()).unwrap();
            let start = load_in(&dir);
            assert_eq!(start.wheel.unwrap().items(), wheel.items());
            assert!(start.notice.is_empty() && !start.changed);
            assert_eq!(files(&dir), [FILE]);
        }
    }

    #[test]
    fn unreadable_files_are_kept_under_new_names() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let good = wheel().to_json();
        let contents: [&[u8]; 4] = [b"", b"\xff\xfe", b"{", &good.as_bytes()[..good.len() / 2]];
        for (i, content) in contents.into_iter().enumerate() {
            fs::write(&path, content).unwrap();
            let start = load_in(&dir);
            assert!(start.wheel.is_none() && start.path.is_some());
            let old = dir.path().join(format!("wheel-damaged-{}.json", i + 1));
            assert!(start.notice.contains(old.to_str().unwrap()));
            assert_eq!(fs::read(old).unwrap(), content);
            assert!(!path.exists());
        }
        assert_eq!(files(&dir).len(), contents.len());
    }

    #[test]
    fn a_partly_invalid_file_is_copied_first() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let older = dir.path().join("wheel-damaged-1.json");
        let text = wheel().to_json().replace(r#""a""#, "3");
        fs::write(&path, &text).unwrap();
        fs::write(&older, "older").unwrap();
        let start = load_in(&dir);
        assert_eq!(start.wheel.unwrap().items().len(), 1);
        assert!(start.changed && start.path.is_some());
        let copy = dir.path().join("wheel-damaged-2.json");
        assert!(start.notice.contains(copy.to_str().unwrap()));
        assert_eq!(fs::read_to_string(copy).unwrap(), text);
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        assert_eq!(fs::read_to_string(older).unwrap(), "older");
    }

    #[test]
    fn a_newer_file_is_left_alone() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, r#"{"version": 2}"#).unwrap();
        let start = load_in(&dir);
        assert!(start.wheel.is_none() && start.path.is_none());
        assert!(start.notice.contains("newer") && start.notice.contains(path.to_str().unwrap()));
        assert_eq!(files(&dir), [FILE]);
        assert_eq!(fs::read_to_string(path).unwrap(), r#"{"version": 2}"#);
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_not_damaged() {
        let dir = tempdir().unwrap();
        // A folder cannot be read as a file.
        fs::create_dir(dir.path().join(FILE)).unwrap();
        let started = Instant::now();
        let start = load_in(&dir);
        assert!((500..5000).contains(&started.elapsed().as_millis()));
        assert!(start.wheel.is_none() && start.path.is_none());
        assert!(start.notice.contains("could not be opened"));
        assert_eq!(files(&dir), [FILE]);

        let start = load(None);
        assert!(start.path.is_none() && start.notice.contains("not be saved"));
    }

    #[test]
    fn a_file_that_opens_late_is_read() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::create_dir(&path).unwrap();
        let free = std::thread::spawn({
            let path = path.clone();
            move || {
                std::thread::sleep(TRY_AGAIN * 3 / 2);
                fs::remove_dir(&path).unwrap();
                write(&path, &wheel().to_json()).unwrap();
            }
        });
        // Until then there is a moment without a file, as on a first run.
        let start = loop {
            let start = load_in(&dir);
            if start.wheel.is_some() {
                break start;
            }
            assert!(start.path.is_some(), "{}", start.notice);
        };
        free.join().unwrap();
        assert!(start.notice.is_empty() && start.path.is_some());
    }

    #[test]
    fn reading_changes_nothing_on_disk() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        for text in ["{", &wheel().to_json().replace(r#""a""#, "3")] {
            fs::write(&path, text).unwrap();
            let _ = read(Some(dir.path().into()));
            assert_eq!(files(&dir), [FILE]);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
    }

    /// The file fits into the longest path, the name of a copy does not.
    #[cfg(target_os = "linux")]
    #[test]
    fn nothing_is_saved_when_the_old_file_cannot_be_kept() {
        let dir = tempdir().unwrap();
        let mut folder = dir.path().to_path_buf();
        while folder.as_os_str().len() < 4082 {
            let left = 4082 - folder.as_os_str().len() - 1;
            folder.push("x".repeat(if left > 200 { 100 } else { left }));
        }
        fs::create_dir_all(&folder).unwrap();
        for (text, loaded) in [
            (wheel().to_json().replace(r#""a""#, "3"), true),
            ("{".into(), false),
        ] {
            fs::write(folder.join(FILE), &text).unwrap();
            let start = load(Some(folder.clone()));
            assert_eq!(start.wheel.is_some(), loaded);
            assert!(start.path.is_none() && !start.changed);
            assert!(start.notice.contains("changes will not be saved"));
            assert_eq!(fs::read_to_string(folder.join(FILE)).unwrap(), text);
        }
    }

    #[test]
    fn a_partial_copy_is_deleted() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("copy");
        let failed = create(&path, |file| {
            file.write_all(b"half")?;
            Err(io::Error::other("disk full"))
        });
        assert!(failed.is_err() && files(&dir).is_empty());
        create(&path, |file| file.write_all(b"whole")).unwrap();
        // Not the file of someone else.
        assert!(create(&path, |file| file.write_all(b"new")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "whole");
    }

    #[test]
    fn replacing_a_held_file_is_retried() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        // A folder with content cannot be replaced.
        fs::create_dir_all(path.join("x")).unwrap();
        let saver = Saver::start(path.clone(), None, || {}).unwrap();
        saver.save("new".into());
        let free = std::thread::spawn({
            let path = path.clone();
            move || {
                std::thread::sleep(TRY_AGAIN * 5 / 2);
                fs::remove_dir_all(path).unwrap();
            }
        });
        // As on exit.
        assert!(saver.finish().unwrap().is_ok());
        free.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(files(&dir), [FILE]);
    }

    #[test]
    fn an_interrupted_write_leaves_the_old_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        write(&path, "old").unwrap();
        let temp = write_temp(&path, "new").unwrap();
        assert_eq!(temp.parent(), path.parent());
        assert_eq!(fs::read_to_string(&temp).unwrap(), "new");
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        // The old file is replaced, never written to.
        let link = dir.path().join("link");
        fs::hard_link(&path, &link).unwrap();
        write(&path, "newer").unwrap();
        assert_eq!(fs::read_to_string(&link).unwrap(), "old");
        assert_eq!(fs::read_to_string(&path).unwrap(), "newer");
        assert_eq!(files(&dir), ["link", FILE]);
    }

    #[test]
    fn a_failed_write_cleans_up() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("x"), "").unwrap();
        assert!(write(&path, "new").is_err());
        assert_eq!(files(&dir), [FILE]);
    }

    #[test]
    fn saver_skips_what_is_already_saved() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let start = || Saver::start(path.clone(), Some("a".into()), || {}).unwrap();
        let saver = start();
        saver.save("a".into());
        assert!(saver.finish().unwrap().is_ok());
        assert!(files(&dir).is_empty());
        let saver = start();
        for text in ["b", "a", "c"] {
            saver.save(text.into());
        }
        assert!(saver.finish().unwrap().is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), "c");
        assert!(start().finish().is_none());
    }
}
