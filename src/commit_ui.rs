//! The “Commit” and “Push” windows. Their parts are separated by lines that can be dragged.

use crate::app::{App, Msg};
use crate::dialogs::Dialog;
use crate::diff_view::Diff;
use crate::git::{self, Change, Commit, CommitOptions, Info};
use crate::git_ui::{self, Act, Kind, Reply, Then, Window};
use crate::highlight::Lang;
use crate::icons::{GAP, Icon};
use crate::text_menu::text_field;
use crate::ui::{ACCENT, DANGER, compact_rows};
use egui::containers::menu::MenuButton;
use egui::{Align, Atom, Button, Checkbox, Color32, ComboBox, CursorIcon, Layout, Rect, Role, RichText, ScrollArea, Sense, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// The place between two parts of a window, with the line to drag.
const DIVIDER: f32 = 11.0;
/// The width of the column with the commit options.
const OPTIONS: f32 = 240.0;

/// The sizes of the window parts as a share of the whole; they are kept until the program is closed.
pub struct Sizes {
    /// The file list above the message.
    pub files: f32,
    /// The file list and the message above the differences.
    pub top: f32,
    /// The commits to the left of the files.
    pub commits: f32,
    /// Whether the differences are visible.
    pub diff: bool,
    /// The commits of the Git history to the left of the files and differences.
    pub log: f32,
    /// The files to the left of the differences in the Git history.
    pub log_files: f32,
    /// The differences in the Git history are in a single column.
    pub unified: bool,
    /// The old version of a file to the left of the new one.
    pub sides: f32,
}

impl Default for Sizes {
    fn default() -> Self {
        Self { files: 0.5, top: 0.5, commits: 0.5, diff: true, log: 0.45, log_files: 0.32, unified: true, sides: 0.5 }
    }
}

#[derive(Default)]
pub struct CommitForm {
    pub message: String,
    pub selected: BTreeSet<String>,
    pub options: CommitOptions,
    /// The user, when Git does not know them yet.
    pub name: String,
    pub email: String,
    pub preview: Option<Preview>,
    /// Collapsed folders.
    pub closed: BTreeSet<String>,
}

/// The file whose differences are shown.
pub struct Preview {
    pub file: String,
    /// The differences have been requested since the repository was last read.
    pub asked: bool,
    pub diff: Option<Result<Box<Diff>, String>>,
}

impl Preview {
    pub fn new(file: String) -> Self {
        Self { file, asked: false, diff: None }
    }

    pub fn accept(&mut self, mut diff: Result<Box<Diff>, String>) {
        if let (Ok(new), Some(Ok(old))) = (&mut diff, &self.diff) {
            new.keep_view(old);
        }
        self.diff = Some(diff);
    }
}

#[derive(Default)]
pub struct PushForm {
    pub remote: String,
    pub target: String,
    force: bool,
    tags: bool,
    /// The files have been requested since the repository was last read.
    pub asked: bool,
    /// Files of every commit to push, by its hash.
    files: HashMap<String, Vec<Change>>,
    /// The commit whose files are shown; `None` means all commits.
    commit: Option<String>,
    shown: Vec<Change>,
    pub closed: BTreeSet<String>,
}

impl PushForm {
    pub fn accept(&mut self, files: HashMap<String, Vec<Change>>, outgoing: &[Commit]) {
        self.files = files;
        let commit = self.commit.take().filter(|h| outgoing.iter().any(|c| c.hash == *h));
        self.choose(commit, outgoing);
    }

    fn choose(&mut self, commit: Option<String>, outgoing: &[Commit]) {
        self.shown = match &commit {
            Some(hash) => self.files.get(hash).cloned().unwrap_or_default(),
            // The list of commits starts with the newest one.
            None => joined(outgoing.iter().rev().filter_map(|c| self.files.get(&c.hash))),
        };
        self.commit = commit;
    }
}

/// The result of successive commits, from the oldest one.
fn joined<'a>(commits: impl Iterator<Item = &'a Vec<Change>>) -> Vec<Change> {
    let mut all: BTreeMap<&str, Change> = BTreeMap::new();
    for c in commits.flatten() {
        let before = all.get(c.path.as_str()).map(Change::letter);
        let mut now = c.clone();
        match (before, c.letter()) {
            (Some('A'), 'D') => {
                all.remove(c.path.as_str());
                continue;
            }
            (Some('A'), _) => now.work = 'A',
            (Some('D'), 'A') => now.work = 'M',
            _ => {}
        }
        all.insert(&c.path, now);
    }
    all.into_values().collect()
}

fn can_push(i: &Info) -> bool {
    !i.remotes.is_empty() && !i.branch.is_empty() && i.has_head
}

/// Without changes there is only a message, unless the last commit is being amended or a merge finished.
fn can_commit(form: &CommitForm, i: &Info) -> bool {
    !i.changes.is_empty() || i.state.is_some() || form.options.amend
}

/// The size of a window divided into parts; `None` for windows as large as their content.
pub fn window_size(ui: &Ui, kind: &Kind, info: Option<&Info>) -> Option<Vec2> {
    let wanted = match (kind, info?) {
        (Kind::Commit(form), i) if can_commit(form, i) => vec2(1240.0, 980.0),
        (Kind::Push(_), i) if can_push(i) => vec2(860.0, 540.0),
        (Kind::Rollback(form), i) => form.size(i)?,
        _ => return None,
    };
    // The frame of the window takes 20 points on every side.
    Some((ui.ctx().content_rect().size() * 0.96 - Vec2::splat(40.0)).min(wanted).floor())
}

// ------------------------------------------------------------ parts of the windows

/// The place of the parts that `divide` makes.
pub(crate) fn halves(area: Rect, down: bool, share: f32, min: [f32; 2]) -> (Rect, Rect) {
    let (start, length) = if down { (area.top(), area.height()) } else { (area.left(), area.width()) };
    let (low, high, room) = limits(length, min);
    let at = start + (room * share).clamp(low, high);
    if down {
        (area.with_max_y(at), area.with_min_y(at + DIVIDER))
    } else {
        (area.with_max_x(at), area.with_min_x(at + DIVIDER))
    }
}

/// The smallest and the largest size of the first part, and the room for both parts.
fn limits(length: f32, min: [f32; 2]) -> (f32, f32, f32) {
    let room = (length - DIVIDER).max(0.0);
    let low = min[0].min(room);
    (low, (room - min[1]).max(low), room)
}

/// Divides the area with a line that can be dragged, `down` one below the other. `min` are the smallest sizes of both parts.
pub(crate) fn divide(ui: &mut Ui, id: &str, area: Rect, down: bool, share: &mut f32, min: [f32; 2]) -> (Rect, Rect) {
    let (start, length) = if down { (area.top(), area.height()) } else { (area.left(), area.width()) };
    let (low, high, room) = limits(length, min);
    let (first, second) = halves(area, down, *share, min);
    let bar = if down {
        area.with_min_y(first.bottom()).with_max_y(second.top())
    } else {
        area.with_min_x(first.right()).with_max_x(second.left())
    };
    let cursor = if down { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal };
    let r = ui.interact(bar, ui.scope_id().with(id), Sense::drag()).on_hover_and_drag_cursor(cursor);
    r.widget_info(|| WidgetInfo::new(Role::Splitter));
    if r.dragged()
        && let Some(p) = r.interact_pointer_pos()
    {
        let wanted = if down { p.y } else { p.x } - start - DIVIDER / 2.0;
        *share = wanted.clamp(low, high) / room.max(1.0);
        ui.ctx().request_repaint();
    }
    let v = ui.visuals();
    let line = if r.dragged() || r.hovered() { egui::Stroke::new(2.0, ACCENT) } else { v.widgets.noninteractive.bg_stroke };
    if down {
        ui.painter().hline(area.x_range(), bar.center().y, line);
    } else {
        ui.painter().vline(bar.center().x, area.y_range(), line);
    }
    (first, second)
}

/// Draws a part of the window in its place.
pub(crate) fn part<T>(ui: &mut Ui, id: &str, area: Rect, add: impl FnOnce(&mut Ui) -> T) -> T {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(area).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(area.expand(2.0).intersect(ui.clip_rect()));
    add(&mut child)
}

fn button_height(ui: &Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y
}

/// The bottom row of a window. The buttons are added from the right, so the first one is in the corner.
pub(crate) fn bottom_row<T>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> T) -> T {
    ui.add_space(10.0);
    let row = vec2(ui.available_width(), button_height(ui));
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), add).inner
}

/// The place for the parts: all that remains above the buttons and the error.
pub(crate) fn room(ui: &mut Ui, busy: bool, error: bool) -> Rect {
    let below = button_height(ui) + 16.0 + if busy { 30.0 } else if error { 90.0 } else { 0.0 };
    ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - below).max(0.0)), Sense::hover()).0
}

fn heading(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).strong());
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
    });
}

pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Buttons that open and close all folders, drawn from the right.
fn fold_buttons(ui: &mut Ui, closed: &mut BTreeSet<String>, changes: &[Change]) {
    if ui.add(Icon::FOLD.only()).on_hover_text(tr!("git.collapse_all")).clicked() {
        *closed = changes.iter().map(|c| folder_of(&c.path).to_owned()).collect();
    }
    if ui.add(Icon::UNFOLD.only()).on_hover_text(tr!("git.expand_all")).clicked() {
        closed.clear();
    }
}

/// The check box of a group of files.
pub(crate) fn folder_check(ui: &mut Ui, files: &[&Change], selected: &mut BTreeSet<String>, name: &str) {
    let count = files.iter().filter(|c| selected.contains(&c.path)).count();
    let mut all = count == files.len() && count > 0;
    let r = ui.add(Checkbox::without_text(&mut all).indeterminate(count > 0 && count < files.len()));
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, all, name));
    if r.clicked() {
        for c in files {
            if all {
                selected.insert(c.path.clone());
            } else {
                selected.remove(&c.path);
            }
        }
    }
}

pub(crate) fn file_check(ui: &mut Ui, c: &Change, selected: &mut BTreeSet<String>) {
    let mut on = selected.contains(&c.path);
    let r = ui.checkbox(&mut on, "");
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, &c.path));
    if r.clicked() {
        if on {
            selected.insert(c.path.clone());
        } else {
            selected.remove(&c.path);
        }
    }
}

/// The name of a file in the color of its state, `folder` also with its folder. Returns whether it was clicked.
pub(crate) fn file_button(ui: &mut Ui, c: &Change, on: bool, folder: bool) -> bool {
    let name = c.path.rsplit('/').next().unwrap_or_default();
    let hint = git_ui::change_hint(c.letter());
    let text = RichText::new(name).color(git_ui::change_color(ui, c.letter(), on));
    let dir = RichText::new(if folder { folder_of(&c.path) } else { "" }).weak();
    // The empty space on the right keeps the name on the left.
    let b = if folder {
        Button::selectable(on, (Icon::file(name).atom(), text, dir, Atom::grow()))
    } else {
        Button::selectable(on, (Icon::file(name).atom(), text, Atom::grow()))
    };
    let r = ui.add(b.truncate().min_size(vec2(ui.available_width(), 0.0))).on_hover_text(format!("{}\n{hint}", c.path));
    // A screen reader cannot tell the color.
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{name}: {hint}")));
    r.clicked()
}

/// The number of files in every state.
pub(crate) fn counts<'a>(ui: &mut Ui, changes: impl Iterator<Item = &'a Change> + Clone) {
    for letter in ['M', 'A', '?', 'D', '!'] {
        let count = changes.clone().filter(|c| c.letter() == letter).count();
        if count > 0 {
            let text = match letter {
                'M' => tr!("git.count_modified", count),
                'A' => tr!("git.count_added", count),
                '?' => tr!("git.count_new", count),
                'D' => tr!("git.count_deleted", count),
                _ => tr!("git.count_conflicts", count),
            };
            ui.colored_label(git_ui::change_color(ui, letter, false), text).on_hover_text(git_ui::change_hint(letter));
            ui.add_space(6.0);
        }
    }
}

enum Line<'a> {
    Folder(&'a str, Vec<&'a Change>),
    File(&'a Change),
}

/// Files grouped by folder, with check boxes when they can be `selected`. Returns the clicked file.
pub(crate) fn file_tree(
    ui: &mut Ui, root: &Path, changes: &[Change], closed: &mut BTreeSet<String>, shown: Option<&str>, mut selected: Option<&mut BTreeSet<String>>,
) -> Option<String> {
    let mut folders: BTreeMap<&str, Vec<&Change>> = BTreeMap::new();
    for c in changes {
        folders.entry(folder_of(&c.path)).or_default().push(c);
    }
    let mut lines = vec![];
    for (dir, files) in folders {
        let open = !closed.contains(dir);
        lines.push(Line::Folder(dir, files.clone()));
        if open {
            lines.extend(files.into_iter().map(Line::File));
        }
    }
    let mut clicked = None;
    compact_rows(ui);
    let row = ui.spacing().interact_size.y.max(16.0 + 2.0 * ui.spacing().button_padding.y);
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt("git-files").min_scrolled_height(0.0).auto_shrink(false).show_rows(ui, row, lines.len(), |ui, rows| {
        for line in &lines[rows] {
            let place = vec2(ui.available_width(), row);
            ui.allocate_ui_with_layout(place, Layout::left_to_right(Align::Center), |ui| match line {
                Line::Folder(dir, files) => {
                    let open = !closed.contains(*dir);
                    let arrow = if open { Icon::DOWN } else { Icon::RIGHT };
                    let mut turn = ui.add(arrow.only().frame(false)).clicked();
                    let name = if dir.is_empty() { root.to_owned() } else { root.join(dir) }.display().to_string();
                    if let Some(selected) = &mut selected {
                        folder_check(ui, files, selected, &name);
                    }
                    let count = RichText::new(files.len().to_string()).weak();
                    turn |= ui.add(Button::new((Icon::FOLDER.atom(), name.as_str(), count)).frame(false).truncate()).clicked();
                    if turn && !closed.remove(*dir) {
                        closed.insert((*dir).to_owned());
                    }
                }
                Line::File(c) => {
                    ui.add_space(24.0);
                    if let Some(selected) = &mut selected {
                        file_check(ui, c, selected);
                    }
                    if file_button(ui, c, shown == Some(c.path.as_str()), false) {
                        clicked = Some(c.path.clone());
                    }
                }
            });
        }
    });
    clicked
}

// ------------------------------------------------------------ Commit

/// Requests the differences of the chosen file, unless this has already been done.
pub(crate) fn ask(app: &App, root: &Path, preview: &mut Option<Preview>) {
    let Some(p) = preview.as_mut().filter(|p| !p.asked) else { return };
    p.asked = true;
    let (root, file) = (root.to_owned(), p.file.clone());
    app.job(move || {
        let path = root.join(&file);
        let diff = git::sides(&root, &path).map(|(old, new)| Box::new(Diff::new(old, new, Lang::from_path(&path))));
        Msg::Git(Reply::Preview { root, file, diff })
    });
}

pub fn commit_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool, focus: bool) -> bool {
    let Window { root, path, kind: Kind::Commit(form), error, focus: next_focus, .. } = w else { return false };
    if !can_commit(form, i) {
        ui.label(tr!("git.nothing_to_commit"));
        // The description of the last commit can be corrected without any changes.
        if i.has_head {
            ui.add_space(10.0);
            if ui.button(tr!("git.amend")).clicked() {
                form.options.amend = true;
                if form.message.trim().is_empty() {
                    form.message.clone_from(&i.last_message);
                }
                *next_focus = true;
            }
        }
        return true;
    }
    if form.preview.is_none() {
        let first = |c: &&Change| root.join(&c.path) == *path;
        let file = i.changes.iter().find(first).or_else(|| i.changes.iter().find(|c| form.selected.contains(&c.path))).or(i.changes.first());
        form.preview = file.map(|c| Preview::new(c.path.clone()));
    }
    ask(app, root, &mut form.preview);

    let mut keep = true;
    let area = room(ui, busy, error.is_some());
    let (top, bottom) = if app.git.sizes.diff {
        divide(ui, "commit-diff", area, true, &mut app.git.sizes.top, [180.0, 90.0])
    } else {
        let at = (area.bottom() - 26.0).max(area.top());
        (area.with_max_y(at), area.with_min_y(at))
    };
    let left = top.with_max_x(top.right() - OPTIONS - 14.0);
    let (files, message) = divide(ui, "commit-message", left, true, &mut app.git.sizes.files, [88.0, 70.0]);
    part(ui, "commit-files", files, |ui| keep = files_part(app, ui, root, form, i, busy));
    part(ui, "commit-message-part", message, |ui| message_part(ui, form, i, focus));
    part(ui, "commit-options", top.with_min_x(top.right() - OPTIONS), |ui| options_part(ui, form, i));
    if !form.options.amend {
        app.git.draft.clone_from(&form.message);
    }
    part(ui, "commit-diff-part", bottom, |ui| diff_part(app, ui, form, i));

    let unknown = i.user.is_empty() || i.email.is_empty();
    let ready = !busy
        && !form.message.trim().is_empty()
        && !form.name.trim().is_empty()
        && !form.email.trim().is_empty()
        && (!form.selected.is_empty() || form.options.amend || i.state.is_some());
    let mut push = None;
    bottom_row(ui, |ui| {
        let b = Button::new(RichText::new("Commit").color(Color32::WHITE)).fill(ACCENT);
        if ui.add_enabled(ready, b).clicked() {
            push = Some(false);
        }
        if ui.add_enabled(ready, Button::new("Commit + Push…")).clicked() {
            push = Some(true);
        }
        keep &= !ui.button(tr!("common.cancel")).clicked();
    });
    if let Some(push) = push {
        let dir = root.clone();
        let (message, selected, options) = (form.message.trim().to_owned(), form.selected.clone(), form.options.clone());
        let user = unknown.then(|| (form.name.clone(), form.email.clone()));
        *error = None;
        app.git_run(root, "Commit", Then::Committed(path.clone(), push), move || {
            if let Some((name, email)) = user {
                git::set_user(&dir, &name, &email)?;
            }
            git::commit(&dir, &message, &selected, &options)
        });
    }
    keep
}

/// The changed files; `false` when another window takes the place of this one.
fn files_part(app: &mut App, ui: &mut Ui, root: &Path, form: &mut CommitForm, i: &Info, busy: bool) -> bool {
    let mut rollback = None;
    ui.horizontal(|ui| {
        let mut all = !i.changes.is_empty() && form.selected.len() == i.changes.len();
        let text = tr!("git.all_files", count = form.selected.len(), total = i.changes.len());
        if ui.checkbox(&mut all, text).clicked() {
            form.selected = if all { i.changes.iter().map(|c| c.path.clone()).collect() } else { BTreeSet::new() };
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            fold_buttons(ui, &mut form.closed, &i.changes);
            ui.separator();
            if ui.add_enabled(!busy, Icon::RESET.only()).on_hover_text(tr!("git.refresh")).clicked() && app.save_all() {
                app.git_info(root);
            }
            let file = form.preview.as_ref().map(|p| &p.file).filter(|f| i.changes.iter().any(|c| c.path == **f && (!c.untracked() || c.removable())));
            let free = !busy && !app.git.running();
            if ui.add_enabled(free && file.is_some(), Icon::UNDO.only()).on_hover_text(tr!("git.rollback")).clicked() {
                rollback = file.map(|f| root.join(f));
            }
        });
    });
    let status = ui.spacing().interact_size.y;
    let list = ui.available_rect_before_wrap();
    let list = list.with_max_y((list.bottom() - status).max(list.top()));
    let shown = form.preview.as_ref().map(|p| p.file.clone());
    let clicked = part(ui, "list", list, |ui| file_tree(ui, root, &i.changes, &mut form.closed, shown.as_deref(), Some(&mut form.selected)));
    if let Some(file) = clicked {
        app.git.sizes.diff = true;
        if shown.as_ref() != Some(&file) {
            form.preview = Some(Preview::new(file));
        }
    }
    let bar = list.with_min_y(list.bottom()).with_max_y(list.bottom() + status);
    part(ui, "status", bar, |ui| {
        ui.horizontal_centered(|ui| {
            let branch = if i.branch.is_empty() { tr!("git.detached") } else { &i.branch };
            let color = ui.visuals().text_color();
            Icon::BRANCH.label(ui, color, branch).on_hover_text(root.display().to_string());
            ui.add_space(6.0);
            counts(ui, i.changes.iter());
        });
    });
    let Some(file) = rollback else { return true };
    app.git(Act::Rollback, &file);
    // The command may not have started.
    !matches!(app.dialog, Some(Dialog::Git(_)))
}

fn message_part(ui: &mut Ui, form: &mut CommitForm, i: &Info, focus: bool) {
    let label = ui
        .horizontal(|ui| {
            let label = ui.label(RichText::new(tr!("git.message")).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!i.recent.is_empty(), |ui| {
                    let (r, _) = MenuButton::from_button(Icon::HISTORY.only()).ui(ui, |ui| {
                        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            let mut seen = BTreeSet::new();
                            for c in i.recent.iter().filter(|c| seen.insert(c.subject.as_str())) {
                                let short: String = c.subject.chars().take(80).collect();
                                if ui.button(short).clicked() {
                                    form.message.clone_from(&c.subject);
                                    ui.close();
                                }
                            }
                        });
                    });
                    r.on_hover_text(tr!("git.recent_messages"));
                });
            });
            label
        })
        .inner;
    ScrollArea::vertical().id_salt("git-message").min_scrolled_height(0.0).auto_shrink(false).show(ui, |ui| {
        let size = vec2(0.0, ui.available_height() - 2.0);
        let edit = TextEdit::multiline(&mut form.message).desired_rows(1).desired_width(f32::INFINITY).min_size(size);
        let r = text_field(ui, edit).labelled_by(label.id);
        if focus {
            r.request_focus();
        }
    });
}

fn options_part(ui: &mut Ui, form: &mut CommitForm, i: &Info) {
    fn line(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> egui::Response {
        let l = ui.label(label);
        text_field(ui, TextEdit::singleline(text).hint_text(hint.to_owned()).desired_width(f32::INFINITY)).labelled_by(l.id)
    }
    ScrollArea::vertical().id_salt("git-options").min_scrolled_height(0.0).auto_shrink(false).show(ui, |ui| {
        heading(ui, "Git");
        if i.user.is_empty() || i.email.is_empty() {
            ui.weak(tr!("git.who"));
            line(ui, tr!("git.user_name"), &mut form.name, "");
            line(ui, "E-mail", &mut form.email, "");
            ui.add_space(6.0);
        }
        let user = if i.user.is_empty() || i.email.is_empty() { String::new() } else { format!("{} <{}>", i.user, i.email) };
        line(ui, tr!("git.author"), &mut form.options.author, &user).on_hover_text(tr!("git.author_hint"));
        ui.add_space(6.0);
        let amend = &mut form.options.amend;
        if ui.add_enabled(i.has_head && i.state.is_none(), Checkbox::new(amend, tr!("git.amend"))).clicked() {
            if *amend && form.message.trim().is_empty() {
                form.message.clone_from(&i.last_message);
            } else if !*amend && form.message == i.last_message {
                form.message.clear();
            }
        }
        ui.checkbox(&mut form.options.sign_off, tr!("git.sign_off"));
    });
}

fn diff_part(app: &mut App, ui: &mut Ui, form: &mut CommitForm, i: &Info) {
    let open = app.git.sizes.diff;
    let diff = form.preview.as_mut().and_then(|p| p.diff.as_mut());
    ui.horizontal(|ui| {
        let arrow = if open { Icon::DOWN } else { Icon::RIGHT };
        if ui.add(arrow.button(tr!("git.differences")).frame(false)).clicked() {
            app.git.sizes.diff = !open;
        }
        if !open {
            return;
        }
        ui.add_space(8.0);
        let mut diff = diff;
        if let Some(Ok(d)) = &mut diff {
            d.toolbar(ui);
        }
    });
    if !open {
        return;
    }
    preview_part(app, ui, &mut form.preview, i);
}

/// The differences of the chosen file.
pub(crate) fn preview_part(app: &mut App, ui: &mut Ui, preview: &mut Option<Preview>, i: &Info) {
    match preview {
        None => _ = ui.weak(tr!("git.pick_file")),
        Some(Preview { diff: None, .. }) => _ = ui.spinner(),
        Some(Preview { diff: Some(Err(e)), .. }) => _ = ui.weak(e.as_str()),
        Some(Preview { diff: Some(Ok(d)), .. }) => {
            let head = i.recent.first().map_or("HEAD", |c| c.hash.as_str());
            d.show(ui, &app.settings.colors, app.settings.dark, [head, tr!("git.your_version")], &mut app.git.sizes.sides);
        }
    }
}

// ------------------------------------------------------------ Push

pub fn push_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool) -> bool {
    if !can_push(i) {
        return git_ui::missing(app, ui, i, &w.path);
    }
    let Window { root, kind: Kind::Push(form), error, .. } = w else { return false };
    if !std::mem::replace(&mut form.asked, true) {
        let root = root.clone();
        let hashes: Vec<String> = i.outgoing.iter().map(|c| c.hash.clone()).collect();
        app.job(move || {
            let files = git::files_of(&root, &hashes);
            Msg::Git(Reply::Files { root, files })
        });
    }
    let area = room(ui, busy, error.is_some());
    let (left, right) = divide(ui, "push-files", area, false, &mut app.git.sizes.commits, [260.0, 200.0]);
    part(ui, "push-commits", left, |ui| commits_part(ui, root, form, i));
    part(ui, "push-files-part", right, |ui| {
        ui.horizontal(|ui| {
            ui.label(tr!("git.files_count", count = form.shown.len()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| fold_buttons(ui, &mut form.closed, &form.shown));
        });
        file_tree(ui, root, &form.shown, &mut form.closed, None, None);
    });

    let name = form.target.trim();
    let mut pressed = None;
    bottom_row(ui, |ui| {
        let b = Button::new(RichText::new("Push").color(Color32::WHITE)).fill(if form.force { DANGER } else { ACCENT });
        if ui.add_enabled(!busy && !name.is_empty(), b).clicked() {
            pressed = Some(true);
        }
        if ui.button(tr!("common.cancel")).clicked() {
            pressed = Some(false);
        }
        // The options stay on the left.
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.checkbox(&mut form.tags, tr!("git.push_tags"));
            ui.checkbox(&mut form.force, "Force push (--force-with-lease)").on_hover_text(tr!("git.force_hint"));
        });
    });
    if pressed == Some(true) {
        let refs = format!("refs/heads/{}:refs/heads/{name}", i.branch);
        let mut args = vec!["push"];
        if i.upstream.is_none() {
            args.push("--set-upstream");
        }
        if form.force {
            args.push("--force-with-lease");
        }
        if form.tags {
            args.push("--tags");
        }
        args.extend(["--", form.remote.as_str(), &refs]);
        app.git_terminal("Push", root, &args, None);
    }
    pressed.is_none()
}

/// The repository with its commits, and below them where they go.
fn commits_part(ui: &mut Ui, root: &Path, form: &mut PushForm, i: &Info) {
    let row = button_height(ui) + ui.spacing().item_spacing.y;
    let whole = ui.available_rect_before_wrap();
    let at = (whole.bottom() - 2.0 * row - 4.0).max(whole.top());
    let mut chosen = None;
    part(ui, "commits", whole.with_max_y(at), |ui| {
        ui.label(if i.outgoing.is_empty() { tr!("git.nothing_to_push").to_owned() } else { tr!("git.to_push", count = i.outgoing.len()) });
        ScrollArea::vertical().id_salt("git-commits").min_scrolled_height(0.0).auto_shrink(false).show(ui, |ui| {
            compact_rows(ui);
            ui.spacing_mut().item_spacing.y = 1.0;
            let name = root.file_name().unwrap_or_default().to_string_lossy();
            let text = format!("{name}   {} → {} : {}", i.branch, form.remote, form.target.trim());
            let b = Button::selectable(form.commit.is_none(), (Icon::BRANCH.follows_text(), RichText::new(text).strong(), Atom::grow()));
            let b = b.image_tint_follows_text_color(true).gap(2.0 * GAP).truncate().min_size(vec2(ui.available_width(), 0.0));
            if ui.add(b).on_hover_text(root.display().to_string()).clicked() {
                chosen = Some(None);
            }
            for c in &i.outgoing {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let b = Button::selectable(form.commit.as_ref() == Some(&c.hash), c.subject.as_str()).right_text(RichText::new(&c.short).weak());
                    let r = ui.add(b.truncate().min_size(vec2(ui.available_width(), 0.0)));
                    if r.on_hover_text(format!("{}\n{}\n{}", c.subject, c.author, c.date)).clicked() {
                        chosen = Some(Some(c.hash.clone()));
                    }
                });
            }
        });
    });
    if let Some(commit) = chosen {
        form.choose(commit, &i.outgoing);
    }
    part(ui, "target", whole.with_min_y(at + 4.0), |ui| {
        ui.horizontal(|ui| {
            let l = ui.label(tr!("git.remote"));
            let names = ComboBox::from_id_salt("git-remotes").selected_text(form.remote.as_str()).width(ui.available_width()).truncate();
            let list = names.show_ui(ui, |ui| {
                for (n, url) in &i.remotes {
                    ui.selectable_value(&mut form.remote, n.clone(), n).on_hover_text(url);
                }
            });
            list.response.labelled_by(l.id);
        });
        ui.horizontal(|ui| {
            let l = ui.label(tr!("git.branch"));
            text_field(ui, TextEdit::singleline(&mut form.target).desired_width(ui.available_width())).labelled_by(l.id);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_many_commits_are_joined() {
        let commit = |list: &[(char, &str)]| list.iter().map(|(work, path)| Change { path: (*path).into(), index: ' ', work: *work }).collect::<Vec<_>>();
        let commits = [commit(&[('A', "new"), ('A', "gone"), ('D', "back"), ('M', "old")]), commit(&[('M', "new"), ('D', "gone"), ('A', "back"), ('D', "old")])];
        let all: Vec<_> = joined(commits.iter()).iter().map(|c| (c.letter(), c.path.clone())).collect();
        assert_eq!(all, [('M', "back".into()), ('A', "new".into()), ('D', "old".into())]);
    }
}
