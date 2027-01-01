//! Quick navigation: a file by name, a line by number and the `.c`/`.h` file pair.

use crate::app::{App, Msg};
use crate::dialogs::{self, Dialog};
use crate::icons::{GAP, Icon};
use crate::text_menu::text_field;
use crate::{lsp, symbols};
use egui::{AtomExt, Button, EventFilter, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui, vec2};
use std::path::{Path, PathBuf};

/// The most files shown in the list.
const MAX: usize = 100;

/// The window for opening a file by name.
pub struct OpenFile {
    pub query: String,
    /// Project files; `None` while they are being searched for.
    pub files: Option<Vec<PathBuf>>,
    /// Matching files and the phrase the list was made for.
    shown: Vec<PathBuf>,
    shown_for: Option<String>,
    selected: usize,
    focus: bool,
}

/// The go to line window.
pub struct GotoLine {
    pub text: String,
    focus: bool,
}

/// The line and column number (from 1) from the text `120` or `120:5`.
fn line_number(text: &str) -> Option<(usize, usize)> {
    let (line, column) = text.trim().split_once(':').unwrap_or((text.trim(), "1"));
    let number = |t: &str| t.trim().parse::<usize>().ok().filter(|n| *n > 0);
    // A colon without a column is simply text not finished yet.
    Some((number(line)?, if column.trim().is_empty() { 1 } else { number(column)? }))
}

/// Separates a line number appended to a file name: `main.c:120`.
fn split_line(query: &str) -> (&str, Option<(usize, usize)>) {
    match query.split_once(':') {
        Some((name, line)) => (name.trim(), line_number(line)),
        None => (query.trim(), None),
    }
}

/// How well a file matches a phrase written in lowercase; less is better.
fn rank(rel: &str, query: &str) -> Option<usize> {
    let rel = rel.to_lowercase().replace('\\', "/");
    let name = rel.rsplit('/').next().unwrap_or("");
    let letters = |text: &str| {
        let mut chars = text.chars();
        query.chars().all(|q| chars.any(|c| c == q))
    };
    if name == query {
        Some(0)
    } else if name.starts_with(query) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else if rel.contains(query) {
        Some(3)
    } else if letters(name) {
        // Just the letters in the same order, e.g. `mnc` → `main.c`.
        Some(4)
    } else {
        letters(&rel).then_some(5)
    }
}

/// Files matching the phrase, the best first. Without a phrase the files `first` come first.
fn matching(files: &[PathBuf], root: &Path, query: &str, first: &[PathBuf]) -> Vec<PathBuf> {
    let query = query.to_lowercase().replace('\\', "/");
    if query.is_empty() {
        let rest = files.iter().filter(|f| !first.contains(f));
        return first.iter().chain(rest).take(MAX).cloned().collect();
    }
    let mut hits: Vec<_> = files
        .iter()
        .filter_map(|f| {
            let rel = f.strip_prefix(root).unwrap_or(f).to_string_lossy();
            Some((rank(&rel, &query)?, rel.len(), f))
        })
        .collect();
    hits.sort();
    hits.into_iter().take(MAX).map(|h| h.2.clone()).collect()
}

fn project_files(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![];
    symbols::walk(root, symbols::PROJECT_SKIP, &mut |p| files.push(p.to_owned()));
    files
}

/// The header for a source file and the other way round: first from the same folder, then the nearest one from `root`.
pub fn counterpart(path: &Path, root: &Path) -> Option<PathBuf> {
    let header = |p: &Path| p.extension().is_some_and(|e| e.to_string_lossy().to_lowercase().starts_with('h'));
    let fits = |p: &Path| p.file_stem() == path.file_stem() && symbols::is_code(p) && header(p) != header(path);
    let dir = path.parent()?;
    let mut near: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| fits(p) && p.is_file()).collect();
    near.sort();
    if !near.is_empty() {
        return Some(near.swap_remove(0));
    }
    let common = |p: &Path| p.components().zip(path.components()).take_while(|(a, b)| a == b).count();
    let mut best: Option<PathBuf> = None;
    symbols::walk(root, symbols::PROJECT_SKIP, &mut |p| {
        if fits(p) && best.as_ref().is_none_or(|b| common(p) > common(b)) {
            best = Some(p.to_owned());
        }
    });
    best
}

impl App {
    pub fn open_file_dialog(&mut self) {
        let dir = self.dir();
        self.dialog = Some(Dialog::OpenFile(Box::new(OpenFile {
            query: String::new(),
            files: None,
            shown: vec![],
            shown_for: None,
            selected: 0,
            focus: true,
        })));
        self.job(move || {
            let files = project_files(&dir);
            Msg::Files(dir, files)
        });
    }

    pub fn goto_line_dialog(&mut self) {
        if self.doc().is_some() {
            self.dialog = Some(Dialog::GotoLine(GotoLine { text: String::new(), focus: true }));
        }
    }

    /// Goes to a line and a column of the active file, counted from 1 in characters.
    fn goto_position(&mut self, (line, column): (usize, usize)) {
        let Some(d) = self.doc() else { return };
        let line = (line - 1).min(d.text.matches('\n').count());
        let text = d.text.split('\n').nth(line).unwrap_or("");
        let column = text.char_indices().nth(column - 1).map_or(text.len(), |(i, _)| i);
        let path = d.path.clone();
        self.goto(&path, line, column);
    }

    /// Opens the header from the `#include` line at `byte`; returns `false` when there is none.
    pub fn open_header(&mut self, byte: usize) -> bool {
        let Some(d) = self.doc() else { return false };
        let Some(r) = symbols::header_at(&d.path, &d.text, byte) else { return false };
        let (path, spec, dir) = (d.path.clone(), d.text[r].to_owned(), self.dir());
        self.job(move || {
            let (mut dirs, system) = lsp::include_dirs(&dir, &path);
            // The first one is the folder of the file, which counts only for a name in quotes.
            dirs.retain(|d| Some(d.as_path()) != path.parent());
            dirs.extend(lsp::compiler_dirs(&system));
            dirs.extend(system);
            let file = symbols::find_header(&dir, &path, &spec, &dirs);
            Msg::Header(path, spec, file)
        });
        true
    }

    /// Opens the header of a source file or the source file of a header.
    pub fn switch_header(&mut self) {
        let Some(path) = self.doc().map(|d| d.path.clone()).filter(|p| symbols::is_code(p)) else { return };
        let dir = self.dir();
        self.job(move || {
            // An ESP-IDF file has its counterpart in its own component.
            let component = || path.ancestors().skip(1).find(|d| d.join("CMakeLists.txt").is_file()).map(Path::to_owned);
            let root = if path.starts_with(&dir) { Some(dir) } else { component().or_else(|| path.parent().map(Path::to_owned)) };
            let other = root.and_then(|r| counterpart(&path, &r));
            Msg::Counterpart(path, other)
        });
    }
}

/// Shows the window; returns it if it is to stay open.
pub fn open_file(app: &mut App, ui: &mut Ui, mut w: Box<OpenFile>) -> Option<Box<OpenFile>> {
    ui.set_width(620.0);
    dialogs::title(ui, tr!("navigate.open_title"));
    let key = |ui: &Ui, k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    // Before the text field, because it reacts to the arrow keys too.
    let (down, up, enter) = (key(ui, Key::ArrowDown), key(ui, Key::ArrowUp), key(ui, Key::Enter));
    let field = TextEdit::singleline(&mut w.query)
        .hint_text(tr!("navigate.open_hint"))
        .desired_width(f32::INFINITY)
        // Without this an arrow key would move the focus to the list.
        .event_filter(EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() });
    let r = text_field(ui, field);
    if std::mem::take(&mut w.focus) {
        r.request_focus();
    }
    ui.add_space(6.0);
    let dir = app.dir();
    let (name, line) = split_line(&w.query);
    let mut moved = down || up;
    if let Some(files) = w.files.as_ref().filter(|_| w.shown_for.as_deref() != Some(name)) {
        // Without a phrase the list starts with the other open files.
        let open: Vec<_> = app.docs.iter().enumerate().filter(|(i, d)| *i != app.active && d.path.starts_with(&dir)).map(|(_, d)| d.path.clone()).collect();
        w.shown = matching(files, &dir, name, &open);
        w.shown_for = Some(name.to_owned());
        w.selected = 0;
        moved = true;
    }
    let count = w.shown.len();
    if count > 0 {
        let step = usize::from(down) + if up { count - 1 } else { 0 };
        w.selected = (w.selected + step) % count;
    }
    let mut chosen = enter.then(|| w.shown.get(w.selected).cloned()).flatten();
    if w.files.is_none() {
        ui.spinner();
    } else if count == 0 {
        ui.weak(tr!("navigate.no_files"));
    }
    ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
        crate::ui::compact_rows(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, path) in w.shown.iter().enumerate() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let folder = path.parent().and_then(|p| p.strip_prefix(&dir).ok()).map(|p| p.display().to_string()).unwrap_or_default();
            let row = Button::selectable(i == w.selected, (Icon::file(&name).atom(), name.as_ref(), RichText::new(folder).weak().small().atom_shrink(true)))
                .gap(2.0 * GAP)
                .min_size(vec2(ui.available_width(), 0.0));
            let r = ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| ui.add(row)).inner;
            if moved && i == w.selected {
                r.scroll_to_me(None);
            }
            if r.clicked() {
                chosen = Some(path.clone());
            }
        }
    });
    let Some(path) = chosen else { return Some(w) };
    app.show_file(&path);
    if let Some(p) = line.filter(|_| app.doc().is_some_and(|d| d.path == path)) {
        app.goto_position(p);
    }
    None
}

/// Shows the window; returns it if it is to stay open.
pub fn goto_line(app: &mut App, ui: &mut Ui, mut w: GotoLine) -> Option<GotoLine> {
    ui.set_width(360.0);
    dialogs::title(ui, tr!("navigate.line_title"));
    let lines = app.doc().map_or(1, |d| d.text.matches('\n').count() + 1);
    ui.weak(tr!("navigate.line_hint", count = lines));
    let r = text_field(ui, TextEdit::singleline(&mut w.text).desired_width(f32::INFINITY));
    if std::mem::take(&mut w.focus) {
        r.request_focus();
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let position = line_number(&w.text);
    let ok = match dialogs::buttons(ui, tr!("navigate.line_go"), position.is_some()) {
        Some(false) => return None,
        ok => ok.is_some() || enter,
    };
    match position.filter(|_| ok) {
        Some(p) => {
            app.goto_position(p);
            None
        }
        None => {
            // Enter takes the focus away from the field, and the text still needs a correction.
            w.focus = enter;
            Some(w)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_numbers() {
        assert_eq!(line_number(" 120 "), Some((120, 1)));
        assert_eq!(line_number("12:5"), Some((12, 5)));
        assert_eq!(line_number("12:"), Some((12, 1)));
        for t in ["", "0", "a", "3:x", "-1", ":4"] {
            assert_eq!(line_number(t), None, "{t}");
        }
        assert_eq!(split_line("main.c:7"), ("main.c", Some((7, 1))));
        assert_eq!(split_line("main.c"), ("main.c", None));
    }

    #[test]
    fn best_file_is_first() {
        let root = Path::new("/p");
        let files: Vec<PathBuf> = ["CMakeLists.txt", "main/domain.c", "main/main.c", "main/wifi/Station.cpp", "main/x.c"].iter().map(|f| root.join(f)).collect();
        let find = |q: &str| matching(&files, root, q, &[]).iter().map(|f| f.strip_prefix(root).unwrap().display().to_string()).collect::<Vec<_>>();
        assert_eq!(find("main")[..2], ["main/main.c", "main/domain.c"]);
        assert_eq!(find("station"), ["main/wifi/Station.cpp"]);
        assert_eq!(find("wifi/st"), ["main/wifi/Station.cpp"]);
        assert_eq!(find("mnc")[0], "main/main.c");
        assert!(find("zzz").is_empty());
        let first = [files[2].clone()];
        assert_eq!(matching(&files, root, "", &first)[..2], [files[2].clone(), files[0].clone()]);
    }

    #[test]
    fn header_and_source_are_a_pair() {
        let t = tempfile::tempdir().unwrap();
        for f in ["main/a.c", "main/a.h", "components/x/src/led.cpp", "components/x/include/led.hpp", "components/y/led.h", "build/b.h", "main/b.c"] {
            let p = t.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let other = |f: &str| counterpart(&t.path().join(f), t.path()).map(|p| p.strip_prefix(t.path()).unwrap().display().to_string());
        assert_eq!(other("main/a.c").as_deref(), Some("main/a.h"));
        assert_eq!(other("main/a.h").as_deref(), Some("main/a.c"));
        assert_eq!(other("components/x/src/led.cpp").as_deref(), Some("components/x/include/led.hpp"));
        assert_eq!(other("components/y/led.h").as_deref(), Some("components/x/src/led.cpp"));
        assert_eq!(other("main/b.c"), None);
    }
}
