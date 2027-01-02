//! The “Rollback” window: a tree of all changed files, in which the files the command was called for are selected.

use crate::app::App;
use crate::commit_ui::{self, Preview, bottom_row, counts, divide, file_button, file_check, folder_check, folder_of, part, room};
use crate::git::{self, Change, Info};
use crate::git_ui::{Kind, Then, Window};
use crate::icons::Icon;
use crate::ui::{DANGER, compact_rows};
use egui::{Align, Button, Checkbox, Color32, Layout, RichText, Role, ScrollArea, Ui, WidgetInfo, vec2};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The key of the top row in `closed`; no folder has such a name.
const ALL: &str = "/";

pub struct RollbackForm {
    /// Files can stay here when they are not listed, so the selection returns together with the new files.
    pub selected: BTreeSet<String>,
    /// Whether to delete the new files too.
    new: bool,
    /// The main `CMakeLists.txt` of the project, relative to the repository.
    main: String,
    /// The highlighted file.
    pub preview: Option<Preview>,
    /// The differences of the highlighted file are visible.
    diff: bool,
    /// Without folders.
    flat: bool,
    /// Collapsed folders.
    closed: BTreeSet<String>,
}

impl RollbackForm {
    pub fn new(main: String) -> Self {
        Self { selected: BTreeSet::new(), new: true, main, preview: None, diff: false, flat: false, closed: BTreeSet::new() }
    }

    /// Accepts the repository state; the `first` time selects the files in `path`.
    pub fn accept(&mut self, root: &Path, path: &Path, i: &Info, first: bool) {
        if first {
            self.selected = i.changes.iter().filter(|c| git::covers(root, path, c)).map(|c| c.path.clone()).collect();
            let file = self.files(i).into_iter().find(|c| self.selected.contains(&c.path)).map(|c| c.path.clone());
            self.preview = file.map(Preview::new);
        }
        self.selected.retain(|s| i.changes.iter().any(|c| c.path == *s));
        self.preview.take_if(|p| !i.changes.iter().any(|c| c.path == p.file));
        if let Some(p) = &mut self.preview {
            // The file may have changed too.
            p.asked = false;
        }
    }

    fn can_delete(&self, i: &Info) -> bool {
        // Before the first commit, or in a project that is not in it yet, deleting the new files would delete the whole project.
        let uncommitted = !i.has_head || i.changes.iter().any(|c| c.is_new() && c.path == self.main);
        !uncommitted && i.changes.iter().any(Change::removable)
    }

    /// The files that can be rolled back with the current options.
    fn files<'a>(&self, i: &'a Info) -> Vec<&'a Change> {
        let delete = self.new && self.can_delete(i);
        i.changes.iter().filter(|c| !c.untracked() || delete && c.removable()).collect()
    }

    /// Without any files there is only a message.
    fn has_files(&self, i: &Info) -> bool {
        self.can_delete(i) || i.changes.iter().any(|c| !c.untracked())
    }

    /// The size of the window; `None` when it is as large as its content.
    pub fn size(&self, i: &Info) -> Option<egui::Vec2> {
        self.has_files(i).then(|| if self.diff { vec2(1240.0, 900.0) } else { vec2(620.0, 600.0) })
    }
}

enum Row<'a> {
    Group { key: &'a str, name: String, files: Vec<&'a Change> },
    File(&'a Change),
}

/// The deepest folder that contains all the files.
fn common_dir<'a>(files: &[&'a Change]) -> &'a str {
    let mut dir = files.first().map_or("", |c| folder_of(&c.path));
    for c in files {
        while !dir.is_empty() && !c.path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')) {
            dir = folder_of(dir);
        }
    }
    dir
}

/// Adds a folder with its content: first the subfolders, then the files. Folders with just one subfolder are joined with it.
fn add_folder<'a>(rows: &mut Vec<(usize, Row<'a>)>, depth: usize, key: &'a str, name: String, files: Vec<&'a Change>, closed: &BTreeSet<String>) {
    let skip = if key.is_empty() { 0 } else { key.len() + 1 };
    let mut folders: BTreeMap<&str, Vec<&Change>> = BTreeMap::new();
    let mut direct = vec![];
    if !closed.contains(key) {
        for &c in &files {
            match c.path[skip..].split_once('/') {
                Some((folder, _)) => folders.entry(folder).or_default().push(c),
                None => direct.push((depth + 1, Row::File(c))),
            }
        }
    }
    rows.push((depth, Row::Group { key, name, files }));
    for files in folders.into_values() {
        let dir = common_dir(&files);
        add_folder(rows, depth + 1, dir, dir[skip..].to_owned(), files, closed);
    }
    rows.extend(direct);
}

/// The visible rows with their depth.
fn tree<'a>(root: &Path, files: &[&'a Change], flat: bool, closed: &BTreeSet<String>) -> Vec<(usize, Row<'a>)> {
    let mut rows = vec![(0, Row::Group { key: ALL, name: tr!("git.changes").to_owned(), files: files.to_vec() })];
    if files.is_empty() || closed.contains(ALL) {
        return rows;
    }
    if flat {
        rows.extend(files.iter().map(|c| (1, Row::File(c))));
    } else {
        let dir = common_dir(files);
        let name = if dir.is_empty() { root.to_owned() } else { root.join(dir) }.display().to_string();
        add_folder(&mut rows, 1, dir, name, files.to_vec(), closed);
    }
    rows
}

pub fn body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool) -> bool {
    let title = w.kind.title();
    let Window { root, kind: Kind::Rollback(form), error, .. } = w else { return false };
    if !form.has_files(i) {
        ui.label(tr!("git.no_changes"));
        return true;
    }
    if form.diff {
        commit_ui::ask(app, root, &mut form.preview);
    }
    let area = room(ui, busy, error.is_some());
    let (top, bottom) = if form.diff {
        let (top, bottom) = divide(ui, "rollback-diff", area, true, &mut app.git.sizes.top, [200.0, 90.0]);
        (top, Some(bottom))
    } else {
        (area, None)
    };
    part(ui, "rollback-files", top, |ui| files_part(ui, root, form, i));
    if let Some(bottom) = bottom {
        part(ui, "rollback-diff-part", bottom, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("git.differences")).strong());
                ui.add_space(8.0);
                if let Some(Ok(d)) = form.preview.as_mut().and_then(|p| p.diff.as_mut()) {
                    d.toolbar(ui);
                }
            });
            commit_ui::preview_part(app, ui, &mut form.preview, i);
        });
    }

    let chosen: Vec<_> = form.files(i).into_iter().filter(|c| form.selected.contains(&c.path)).collect();
    let (mut pressed, mut keep) = (false, true);
    bottom_row(ui, |ui| {
        keep = !ui.button(tr!("common.close")).clicked();
        let b = Button::new(RichText::new(tr!("git.rollback_button")).color(Color32::WHITE)).fill(DANGER);
        pressed = ui.add_enabled(!busy && !chosen.is_empty(), b).on_hover_text(tr!("git.rollback_text")).clicked();
    });
    if pressed {
        *error = None;
        // Only the files shown here, even if others have appeared since.
        let names: BTreeSet<_> = chosen.iter().map(|c| c.path.clone()).collect();
        let delete: BTreeSet<_> =
            chosen.iter().filter(|c| form.new && form.can_delete(i) && c.removable()).map(|c| c.path.clone()).collect();
        let removed = delete.iter().map(|n| root.join(n)).collect();
        let (dir, history) = (root.clone(), app.local_history());
        app.git_run(root, title, Then::Removed(removed), move || git::rollback(&dir, &names, &delete, |f| history.record_tree(f)));
    }
    keep
}

/// The tools, the tree, the number of selected files and the option.
fn files_part(ui: &mut Ui, root: &Path, form: &mut RollbackForm, i: &Info) {
    let named = |r: egui::Response, name: &'static str, on: bool| {
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
        r.on_hover_text(name).clicked()
    };
    ui.horizontal(|ui| {
        let diff = Button::new(Icon::DIFF.mark_atom(Color32::WHITE)).selected(form.diff);
        if named(ui.add_enabled(form.diff || form.preview.is_some(), diff), tr!("git.diff"), form.diff) {
            form.diff = !form.diff;
        }
        ui.separator();
        if named(ui.add(Icon::GROUP.only().selected(!form.flat)), tr!("git.group_folders"), !form.flat) {
            form.flat = !form.flat;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if named(ui.add_enabled(!form.flat, Icon::FOLD.only()), tr!("git.collapse_all"), false) {
                // With all parent folders, because any of them may have its own row.
                for c in &i.changes {
                    let mut dir = folder_of(&c.path);
                    while !dir.is_empty() {
                        form.closed.insert(dir.to_owned());
                        dir = folder_of(dir);
                    }
                }
                form.closed.insert(String::new());
            }
            if named(ui.add(Icon::UNFOLD.only()), tr!("git.expand_all"), false) {
                form.closed.clear();
            }
        });
    });

    let files = form.files(i);
    let line = ui.spacing().interact_size.y.max(20.0) + ui.spacing().item_spacing.y;
    let whole = ui.available_rect_before_wrap();
    let at = (whole.bottom() - 2.0 * line).max(whole.top());
    let list = whole.with_max_y(at);
    ui.painter().rect_stroke(list, 2.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
    part(ui, "rollback-tree", list.shrink(4.0), |ui| tree_part(ui, root, form, &files));
    part(ui, "rollback-below", whole.with_min_y(at), |ui| {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), line), Layout::left_to_right(Align::Center), |ui| {
            counts(ui, files.iter().copied().filter(|c| form.selected.contains(&c.path)));
        });
        let can_delete = form.can_delete(i);
        let mut on = can_delete && form.new;
        let hint = if on { tr!("git.rollback_deletes") } else { tr!("git.rollback_keeps") };
        if ui.add_enabled(can_delete, Checkbox::new(&mut on, tr!("git.rollback_new"))).on_hover_text(hint).clicked() {
            form.new = on;
        }
    });
}

fn tree_part(ui: &mut Ui, root: &Path, form: &mut RollbackForm, files: &[&Change]) {
    let rows = tree(root, files, form.flat, &form.closed);
    compact_rows(ui);
    let height = ui.spacing().interact_size.y.max(16.0 + 2.0 * ui.spacing().button_padding.y);
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().id_salt("rollback-tree").min_scrolled_height(0.0).auto_shrink(false).show_rows(ui, height, rows.len(), |ui, range| {
        for (depth, row) in &rows[range] {
            let place = vec2(ui.available_width(), height);
            ui.allocate_ui_with_layout(place, Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(*depth as f32 * 18.0);
                match row {
                    Row::Group { key, name, files } => {
                        let arrow = if form.closed.contains(*key) { Icon::RIGHT } else { Icon::DOWN };
                        let mut turn = ui.add(arrow.only().frame(false)).clicked();
                        folder_check(ui, files, &mut form.selected, name);
                        let count = RichText::new(tr!("git.files_count", count = files.len())).weak();
                        let b = if *key == ALL {
                            Button::new((RichText::new(name).strong(), count))
                        } else {
                            Button::new((Icon::FOLDER.atom(), name.as_str(), count))
                        };
                        turn |= ui.add(b.frame(false).truncate()).clicked();
                        if turn && !form.closed.remove(*key) {
                            form.closed.insert((*key).to_owned());
                        }
                    }
                    Row::File(c) => {
                        // The place of the arrow.
                        ui.add_space(18.0);
                        file_check(ui, c, &mut form.selected);
                        let on = form.preview.as_ref().is_some_and(|p| p.file == c.path);
                        if file_button(ui, c, on, form.flat) && !on {
                            form.preview = Some(Preview::new(c.path.clone()));
                        }
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_nested_and_joined() {
        let list = ["main/main.cpp", "main/models/Defines.h", "main/view/a/b/x.c", "main/view/a/b/y.c"];
        let changes = list.map(|p| Change { path: p.into(), index: ' ', work: 'M' });
        let files: Vec<_> = changes.iter().collect();
        let names = |files: &[&Change], flat: bool, closed: &[&str]| {
            let closed = closed.iter().map(|c| (*c).to_owned()).collect();
            let rows = tree(Path::new("/p"), files, flat, &closed);
            rows.iter()
                .skip(1)
                .map(|(depth, r)| match r {
                    Row::Group { name, files, .. } => format!("{depth} {name} {}", files.len()),
                    Row::File(c) => format!("{depth} {}", c.path),
                })
                .collect::<Vec<_>>()
        };
        let top = Path::new("/p").join("main").display().to_string();
        assert_eq!(
            names(&files, false, &["main/view/a/b"]),
            [format!("1 {top} 4"), "2 models 1".into(), "3 main/models/Defines.h".into(), "2 view/a/b 2".into(), "2 main/main.cpp".into()]
        );
        assert_eq!(names(&files, true, &[]).len(), 4);
        assert!(names(&files, false, &[ALL]).is_empty() && names(&[], false, &[]).is_empty());
        // Similar names are different folders.
        let changes = ["ab/x", "a/x"].map(|p| Change { path: p.into(), index: ' ', work: 'M' });
        assert_eq!(common_dir(&changes.iter().collect::<Vec<_>>()), "");
    }
}
