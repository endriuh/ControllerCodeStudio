//! Local history: previous versions of project files, also without Git.
//!
//! The versions lie next to the program settings, in `history/<path hash>`, so they survive deleting the file and do not get into the
//! repository.

use crate::app::{App, Msg};
use crate::dialogs::{self, Dialog};
use crate::settings::write_atomic;
use egui::{Align, Button, Key, Layout, Modifiers, RichText, ScrollArea, Ui, vec2};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Larger files have no history.
const MAX_SIZE: usize = 1 << 20;
/// The most versions of a single file.
const MAX_VERSIONS: usize = 100;
/// The most files stored when deleting a folder.
const MAX_DELETED: usize = 2000;
const MAX_AGE_MS: u64 = 30 * 24 * 3600 * 1000;
/// Autosave runs every moment, so ordinary saves from this time are merged into one version.
const MERGE_MS: u64 = 60_000;
/// A save shorter by this many bytes does not replace the previous one: it may have deleted needed code.
const MAX_LOSS: u64 = 500;
/// The file with the path that the history directory concerns.
const PATH: &str = "path";

/// Background cleanup must not remove a directory in which a version is just being created.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An ordinary save in the editor.
    Saved,
    /// Content created outside the editor.
    Outside,
    /// The state from before restoring, loading from disk or deleting.
    Before,
}

impl Kind {
    fn letter(self) -> &'static str {
        match self {
            Self::Saved => "s",
            Self::Outside => "o",
            Self::Before => "b",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Saved => tr!("history.saved"),
            Self::Outside => tr!("history.outside"),
            Self::Before => tr!("history.before"),
        }
    }
}

/// The name for the data of a file. It must be the same in every version of the program, so it is computed by FNV-1a and not by
/// `DefaultHasher`.
pub(crate) fn path_hash(path: &Path) -> String {
    let hash = path.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    /// Milliseconds of the Unix epoch.
    pub time: u64,
    pub kind: Kind,
    file: PathBuf,
}

impl Version {
    fn new(dir: &Path, time: u64, kind: Kind) -> Self {
        Self { time, kind, file: dir.join(format!("{time}-{}", kind.letter())) }
    }

    fn parse(file: PathBuf) -> Option<Self> {
        let (time, kind) = file.file_name()?.to_str()?.split_once('-')?;
        let kind = [Kind::Saved, Kind::Outside, Kind::Before].into_iter().find(|k| k.letter() == kind)?;
        Some(Self { time: time.parse().ok()?, kind, file })
    }

    /// The content with the same line endings as in the file.
    pub fn text(&self) -> Option<String> {
        std::fs::read_to_string(&self.file).ok()
    }

    /// Date and time in the computer's time zone.
    fn date(&self) -> String {
        let time = chrono::DateTime::from_timestamp_millis(self.time as i64).unwrap_or_default();
        time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Versions from a directory, from the oldest.
fn list(dir: &Path) -> Vec<Version> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut v: Vec<_> = files.filter_map(|e| Version::parse(e.path())).collect();
    v.sort_by_key(|v| v.time);
    v
}

/// The directory with the history of all files.
#[derive(Clone, Debug)]
pub struct Store(PathBuf);

impl Store {
    pub fn new(settings_dir: &Path) -> Self {
        Self(settings_dir.join("history"))
    }

    fn dir(&self, path: &Path) -> PathBuf {
        self.0.join(path_hash(path))
    }

    /// Versions of a file, from the newest.
    pub fn versions(&self, path: &Path) -> Vec<Version> {
        let mut v = list(&self.dir(path));
        v.reverse();
        v
    }

    /// Adds a version if it differs from the last one. An error must not prevent saving the file itself, so it is ignored.
    pub fn record(&self, path: &Path, text: &str, kind: Kind) {
        let _ = self.record_at(path, text, kind, now());
    }

    fn record_at(&self, path: &Path, text: &str, kind: Kind, now: u64) -> std::io::Result<()> {
        if text.len() > MAX_SIZE {
            return Ok(());
        }
        let _lock = lock();
        let dir = self.dir(path);
        let mut old = list(&dir);
        if let Some(last) = old.last() {
            if std::fs::read(&last.file).is_ok_and(|t| t == text.as_bytes()) {
                // This version must no longer disappear at the next autosave.
                if kind == Kind::Before && last.kind == Kind::Saved {
                    std::fs::rename(&last.file, Version::new(&dir, last.time, kind).file)?;
                }
                return Ok(());
            }
        } else {
            self.create(&dir, path)?;
        }
        let time = old.last().map_or(now, |v| now.max(v.time + 1));
        write_atomic(&Version::new(&dir, time, kind).file, text.as_bytes())?;
        if let [.., previous, last] = &old[..]
            && kind == Kind::Saved
            && last.kind == Kind::Saved
            && time - previous.time < MERGE_MS
            && std::fs::metadata(&last.file).is_ok_and(|m| m.len() <= text.len() as u64 + MAX_LOSS)
        {
            std::fs::remove_file(&last.file)?;
            old.pop();
        }
        for v in &old[..(old.len() + 1).saturating_sub(MAX_VERSIONS)] {
            std::fs::remove_file(&v.file)?;
        }
        Ok(())
    }

    fn create(&self, dir: &Path, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        // Project files, e.g. `sdkconfig`, may contain passwords.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700))?;
        }
        write_atomic(&dir.join(PATH), path.to_string_lossy().as_bytes())
    }

    /// Stores the content from disk before a save replaces it.
    pub fn record_disk(&self, path: &Path, kind: Kind) {
        if std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_SIZE as u64)
            && let Ok(text) = std::fs::read_to_string(path)
            && !text.contains('\0')
        {
            self.record(path, &text, kind);
        }
    }

    /// Stores a file being deleted or the files of a folder, without build results and downloaded components.
    pub fn record_tree(&self, path: &Path) {
        let mut left = MAX_DELETED;
        self.walk(path, &mut left);
    }

    fn walk(&self, path: &Path, left: &mut usize) {
        // Deleting a link does not delete the file it points to.
        if *left == 0 || path.is_symlink() {
            return;
        }
        if !path.is_dir() {
            *left -= 1;
            return self.record_disk(path, Kind::Before);
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with('.') || name == "managed_components" || path.join("CMakeCache.txt").exists() {
            return;
        }
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            self.walk(&e.path(), left);
        }
    }

    /// History directories and the paths of the files they concern.
    fn entries(&self) -> Vec<(PathBuf, PathBuf)> {
        let dirs = std::fs::read_dir(&self.0).into_iter().flatten().flatten().map(|e| e.path());
        dirs.filter_map(|d| std::fs::read_to_string(d.join(PATH)).ok().map(|p| (d, p.into()))).collect()
    }

    /// Moves the history of a file or a whole folder after renaming.
    pub fn moved(&self, from: &Path, to: &Path) {
        let _lock = lock();
        for (dir, path) in self.entries() {
            let Ok(rest) = path.strip_prefix(from) else { continue };
            let new = if rest.as_os_str().is_empty() { to.to_owned() } else { to.join(rest) };
            let target = self.dir(&new);
            // There may have been another file under the new name earlier: its versions stay.
            if self.create(&target, &new).is_err() {
                continue;
            }
            for v in list(&dir) {
                let _ = std::fs::rename(&v.file, Version::new(&target, v.time, v.kind).file);
            }
            remove_empty(&dir);
        }
    }

    /// Files of a folder that no longer exist and the time of their last version in seconds; from the most recently deleted.
    pub fn deleted(&self, dir: &Path) -> Vec<(PathBuf, u64)> {
        let gone = self.entries().into_iter().filter(|(_, p)| p.starts_with(dir) && !p.exists());
        let mut v: Vec<_> = gone.filter_map(|(d, p)| Some((p, list(&d).last()?.time / 1000))).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }

    /// Removes old versions.
    pub fn clean(&self) {
        self.clean_before(now().saturating_sub(MAX_AGE_MS));
    }

    fn clean_before(&self, oldest: u64) {
        for (dir, _) in self.entries() {
            let _lock = lock();
            for v in list(&dir).iter().filter(|v| v.time < oldest) {
                let _ = std::fs::remove_file(&v.file);
            }
            remove_empty(&dir);
        }
    }
}

/// Removes a history directory that has no versions left.
fn remove_empty(dir: &Path) {
    if list(dir).is_empty() {
        let _ = std::fs::remove_file(dir.join(PATH));
        let _ = std::fs::remove_dir(dir);
    }
}

// ------------------------------------------------------------ windows

pub enum Window {
    File(FileHistory),
    /// Deleted files of a folder; `None` while the search is running.
    Deleted { dir: PathBuf, files: Option<Vec<(PathBuf, u64)>> },
}

pub struct FileHistory {
    pub path: PathBuf,
    pub versions: Vec<Version>,
    pub selected: usize,
    /// The preview of the selected version, and its file and the text version in the editor it was made for.
    shown: Option<((PathBuf, Option<i64>), Preview)>,
    /// Show the selected row.
    scroll: bool,
    error: Option<String>,
}

enum Preview {
    /// Differences from the current text; empty when there are none.
    Diff(Vec<String>),
    /// The whole content of a deleted file.
    Text(Vec<String>),
    Unreadable,
}

impl App {
    pub fn local_history(&self) -> Store {
        Store::new(&self.settings.dir)
    }

    /// The window with the versions of a file. An existing file is opened, because we compare with the text in the editor.
    pub fn history_dialog(&mut self, path: &Path) {
        if path.exists() && !self.open_file(path) {
            return;
        }
        let doc = self.doc().filter(|_| path.exists());
        if doc.is_some_and(|d| d.readonly) {
            return;
        }
        let path = doc.map_or_else(|| path.to_owned(), |d| d.path.clone());
        let versions = self.local_history().versions(&path);
        // The newest version is usually the current text, so we select the first different one.
        let current = doc.map(|d| d.text.as_str());
        let differs = |v: &Version| v.text().is_some_and(|t| Some(t.replace("\r\n", "\n").as_str()) != current);
        let selected = versions.iter().take(3).position(differs).unwrap_or(0);
        self.dialog = Some(Dialog::History(Box::new(Window::File(FileHistory { path, versions, selected, shown: None, scroll: true, error: None }))));
    }

    /// The window with the deleted files of a folder.
    pub fn deleted_dialog(&mut self, dir: &Path) {
        self.dialog = Some(Dialog::History(Box::new(Window::Deleted { dir: dir.to_owned(), files: None })));
        let (store, dir) = (self.local_history(), dir.to_owned());
        self.job(move || {
            let files = store.deleted(&dir);
            Msg::Deleted(dir, files)
        });
    }

    /// Restores a version in the editor and on disk. The replaced text stays in the history.
    fn restore_version(&mut self, path: &Path, v: &Version) -> Result<(), String> {
        let text = v.text().ok_or_else(|| tr!("history.unreadable"))?;
        if let Some(d) = self.docs.iter_mut().find(|d| d.path == path) {
            d.check_disk();
            if d.conflict.is_some() {
                return Err(tr!("app.resolve_conflict_first").into());
            }
            d.keep();
            d.refocus();
            if let Some(e) = self.write_changes(vec![(path.to_owned(), text)]).into_iter().next() {
                return Err(e);
            }
        } else {
            let dir = path.parent().unwrap_or(path);
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            crate::new_item::write_new(path, &text)?;
            self.tree_cache.clear();
            dialogs::show_created(self, dir, &[path.to_owned()]);
        }
        self.toast(tr!("history.restored", file = path.file_name().unwrap_or_default().to_string_lossy(), date = v.date()), false);
        Ok(())
    }
}

/// Shows the window; returns it if it is to stay open.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    ui.set_width(780.0);
    let height = (ui.ctx().content_rect().height() - 280.0).clamp(150.0, 440.0);
    let keep = match &mut *w {
        Window::File(f) => file_window(app, ui, f, height),
        Window::Deleted { dir, files } => deleted_window(app, ui, dir, files.as_deref(), height),
    };
    keep.then_some(w)
}

fn deleted_window(app: &mut App, ui: &mut Ui, dir: &Path, files: Option<&[(PathBuf, u64)]>, height: f32) -> bool {
    dialogs::title(ui, tr!("history.deleted_title"));
    ui.weak(dir.display().to_string());
    ui.add_space(6.0);
    let Some(files) = files else {
        ui.spinner();
        return true;
    };
    if files.is_empty() {
        ui.weak(tr!("history.no_deleted"));
        return true;
    }
    let mut chosen = None;
    crate::ui::compact_rows(ui);
    let row = ui.spacing().interact_size.y.max(16.0 + 2.0 * ui.spacing().button_padding.y);
    // The window remembers the height from before the list was loaded, so without a minimum height the list would be cut off.
    ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink(false).show_rows(ui, row, files.len(), |ui, rows| {
        for (path, time) in &files[rows] {
            let name = path.strip_prefix(dir).unwrap_or(path).display().to_string();
            let icon = crate::icons::Icon::file(&path.file_name().unwrap_or_default().to_string_lossy()).atom();
            let b = Button::selectable(false, (icon, name)).right_text(RichText::new(crate::ui::ago(*time)).weak().small());
            if ui.add(b.min_size(vec2(ui.available_width(), row))).clicked() {
                chosen = Some(path);
            }
        }
    });
    if let Some(path) = chosen {
        app.history_dialog(path);
    }
    chosen.is_none()
}

fn file_window(app: &mut App, ui: &mut Ui, w: &mut FileHistory, height: f32) -> bool {
    dialogs::title(ui, tr!("history.title"));
    ui.weak(w.path.strip_prefix(app.dir()).unwrap_or(&w.path).display().to_string()).on_hover_text(w.path.display().to_string());
    ui.add_space(6.0);
    // Autosave may have merged versions while the window was open.
    if w.versions.get(w.selected).is_some_and(|v| !v.file.exists()) {
        w.versions = app.local_history().versions(&w.path);
        w.selected = w.selected.min(w.versions.len().saturating_sub(1));
    }
    let count = w.versions.len();
    if count == 0 {
        ui.weak(tr!("history.empty"));
        return true;
    }
    let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let (down, up) = (key(Key::ArrowDown), key(Key::ArrowUp));
    if down || up {
        w.selected = (w.selected + usize::from(down) + if up { count - 1 } else { 0 }) % count;
        w.scroll = true;
    }

    let version = w.versions[w.selected].clone();
    let doc = app.docs.iter().find(|d| d.path == w.path);
    let shown_for = (version.file.clone(), doc.map(|d| d.rev));
    if w.shown.as_ref().is_none_or(|s| s.0 != shown_for) {
        let lines = |t: &str| t.lines().map(str::to_owned).collect();
        let preview = match (version.text().map(|t| t.replace("\r\n", "\n")), doc) {
            (None, _) => Preview::Unreadable,
            (Some(t), None) => Preview::Text(lines(&t)),
            (Some(t), Some(d)) => Preview::Diff(crate::changes::unified(&t, &d.text)),
        };
        w.shown = Some((shown_for, preview));
    }
    let Some((_, preview)) = &w.shown else { return true };

    let selected = w.selected;
    let scroll = std::mem::take(&mut w.scroll);
    // A fixed height: a vertical line takes all the available one.
    let columns = Layout::left_to_right(Align::Min);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), columns, |ui| {
        ui.allocate_ui_with_layout(vec2(245.0, height), Layout::top_down(Align::Min), |ui| {
            ScrollArea::vertical().id_salt("history-versions").max_height(height).auto_shrink(false).show(ui, |ui| {
                crate::ui::compact_rows(ui);
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, v) in w.versions.iter().enumerate() {
                    let detail = RichText::new(format!("{}, {}", v.kind.label(), crate::ui::ago(v.time / 1000))).weak().small();
                    let r = ui
                        .vertical(|ui| {
                            let b = Button::selectable(i == selected, v.date()).min_size(vec2(ui.available_width(), 0.0));
                            let r = ui.add(b);
                            ui.horizontal(|ui| {
                                ui.add_space(ui.spacing().button_padding.x);
                                ui.label(detail);
                            });
                            r
                        })
                        .inner;
                    if scroll && i == selected {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        w.selected = i;
                    }
                }
            });
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.set_min_height(height);
            let dark = app.settings.dark;
            let rest = height - ui.text_style_height(&egui::TextStyle::Body) - ui.spacing().item_spacing.y;
            match preview {
                Preview::Unreadable => _ = ui.weak(tr!("history.unreadable")),
                Preview::Diff(lines) if lines.is_empty() => _ = ui.weak(tr!("history.same")),
                Preview::Diff(lines) => {
                    ui.weak(tr!("history.diff"));
                    crate::git_ui::text_lines(ui, "history-preview", lines, true, dark, rest);
                }
                Preview::Text(lines) => {
                    ui.weak(tr!("history.content"));
                    crate::git_ui::text_lines(ui, "history-preview", lines, false, dark, rest);
                }
            }
        });
    });
    let can = match preview {
        Preview::Diff(lines) => !lines.is_empty(),
        Preview::Text(_) => true,
        Preview::Unreadable => false,
    };
    dialogs::error(ui, w.error.as_ref());
    match dialogs::buttons(ui, tr!("history.restore"), can) {
        Some(true) => match app.restore_version(&w.path, &version) {
            Ok(()) => false,
            Err(e) => {
                w.error = Some(e);
                true
            }
        },
        Some(false) => false,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(s: &Store, p: &Path) -> Vec<String> {
        s.versions(p).iter().map(|v| v.text().unwrap()).collect()
    }

    #[test]
    fn frequent_saves_are_merged() {
        let t = tempfile::tempdir().unwrap();
        let (s, p) = (Store::new(t.path()), Path::new("/project/a.c"));
        let add = |text: &str, kind, time| s.record_at(p, text, kind, time).unwrap();
        add("0", Kind::Outside, 1000);
        add("1", Kind::Saved, 1000);
        add("1", Kind::Saved, 1500);
        assert_eq!(texts(&s, p), ["1", "0"]);
        add("2", Kind::Saved, 2000);
        add("3", Kind::Saved, 3000);
        assert_eq!(texts(&s, p), ["3", "0"]);
        add("4", Kind::Saved, 70_000);
        add("5", Kind::Saved, 71_000);
        // More than a minute passed between “3” and “5”, so the intermediate versions stay too.
        assert_eq!(texts(&s, p), ["5", "4", "3", "0"]);
        add("6", Kind::Saved, 72_000);
        assert_eq!(texts(&s, p), ["6", "4", "3", "0"]);
    }

    #[test]
    fn important_versions_are_not_merged() {
        let t = tempfile::tempdir().unwrap();
        let (s, p) = (Store::new(t.path()), Path::new("/project/a.c"));
        let add = |text: &str, kind, time| s.record_at(p, text, kind, time).unwrap();
        let long = "x".repeat(1000);
        add("0", Kind::Saved, 1000);
        add(&long, Kind::Saved, 2000);
        // A large fragment deleted.
        add("1", Kind::Saved, 3000);
        assert_eq!(texts(&s, p), ["1", &long, "0"]);
        // The version from before restoring, already saved earlier.
        add("1", Kind::Before, 4000);
        add("2", Kind::Saved, 5000);
        assert_eq!(texts(&s, p), ["2", "1", &long, "0"]);
        assert_eq!(s.versions(p)[1].kind, Kind::Before);
        add(&"x".repeat(MAX_SIZE + 1), Kind::Before, 6000);
        assert_eq!(s.versions(p).len(), 4);
    }

    #[test]
    fn number_and_age_are_limited() {
        let t = tempfile::tempdir().unwrap();
        let (s, p) = (Store::new(t.path()), Path::new("/project/a.c"));
        for i in 0..MAX_VERSIONS as u64 + 5 {
            s.record_at(p, &i.to_string(), Kind::Before, i * 10).unwrap();
        }
        let all = texts(&s, p);
        assert_eq!((all.len(), all.last().unwrap().as_str()), (MAX_VERSIONS, "5"));
        s.clean_before(1000);
        assert_eq!(texts(&s, p), ["104", "103", "102", "101", "100"]);
        s.clean();
        assert!(s.versions(p).is_empty() && !s.dir(p).exists());
    }

    #[test]
    fn history_follows_renamed_and_deleted_files() {
        let t = tempfile::tempdir().unwrap();
        let s = Store::new(&t.path().join("cfg"));
        let root = t.path().join("project");
        let old = root.join("drv/a.c");
        std::fs::create_dir_all(root.join("drv/build")).unwrap();
        std::fs::write(&old, "a\r\n").unwrap();
        std::fs::write(root.join("drv/b.bin"), [0xFF, 0, 1]).unwrap();
        std::fs::write(root.join("drv/build/CMakeCache.txt"), "x").unwrap();
        s.record_tree(&root.join("drv"));
        assert_eq!(s.entries().len(), 1);
        assert!(s.deleted(&root).is_empty());

        // There already was another file under the new name.
        let new = root.join("led/a.c");
        s.record_at(&new, "old", Kind::Before, 10).unwrap();
        std::fs::rename(root.join("drv"), root.join("led")).unwrap();
        s.moved(&root.join("drv"), &root.join("led"));
        assert_eq!(texts(&s, &new), ["a\r\n", "old"]);
        assert!(s.versions(&old).is_empty() && s.deleted(&root).is_empty());

        std::fs::remove_dir_all(root.join("led")).unwrap();
        assert_eq!(s.deleted(&root).iter().map(|d| &d.0).collect::<Vec<_>>(), [&new]);
        assert!(s.deleted(&root.join("main")).is_empty());
    }
}
