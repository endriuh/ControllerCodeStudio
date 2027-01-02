//! Renaming the whole project: its name in the files, the project directory and the paths that lead to it.

use crate::app::{App, Msg, TaskKind};
use crate::dialogs::{self, Dialog};
use crate::highlight::{Kind, Lang, is_ident, tokenize};
use crate::history::{self, Store};
use crate::project::{self, EXT, Project};
use crate::settings::write_atomic;
use crate::symbols::{PROJECT_SKIP, find_text};
use crate::text_menu::text_field;
use egui::{Key, RichText, ScrollArea, TextEdit, Ui};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 4 << 20;
const CMAKE: &str = "CMakeLists.txt";
/// Hidden directories with settings that may mention the project; the other ones belong to tools.
const HIDDEN: [&str; 5] = [".vscode", ".github", ".devcontainer", ".idea", ".settings"];
/// Files that the build creates under the name of the project.
const PRODUCTS: [&str; 7] = [".elf", ".bin", ".hex", ".eep", ".map", ".uf2", ".ccsproj"];

/// A project file that mentions the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Relative to the project directory.
    pub path: PathBuf,
    /// The number of occurrences of the name.
    pub names: usize,
    /// The number of paths to the project directory; they are always corrected.
    pub paths: usize,
    /// Whether to change the name in this file.
    pub enabled: bool,
}

pub struct Window {
    /// The `.ccsproj` file of the project.
    pub file: PathBuf,
    pub name: String,
    old: String,
    focus: bool,
    /// `None` while the files are being read.
    pub found: Option<Vec<Found>>,
    pub busy: bool,
    pub error: Option<String>,
}

/// The result of renaming. `warnings` are the files that could not be corrected.
#[derive(Debug)]
pub struct Renamed {
    pub project: Project,
    pub files: usize,
    /// The project had been configured, so it has to be configured again in the new directory.
    pub configured: bool,
    pub warnings: Vec<String>,
}

// ------------------------------------------------------------ searching

/// The paths of the project directory as they may be written in a file, also relative to the home directory.
fn spellings(dir: &Path, home: Option<&Path>) -> Vec<String> {
    let mut all = vec![dir.display().to_string()];
    if let Some(rest) = home.filter(|h| h.parent().is_some()).and_then(|h| dir.strip_prefix(h).ok()).filter(|r| !r.as_os_str().is_empty()) {
        all.extend(["~", "$HOME", "${HOME}", "$ENV{HOME}", "${env:HOME}"].map(|h| format!("{h}/{}", rest.display())));
    }
    all
}

fn in_name(b: u8) -> bool {
    is_ident(b) || b == b'-'
}

/// Places of the path `dir`, without paths that only begin or end in the same way.
fn path_places(text: &str, dir: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let ends = |end: usize| match b.get(end) {
        Some(b'.') => !b.get(end + 1).is_some_and(|c| in_name(*c)),
        c => !c.is_some_and(|c| in_name(*c)),
    };
    let starts = |start: usize| {
        let before = b[..start].iter().rposition(|c| !in_name(*c) && *c != b'.').map_or(0, |i| i + 1);
        // A compiler option may stand right before the path: `-I/home/…`.
        before == start || b[before] == b'-'
    };
    text.match_indices(dir).map(|(i, _)| i..i + dir.len()).filter(|r| starts(r.start) && ends(r.end)).collect()
}

/// Places of the project name. In code and configuration files these are only comments, strings and names of build results, because
/// the same word elsewhere may be a function, a component or an option. `known` are the names of files and directories, which stay.
fn name_places(path: &Path, text: &str, name: &str, known: &HashSet<String>, parent: &str) -> Vec<Range<usize>> {
    // Every ESP-IDF project has the `main` component, so this word says nothing about the project.
    if name.is_empty() || name == "main" {
        return vec![];
    }
    let b = text.as_bytes();
    let mut places = find_text(text, name, true, true);
    places.retain(|r| {
        if r.start > 0 && b[r.start - 1] == b'-' || b.get(r.end) == Some(&b'-') {
            return false;
        }
        let around = |stop: &dyn Fn(u8) -> bool| {
            let start = b[..r.start].iter().rposition(|c| stop(*c)).map_or(0, |i| i + 1);
            let end = b[r.end..].iter().position(|c| stop(*c)).map_or(b.len(), |i| r.end + i);
            &text[start..end]
        };
        let file = around(&|c| !in_name(c) && c != b'.');
        let word = around(&|c| c.is_ascii_whitespace() || b"\"'<>()`".contains(&c));
        // An address on the Internet or a directory outside the project does not change with the name.
        !(known.contains(file.trim_matches('.')) || word.contains("://") || word.starts_with("git@") || parent.len() > 1 && word.contains(parent))
    });
    let lang = Lang::from_path(path);
    if places.is_empty() || lang == Lang::Plain {
        return places;
    }
    let tokens = tokenize(text, lang);
    places.retain(|r| {
        let line = text[..r.start].rfind('\n').map_or(0, |i| i + 1);
        if lang == Lang::C && text[line..].trim_start().strip_prefix('#').is_some_and(|l| l.trim_start().starts_with("include")) {
            return false;
        }
        let i = tokens.partition_point(|(t, _)| t.end <= r.start);
        PRODUCTS.iter().any(|p| text[r.end..].starts_with(p)) || tokens.get(i).is_some_and(|(_, k)| matches!(k, Kind::Comment | Kind::Str))
    });
    places
}

/// Documents in which the name is ordinary text. In other files of an unknown kind, e.g. scripts, the user decides.
fn is_document(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    matches!(ext.as_str(), "" | "md" | "txt" | "rst" | "adoc") && path.file_name().is_some_and(|n| !n.eq_ignore_ascii_case("makefile"))
}

/// Files and symbolic links of the project, and the names of everything in it that contain `name`.
#[derive(Default)]
struct Tree {
    files: Vec<PathBuf>,
    links: Vec<PathBuf>,
    known: HashSet<String>,
}

impl Tree {
    fn read(root: &Path, name: &str) -> Self {
        let mut t = Self::default();
        t.walk(root, name);
        t.files.sort();
        t
    }

    fn walk(&mut self, dir: &Path, name: &str) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (path, own) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let Ok(kind) = e.file_type() else { continue };
            let project_file = path.extension().is_some_and(|e| e == EXT);
            if own.contains(name) && !project_file {
                self.known.insert(own.clone());
            }
            if kind.is_symlink() {
                self.links.push(path);
            } else if kind.is_dir() {
                let skip = PROJECT_SKIP.contains(&&*own) || own.starts_with('.') && !HIDDEN.contains(&&*own);
                // Build results are created anew, and a nested repository is a separate project.
                if !skip && !path.join("CMakeCache.txt").exists() && !path.join(".git").exists() {
                    self.walk(&path, name);
                }
            } else if !project_file && own != "dependencies.lock" && e.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
                if path.extension().is_some_and(|e| e == "csv")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    // The program looks for partitions by these names, so they stay in the code as well.
                    self.known.extend(text.lines().filter_map(|l| l.split(',').next()).map(|n| n.trim().to_owned()).filter(|n| n == name));
                }
                self.files.push(path);
            }
        }
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|t| !t.contains('\0'))
}

fn parent_of(dir: &Path) -> String {
    dir.parent().map(|p| p.display().to_string()).unwrap_or_default()
}

/// Files that mention the project, apart from the `.ccsproj` file and the `project()` call, which always change.
pub fn find(dir: &Path, name: &str) -> Vec<Found> {
    let tree = Tree::read(dir, name);
    let (dirs, parent) = (spellings(dir, dirs::home_dir().as_deref()), parent_of(dir));
    let found = tree.files.iter().filter_map(|path| {
        let text = read_text(path)?;
        let paths = dirs.iter().map(|d| path_places(&text, d).len()).sum();
        let mut names = name_places(path, &text, name, &tree.known, &parent);
        if *path == dir.join(CMAKE) {
            let call = project::project_call(&text);
            names.retain(|r| call.as_ref() != Some(r));
        }
        let enabled = Lang::from_path(path) != Lang::Plain || is_document(path);
        let path = path.strip_prefix(dir).ok()?.to_owned();
        (paths + names.len() > 0).then_some(Found { path, names: names.len(), paths, enabled })
    });
    found.collect()
}

// ------------------------------------------------------------ renaming

fn replace(text: &mut String, places: &[Range<usize>], new: &str) {
    for r in places.iter().rev() {
        text.replace_range(r.clone(), new);
    }
}

/// Where the project directory goes, or why it cannot go there.
pub fn target(file: &Path, name: &str) -> Result<PathBuf, String> {
    if !project::valid_name(name) {
        return Err(tr!("project.bad_name").into());
    }
    let old = file.parent().unwrap_or(Path::new("."));
    let new = old.with_file_name(name);
    let taken = |p: &Path| p.symlink_metadata().is_ok();
    if new != old && taken(&new) {
        return Err(tr!("rename_project.taken", path = new.display()));
    }
    let own = old.join(format!("{name}.{EXT}"));
    if own != file && taken(&own) {
        return Err(tr!("rename_project.taken", path = own.display()));
    }
    Ok(new)
}

/// Renames a closed project. The name changes in the files `chosen` (relative paths). An error means that nothing has changed.
pub fn run(file: &Path, name: &str, chosen: &HashSet<PathBuf>, history: &Store) -> Result<Renamed, String> {
    let new_dir = target(file, name)?;
    let old_dir = file.parent().unwrap_or(Path::new(".")).to_owned();
    let mut p = Project::load(file)?;
    let git = old_dir.join(".git");
    if std::fs::read_to_string(&git).is_ok_and(|t| t.contains("/modules/")) {
        return Err(tr!("rename_project.submodule").into());
    }
    let linked = git.is_file() || git.join("worktrees").is_dir();
    let old_name = std::mem::replace(&mut p.name, name.to_owned());
    let tree = Tree::read(&old_dir, &old_name);

    let moved = new_dir != old_dir;
    if moved {
        std::fs::rename(&old_dir, &new_dir).map_err(|e| tr!("rename_project.failed", error = e))?;
    }
    let dirs: Vec<(String, String)> = {
        let home = dirs::home_dir();
        spellings(&old_dir, home.as_deref()).into_iter().zip(spellings(&new_dir, home.as_deref())).collect()
    };
    let fix_paths = |text: &mut String| {
        for (old, new) in dirs.iter().filter(|_| moved) {
            let places = path_places(text, old);
            replace(text, &places, new);
        }
    };
    let old_file = new_dir.join(file.file_name().unwrap_or_default());
    p.file = new_dir.join(format!("{name}.{EXT}"));
    fix_paths(&mut p.idf_args);
    if let Some(i) = &mut p.idf_path {
        rebase(i, &old_dir, &new_dir);
    }
    if let Err(e) = p.save() {
        if moved {
            let _ = std::fs::rename(&new_dir, &old_dir);
        }
        return Err(e);
    }
    let mut warnings = vec![];
    let mut check = |path: &Path, r: std::io::Result<()>| match r {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("{}: {e}", path.display()));
            false
        }
    };
    if moved {
        history.moved(&old_dir, &new_dir);
    }
    if old_file != p.file {
        check(&old_file, std::fs::remove_file(&old_file));
        history.moved(&old_file, &p.file);
    }

    let mut files = 0;
    let parent = parent_of(&old_dir);
    for path in tree.files.iter().filter_map(|f| f.strip_prefix(&old_dir).ok()) {
        let now = new_dir.join(path);
        let Some(before) = read_text(&now) else { continue };
        let mut text = before.clone();
        if chosen.contains(path) {
            let places = name_places(path, &text, &old_name, &tree.known, &parent);
            replace(&mut text, &places, name);
        }
        if path == Path::new(CMAKE)
            && let Some(r) = project::project_call(&text).filter(|r| project::valid_name(&text[r.clone()]))
        {
            // A variable, e.g. `project(${NAME})`, stays: its value is a string that changes with the others.
            text.replace_range(r, name);
        }
        fix_paths(&mut text);
        if text != before {
            history.record(&now, &before, history::Kind::Outside);
            if check(&now, write_atomic(&now, text.as_bytes())) {
                history.record(&now, &text, history::Kind::Saved);
                files += 1;
            }
        }
    }
    #[cfg(unix)]
    for link in tree.links.iter().filter(|_| moved).filter_map(|l| l.strip_prefix(&old_dir).ok()) {
        let link = new_dir.join(link);
        let Ok(mut to) = std::fs::read_link(&link) else { continue };
        if rebase(&mut to, &old_dir, &new_dir) {
            check(&link, std::fs::remove_file(&link).and_then(|()| std::os::unix::fs::symlink(&to, &link)));
        }
    }
    // CMake refuses to work in a moved build directory, and the results have the old name.
    let build = new_dir.join("build");
    let configured = build.join("CMakeCache.txt").is_file();
    if configured {
        check(&build, std::fs::remove_dir_all(&build));
    }
    if linked && moved {
        // The linked working trees and the repository point to each other with full paths.
        if let Err(e) = crate::git::run(&new_dir, &["worktree", "repair"]) {
            warnings.push(e);
        }
    }
    Ok(Renamed { project: p, files, configured, warnings })
}

/// Moves a path from the directory `old` to `new`; `false` when it lies elsewhere.
pub fn rebase(path: &mut PathBuf, old: &Path, new: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(old) else { return false };
    // Joining an empty path would add a slash at the end.
    *path = if rest.as_os_str().is_empty() { new.to_owned() } else { new.join(rest) };
    true
}

// ------------------------------------------------------------ window

impl App {
    pub fn rename_project_dialog(&mut self) {
        let Some(p) = &self.project else { return };
        let (file, name) = (p.file.clone(), p.name.clone());
        // The files are searched on disk.
        if !self.save_all() {
            return;
        }
        self.dialog = Some(Dialog::RenameProject(Box::new(Window {
            file: file.clone(),
            name: name.clone(),
            old: name.clone(),
            focus: true,
            found: None,
            busy: false,
            error: None,
        })));
        self.job(move || {
            let found = find(file.parent().unwrap_or(Path::new(".")), &name);
            Msg::ProjectMentions(file, found)
        });
    }

    /// Something that works in the project directory and must not be interrupted.
    fn project_in_use(&self) -> bool {
        self.debug.is_some()
            || self.git.busy
            || self.git.running()
            || self.task.as_ref().is_some_and(|t| t.kind != TaskKind::Monitor && t.term.running())
    }

    /// Closes the project and renames it in the background; it opens again in [`App::project_renamed`].
    fn rename_project(&mut self, w: &mut Window) {
        if self.project_in_use() {
            w.error = Some(tr!("rename_project.in_use").into());
            return;
        }
        if !self.close_project() {
            return;
        }
        w.busy = true;
        w.error = None;
        let (file, name, history) = (w.file.clone(), w.name.trim().to_owned(), self.local_history());
        let chosen = w.found.iter().flatten().filter(|f| f.enabled).map(|f| f.path.clone()).collect();
        self.job(move || {
            let r = run(&file, &name, &chosen, &history);
            Msg::ProjectRenamed(file, r)
        });
    }

    pub fn project_renamed(&mut self, old: &Path, r: Result<Renamed, String>) {
        // The user may have opened another project in the meantime.
        let free = self.project.is_none();
        match r {
            Ok(r) => {
                if matches!(self.dialog, Some(Dialog::RenameProject(_))) {
                    self.dialog = None;
                }
                self.settings.project_moved(old, &r.project);
                // Without them the project just opens its main file.
                let _ = crate::workspace::moved(&self.settings.dir, old, &r.project.file);
                self.save_settings();
                self.toast(tr!("rename_project.done", name = r.project.name, count = r.files), false);
                for w in r.warnings {
                    self.toast(w, true);
                }
                if free {
                    self.set_project(r.project, r.configured);
                }
            }
            Err(e) => {
                if free {
                    self.open_project(old);
                }
                match &mut self.dialog {
                    Some(Dialog::RenameProject(w)) => {
                        w.busy = false;
                        w.error = Some(e);
                    }
                    _ => self.toast(e, true),
                }
            }
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    ui.set_width(560.0);
    dialogs::title(ui, tr!("rename_project.title"));
    let mut enter = false;
    ui.add_enabled_ui(!w.busy, |ui| {
        let l = ui.label(tr!("import.new_name"));
        let r = text_field(ui, TextEdit::singleline(&mut w.name).desired_width(f32::INFINITY)).labelled_by(l.id);
        if std::mem::take(&mut w.focus) {
            r.request_focus();
        }
        if r.changed() {
            w.error = None;
        }
        enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    });
    let name = w.name.trim().to_owned();
    let old_dir = w.file.parent().unwrap_or(Path::new(".")).to_owned();
    let changed = name != w.old || old_dir.file_name().is_some_and(|n| n != name.as_str());
    let to = target(&w.file, &name);
    ui.add_space(4.0);
    if !w.busy {
        match &to {
            Ok(dir) => {
                ui.weak(tr!("rename_project.folder", path = dir.display()));
            }
            Err(e) if !name.is_empty() => dialogs::error(ui, Some(e)),
            Err(_) => {}
        }
    }
    ui.add_space(6.0);
    ui.add_enabled_ui(!w.busy, |ui| match &mut w.found {
        None => {
            ui.spinner();
        }
        Some(found) if found.is_empty() => {
            ui.label(tr!("rename_project.no_files"));
        }
        Some(found) => {
            ui.label(tr!("rename_project.files"));
            ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                for f in found {
                    let text = format!("{}  ({})", f.path.display(), f.names + f.paths);
                    // Paths to the project change regardless of the choice, because the old ones would lead nowhere.
                    ui.add_enabled(f.names > 0, egui::Checkbox::new(&mut f.enabled, text));
                }
            });
        }
    });
    ui.add_space(6.0);
    ui.add(egui::Label::new(RichText::new(tr!("rename_project.note")).weak()).wrap());
    dialogs::error(ui, w.error.as_ref());
    if w.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!("rename_project.working"));
        });
        return Some(w);
    }
    // The database for clangd is being written in the project directory.
    let ready = changed && to.is_ok() && w.found.is_some() && !app.db_busy;
    match dialogs::buttons(ui, tr!("rename.apply"), ready) {
        Some(false) => return None,
        Some(true) => app.rename_project(&mut w),
        None if enter && ready => app.rename_project(&mut w),
        None => {}
    }
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(file: &str, text: &str) -> String {
        let known = HashSet::from(["blink.c".to_owned()]);
        let mut out = text.to_owned();
        replace(&mut out, &name_places(Path::new(file), text, "blink", &known, "/home/x"), "NEW");
        out
    }

    #[test]
    fn name_changes_only_where_it_means_the_project() {
        for (file, text, expected) in [
            ("a.c", "#include \"blink.h\"\nvoid blink(void); // blink\nlog(\"blink\");", "#include \"blink.h\"\nvoid blink(void); // NEW\nlog(\"NEW\");"),
            ("a.c", "// blinking blink-2 my_blink blink.c", "// blinking blink-2 my_blink blink.c"),
            ("CMakeLists.txt", "set(SRCS \"blink.c\")\nset(REQUIRES blink)\nadd(blink.elf) # blink", "set(SRCS \"blink.c\")\nset(REQUIRES blink)\nadd(NEW.elf) # NEW"),
            ("README.md", "# blink\nbuild/blink.bin, https://x.org/blink, /home/x/blink/a", "# NEW\nbuild/NEW.bin, https://x.org/blink, /home/x/blink/a"),
            ("sdkconfig", "CONFIG_HOST=\"blink\"\n", "CONFIG_HOST=\"NEW\"\n"),
        ] {
            assert_eq!(places(file, text), expected, "{file}");
        }
        assert!(name_places(Path::new("README.md"), "main", "main", &HashSet::new(), "").is_empty());
    }

    #[test]
    fn whole_paths_are_found() {
        let d = "/home/x/blink";
        for (text, n) in [
            ("/home/x/blink", 1), ("-I/home/x/blink/main", 1), ("file:///home/x/blink.", 1), ("\"/home/x/blink\":1", 1),
            ("/home/x/blink2", 0), ("/home/x/blink-2", 0), ("/home/x/blink.old", 0), ("/mnt/home/x/blink", 0),
        ] {
            assert_eq!(path_places(text, d).len(), n, "{text}");
        }
        let all = spellings(Path::new("/home/x/p/blink"), Some(Path::new("/home/x")));
        assert!(all.contains(&"~/p/blink".to_owned()) && all.contains(&"${HOME}/p/blink".to_owned()));
    }

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn whole_project_is_renamed() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let (old, new) = (root.join("blink"), root.join("lamp-2"));
        write(&old.join("CMakeLists.txt"), "project(blink)\r\n");
        write(&old.join("README.md"), "# blink\n");
        write(&old.join("run.sh"), "blink\n");
        write(&old.join("main/blink.c"), "const char *TAG = \"blink\";\n");
        write(&old.join(".vscode/settings.json"), &format!("{{\"dir\": \"{}/build\"}}", old.display()));
        write(&old.join("build/CMakeCache.txt"), "blink");
        #[cfg(unix)]
        std::os::unix::fs::symlink(old.join("main"), old.join("link")).unwrap();
        let mut p = Project::open(&old).unwrap();
        p.idf_args = format!("-DX={}/x", old.display());
        p.save().unwrap();
        let history = Store::new(&root.join("cfg"));
        history.record(&old.join("README.md"), "first\n", history::Kind::Saved);

        let found = find(&old, "blink");
        let list: Vec<_> = found.iter().map(|f| (f.path.to_str().unwrap(), f.names, f.paths, f.enabled)).collect();
        assert_eq!(list, [(".vscode/settings.json", 0, 1, true), ("README.md", 1, 0, true), ("main/blink.c", 1, 0, true), ("run.sh", 1, 0, false)]);
        let chosen = found.into_iter().filter(|f| f.enabled).map(|f| f.path).collect();

        // A taken name changes nothing.
        write(&new.join("x"), "");
        assert!(run(&p.file, "lamp-2", &chosen, &history).is_err() && p.file.is_file());
        std::fs::remove_dir_all(&new).unwrap();

        let r = run(&p.file, "lamp-2", &chosen, &history).unwrap();
        assert!(r.warnings.is_empty() && r.configured && !old.exists() && !new.join("build").exists(), "{r:?}");
        let read = |f: &str| std::fs::read_to_string(new.join(f)).unwrap();
        assert_eq!(read("CMakeLists.txt"), "project(lamp-2)\r\n");
        assert_eq!(read("README.md"), "# lamp-2\n");
        assert_eq!(read("run.sh"), "blink\n");
        assert_eq!(read("main/blink.c"), "const char *TAG = \"lamp-2\";\n");
        assert_eq!(read(".vscode/settings.json"), format!("{{\"dir\": \"{}/build\"}}", new.display()));
        #[cfg(unix)]
        assert_eq!(std::fs::read_link(new.join("link")).unwrap(), new.join("main"));
        assert!(!new.join("blink.ccsproj").exists());
        let p = Project::open(&new).unwrap();
        assert_eq!((p.name.as_str(), p.idf_args), ("lamp-2", format!("-DX={}/x", new.display())));
        assert_eq!(history.versions(&new.join("README.md")).len(), 3);
    }

    #[test]
    fn linked_working_tree_still_works() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let (main, tree) = (root.join("repo"), root.join("blink"));
        write(&main.join("CMakeLists.txt"), "project(blink)\n");
        let git = |dir: &Path, args: &[&str]| crate::git::run(dir, args).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["add", "."]);
        git(&main, &["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-qm", "x"]);
        git(&main, &["worktree", "add", "-q", tree.to_str().unwrap()]);
        let p = Project::open(&tree).unwrap();
        let r = run(&p.file, "lamp", &HashSet::new(), &Store::new(&root.join("cfg"))).unwrap();
        assert!(r.warnings.is_empty(), "{r:?}");
        assert!(git(&main, &["worktree", "list"]).contains("/lamp"));
        git(&root.join("lamp"), &["status"]);
    }
}
