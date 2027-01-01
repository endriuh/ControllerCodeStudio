//! The Git history in the “Git” tab: the commits, the files of the chosen commit and the differences of the chosen file. The parts are
//! separated by lines that can be dragged. The history of a single file has no file list.
//! Changes that are not in a commit yet look the same, only without the list of commits.

use crate::app::{App, Msg};
use crate::commit_ui::{Sizes, divide, file_tree, part};
use crate::diff_view::Diff;
use crate::git::{self, Change, Commit};
use crate::git_ui::{Act, BLUE, Reply};
use crate::highlight::Lang;
use crate::icons::Icon;
use crate::settings::Settings;
use egui::{Color32, ComboBox, FontId, Galley, Role, ScrollArea, Sense, Stroke, TextStyle, TextWrapMode, Ui, WidgetInfo, WidgetText, pos2, vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The line joining the commits.
const RAIL: Color32 = Color32::from_rgb(0x8A, 0x7C, 0xC2);
/// The widest author column.
const MAX_AUTHOR: f32 = 150.0;
const SPACE: f32 = 12.0;

pub struct Log {
    pub title: String,
    pub root: PathBuf,
    /// The file or folder the history concerns.
    path: PathBuf,
    /// The name of a single file before and after every commit.
    names: Option<Vec<(String, String)>>,
    pub commits: Vec<Commit>,
    /// Changes not committed yet, compared with the last commit: they are the only entry of `commits`, with an empty hash.
    working: bool,
    authors: BTreeSet<String>,
    chosen: usize,
    files: Option<Result<Vec<Change>, String>>,
    /// Collapsed folders.
    closed: BTreeSet<String>,
    file: Option<String>,
    diff: Option<Result<Box<Diff>, String>>,
}

/// What the user clicked.
pub enum Click {
    Commit(usize),
    File(String),
    /// The description and all changes of a commit as text.
    Whole(Commit),
    Menu(Act, Commit),
}

impl Log {
    /// Waits for `git`, so call it in a thread.
    pub fn read(root: PathBuf, path: PathBuf, title: String) -> Result<Self, String> {
        let commits = git::log(&root, &path)?;
        let names = if path == root || path.is_dir() { None } else { Some(git::names(&root, &path, &commits)?) };
        let authors = commits.iter().map(|c| c.author.clone()).collect();
        Ok(Self { title, root, path, names, commits, working: false, authors, chosen: 0, files: None, closed: BTreeSet::new(), file: None, diff: None })
    }

    /// Changes in `path` since the last commit. Waits for `git`, so call it in a thread.
    pub fn changes(root: PathBuf, path: PathBuf, title: String) -> Result<Self, String> {
        let files = git::changes_in(&root, &path)?;
        let rel = git::relative(&root, &path);
        let single = files.len() == 1 && files[0].path == rel;
        let commits = vec![Commit { parent: git::last_commit(&root).unwrap_or_default(), ..Commit::default() }];
        Ok(Self {
            title,
            root,
            path,
            names: single.then(|| vec![(rel.clone(), rel)]),
            commits,
            working: true,
            authors: BTreeSet::new(),
            chosen: 0,
            files: Some(Ok(files)),
            closed: BTreeSet::new(),
            file: None,
            diff: None,
        })
    }

    pub fn working(&self) -> bool {
        self.working
    }

    /// There is nothing to commit.
    pub fn unchanged(&self) -> bool {
        self.working && matches!(&self.files, Some(Ok(f)) if f.is_empty())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn chosen(&self) -> usize {
        self.chosen
    }

    /// After the history is read again the same commit and file stay chosen.
    pub fn keep(&mut self, old: &Self) {
        if self.path != old.path || self.working != old.working {
            return;
        }
        let hash = old.commits.get(old.chosen).map(|c| &c.hash);
        self.chosen = self.commits.iter().position(|c| Some(&c.hash) == hash).unwrap_or(0);
        self.closed.clone_from(&old.closed);
        self.file.clone_from(&old.file);
    }

    fn is_chosen(&self, root: &Path, hash: &str) -> bool {
        self.root == root && self.commits.get(self.chosen).is_some_and(|c| c.hash == hash)
    }

    /// Accepts the files of a commit; `true` when the differences of one of them are needed.
    pub fn accept_files(&mut self, root: &Path, hash: &str, mut files: Result<Vec<Change>, String>) -> bool {
        if !self.is_chosen(root, hash) {
            return false;
        }
        if let Ok(list) = &mut files {
            // The history of a folder shows only what lies in it.
            if !self.working && self.path != self.root {
                let dir = git::relative(&self.root, &self.path) + "/";
                list.retain(|c| c.path.starts_with(&dir));
            }
            self.file = self.file.take().filter(|f| list.iter().any(|c| c.path == *f)).or_else(|| list.first().map(|c| c.path.clone()));
        }
        self.files = Some(files);
        self.file.is_some()
    }

    pub fn accept_diff(&mut self, root: &Path, hash: &str, file: &str, diff: Result<Box<Diff>, String>) {
        if self.is_chosen(root, hash) && self.file.as_deref() == Some(file) {
            self.diff = Some(diff);
        }
    }
}

impl App {
    /// Chooses a commit and reads what it changed.
    pub(crate) fn log_choose(&mut self, n: usize) {
        let Some(log) = self.git.log() else { return };
        let Some(c) = log.commits.get(n) else { return };
        if log.working {
            if let Some(files) = log.files.take() {
                let (root, hash) = (log.root.clone(), c.hash.clone());
                log.accept_files(&root, &hash, files);
            }
            return self.log_diff();
        }
        (log.chosen, log.files, log.diff) = (n, None, None);
        if let Some(names) = &log.names {
            log.file = names.get(n).map(|(_, new)| new.clone());
            return self.log_diff();
        }
        let (root, hash) = (log.root.clone(), c.hash.clone());
        self.job(move || {
            let files = git::files_of(&root, std::slice::from_ref(&hash)).map(|mut all| all.remove(&hash).unwrap_or_default());
            Msg::Git(Reply::LogFiles { root, hash, files })
        });
    }

    /// Reads the differences of the chosen file.
    pub(crate) fn log_diff(&mut self) {
        let Some(log) = self.git.any_log() else { return };
        let (Some(c), Some(file)) = (log.commits.get(log.chosen), log.file.clone()) else { return };
        let old = log.names.as_ref().and_then(|n| n.get(log.chosen)).map_or_else(|| file.clone(), |(old, _)| old.clone());
        let (root, hash) = (log.root.clone(), c.hash.clone());
        let working = log.working;
        log.diff = None;
        self.job(move || {
            let lang = Lang::from_path(Path::new(&file));
            let sides = if working { git::sides(&root, &root.join(&file)) } else { git::commit_sides(&root, &hash, &old, &file) };
            let diff = sides.map(|(old, new)| Box::new(Diff::new(old, new, lang)));
            Msg::Git(Reply::LogDiff { root, hash, file, diff })
        });
    }

    pub(crate) fn log_click(&mut self, click: Click) {
        match click {
            Click::Commit(n) => self.log_choose(n),
            Click::File(file) => {
                if let Some(log) = self.git.log() {
                    log.file = Some(file);
                }
                self.log_diff();
            }
            Click::Whole(c) => self.git_whole_commit(c),
            Click::Menu(act, c) => self.git_at_commit(act, c),
        }
    }
}

/// Fills the remaining place of the tab.
pub fn show(ui: &mut Ui, log: &mut Log, sizes: &mut Sizes, settings: &Settings) -> Option<Click> {
    if log.commits.is_empty() {
        ui.weak(tr!("git.empty", title = log.title));
        return None;
    }
    let area = ui.available_rect_before_wrap();
    ui.advance_cursor_after_rect(area);
    let mut click = None;
    let single = log.names.is_some();
    let mut right = area;
    if !log.working {
        let left;
        (left, right) = divide(ui, "log-commits", area, false, &mut sizes.log, [200.0, if single { 200.0 } else { 330.0 }]);
        part(ui, "log-commits-part", left, |ui| commits(ui, log, settings.dark, &mut click));
    }
    if !single {
        let files;
        (files, right) = divide(ui, "log-files", right, false, &mut sizes.log_files, [120.0, 190.0]);
        part(ui, "log-files-part", files, |ui| match &log.files {
            None => _ = ui.spinner(),
            Some(Err(e)) => _ = ui.colored_label(ui.visuals().error_fg_color, e),
            Some(Ok(list)) if list.is_empty() => _ = ui.weak(if log.working { tr!("git.no_changes") } else { tr!("git.no_files") }),
            Some(Ok(list)) => {
                let shown = log.file.as_deref();
                let file = file_tree(ui, &log.root, list, &mut log.closed, shown, None);
                if let Some(file) = file.filter(|f| Some(f.as_str()) != shown) {
                    click = Some(Click::File(file));
                }
            }
        });
    }
    part(ui, "log-diff-part", right, |ui| differences(ui, log, sizes, settings));
    click
}

/// One line of text, cut to `width`.
fn line(ui: &Ui, text: impl Into<WidgetText>, width: f32, font: &FontId) -> Arc<Galley> {
    text.into().into_galley(ui, Some(TextWrapMode::Truncate), width.max(0.0), font.clone())
}

fn commits(ui: &mut Ui, log: &Log, dark: bool, click: &mut Option<Click>) {
    let font = TextStyle::Body.resolve(ui.style());
    let author_w = log.authors.iter().map(|a| line(ui, a.as_str(), MAX_AUTHOR, &font).size().x).fold(0.0, f32::max);
    let date_w = line(ui, "0000-00-00 00:00", f32::INFINITY, &font).size().x;
    let now = chrono::Utc::now().timestamp();
    crate::ui::compact_rows(ui);
    let row = ui.spacing().interact_size.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt("log").min_scrolled_height(0.0).auto_shrink(false).show_rows(ui, row, log.commits.len(), |ui, rows| {
        for n in rows {
            let c = &log.commits[n];
            let chosen = n == log.chosen;
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), row), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, &c.subject));
            let v = ui.visuals();
            let (color, weak, blue) = if chosen {
                ui.painter().rect_filled(rect, 0.0, v.selection.bg_fill);
                let color = v.selection.stroke.color;
                (color, color, color)
            } else {
                if r.hovered() || r.has_focus() {
                    ui.painter().rect_filled(rect, 0.0, v.widgets.hovered.weak_bg_fill);
                }
                (v.text_color(), v.weak_text_color(), if dark { BLUE } else { Color32::from_rgb(0x0B, 0x5C, 0x9E) })
            };
            let mid = rect.center().y;
            let put = |x: f32, g: Arc<Galley>, color: Color32| ui.painter().galley(pos2(x, mid - g.size().y / 2.0), g, color);
            let mut x = rect.left() + 6.0;
            // In a narrow list the descriptions matter more than the authors.
            if rect.width() > author_w + date_w + 180.0 {
                put(x, line(ui, c.author.as_str(), author_w + 1.0, &font), weak);
                x += author_w + SPACE;
            }
            put(x, line(ui, when(c, now), date_w + 1.0, &font), weak);
            x += date_w + SPACE;
            let rail = if chosen { color } else { RAIL };
            let (top, bottom) = (if n == 0 { mid } else { rect.top() }, if n + 1 == log.commits.len() { mid } else { rect.bottom() });
            ui.painter().vline(x + 4.0, top..=bottom, Stroke::new(1.5, rail));
            ui.painter().circle_filled(pos2(x + 4.0, mid), 4.0, rail);
            x += 8.0 + 6.0;
            let mut end = rect.right() - 6.0;
            let refs = refs(&c.refs);
            if !refs.is_empty() {
                let g = line(ui, refs, (end - x) * 0.4, &font);
                end -= g.size().x;
                put(end, g, blue);
                end -= 16.0;
                Icon::BRANCH.mark(12.0, blue).paint_at(ui, egui::Rect::from_center_size(pos2(end + 6.0, mid), vec2(12.0, 12.0)));
                end -= 8.0;
            }
            put(x, line(ui, c.subject.as_str(), end - x, &font), color);

            if r.clicked() && !chosen {
                *click = Some(Click::Commit(n));
            }
            r.context_menu(|ui| {
                if ui.button(tr!("git.show_commit")).clicked() {
                    *click = Some(Click::Whole(c.clone()));
                    ui.close();
                }
                if ui.button(tr!("git.copy_hash")).clicked() {
                    ui.copy_text(c.hash.clone());
                    ui.close();
                }
                for act in [Act::NewBranch, Act::NewTag, Act::Reset] {
                    if ui.button(act.label()).clicked() {
                        *click = Some(Click::Menu(act, c.clone()));
                        ui.close();
                    }
                }
            });
            r.on_hover_ui(|ui| {
                ui.label(&c.subject);
                ui.weak(format!("{}  {}  {}", c.short, c.author, c.date));
                if !c.refs.is_empty() {
                    ui.weak(&c.refs);
                }
            });
        }
    });
}

/// The time of a commit: recent ones in minutes, others as a date.
fn when(c: &Commit, now: i64) -> String {
    match now - c.time {
        0..60 => tr!("git.just_now").to_owned(),
        age @ 60..3600 => tr!("git.minutes_ago", count = age / 60),
        _ => c.date.clone(),
    }
}

/// Branches and tags of a commit; a branch and its remote counterpart are joined, e.g. “origin & main”.
fn refs(text: &str) -> String {
    let all: Vec<&str> = text.split(", ").map(|r| r.trim_start_matches("HEAD -> ").trim_start_matches("tag: ")).filter(|r| !r.is_empty() && !r.ends_with("/HEAD")).collect();
    let remote = |name: &str| all.iter().find_map(|r| r.split_once('/').filter(|(_, b)| *b == name).map(|(remote, _)| remote));
    let joined = |r: &str| r.split_once('/').is_some_and(|(_, b)| all.contains(&b));
    let names = all.iter().filter(|r| !joined(r)).map(|r| remote(r).map_or_else(|| (*r).to_owned(), |remote| format!("{remote} & {r}")));
    names.collect::<Vec<_>>().join(", ")
}

fn differences(ui: &mut Ui, log: &mut Log, sizes: &mut Sizes, settings: &Settings) {
    let unified = &mut sizes.unified;
    let Some(c) = log.commits.get(log.chosen) else { return };
    match &mut log.diff {
        None if log.file.is_none() || matches!(&log.files, Some(Ok(f)) if f.is_empty()) => {}
        None => _ = ui.spinner(),
        Some(Err(e)) => _ = ui.weak(e.as_str()),
        Some(Ok(d)) => {
            ui.horizontal_wrapped(|ui| {
                let names = [(true, tr!("git.unified")), (false, tr!("git.side_by_side"))];
                let name = if *unified { names[0].1 } else { names[1].1 };
                ComboBox::from_id_salt("log-viewer").selected_text(name).show_ui(ui, |ui| {
                    for (value, name) in names {
                        ui.selectable_value(unified, value, name);
                    }
                });
                d.set_unified(*unified);
                d.toolbar(ui);
            });
            let file = log.file.as_deref().unwrap_or_default();
            let name = file.rsplit('/').next().unwrap_or_default();
            let new = format!("{} ({name})", if log.working { tr!("git.your_version") } else { &c.short });
            // The first commit has nothing before it.
            let old = if c.parent.is_empty() { "–" } else { &c.parent };
            d.show(ui, &settings.colors, settings.dark, [old, &new], &mut sizes.sides);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_are_joined() {
        for (text, expected) in [
            ("", ""),
            ("HEAD -> main, origin/main, origin/HEAD", "origin & main"),
            ("tag: v1.0, origin/work, other", "v1.0, origin/work, other"),
            ("HEAD", "HEAD"),
        ] {
            assert_eq!(refs(text), expected, "{text}");
        }
    }

    #[test]
    fn recent_commits_have_minutes() {
        let c = Commit { time: 1000, date: "2026-12-18 21:04".into(), ..Commit::default() };
        assert!(when(&c, 1000 + 15 * 60 + 5).contains("15"));
        assert_eq!(when(&c, 1000 + 3600), c.date);
        // A clock set back.
        assert_eq!(when(&c, 900), c.date);
    }
}
