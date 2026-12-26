//! The current wheel and the wheels saved for reuse on disk.

use std::cell::Cell;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use spin_wheel_core::{LoadError, SavedWheels, SpinWheel};

/// A file of the app, and how messages speak of it.
struct Kind {
    /// Without the extension.
    name: &'static str,
    content: &'static str,
    /// What there is instead of content that cannot be read.
    instead: &'static str,
    /// What follows when the file has to stay as it is.
    unsaved: &'static str,
    without_folder: &'static str,
}

const WHEEL: Kind = Kind {
    name: "wheel",
    content: "wheel",
    instead: "here are the sample items",
    unsaved: "changes will not be saved",
    without_folder: "Windows did not name a folder for saved data. Changes will not be saved.",
};
const WHEELS: Kind = Kind {
    name: "saved-wheels",
    content: "list of wheels",
    instead: "the list is empty",
    unsaved: "you cannot save or delete wheels",
    // The other message says enough.
    without_folder: "",
};

/// Tries to open a file that another program holds, or to replace it.
const TRIES: u32 = 10;
const TRY_AGAIN: Duration = Duration::from_millis(100);

enum Found {
    Fine,
    /// No file, or a folder that is offline.
    Missing,
    Repaired,
    Damaged,
    Newer,
    Unopened(io::Error),
}

/// The file as it was found. Nothing on disk changes before
/// [`settle`](Self::settle).
pub struct Stored {
    kind: &'static Kind,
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
    /// No file is there, so the first save must not replace one.
    pub new: bool,
    /// The file does not match what was read yet.
    pub changed: bool,
}

/// What was read, and whether parts of it were invalid.
type Parsed<T> = Result<(T, bool), LoadError>;

/// Reads the wheel saved in `folder`; no wheel stands for the sample items.
/// Takes a second if the file cannot be opened.
pub fn read(folder: Option<PathBuf>) -> (Option<SpinWheel>, Stored) {
    read_with(folder, &WHEEL, parse_wheel, read_if_any)
}

/// Like [`read`], for the wheels saved for reuse.
pub fn read_wheels(folder: Option<PathBuf>) -> (Option<SavedWheels>, Stored) {
    let parse = |text: &str| SavedWheels::from_json(text).map(|l| (l.wheels, l.repaired));
    read_with(folder, &WHEELS, parse, read_if_any)
}

fn parse_wheel(text: &str) -> Parsed<SpinWheel> {
    SpinWheel::from_json(text).map(|l| (l.wheel, l.repaired))
}

fn read_with<T>(
    folder: Option<PathBuf>,
    kind: &'static Kind,
    parse: impl FnOnce(&str) -> Parsed<T>,
    mut open: impl FnMut(&Path) -> io::Result<Option<Vec<u8>>>,
) -> (Option<T>, Stored) {
    let path = folder.map(|f| f.join(format!("{}.json", kind.name)));
    let (content, found) = match &path {
        None => (None, Found::Fine),
        Some(path) => match retry(TRIES, || open(path)) {
            Ok(None) => (None, Found::Missing),
            Ok(Some(content)) => understand(content, parse),
            Err(e) => (None, Found::Unopened(e)),
        },
    };
    (content, Stored { kind, path, found })
}

fn read_if_any(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        content => content.map(Some),
    }
}

fn understand<T>(content: Vec<u8>, parse: impl FnOnce(&str) -> Parsed<T>) -> (Option<T>, Found) {
    let Ok(text) = String::from_utf8(content) else {
        return (None, Found::Damaged);
    };
    match parse(&text) {
        Ok((content, true)) => (Some(content), Found::Repaired),
        Ok((content, false)) => (Some(content), Found::Fine),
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
        let Kind {
            content,
            instead,
            unsaved,
            without_folder,
            ..
        } = self.kind;
        let Some(path) = self.path else {
            return Settled {
                notice: without_folder.to_string(),
                ..Settled::default()
            };
        };
        let file = path.display();
        let (notice, save) = match self.found {
            Found::Fine | Found::Missing => (String::new(), true),
            Found::Repaired => match copy_aside(&path) {
                Ok(copy) => (
                    format!(
                        "Parts of your saved {content} could not be read. They were left out or set \
                         to defaults. The original file is kept as {}",
                        copy.display()
                    ),
                    true,
                ),
                Err(e) => (
                    format!(
                        "Parts of your saved {content} could not be read, and the file could not be \
                         copied ({e}). It stays as it is, so {unsaved}: {file}"
                    ),
                    false,
                ),
            },
            Found::Damaged => match move_aside(&path) {
                Ok(old) => (
                    format!(
                        "Your saved {content} could not be read, so {instead}. The \
                         old file is kept as {}",
                        old.display()
                    ),
                    true,
                ),
                Err(e) => (
                    format!(
                        "Your saved {content} could not be read or renamed ({e}). It stays as it is, \
                         so {unsaved}: {file}"
                    ),
                    false,
                ),
            },
            Found::Newer => (
                format!(
                    "Your {content} was saved by a newer version of Spin Wheel. The file stays as \
                     it is, so {unsaved}: {file}"
                ),
                false,
            ),
            Found::Unopened(ref e) => (
                format!(
                    "Your saved {content} could not be opened ({e}), so {instead}. \
                     The file stays as it is, so {unsaved}. Close other programs \
                     that use it, then start the app again: {file}"
                ),
                false,
            ),
        };
        Settled {
            notice,
            changed: save && matches!(self.found, Found::Repaired),
            new: save && matches!(self.found, Found::Missing | Found::Damaged),
            path: save.then_some(path),
        }
    }
}

/// An unused name beside `path`.
fn spare_name(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut n = 1;
    loop {
        let spare = path.with_file_name(format!("{name}-damaged-{n}.json"));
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

/// Creates the file in one step, unless there is one by now.
fn write_new(path: &Path, text: &str) -> Result<(), SaveError> {
    let temp = write_temp(path, text)?;
    let created = retry(TRIES, || match rename_new(&temp, path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        done => done.map(|()| true),
    });
    if !matches!(created, Ok(true)) {
        let _ = fs::remove_file(&temp);
    }
    if created? {
        Ok(())
    } else {
        Err(SaveError::Appeared(path.into()))
    }
}

/// Atomic; fails with `AlreadyExists` if `to` exists.
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
    use windows::core::HSTRING;

    // SAFETY: both strings are NUL-terminated and outlive the call.
    let moved = unsafe {
        MoveFileExW(
            &HSTRING::from(from),
            &HSTRING::from(to),
            MOVE_FILE_FLAGS::default(),
        )
    };
    // The low half of the HRESULT is the Win32 error.
    moved.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))
}

/// Atomic; fails with `AlreadyExists` if `to` exists.
#[cfg(not(windows))]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    let _ = fs::remove_file(from);
    Ok(())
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

#[derive(Debug)]
pub enum SaveError {
    /// A file that was not there at the start. Saving has stopped.
    Appeared(PathBuf),
    Failed(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Failed(e)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Appeared(path) => write!(
                f,
                "A saved wheel that could not be found at the start is there now. It stays as it \
                 is, so your changes since the start are not saved. Start the app again to use \
                 it: {}",
                path.display()
            ),
            Self::Failed(e) => e.fmt(f),
        }
    }
}

/// Writes on its own thread, so that a slow disk does not hold up the window.
pub struct Saver {
    texts: Sender<(u64, String)>,
    results: Receiver<(u64, Result<(), SaveError>)>,
    thread: JoinHandle<()>,
    /// The latest change to save, with an outcome, and on disk.
    asked: Cell<u64>,
    answered: Cell<u64>,
    stored: Cell<u64>,
    #[cfg(test)]
    requests: Cell<u32>,
}

impl Saver {
    /// `new` keeps the first save from replacing a file. `current` is the text
    /// that needs no saving. `done` runs on the thread
    /// after each save, when its result is ready.
    pub fn start(
        path: PathBuf,
        mut new: bool,
        mut current: Option<String>,
        done: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (texts, queue) = channel::<(u64, String)>();
        let (sender, results) = channel();
        let work = move || {
            while let Ok(first) = queue.recv() {
                let (change, text) = queue.try_iter().last().unwrap_or(first);
                let result = if current.as_ref() == Some(&text) {
                    Ok(())
                } else {
                    let written = if new {
                        write_new(&path, &text)
                    } else {
                        write(&path, &text).map_err(SaveError::from)
                    };
                    written.inspect(|()| {
                        new = false;
                        current = Some(text);
                    })
                };
                let stop = matches!(result, Err(SaveError::Appeared(_)));
                let _ = sender.send((change, result));
                done();
                if stop {
                    break;
                }
            }
        };
        Ok(Self {
            texts,
            results,
            thread: std::thread::Builder::new().spawn(work)?,
            asked: Cell::default(),
            answered: Cell::default(),
            stored: Cell::default(),
            #[cfg(test)]
            requests: Cell::default(),
        })
    }

    #[cfg(test)]
    pub fn requests(&self) -> u32 {
        self.requests.get()
    }

    /// `change` numbers the state that `text` is of, 0 if that does not matter.
    pub fn save(&self, change: u64, text: String) {
        #[cfg(test)]
        self.requests.update(|n| n + 1);
        self.asked.set(change);
        let _ = self.texts.send((change, text));
    }

    /// Outcome of the latest save since the last call.
    pub fn result(&self) -> Option<Result<(), SaveError>> {
        let seen = self.results.try_iter().inspect(|(change, result)| {
            self.answered.set(*change);
            if result.is_ok() {
                self.stored.set(*change);
            }
        });
        seen.last().map(|(_, result)| result)
    }

    /// The latest change on disk, as of the last [`result`](Self::result).
    pub fn stored(&self) -> u64 {
        self.stored.get()
    }

    /// Whether the latest change has no outcome yet.
    pub fn is_busy(&self) -> bool {
        self.asked != self.answered
    }

    /// Waits for the saves to end. Outcome of the last one, if not yet seen.
    pub fn finish(self) -> Option<Result<(), SaveError>> {
        drop(self.texts);
        if self.thread.join().is_err() {
            return Some(Err(io::Error::other("saving stopped unexpectedly").into()));
        }
        self.results.try_iter().last().map(|(_, result)| result)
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

    const FILE: &str = "wheel.json";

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
        new: bool,
        changed: bool,
    }

    fn load(folder: Option<PathBuf>) -> Start {
        start(read(folder))
    }

    fn wheels() -> SavedWheels {
        let mut wheels = SavedWheels::default();
        assert!(wheels.save("one", &wheel()) && wheels.save("two", &wheel()));
        wheels
    }

    fn start((wheel, stored): (Option<SpinWheel>, Stored)) -> Start {
        let Settled {
            notice,
            path,
            new,
            changed,
        } = stored.settle();
        Start {
            wheel,
            notice,
            path,
            new,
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
        assert!(start.new);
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
            assert!(start.notice.is_empty() && !start.changed && !start.new);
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
            assert!(start.wheel.is_none() && start.path.is_some() && start.new);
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
        assert!(start.changed && start.path.is_some() && !start.new);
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
        // A folder cannot be read as a file.
        fs::create_dir(&path).unwrap();
        for free_at in [2, TRIES] {
            let mut tries = 0;
            let open = |path: &Path| {
                tries += 1;
                if tries == free_at {
                    fs::remove_dir(path).unwrap();
                    write(path, &wheel().to_json()).unwrap();
                }
                read_if_any(path)
            };
            let folder = Some(dir.path().into());
            let start = start(read_with(folder, &WHEEL, parse_wheel, open));
            assert_eq!(tries, free_at);
            assert_eq!(start.wheel.unwrap().items().len(), 2);
            assert!(start.notice.is_empty() && start.path.is_some() && !start.new);
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
        }
    }

    #[test]
    fn the_list_of_wheels_has_its_own_file() {
        let dir = tempdir().unwrap();
        let folder = || Some(dir.path().to_path_buf());
        let path = dir.path().join("saved-wheels.json");
        let load = || {
            let (wheels, stored) = read_wheels(folder());
            (wheels, stored.settle())
        };
        let (none, settled) = load();
        assert!(none.is_none() && settled.new && settled.notice.is_empty());
        assert_eq!(settled.path, Some(path.clone()));

        write(&path, &wheels().to_json()).unwrap();
        let (back, settled) = load();
        assert_eq!(back.unwrap().to_json(), wheels().to_json());
        assert!(!settled.new && !settled.changed && settled.notice.is_empty());
        assert_eq!(files(&dir), ["saved-wheels.json"]);

        // The rest is used, the original is kept.
        let text = wheels().to_json().replace(r#""one""#, "3");
        fs::write(&path, &text).unwrap();
        let (back, settled) = load();
        assert!(back.unwrap().find("two").is_some() && settled.changed);
        let copy = dir.path().join("saved-wheels-damaged-1.json");
        assert!(settled.notice.contains(copy.to_str().unwrap()));
        assert!(
            settled
                .notice
                .starts_with("Parts of your saved list of wheels")
        );
        assert_eq!(fs::read_to_string(copy).unwrap(), text);

        fs::write(&path, "{").unwrap();
        let (none, settled) = load();
        assert!(none.is_none() && settled.new && settled.path.is_some());
        assert!(settled.notice.contains("saved-wheels-damaged-2.json"));
        assert!(!path.exists());

        fs::write(&path, r#"{"version": 2}"#).unwrap();
        let (none, settled) = load();
        assert!(none.is_none() && settled.path.is_none());
        assert!(settled.notice.contains("cannot save or delete wheels"));
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version": 2}"#);
        assert!(read(folder()).1.settle().notice.is_empty());

        assert!(read_wheels(None).1.settle().notice.is_empty());
    }

    #[test]
    fn a_file_that_appears_is_not_replaced() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let saver = Saver::start(path.clone(), true, None, || {}).unwrap();
        // Lets the first save end before the file appears again.
        saver.save(0, "first".into());
        assert!(saver.finish().unwrap().is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");

        let saver = Saver::start(path.clone(), true, None, || {}).unwrap();
        saver.save(0, "second".into());
        let (_, result) = saver.results.recv().unwrap();
        assert!(matches!(result, Err(SaveError::Appeared(p)) if p == path));
        // Saving has stopped.
        fs::remove_file(&path).unwrap();
        saver.save(0, "third".into());
        assert!(saver.finish().is_none());
        assert!(files(&dir).is_empty());
    }

    #[test]
    fn later_saves_replace_the_new_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("new").join(FILE);
        let saver = Saver::start(path.clone(), true, None, || {}).unwrap();
        for text in ["one", "two"] {
            saver.save(0, text.into());
            assert!(saver.results.recv().unwrap().1.is_ok());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        assert!(saver.finish().is_none());
    }

    #[test]
    fn only_one_of_many_creates_the_file() {
        let dir = tempdir().unwrap();
        for round in 0..50 {
            let path = dir.path().join(format!("{round}"));
            let ready = std::sync::Barrier::new(8);
            let created: Vec<String> = std::thread::scope(|scope| {
                let all: Vec<_> = (0..8)
                    .map(|i| {
                        let (path, ready) = (&path, &ready);
                        scope.spawn(move || {
                            let temp = path.with_extension(format!("{i}.tmp"));
                            fs::write(&temp, format!("{i}")).unwrap();
                            ready.wait();
                            match rename_new(&temp, path) {
                                Ok(()) => Some(format!("{i}")),
                                Err(e) => {
                                    assert_eq!(e.kind(), ErrorKind::AlreadyExists);
                                    None
                                }
                            }
                        })
                    })
                    .collect();
                all.into_iter().filter_map(|t| t.join().unwrap()).collect()
            });
            assert_eq!(created, [fs::read_to_string(&path).unwrap()]);
        }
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
        let saver = Saver::start(path.clone(), false, None, || {}).unwrap();
        saver.save(0, "new".into());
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
    fn saver_tells_which_change_is_on_disk() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let (sender, done) = channel();
        let saver = Saver::start(path.clone(), false, None, move || {
            let _ = sender.send(());
        })
        .unwrap();
        assert!(!saver.is_busy() && saver.stored() == 0);
        saver.save(1, "one".into());
        assert!(saver.is_busy());
        done.recv().unwrap();
        assert!(saver.result().unwrap().is_ok());
        assert!(!saver.is_busy() && saver.stored() == 1);
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(path.join("x")).unwrap();
        saver.save(2, "two".into());
        done.recv().unwrap();
        assert!(saver.result().unwrap().is_err());
        assert!(!saver.is_busy() && saver.stored() == 1);
        // Both outcomes are seen at once.
        fs::remove_dir_all(&path).unwrap();
        saver.save(3, "three".into());
        done.recv().unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(path.join("x")).unwrap();
        saver.save(4, "four".into());
        done.recv().unwrap();
        assert!(saver.result().unwrap().is_err());
        assert!(!saver.is_busy() && saver.stored() == 3);
    }

    #[test]
    fn saver_skips_what_is_already_saved() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(FILE);
        let start = || Saver::start(path.clone(), false, Some("a".into()), || {}).unwrap();
        let saver = start();
        saver.save(0, "a".into());
        assert!(saver.finish().unwrap().is_ok());
        assert!(files(&dir).is_empty());
        let saver = start();
        for text in ["b", "a", "c"] {
            saver.save(0, text.into());
        }
        assert!(saver.finish().unwrap().is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), "c");
        assert!(start().finish().is_none());
    }
}
