//! Dialog windows.

use crate::cmake::List;
use crate::app::{App, Msg, Pick, TaskKind};
use crate::icons::Icon;
use crate::avr;
use crate::esp8266;
use crate::idf::{self, Family};
use crate::import;
use crate::lang;
use crate::launcher::{self, Package, Place};
use crate::new_item::{self, Kind};
use crate::project::{self, Project, Source};
use crate::settings::Settings;
use crate::settings_pages::{self as pages, Capture};
use crate::text_menu::text_field;
use crate::ui::{row_action, slider};
use egui::{Button, ComboBox, Grid, Key, Modal, Panel, RichText, ScrollArea, TextEdit, Ui};
use std::path::{Path, PathBuf};

pub enum Dialog {
    NewProject(Box<NewProject>),
    Import(Box<Import>),
    RenameProject(Box<crate::rename_project::Window>),
    Idf(IdfManager),
    Settings(Box<SettingsWindow>),
    Project(Box<Project>),
    Prompt { what: Prompt, text: String, focus: bool, error: Option<String> },
    Delete(PathBuf),
    ChangeTarget(String),
    EraseFlash,
    /// Writing the Arduino bootloader to an AVR chip, which also erases its program.
    AvrBootloader,
    FlashFile(Box<crate::flash_file::Window>),
    /// The question about enabling GDB Stub for a board without JTAG.
    GdbStub,
    MissingToolchain,
    BrokenPython,
    Unsaved,
    Git(Box<crate::git_ui::Window>),
    OpenFile(Box<crate::navigate::OpenFile>),
    GotoLine(crate::navigate::GotoLine),
    Structure(Box<crate::structure::Structure>),
    History(Box<crate::history::Window>),
    Partitions(Box<crate::partitions::Editor>),
    About,
    License,
}

#[derive(Clone)]
pub enum Prompt {
    NewFile(PathBuf),
    NewDir(PathBuf),
    /// A file or files with an extension chosen from a list.
    New { dir: PathBuf, kind: Kind, ext: &'static str },
    Move(PathBuf),
    Component,
}

impl Prompt {
    pub fn new_item(dir: &Path, kind: Kind) -> Self {
        Self::New { dir: dir.to_owned(), kind, ext: kind.extensions()[0] }
    }
}

impl Dialog {
    pub fn prompt(what: Prompt, text: &str) -> Self {
        Self::Prompt { what, text: text.into(), focus: true, error: None }
    }
}

pub struct NewProject {
    pub name: String,
    pub parent: String,
    pub source: Source,
    pub target: String,
    pub idf: Option<PathBuf>,
    pub family: Family,
    /// An index in [`esp8266::BOARDS`].
    pub board: usize,
    /// An index in [`avr::BOARDS`]; `None` for a chip without a board.
    pub avr_board: Option<usize>,
    /// Shows the chip, the clock and the programmer of a board. Without a board they are always visible.
    pub avr_advanced: bool,
    pub avr: avr::Options,
    pub filter: String,
    pub error: Option<String>,
}

impl NewProject {
    pub fn new(app: &App, family: Family) -> Self {
        Self {
            name: tr!("new_project.default_name").into(),
            parent: app.settings.projects_dir.display().to_string(),
            source: Source::TemplateC,
            target: family.target().into(),
            idf: app.default_installation(family).map(|i| i.path.clone()),
            family,
            board: 0,
            avr_board: Some(0),
            avr_advanced: false,
            avr: avr::BOARDS[0].options(),
            filter: String::new(),
            error: None,
        }
    }
}

#[derive(Default)]
pub struct Import {
    pub from: String,
    pub name: String,
    pub parent: String,
    pub target: String,
    pub idf: Option<PathBuf>,
    /// The chip has just been recognized, so the SDK has to be matched to it.
    pub choose_sdk: bool,
    /// The directory `plan` concerns.
    pub scanned: Option<PathBuf>,
    pub plan: Option<Result<import::Plan, String>>,
    pub busy: bool,
    pub error: Option<String>,
}

impl Import {
    pub fn new(app: &App) -> Self {
        Self { parent: app.settings.projects_dir.display().to_string(), target: "esp32".into(), ..Default::default() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SettingsPage {
    #[default]
    General,
    Colors,
    Style,
    Warnings,
    Shortcuts,
    Terminal,
    Ai,
    Esp,
    Esp8266,
    Avr,
}

impl SettingsPage {
    /// Pages from the list under the “Editor” button.
    fn in_editor(self) -> bool {
        matches!(self, Self::Colors | Self::Style | Self::Warnings)
    }

    fn name(self) -> &'static str {
        match self {
            Self::General => tr!("settings.general"),
            Self::Colors => tr!("settings.colors"),
            Self::Style => tr!("settings.style"),
            Self::Warnings => tr!("settings.warnings"),
            Self::Shortcuts => tr!("settings.shortcuts"),
            Self::Terminal => tr!("task.terminal"),
            Self::Ai => "AI",
            Self::Esp => Family::Esp32.name(),
            Self::Esp8266 => Family::Esp8266.name(),
            Self::Avr => Family::Avr.name(),
        }
    }

    /// The settings `s` with the default values of this page.
    fn defaults(self, s: &Settings) -> Settings {
        let (d, s) = (Settings::default(), s.clone());
        match self {
            Self::General => {
                let keep = Settings {
                    language: s.language.clone(),
                    colors: s.colors.clone(),
                    style: s.style.clone(),
                    warnings: s.warnings.clone(),
                    shortcuts: s.shortcuts.clone(),
                    terminal: s.terminal.clone(),
                    ai: s.ai.clone(),
                    ..d
                };
                with_options(&s, &keep)
            }
            Self::Colors => Settings { colors: d.colors, ..s },
            Self::Style => Settings { style: d.style, ..s },
            Self::Warnings => Settings { warnings: d.warnings, ..s },
            Self::Shortcuts => Settings { shortcuts: d.shortcuts, ..s },
            Self::Terminal => Settings { terminal: d.terminal, ..s },
            Self::Ai => Settings { ai: d.ai, ..s },
            Self::Esp | Self::Esp8266 | Self::Avr => s,
        }
    }
}

/// The settings window. The pages are visible only with an open project; without it there is only the general one.
pub struct SettingsWindow {
    /// A copy of the settings; it takes effect only after “Save”.
    pub options: Settings,
    pub page: SettingsPage,
    /// Whether the list under the “Editor” button is expanded.
    pub editor_open: bool,
    /// The theme whose colors the color page shows.
    pub dark_colors: bool,
    pub capture: Capture,
    pub idf: IdfManager,
    pub esp8266: IdfManager,
    pub avr: IdfManager,
}

impl SettingsWindow {
    pub fn new(app: &App) -> Self {
        Self {
            options: app.settings.clone(),
            page: SettingsPage::default(),
            editor_open: false,
            dark_colors: app.settings.dark,
            capture: Capture::default(),
            idf: IdfManager::default(),
            esp8266: IdfManager::new(Family::Esp8266),
            avr: IdfManager::new(Family::Avr),
        }
    }

    /// The SDK versions on the open page.
    pub fn manager(&mut self) -> &mut IdfManager {
        match self.page {
            SettingsPage::Esp8266 => &mut self.esp8266,
            SettingsPage::Avr => &mut self.avr,
            _ => &mut self.idf,
        }
    }
}

pub struct IdfManager {
    pub family: Family,
    pub root: String,
    pub version: Option<String>,
    pub targets: Vec<String>,
    pub show_old: bool,
}

impl Default for IdfManager {
    fn default() -> Self {
        Self::new(Family::Esp32)
    }
}

impl IdfManager {
    pub fn new(family: Family) -> Self {
        let root = match family {
            Family::Esp32 => idf::install_root(),
            Family::Esp8266 => esp8266::default_root(),
            Family::Avr => avr::default_root(),
        };
        Self {
            family,
            root: root.display().to_string(),
            version: None,
            targets: vec![],
            show_old: false,
        }
    }
}

/// What to do with the window after drawing.
enum Next {
    Keep(Dialog),
    Close,
}

pub fn show(app: &mut App, ui: &mut Ui) {
    menuconfig(app, ui);
    if let Some(d) = app.dialog.take() {
        let mut next = Next::Close;
        let mut frame = egui::Frame::popup(ui.style()).inner_margin(20);
        if matches!(d, Dialog::Settings(_)) && app.project.is_some() {
            // The page panel reaches the edge of the window.
            frame = frame.inner_margin(0);
        }
        let modal = modal(ui, "window", frame, |ui| {
            next = match d {
                Dialog::NewProject(n) => new_project(app, ui, n),
                Dialog::Import(n) => import(app, ui, n),
                Dialog::RenameProject(w) => crate::rename_project::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::RenameProject(w))),
                Dialog::Idf(m) => idf_manager(app, ui, m),
                Dialog::Settings(s) => settings(app, ui, s),
                Dialog::Project(p) => project_settings(app, ui, p),
                Dialog::Prompt { what, text, focus, error } => prompt(app, ui, what, text, focus, error),
                Dialog::Delete(p) => delete(app, ui, p),
                Dialog::ChangeTarget(t) => {
                    let msg = tr!("target.change_text", target = idf::target_label(&t));
                    match confirm(ui, tr!("target.change_title"), &msg, tr!("target.change_button"), crate::ui::ACCENT) {
                        Some(true) => {
                            app.set_target(&t);
                            Next::Close
                        }
                        Some(false) => Next::Close,
                        None => Next::Keep(Dialog::ChangeTarget(t)),
                    }
                }
                Dialog::EraseFlash => {
                    let text = if app.family() == Family::Avr { tr!("avr.erase_text") } else { tr!("erase.text") };
                    match confirm(ui, tr!("erase.title"), text, tr!("erase.button"), crate::ui::DANGER) {
                        Some(true) => {
                            app.idf(TaskKind::Flash, tr!("task.erase_flash"), &["erase-flash"]);
                            // `idf` may have set its own window; we do not overwrite it.
                            Next::Close
                        }
                        Some(false) => Next::Close,
                        None => Next::Keep(Dialog::EraseFlash),
                    }
                }
                Dialog::AvrBootloader => {
                    let target = app.project.as_ref().map_or(avr::TARGET, |p| p.target.as_str());
                    let programmer = if target == "atmega2560" { "Arduino Mega (USB)" } else { "Arduino (USB)" };
                    let text = tr!("avr.bootloader_text", chip = idf::target_label(target), programmer);
                    match confirm(ui, tr!("avr.bootloader_title"), &text, tr!("flash_file.flash"), crate::ui::DANGER) {
                        Some(true) => {
                            app.idf(TaskKind::Flash, tr!("avr.bootloader_title"), &["bootloader-flash"]);
                            Next::Close
                        }
                        Some(false) => Next::Close,
                        None => Next::Keep(Dialog::AvrBootloader),
                    }
                }
                Dialog::FlashFile(w) => crate::flash_file::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::FlashFile(w))),
                Dialog::GdbStub => match confirm(ui, tr!("debug.stub_title"), tr!("debug.stub_text"), tr!("debug.stub_button"), crate::ui::ACCENT) {
                    Some(true) => {
                        app.enable_gdb_stub();
                        Next::Close
                    }
                    Some(false) => Next::Close,
                    None => Next::Keep(Dialog::GdbStub),
                },
                Dialog::MissingToolchain => missing_toolchain(app, ui),
                Dialog::BrokenPython => broken_python(app, ui),
                Dialog::Unsaved => unsaved(app, ui),
                Dialog::Git(w) => crate::git_ui::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::Git(w))),
                Dialog::OpenFile(w) => crate::navigate::open_file(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::OpenFile(w))),
                Dialog::GotoLine(w) => crate::navigate::goto_line(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::GotoLine(w))),
                Dialog::Structure(w) => crate::structure::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::Structure(w))),
                Dialog::History(w) => crate::history::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::History(w))),
                Dialog::Partitions(w) => crate::partitions::show(app, ui, w).map_or(Next::Close, |w| Next::Keep(Dialog::Partitions(w))),
                Dialog::About => Next::Keep(if crate::help::about(app, ui) { Dialog::License } else { Dialog::About }),
                Dialog::License => {
                    crate::help::license(ui);
                    Next::Keep(Dialog::License)
                }
            };
        });
        if let Next::Keep(d) = next
            && !modal.should_close()
            && app.dialog.is_none()
        {
            app.dialog = Some(d);
        } else {
            to_center(ui, "window");
        }
    }
    rename(app, ui);
}

/// The position of a window moved by its title.
#[derive(Clone, Copy, Default)]
struct Position {
    /// The offset from the center.
    offset: egui::Vec2,
    /// The size from the previous drawing.
    size: egui::Vec2,
}

fn place_id(id: &str) -> egui::Id {
    egui::Id::unique(("window-position", id))
}

/// The next window with this identifier will open in the center.
fn to_center(ui: &Ui, id: &str) {
    ui.data_mut(|d| d.remove_temp::<Position>(place_id(id)));
}

/// A window that can be moved by its bar from [`title_bar`], but only so that all of it stays visible.
fn modal<T>(ui: &Ui, id: &str, frame: egui::Frame, content: impl FnOnce(&mut Ui) -> T) -> egui::ModalResponse<T> {
    let place = place_id(id);
    let Position { offset: wanted, size } = ui.data(|d| d.get_temp(place)).unwrap_or_default();
    let room = ((ui.ctx().content_rect().size() - size) / 2.0).max(egui::Vec2::ZERO);
    let offset = wanted.clamp(-room, room);
    // The title bar does not know its window.
    let drag = egui::Id::unique("window-drag");
    let border = frame.stroke.width;
    ui.data_mut(|d| {
        d.remove_temp::<egui::Vec2>(drag);
        d.insert_temp(bar_id(), (frame.inner_margin, size.x - 2.0 * border));
    });
    let radius = frame.corner_radius;
    let mut background = None;
    let mut window = Modal::new(egui::Id::unique(id)).frame(frame);
    window.area = window.area.anchor(egui::Align2::CENTER_CENTER, offset);
    let r = window.show(ui.ctx(), |ui| {
        crate::ui::window_buttons(ui);
        background = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
        content(ui)
    });
    // Drawn under the title, but only now, when the width of the window is known.
    if let Some((painter, place)) = background {
        let mut bar = r.response.rect.shrink(border);
        bar.max.y = bar.top() + TITLE_BAR;
        let shade = if ui.visuals().dark_mode { egui::Color32::from_white_alpha(16) } else { egui::Color32::from_black_alpha(22) };
        let corners = egui::CornerRadius { sw: 0, se: 0, ..radius };
        let line = egui::Shape::hline(bar.x_range(), bar.bottom(), ui.visuals().widgets.noninteractive.bg_stroke);
        painter.set(place, egui::Shape::Vec(vec![egui::Shape::rect_filled(bar, corners, shade), line]));
    }
    // While dragging we remember the position from before the limit, so that the window does not come off the pointer.
    let moved = ui.data_mut(|d| d.remove_temp::<egui::Vec2>(drag)).map_or(offset, |by| wanted + by);
    if moved != wanted {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(place, Position { offset: moved, size: r.response.rect.size() }));
    r
}

/// The height of the title bar.
const TITLE_BAR: f32 = 38.0;

/// The title bar: a separate strip across the whole window, like in the windows of the system. Dragging any part of it moves the window.
/// `right` adds buttons before the close button; they must set their own cursor, because the bar under them is hovered too.
/// Returns whether the close button was clicked.
fn title_bar(ui: &mut Ui, text: &str, close_hint: &str, right: impl FnOnce(&mut Ui)) -> bool {
    // The bar also covers the margin of the window, and a window can be wider than the space given to its content.
    let (margin, width) = ui.data(|d| d.get_temp::<(egui::Margin, f32)>(bar_id())).unwrap_or_default();
    let inner = ui.max_rect();
    let min = egui::pos2(inner.left() - margin.leftf(), ui.cursor().top() - margin.topf());
    let right_edge = (inner.right() + margin.rightf()).max(min.x + width);
    let bar = egui::Rect::from_min_max(min, egui::pos2(right_edge, min.y + TITLE_BAR));
    // Before the buttons, so that they are above it.
    let r = ui.interact(bar, ui.scope_id().with("title-bar"), egui::Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
    if r.dragged() {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        // Before `data_mut`, because reading also locks the context.
        let by = r.drag_delta();
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("window-drag"), by));
    }
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(egui::vec2(8.0, 0.0))).layout(layout));
    let close = row.add(Icon::CLOSE.only()).on_hover_text(close_hint).on_hover_cursor(egui::CursorIcon::Default).clicked();
    right(&mut row);
    row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add_space(6.0);
        // Selecting the text would take over dragging the window.
        ui.add(egui::Label::new(RichText::new(text).size(16.0).strong()).selectable(false).truncate());
    });
    ui.expand_to_include_x(inner.right());
    ui.add_space(TITLE_BAR - margin.topf());
    close
}

fn bar_id() -> egui::Id {
    egui::Id::unique("window-title-bar")
}

/// The title bar of a window with a close button that works like the Esc key.
pub fn title(ui: &mut Ui, text: &str) {
    if title_bar(ui, text, tr!("common.close"), |_| {}) {
        ui.close();
    }
    ui.add_space(12.0);
}

pub fn error(ui: &mut Ui, e: Option<&String>) {
    if let Some(e) = e {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
}

/// The “Cancel” and confirm buttons; `Some(true)` = confirmed.
pub fn buttons(ui: &mut Ui, ok: &str, enabled: bool) -> Option<bool> {
    colored_buttons(ui, ok, enabled, crate::ui::ACCENT)
}

pub fn colored_buttons(ui: &mut Ui, ok: &str, enabled: bool, color: egui::Color32) -> Option<bool> {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let b = Button::new(RichText::new(ok).color(egui::Color32::WHITE)).fill(color);
        if ui.add_enabled(enabled, b).clicked() {
            return Some(true);
        }
        ui.button(tr!("common.cancel")).clicked().then_some(false)
    })
    .inner
}

fn confirm(ui: &mut Ui, head: &str, msg: &str, ok: &str, color: egui::Color32) -> Option<bool> {
    ui.set_width(440.0);
    title(ui, head);
    ui.label(msg);
    colored_buttons(ui, ok, true, color)
}

fn new_project(app: &mut App, ui: &mut Ui, mut n: Box<NewProject>) -> Next {
    ui.set_width(640.0);
    title(ui, tr!("new_project.title"));
    if app.default_installation(n.family).is_none() {
        return no_idf(app, ui, n.family, Dialog::NewProject(n));
    }
    let idf_path = valid_idf(app, &mut n.idf, n.family);
    Grid::new("new-project").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
        let l = ui.label(tr!("common.name"));
        text_field(ui, TextEdit::singleline(&mut n.name).desired_width(320.0)).labelled_by(l.id);
        ui.end_row();
        let l = ui.label(tr!("common.folder"));
        ui.horizontal(|ui| {
            text_field(ui, TextEdit::singleline(&mut n.parent).desired_width(320.0)).labelled_by(l.id);
            if ui.button(tr!("common.choose")).clicked() {
                app.pick(Pick::ProjectParent, Path::new(&n.parent));
            }
        });
        ui.end_row();
        if n.family == Family::Avr {
            avr_board(ui, &mut n);
        }
        if n.family == Family::Esp8266 {
            let l = ui.label(tr!("esp8266.board"));
            let shown = |b: &esp8266::Board| format!("{} · {} MB", b.name, b.flash_mb);
            ComboBox::from_id_salt("board")
                .selected_text(shown(&esp8266::BOARDS[n.board]))
                .width(180.0)
                .show_ui(ui, |ui| {
                    for (i, b) in esp8266::BOARDS.iter().enumerate() {
                        ui.selectable_value(&mut n.board, i, shown(b));
                    }
                })
                .response
                .labelled_by(l.id)
                .on_hover_text(tr!("esp8266.board_hint"));
            ui.end_row();
        }
        sdk_row(app, ui, &mut n.idf, &mut n.target, Some(n.family));
        if n.family != Family::Avr || avr_advanced(ui, &mut n) {
            target_row(ui, n.idf.as_deref(), &mut n.target);
        }
        if let Some(chip) = avr::find_chip(&n.target) {
            if n.avr_board.is_some_and(|b| avr::BOARDS[b].target != n.target) || !n.avr.programmer().suits(chip) {
                // Another chip is not on this board any more.
                n.avr_board = None;
                n.avr = avr::Options::for_target(&n.target);
            }
            if n.avr_board.is_none() || n.avr_advanced {
                avr_options(ui, chip, &mut n.avr);
            }
        }
        ui.label(tr!("new_project.start"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut n.source, Source::TemplateC, tr!("new_project.empty_c"));
            ui.selectable_value(&mut n.source, Source::TemplateCpp, tr!("new_project.empty_cpp"));
            let ex = matches!(n.source, Source::Example(_));
            let (name, first) = match n.family {
                Family::Esp32 => (tr!("new_project.example"), "get-started/hello_world"),
                Family::Esp8266 => (tr!("esp8266.example"), "get-started/hello_world"),
                Family::Avr => (tr!("avr.example"), "blink"),
            };
            if ui.selectable_label(ex, name).clicked() && !ex {
                n.source = Source::Example(PathBuf::from(first));
            }
        });
        ui.end_row();
    });
    if let Source::Example(selected) = &mut n.source {
        ui.add_space(6.0);
        text_field(ui, TextEdit::singleline(&mut n.filter).hint_text(tr!("new_project.filter")).desired_width(f32::INFINITY));
        match app.examples.get(&idf_path) {
            None => {
                ui.spinner();
                app.examples.insert(idf_path.clone(), vec![]);
                let p = idf_path.clone();
                app.job(move || Msg::Examples(p.clone(), project::list_examples(&p)));
            }
            Some(list) => {
                let words: Vec<String> = n.filter.to_lowercase().split_whitespace().map(str::to_owned).collect();
                let hits: Vec<_> = list
                    .iter()
                    .filter(|e| {
                        let s = e.to_string_lossy().to_lowercase();
                        words.iter().all(|w| s.contains(w))
                    })
                    .collect();
                ScrollArea::vertical().max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                    for e in hits {
                        if ui.selectable_label(selected == e, e.display().to_string()).clicked() {
                            selected.clone_from(e);
                            let base = e.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            if project::valid_name(&base) {
                                n.name = base;
                            }
                        }
                    }
                });
            }
        }
    }
    error(ui, n.error.as_ref());
    match buttons(ui, tr!("new_project.create"), !n.name.is_empty()) {
        Some(true) => {
            let parent = PathBuf::from(n.parent.trim());
            let created = project::create(&idf_path, &n.source, &parent, n.name.trim(), &n.target).and_then(|mut p| {
                if n.family == Family::Avr {
                    p.avr = Some(n.avr.clone());
                    p.save()?;
                }
                if n.family == Family::Esp8266 {
                    esp8266::set_flash(p.dir(), esp8266::BOARDS[n.board].flash_mb).map_err(|e| tr!("project.create_failed", error = e))?;
                }
                Ok(p)
            });
            match created {
                Ok(p) => {
                    app.set_project(p, true);
                    Next::Close
                }
                Err(e) => {
                    n.error = Some(e);
                    Next::Keep(Dialog::NewProject(n))
                }
            }
        }
        Some(false) => Next::Close,
        None => Next::Keep(Dialog::NewProject(n)),
    }
}

fn no_idf(app: &mut App, ui: &mut Ui, family: Family, dialog: Dialog) -> Next {
    let (text, get) = match family {
        Family::Esp32 => (tr!("new_project.needs_idf"), tr!("new_project.get_idf")),
        Family::Esp8266 => (tr!("esp8266.needs_sdk"), tr!("esp8266.get_sdk")),
        Family::Avr => (tr!("avr.needs_sdk"), tr!("avr.get_sdk")),
    };
    ui.label(text);
    ui.add_space(8.0);
    let mut next = Next::Keep(dialog);
    ui.horizontal(|ui| {
        if ui.button(get).clicked() {
            app.sdk_dialog(family);
        }
        if ui.button(tr!("common.cancel")).clicked() {
            next = Next::Close;
        }
    });
    next
}

/// The choice of a board sets the chip, its clock and the way of flashing.
fn avr_board(ui: &mut Ui, n: &mut NewProject) {
    let l = ui.label(tr!("esp8266.board"));
    let shown = |b: Option<usize>| b.map_or(tr!("avr.no_board"), |i| avr::BOARDS[i].name);
    let before = n.avr_board;
    ComboBox::from_id_salt("avr-board")
        .selected_text(shown(n.avr_board))
        .width(180.0)
        .height(300.0)
        .show_ui(ui, |ui| {
            for b in (0..avr::BOARDS.len()).map(Some).chain([None]) {
                ui.selectable_value(&mut n.avr_board, b, shown(b));
            }
        })
        .response
        .labelled_by(l.id)
        .on_hover_text(tr!("avr.board_hint"));
    ui.end_row();
    if n.avr_board != before {
        match n.avr_board {
            Some(b) => {
                n.target = avr::BOARDS[b].target.into();
                n.avr = avr::BOARDS[b].options();
            }
            None => n.avr = avr::Options::for_target(&n.target),
        }
    }
}

/// A grid row with the option that shows the settings of the board; `true` when they are visible.
fn avr_advanced(ui: &mut Ui, n: &mut NewProject) -> bool {
    let Some(b) = n.avr_board else { return true };
    ui.label("");
    ui.checkbox(&mut n.avr_advanced, tr!("avr.advanced")).on_hover_text(tr!("avr.advanced_hint"));
    ui.end_row();
    if !n.avr_advanced {
        // Hidden settings always fit the board, also after they were changed by hand.
        n.target = avr::BOARDS[b].target.into();
        n.avr = avr::BOARDS[b].options();
    }
    n.avr_advanced
}

/// Grid rows with the clock and the programmer.
fn avr_options(ui: &mut Ui, chip: &avr::Chip, o: &mut avr::Options) {
    let l = ui.label(tr!("avr.clock"));
    ComboBox::from_id_salt("avr-clock")
        .selected_text(avr::clock_label(o.clock))
        .height(420.0)
        .show_ui(ui, |ui| {
            for c in avr::CLOCKS {
                ui.selectable_value(&mut o.clock, c, avr::clock_label(c));
            }
        })
        .response
        .labelled_by(l.id)
        .on_hover_text(tr!("avr.clock_hint", clock = avr::clock_label(chip.factory_clock())));
    ui.end_row();
    ui.label(tr!("avr.programmer"));
    programmer_combo(ui, chip, o);
    ui.end_row();
}

/// The list of programmers that work with the chip. The toolbar has no room for its label.
pub(crate) fn programmer_combo(ui: &mut Ui, chip: &avr::Chip, o: &mut avr::Options) {
    let mut id = o.programmer().id;
    let list = ComboBox::from_id_salt("avr-programmer")
        .selected_text(o.programmer().name)
        .width(0.0)
        .height(360.0)
        .show_ui(ui, |ui| {
            for p in avr::PROGRAMMERS.iter().filter(|p| p.suits(chip)) {
                ui.selectable_value(&mut id, p.id, p.name);
            }
        })
        .response
        .on_hover_text(tr!("avr.programmer_hint"));
    ui.ctx().accesskit_node_builder(list.id, |node| node.set_label(tr!("avr.programmer")));
    if id != o.programmer().id {
        o.programmer = id.into();
    }
}

/// The selected installation, and when there is none, the default one.
fn valid_idf(app: &App, idf: &mut Option<PathBuf>, family: Family) -> PathBuf {
    if idf.as_ref().is_none_or(|p| !app.installs.iter().any(|i| i.path == *p)) {
        *idf = app.default_installation(family).or(app.installs.first()).map(|i| i.path.clone());
    }
    idf.clone().unwrap_or_default()
}

/// The name of an installation in a list with SDKs of various families.
fn sdk_label(i: &idf::Installation) -> String {
    format!("{} {}", i.family().sdk_name(), i.name)
}

/// A grid row with the choice of the SDK version. Without `family` the SDKs of all families are in the list.
fn sdk_row(app: &App, ui: &mut Ui, idf: &mut Option<PathBuf>, target: &mut String, family: Option<Family>) {
    ui.label(family.map_or("SDK", Family::sdk_name));
    let label = |i: &idf::Installation| if family.is_some() { i.name.clone() } else { sdk_label(i) };
    let name = app.installs.iter().find(|i| Some(&i.path) == idf.as_ref()).map(label).unwrap_or_default();
    ComboBox::from_id_salt("idf").selected_text(name).show_ui(ui, |ui| {
        for i in app.installs.iter().filter(|i| family.is_none_or(|f| i.family() == f)) {
            ui.selectable_value(idf, Some(i.path.clone()), label(i)).on_hover_text(i.path.display().to_string());
        }
    });
    ui.end_row();
    // A chip from another family cannot be built with this SDK.
    let family = Family::of_sdk(idf.as_deref().unwrap_or(Path::new("")));
    if Family::of_target(target) != family {
        *target = family.target().into();
    }
}

/// A grid row with the choice of the chip.
fn target_row(ui: &mut Ui, idf: Option<&Path>, target: &mut String) {
    let l = ui.label(tr!("common.chip"));
    let combo = ComboBox::from_id_salt("target");
    let (list, chosen) = chip_combo(ui, combo, target, || idf::targets(idf.unwrap_or(Path::new(""))));
    list.labelled_by(l.id);
    if let Some(t) = chosen {
        *target = t;
    }
    ui.end_row();
}

/// The list of chips with a search field; returns the chosen one. `targets` is called only when the list is open.
pub(crate) fn chip_combo(ui: &mut Ui, combo: ComboBox, current: &str, targets: impl FnOnce() -> Vec<(String, bool)>) -> (egui::Response, Option<String>) {
    let filter_id = ui.make_persistent_id("chip-filter");
    let out = combo
        .selected_text(idf::target_label(current))
        .height(340.0)
        // A click in the search field must not close the list.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let mut targets = targets();
            let mut enter = false;
            let searched = targets.len() > 1;
            if searched {
                // The text is forgotten when the list closes.
                let last = ui.data(|d| d.get_temp::<String>(filter_id));
                let opened = last.is_none();
                let mut filter = last.unwrap_or_default();
                ui.set_width(170.0);
                let example = if avr::is_target(current) { "328p" } else { "s3" };
                let r = text_field(ui, TextEdit::singleline(&mut filter).hint_text(tr!("chips.search", example = example)).desired_width(f32::INFINITY));
                if opened {
                    r.request_focus();
                }
                enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !filter.trim().is_empty();
                targets.retain(|(t, _)| chip_matches(t, &filter));
                ui.data_mut(|d| d.insert_temp(filter_id, filter));
            }
            let mut chosen = None;
            let rows = |ui: &mut Ui| {
                if targets.is_empty() {
                    ui.weak(tr!("chips.none"));
                }
                for (i, (t, preview)) in targets.into_iter().enumerate() {
                    let label = idf::target_label(&t) + if preview { tr!("common.preview") } else { "" };
                    if ui.selectable_label(t == current, label).clicked() || enter && i == 0 {
                        chosen = Some(t);
                    }
                }
            };
            if searched {
                ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, rows);
            } else {
                rows(ui);
            }
            if chosen.is_some() {
                ui.close();
            }
            chosen
        });
    if out.inner.is_none() {
        ui.data_mut(|d| d.remove::<String>(filter_id));
    }
    (out.response, out.inner.flatten().filter(|t| t != current))
}

/// Whether the name of the chip has all the typed words, e.g. “mega 328” or “ESP32-S3”.
fn chip_matches(target: &str, filter: &str) -> bool {
    filter.to_lowercase().replace('-', "").split_whitespace().all(|w| target.contains(w))
}

fn import(app: &mut App, ui: &mut Ui, mut n: Box<Import>) -> Next {
    ui.set_width(640.0);
    title(ui, tr!("import.title"));
    if app.installs.is_empty() {
        return no_idf(app, ui, Family::Esp32, Dialog::Import(n));
    }
    if std::mem::take(&mut n.choose_sdk) {
        let family = Family::of_target(&n.target);
        if let Some(i) = app.default_installation(family)
            && n.idf.as_ref().is_none_or(|p| Family::of_sdk(p) != family)
        {
            n.idf = Some(i.path.clone());
        }
    }
    let idf_path = valid_idf(app, &mut n.idf, Family::Esp32);
    ui.label(tr!("import.intro"));
    ui.add_space(8.0);
    let mut typing = false;
    ui.add_enabled_ui(!n.busy, |ui| {
        Grid::new("import").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
            let l = ui.label(tr!("import.from"));
            ui.horizontal(|ui| {
                let r = text_field(ui, TextEdit::singleline(&mut n.from).desired_width(400.0)).labelled_by(l.id);
                typing = r.has_focus();
                if ui.button(tr!("import.browse")).clicked() {
                    let start = if n.from.is_empty() { n.parent.clone() } else { n.from.clone() };
                    app.pick(Pick::ImportSource, Path::new(&start));
                }
            });
            ui.end_row();
            let l = ui.label(tr!("import.new_name"));
            text_field(ui, TextEdit::singleline(&mut n.name).desired_width(400.0)).labelled_by(l.id);
            ui.end_row();
            let l = ui.label(tr!("common.folder"));
            ui.horizontal(|ui| {
                text_field(ui, TextEdit::singleline(&mut n.parent).desired_width(400.0)).labelled_by(l.id);
                if ui.button(tr!("common.choose")).clicked() {
                    app.pick(Pick::ProjectParent, Path::new(&n.parent));
                }
            });
            ui.end_row();
            sdk_row(app, ui, &mut n.idf, &mut n.target, None);
            target_row(ui, n.idf.as_deref(), &mut n.target);
        });
    });
    // A typed path is checked only after leaving the field.
    let from = PathBuf::from(n.from.trim());
    if !typing && !n.from.trim().is_empty() && n.scanned.as_ref() != Some(&from) {
        n.scanned = Some(from.clone());
        n.plan = None;
        n.error = None;
        let p = from.clone();
        app.job(move || Msg::ImportPlan(p.clone(), import::inspect(&p)));
    }
    ui.add_space(6.0);
    let fresh = n.scanned.as_ref() == Some(&from);
    match &n.plan {
        Some(Ok(p)) if fresh => {
            ui.label(tr!("import.recognized", origin = p.origin, count = p.files.len()));
            if Family::of_target(&p.target) == Family::Esp8266 && app.default_installation(Family::Esp8266).is_none() {
                Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("esp8266.import_needs_sdk"));
            }
            if Family::of_target(&p.target) == Family::Avr && app.default_installation(Family::Avr).is_none() {
                Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("avr.import_needs_sdk"));
            }
            ScrollArea::vertical().max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                for w in &p.warnings {
                    ui.horizontal(|ui| {
                        let color = ui.visuals().warn_fg_color;
                        ui.add(Icon::WARNING.mark(13.0, color));
                        ui.add(egui::Label::new(RichText::new(w).color(color)).wrap());
                    });
                }
            });
        }
        Some(Err(e)) if fresh => error(ui, Some(e)),
        _ if fresh => {
            ui.spinner();
        }
        _ => {}
    }
    error(ui, n.error.as_ref());
    if n.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!("import.copying"));
        });
        return Next::Keep(Dialog::Import(n));
    }
    let ready = fresh && matches!(n.plan, Some(Ok(_))) && !n.name.trim().is_empty();
    match buttons(ui, tr!("import.button"), ready) {
        Some(true) => {
            if let Some(Ok(plan)) = n.plan.clone() {
                let parent = PathBuf::from(n.parent.trim());
                let (name, target) = (n.name.trim().to_owned(), n.target.clone());
                n.busy = true;
                n.error = None;
                app.job(move || Msg::Imported(import::run(&plan, &idf_path, &parent, &name, &target)));
            }
            Next::Keep(Dialog::Import(n))
        }
        Some(false) => Next::Close,
        None => Next::Keep(Dialog::Import(n)),
    }
}

fn idf_manager(app: &mut App, ui: &mut Ui, mut m: IdfManager) -> Next {
    ui.set_width(700.0);
    let name = match m.family {
        Family::Esp32 => tr!("versions.title"),
        Family::Esp8266 => tr!("esp8266.title"),
        Family::Avr => tr!("avr.title"),
    };
    title(ui, name);
    let started = idf_page(app, ui, &mut m);
    ui.add_space(8.0);
    if ui.button(tr!("common.close")).clicked() || started { Next::Close } else { Next::Keep(Dialog::Idf(m)) }
}

/// Installed SDK versions and downloading new ones; `true` when an installation or a repair has started.
fn idf_page(app: &mut App, ui: &mut Ui, m: &mut IdfManager) -> bool {
    ui.label(pages::group_title(tr!("versions.installed")));
    let default = app.default_installation(m.family).map(|i| i.path.clone());
    let mut fix = None;
    let mut choose = None;
    let mut forget = None;
    if default.is_none() {
        ui.weak(tr!("versions.none"));
    }
    for i in app.family_installs(m.family) {
        ui.horizontal_wrapped(|ui| {
            if ui.radio(default.as_ref() == Some(&i.path), &i.name).on_hover_text(tr!("versions.default_hint")).clicked() {
                choose = Some(i.path.clone());
            }
            ui.weak(i.path.display().to_string());
            if !i.is_finished() {
                Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("versions.incomplete"));
            }
            if i.is_managed() && app.eim_next.is_none() && row_action(ui, tr!("versions.repair")).on_hover_text(tr!("versions.repair_hint")).clicked() {
                fix = Some(i.path.clone());
            }
            if let Some(root) = esp8266::own_root(&i.path)
                && ui.add_enabled_ui(!app.task_running(), |ui| row_action(ui, tr!("versions.repair"))).inner.on_hover_text(tr!("esp8266.repair_hint")).clicked()
            {
                fix = Some(root.to_owned());
            }
            if let Some(r) = app.settings.idf_roots.iter().position(|r| i.path.starts_with(r))
                && row_action(ui, tr!("versions.forget")).on_hover_text(tr!("versions.forget_hint")).clicked()
            {
                forget = Some(r);
            }
        });
    }
    ui.add_space(4.0);
    let locate = if m.family == Family::Esp32 { tr!("versions.locate") } else { tr!("esp8266.locate") };
    if ui.add(Icon::OPEN.button(locate)).clicked() {
        let start = if m.family == Family::Avr { avr::default_root() } else { idf::default_root() };
        app.pick(Pick::EspressifRoot, &start);
    }
    ui.separator();
    if m.family != Family::Esp32 {
        let install = sdk_download(app, ui, m);
        if let Some(p) = choose {
            let default = if m.family == Family::Avr { &mut app.settings.default_avr } else { &mut app.settings.default_esp8266 };
            *default = Some(p);
            app.save_settings();
        }
        if let Some(i) = forget {
            app.settings.idf_roots.remove(i);
            app.save_settings();
            app.rescan();
        }
        let root = fix.or_else(|| install.then(|| PathBuf::from(m.root.trim())));
        if let Some(r) = &root {
            app.sdk_install(m.family, r);
        }
        return root.is_some();
    }
    ui.label(pages::group_title(tr!("versions.download_title")));
    let mut install = false;
    let mut retry = false;
    match &app.eim {
        None => ui.weak(tr!("versions.eim_intro", folder = idf::eim_dir().display())),
        Some(eim) => ui.weak(format!("EIM: {}", eim.display())),
    };
    match &app.releases {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr!("versions.list_loading"));
            });
        }
        Some(Err(e)) => {
            error(ui, Some(e));
            retry = ui.button(tr!("versions.retry")).clicked();
        }
        Some(Ok(list)) => {
            let installed = |v: &str| app.installs.iter().any(|i| i.is_release(v));
            if m.version.is_none() {
                m.version = list.iter().find(|r| !r.pre_release && !r.old).map(|r| r.name.clone());
            }
            ui.horizontal(|ui| {
                ui.label(tr!("common.version"));
                ComboBox::from_id_salt("version").selected_text(m.version.clone().unwrap_or_default()).show_ui(ui, |ui| {
                    for r in list.iter().filter(|r| m.show_old || !r.old) {
                        let mut label = format!("{}{}", r.name, if r.pre_release { tr!("versions.pre_release") } else { "" });
                        if installed(&r.name) {
                            label += tr!("versions.already_installed");
                        }
                        ui.selectable_value(&mut m.version, Some(r.name.clone()), label);
                    }
                });
                ui.checkbox(&mut m.show_old, tr!("versions.show_old"));
            });
            let targets = list.iter().find(|r| Some(&r.name) == m.version.as_ref()).map(|r| r.supported_targets.clone()).unwrap_or_default();
            m.targets.retain(|t| targets.contains(t));
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!("versions.chips"));
                let mut all = m.targets.is_empty();
                if ui.checkbox(&mut all, tr!("versions.all")).changed() {
                    m.targets.clear();
                }
                let mut seen: Vec<&String> = vec![];
                for t in &targets {
                    // The Espressif list contains repetitions.
                    if seen.contains(&t) {
                        continue;
                    }
                    seen.push(t);
                    let mut on = m.targets.contains(t);
                    if ui.checkbox(&mut on, idf::target_label(t)).changed() {
                        if on {
                            m.targets.push(t.clone());
                        } else {
                            m.targets.retain(|x| x != t);
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                let l = ui.label(tr!("common.folder"));
                text_field(ui, TextEdit::singleline(&mut m.root).desired_width(360.0)).labelled_by(l.id);
                if ui.button(tr!("common.choose")).clicked() {
                    app.pick(Pick::InstallRoot, Path::new(&m.root));
                }
            });
            if m.version.as_ref().is_some_and(|v| installed(v)) {
                Icon::CHECK.label(ui, ui.visuals().strong_text_color(), RichText::new(tr!("versions.is_installed")).strong()).on_hover_text(tr!("versions.is_installed_hint"));
            } else {
                let root_ok = idf::install_root_ok(Path::new(m.root.trim()));
                if root_ok {
                    ui.weak(tr!("versions.size"));
                } else {
                    Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("versions.bad_folder"));
                }
                let ready = m.version.is_some() && root_ok && !app.task_running() && app.eim_next.is_none();
                ui.horizontal(|ui| {
                    install = ui.add_enabled(ready, Icon::DOWNLOAD.button(tr!("versions.install"))).clicked();
                    if app.eim_next.is_some() {
                        ui.spinner();
                        ui.label(tr!("versions.eim_downloading"));
                    }
                });
            }
        }
    }
    if let Some(p) = choose {
        app.settings.default_idf = Some(p);
        app.save_settings();
    }
    if let Some(i) = forget {
        app.settings.idf_roots.remove(i);
        app.save_settings();
        app.rescan();
    }
    if retry {
        app.fetch_releases();
    }
    if let Some(p) = fix {
        app.eim_fix(&p);
        return app.eim_next.is_none();
    }
    if install && let Some(v) = &m.version {
        app.eim_install(v, &m.targets, Path::new(m.root.trim()));
        // During the download of EIM the window stays and shows it.
        return app.eim_next.is_none();
    }
    false
}

/// Downloading ESP8266_RTOS_SDK or the AVR SDK; `true` after “Install” is clicked.
fn sdk_download(app: &mut App, ui: &mut Ui, m: &mut IdfManager) -> bool {
    let (about, size) = if m.family == Family::Avr { (tr!("avr.about"), tr!("avr.size")) } else { (tr!("esp8266.about"), tr!("esp8266.size")) };
    ui.label(pages::group_title(tr!("esp8266.download_title")));
    ui.label(about);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let l = ui.label(tr!("common.folder"));
        text_field(ui, TextEdit::singleline(&mut m.root).desired_width(360.0)).labelled_by(l.id);
        if ui.button(tr!("common.choose")).clicked() {
            app.pick(Pick::InstallRoot, Path::new(&m.root));
        }
    });
    let root = Path::new(m.root.trim());
    if app.family_installs(m.family).any(|i| i.is_finished() && esp8266::own_root(&i.path) == Some(root)) {
        Icon::CHECK.label(ui, ui.visuals().strong_text_color(), RichText::new(tr!("versions.is_installed")).strong());
        return false;
    }
    let ok = idf::install_root_ok(root);
    if ok {
        ui.weak(size);
    } else {
        Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("esp8266.bad_folder"));
    }
    ui.add_enabled(ok && !app.task_running(), Icon::DOWNLOAD.button(tr!("versions.install"))).clicked()
}

fn missing_toolchain(app: &mut App, ui: &mut Ui) -> Next {
    let target = app.project.as_ref().map(|p| p.target.clone()).unwrap_or_default();
    let text = match app.family() {
        Family::Esp32 => tr!("repair.toolchain_text", version = app.installation().map(|i| i.name.as_str()).unwrap_or(""), target = idf::target_label(&target)),
        Family::Esp8266 => tr!("esp8266.no_toolchain").to_owned(),
        Family::Avr => tr!("avr.no_toolchain").to_owned(),
    };
    repair(app, ui, Dialog::MissingToolchain, tr!("repair.toolchain_title"), &text, tr!("repair.toolchain_button"))
}

fn broken_python(app: &mut App, ui: &mut Ui) -> Next {
    let text = match app.family() {
        Family::Esp32 => tr!("repair.python_text", version = app.installation().map(|i| i.name.as_str()).unwrap_or("")),
        Family::Esp8266 => tr!("esp8266.no_python_env").to_owned(),
        Family::Avr => tr!("avr.no_python_env").to_owned(),
    };
    repair(app, ui, Dialog::BrokenPython, tr!("repair.python_title"), &text, tr!("repair.python_button"))
}

/// The window of an installation fault that `eim fix` or the installer of the SDK removes.
fn repair(app: &mut App, ui: &mut Ui, dialog: Dialog, name: &str, text: &str, fix: &str) -> Next {
    ui.set_width(480.0);
    title(ui, name);
    let inst = app.installation().cloned();
    ui.label(text);
    ui.add_space(10.0);
    let mut next = Next::Keep(dialog);
    ui.horizontal(|ui| {
        if let Some(root) = inst.as_ref().and_then(|i| esp8266::own_root(&i.path))
            && ui.button(tr!("versions.repair")).clicked()
        {
            app.sdk_install(app.family(), root);
            next = Next::Close;
        }
        if let Some(i) = inst.as_ref().filter(|i| i.is_managed())
            && ui.button(fix).clicked()
        {
            app.eim_fix(&i.path);
            next = Next::Close;
        }
        let versions = match app.family() {
            Family::Esp32 => tr!("repair.versions"),
            Family::Esp8266 => tr!("esp8266.versions"),
            Family::Avr => tr!("avr.title"),
        };
        if ui.button(versions).clicked() {
            app.sdk_dialog(app.family());
        }
        if ui.button(tr!("common.cancel")).clicked() {
            next = Next::Close;
        }
    });
    next
}

/// The settings `base` with the fields visible in the window taken from `from`. The rest (e.g. the project list) does not belong to the
/// window and may have changed in the background.
fn with_options(base: &Settings, from: &Settings) -> Settings {
    Settings {
        projects_dir: from.projects_dir.clone(),
        language: from.language.clone(),
        dark: from.dark,
        font_size: from.font_size,
        console_font_size: from.console_font_size,
        autosave: from.autosave,
        autosave_ms: from.autosave_ms,
        background_index: from.background_index,
        eim_do_not_track: from.eim_do_not_track,
        colors: from.colors.clone(),
        style: from.style.clone(),
        warnings: from.warnings.clone(),
        shortcuts: from.shortcuts.clone(),
        terminal: from.terminal.clone(),
        ai: from.ai.clone(),
        ..base.clone()
    }
}

/// The window works on a copy of the settings; they take effect only after “Save”.
fn settings(app: &mut App, ui: &mut Ui, mut w: Box<SettingsWindow>) -> Next {
    if app.project.is_none() {
        ui.set_width(460.0);
        title(ui, tr!("settings.title"));
        page_header(ui, SettingsPage::General, &mut w.options);
        general_page(app, ui, &mut w.options);
        ui.add_space(8.0);
        let done = settings_buttons(app, ui, &w.options);
        return if done { Next::Close } else { Next::Keep(Dialog::Settings(w)) };
    }
    let screen = ui.ctx().content_rect().size();
    let size = (screen - egui::vec2(40.0, 40.0)).min(egui::vec2(900.0, 600.0));
    let mut done = false;
    ui.allocate_ui(size, |ui| {
        ui.set_min_size(size);
        let bar = egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 10));
        if title_bar(ui, tr!("settings.title"), tr!("common.close"), |_| {}) {
            ui.close();
        }
        Panel::bottom("settings-buttons").frame(bar).show(ui, |ui| {
            done = settings_buttons(app, ui, &w.options);
        });
        let shade = egui::Color32::from_black_alpha(if ui.visuals().dark_mode { 60 } else { 18 });
        let side = egui::Frame::new().fill(shade).inner_margin(8);
        Panel::left("settings-pages").resizable(false).exact_size(170.0).frame(side).show(ui, |ui| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                let mut open = None;
                let mut button = |ui: &mut Ui, page: SettingsPage| {
                    let b = Button::selectable(w.page == page, RichText::new(page.name()).strong()).min_size(egui::vec2(0.0, 28.0));
                    if ui.add(b).clicked() {
                        open = Some(page);
                    }
                };
                button(ui, SettingsPage::General);
                // A collapsed list must not hide which page is open.
                let mark = !w.editor_open && w.page.in_editor();
                let name = RichText::new(tr!("settings.editor")).strong();
                let arrow = if w.editor_open { Icon::DOWN } else { Icon::RIGHT }.mark_atom(ui.visuals().text_color());
                let b = Button::selectable(mark, name).right_text(arrow).min_size(egui::vec2(0.0, 28.0));
                let editor = ui.add(b).clicked();
                if w.editor_open {
                    ui.indent("editor-pages", |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                            button(ui, SettingsPage::Colors);
                            button(ui, SettingsPage::Style);
                            button(ui, SettingsPage::Warnings);
                        });
                    });
                }
                button(ui, SettingsPage::Shortcuts);
                button(ui, SettingsPage::Terminal);
                button(ui, SettingsPage::Ai);
                button(ui, SettingsPage::Esp);
                button(ui, SettingsPage::Esp8266);
                button(ui, SettingsPage::Avr);
                if editor {
                    w.editor_open = !w.editor_open;
                    if w.editor_open && !w.page.in_editor() {
                        open = Some(SettingsPage::Colors);
                    }
                }
                if let Some(page) = open.filter(|p| *p != w.page) {
                    w.page = page;
                    w.capture = Capture::default();
                    if page == SettingsPage::Esp {
                        app.need_releases();
                    }
                    if page == SettingsPage::Terminal {
                        app.job(|| Msg::Fonts(crate::fonts::available()));
                    }
                }
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(16)).show(ui, |ui| {
            page_header(ui, w.page, &mut w.options);
            if w.page == SettingsPage::Shortcuts {
                return pages::shortcuts(ui, &mut w.options, &mut w.capture);
            }
            ScrollArea::vertical().id_salt(w.page as u8).auto_shrink(false).show(ui, |ui| match w.page {
                SettingsPage::General => general_page(app, ui, &mut w.options),
                SettingsPage::Colors => pages::colors(ui, &mut w.options, &mut w.dark_colors),
                SettingsPage::Style => pages::style(ui, &mut w.options, crate::style::project_file(&app.dir()).as_deref()),
                SettingsPage::Warnings => pages::warnings(ui, &mut w.options),
                SettingsPage::Shortcuts => {}
                SettingsPage::Terminal => pages::terminal(ui, &mut w.options, &app.fonts),
                SettingsPage::Ai => crate::ai::page(ui, &mut w.options.ai),
                SettingsPage::Esp | SettingsPage::Esp8266 | SettingsPage::Avr => {
                    let started = idf_page(app, ui, w.manager());
                    // The window makes way for the console, but not at the cost of unsaved changes.
                    done |= started && with_options(&app.settings, &w.options) == app.settings;
                }
            });
        });
    });
    if done { Next::Close } else { Next::Keep(Dialog::Settings(w)) }
}

fn general_page(app: &mut App, ui: &mut Ui, s: &mut Settings) {
    ui.label(tr!("settings.language"));
    let name = app.languages.iter().find(|l| l.code == s.language).map_or(s.language.as_str(), |l| l.name.as_str()).to_owned();
    ui.horizontal(|ui| {
        ComboBox::from_id_salt("language").selected_text(name).show_ui(ui, |ui| {
            for l in &app.languages {
                ui.selectable_value(&mut s.language, l.code.clone(), &l.name);
            }
        })
        .response
        .on_hover_text(tr!("settings.language_hint", path = lang::user_dir(&app.settings.dir).display()));
        if ui.button(tr!("settings.import_language")).clicked() {
            app.pick(Pick::Language, &dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default());
        }
    });
    ui.add_space(6.0);
    let l = ui.label(tr!("settings.projects_dir"));
    ui.horizontal(|ui| {
        let mut dir = s.projects_dir.display().to_string();
        if text_field(ui, TextEdit::singleline(&mut dir).desired_width(340.0)).labelled_by(l.id).changed() {
            s.projects_dir = dir.into();
        }
        if ui.button(tr!("common.choose")).clicked() {
            app.pick(Pick::ProjectParent, &s.projects_dir);
        }
    });
    if !s.projects_dir.is_absolute() {
        ui.colored_label(ui.visuals().error_fg_color, tr!("settings.projects_dir_invalid"));
    } else if s.projects_dir.to_string_lossy().contains(' ') {
        ui.colored_label(ui.visuals().warn_fg_color, tr!("project.no_spaces"));
    }
    ui.add_space(6.0);
    ui.label(tr!("settings.theme"));
    ui.horizontal(|ui| {
        for (name, dark) in [(tr!("settings.light"), false), (tr!("settings.dark"), true)] {
            let b = Button::new(name).selected(s.dark == dark).min_size(egui::vec2(80.0, 0.0));
            if ui.add(b).clicked() {
                s.dark = dark;
            }
        }
    });
    ui.add_space(6.0);
    slider(ui, &mut s.font_size, 9.0..=28.0, 1.0, tr!("settings.code_font"), |v| v.to_string());
    slider(ui, &mut s.console_font_size, 7.0..=24.0, 1.0, tr!("settings.console_font"), |v| v.to_string());
    ui.checkbox(&mut s.autosave, tr!("settings.autosave"));
    ui.add_enabled_ui(s.autosave, |ui| {
        slider(ui, &mut s.autosave_ms, 1000..=10_000, 1000.0, tr!("settings.autosave_delay"), |ms| format!("{} s", ms / 1000.0));
    });
    ui.checkbox(&mut s.background_index, tr!("settings.index"))
        .on_hover_text(tr!("settings.index_hint"));
    ui.checkbox(&mut s.eim_do_not_track, tr!("settings.no_tracking"));
    // macOS has no such shortcuts: a program is kept in the Dock there.
    if cfg!(target_os = "macos") {
        return;
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (name, place) in [(tr!("launcher.desktop"), Place::Desktop), (tr!("launcher.menu"), Place::Menu)] {
            let r = ui.button(name).on_hover_ui(|ui| {
                let program = Package::current().map_or_else(|| tr!("launcher.no_program").to_owned(), |p| p.describe());
                ui.label(tr!("launcher.hint", program));
            });
            // Works right away, without “Save”, because it is not a setting.
            if r.clicked() {
                app.job(move || Msg::Launcher(launcher::create(place)));
            }
        }
    });
}

/// The page header with a button that restores the default values of this page only.
fn page_header(ui: &mut Ui, page: SettingsPage, s: &mut Settings) {
    // These pages manage versions and have no default values.
    if matches!(page, SettingsPage::Esp | SettingsPage::Esp8266 | SettingsPage::Avr) {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(page.name()).size(18.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let default = page.defaults(s);
            let b = ui.add_enabled(default != *s, Button::new(tr!("settings.defaults")));
            if b.on_hover_text(tr!("settings.defaults_hint")).clicked() {
                *s = default;
            }
        });
    });
    ui.add_space(6.0);
}

/// The bottom row of the settings window; `true` when the window is to close.
fn settings_buttons(app: &mut App, ui: &mut Ui, s: &Settings) -> bool {
    let new = with_options(&app.settings, s);
    let (mut close, mut save) = (false, false);
    ui.horizontal(|ui| {
        close = ui.button(tr!("common.close")).on_hover_text(tr!("settings.close_hint")).clicked();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let b = Button::new(RichText::new(tr!("common.save")).color(egui::Color32::WHITE)).fill(crate::ui::ACCENT);
            save = ui.add_enabled(s.projects_dir.is_absolute() && new != app.settings, b).clicked();
        });
    });
    if save {
        // clangd reads these settings only at start.
        let restart = new.background_index != app.settings.background_index || new.warnings != app.settings.warnings;
        if new.language != app.settings.language {
            lang::set(&app.settings.dir, &new.language);
        }
        app.settings = new;
        crate::ui::apply_theme(ui.ctx(), app.settings.dark);
        app.save_settings();
        if restart && app.lsp.is_some() {
            app.start_lsp();
        }
    }
    close || save
}

fn project_settings(app: &mut App, ui: &mut Ui, mut p: Box<Project>) -> Next {
    ui.set_width(560.0);
    title(ui, tr!("project_settings.title"));
    Grid::new("project").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
        let l = ui.label(tr!("project_settings.name"));
        text_field(ui, TextEdit::singleline(&mut p.name)).labelled_by(l.id);
        ui.end_row();
        let family = p.family();
        ui.label(family.sdk_name());
        let label = match &p.idf_path {
            None => tr!("common.default").to_owned(),
            Some(x) => app.installs.iter().find(|i| i.path == *x).map_or_else(|| tr!("project_settings.idf_missing", path = x.display()), |i| i.name.clone()),
        };
        ComboBox::from_id_salt("project-idf").selected_text(label).show_ui(ui, |ui| {
            ui.selectable_value(&mut p.idf_path, None, tr!("common.default"));
            for i in app.family_installs(family) {
                ui.selectable_value(&mut p.idf_path, Some(i.path.clone()), &i.name);
            }
        });
        ui.end_row();
        let mut options = (family == Family::Avr).then(|| p.avr());
        if let (Some(o), Some(chip)) = (&mut options, avr::find_chip(&p.target)) {
            avr_options(ui, chip, o);
        }
        // A USB programmer sets its speed itself.
        let no_speed = options.as_ref().is_some_and(|o| !o.programmer().port);
        if options.is_some() {
            p.avr = options;
        }
        for (label, v, monitor) in [(tr!("project_settings.flash_baud"), &mut p.flash_baud, false), (tr!("project_settings.monitor_baud"), &mut p.monitor_baud, true)] {
            if no_speed && !monitor {
                continue;
            }
            ui.label(label);
            ComboBox::from_id_salt(label)
                .selected_text(if *v == 0 { tr!("project_settings.default_baud").into() } else { v.to_string() })
                .show_ui(ui, |ui| {
                    ui.selectable_value(v, 0, tr!("project_settings.default_baud"));
                    let bauds: &[u32] = if family == Family::Avr {
                        &[1200, 2400, 4800, 9600, 19_200, 38_400, 57_600, 115_200, 250_000, 500_000, 1_000_000]
                    } else {
                        &[9600, 57_600, 74_880, 115_200, 230_400, 460_800, 921_600, 1_500_000, 2_000_000]
                    };
                    for b in bauds.iter().copied() {
                        if family != Family::Esp8266 || !monitor || esp8266::MONITOR_BAUDS.contains(&b) {
                            ui.selectable_value(v, b, b.to_string());
                        }
                    }
                });
            ui.end_row();
        }
        if app.can_debug() {
            ui.label(tr!("debug.link"));
            crate::debug_ui::link_combo(ui, app.env.as_ref(), &p.target, &mut p.debug);
            ui.end_row();
        }
        // AVR programs are always optimized for size, because otherwise the functions from <util/delay.h> do not keep the time.
        if family == Family::Avr {
            return;
        }
        ui.label(tr!("project_settings.mode"));
        ui.horizontal(|ui| {
            // Without the option in the project `sdkconfig` applies, and in a new project that is Debug.
            let named = p.idf_args.contains("CMAKE_BUILD_TYPE");
            let now = project::release_in_args(&p.idf_args)
                .or_else(|| (!named).then(|| project::release_in_sdkconfig(p.dir()).unwrap_or(false)));
            for (name, release, hint) in [
                ("Debug", false, tr!("project_settings.debug_hint")),
                ("Release", true, tr!("project_settings.release_hint")),
            ] {
                if ui.radio(now == Some(release), name).on_hover_text(hint).clicked() {
                    project::set_release_in_args(&mut p.idf_args, release);
                }
            }
        });
        ui.end_row();
        let l = ui.label(tr!("project_settings.idf_args"));
        text_field(ui, TextEdit::singleline(&mut p.idf_args).hint_text(tr!("project_settings.idf_args_hint"))).labelled_by(l.id);
        ui.end_row();
    });
    match buttons(ui, tr!("common.save"), !p.name.trim().is_empty()) {
        Some(true) => {
            if let Some(cur) = &mut app.project {
                let reload = cur.idf_path != p.idf_path;
                // The clock is a compiler option.
                let configure = p.avr.as_ref().is_some_and(|o| o.clock != cur.avr().clock);
                cur.avr = p.avr;
                (cur.name, cur.idf_path) = (p.name, p.idf_path);
                cur.debug = p.debug;
                (cur.flash_baud, cur.monitor_baud, cur.idf_args) = (p.flash_baud, p.monitor_baud, p.idf_args);
                app.store_project();
                if reload {
                    app.load_env();
                }
                // While another task is running, the next build notices the change itself.
                if configure && !reload && app.env.is_some() && !app.task_running() {
                    app.configure();
                }
            }
            Next::Close
        }
        Some(false) => Next::Close,
        None => Next::Keep(Dialog::Project(p)),
    }
}

fn prompt(app: &mut App, ui: &mut Ui, mut what: Prompt, mut text: String, focus: bool, mut err: Option<String>) -> Next {
    ui.set_width(420.0);
    let (head, hint) = match &what {
        Prompt::NewFile(d) => (tr!("file.new"), tr!("file.in_dir", path = d.display())),
        Prompt::NewDir(d) => (tr!("file.new_folder"), tr!("file.in_dir", path = d.display())),
        Prompt::New { dir, kind, .. } => {
            let head = match kind {
                Kind::Class => tr!("file.new_class"),
                Kind::Instance => tr!("file.new_instance"),
                Kind::Source => tr!("file.new_source"),
                Kind::Header => tr!("file.new_header"),
                Kind::Html => tr!("file.new_html"),
            };
            (head, tr!("file.in_dir", path = dir.display()))
        }
        Prompt::Move(p) if p.is_dir() => (tr!("file.rename_folder"), p.display().to_string()),
        Prompt::Move(p) => (tr!("file.rename"), p.display().to_string()),
        Prompt::Component => (tr!("file.new_component"), tr!("file.in_components").into()),
    };
    title(ui, head);
    ui.weak(hint);
    let r = text_field(ui, TextEdit::singleline(&mut text).hint_text(tr!("common.name")).desired_width(f32::INFINITY));
    if focus {
        r.request_focus();
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let mut button = "OK";
    if let Prompt::New { kind, ext, .. } = &mut what {
        button = tr!("common.save");
        if kind.extensions().len() > 1 {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let l = ui.label(if *kind == Kind::Class { tr!("file.header") } else { tr!("file.kind") });
                ComboBox::from_id_salt("extension")
                    .selected_text(*ext)
                    .show_ui(ui, |ui| {
                        for e in kind.extensions() {
                            ui.selectable_value(ext, *e, *e);
                        }
                    })
                    .response
                    .labelled_by(l.id);
            });
        }
    }
    error(ui, err.as_ref());
    let ok = match buttons(ui, button, !text.trim().is_empty()) {
        Some(false) => return Next::Close,
        Some(true) => true,
        None => enter && !text.trim().is_empty(),
    };
    if ok {
        match run_prompt(app, &what, text.trim()) {
            Ok(()) => return Next::Close,
            Err(e) => err = Some(e),
        }
    }
    Next::Keep(Dialog::Prompt { what, text, focus: false, error: err })
}

/// Opens new files and adds the sources to CMake.
pub fn show_created(app: &mut App, dir: &Path, files: &[PathBuf]) {
    app.expanded.insert(dir.to_owned());
    for path in files {
        app.open_file(path);
        if path.extension().is_some_and(|e| ["c", "cpp", "cc", "cxx", "S"].iter().any(|x| e == *x)) {
            app.add_to_cmake(path, List::Sources);
        }
    }
}

/// Creates `CMakeLists.txt` right away, without asking for a name.
pub fn create_cmake(app: &mut App, dir: &Path) {
    let project = app.project.as_ref().filter(|p| p.dir() == dir).map(|p| p.name.clone());
    app.tree_cache.clear();
    match new_item::create_cmake(dir, project.as_deref(), app.family()) {
        Ok(path) => show_created(app, dir, &[path]),
        Err(e) => app.toast(e, true),
    }
}

fn run_prompt(app: &mut App, what: &Prompt, name: &str) -> Result<(), String> {
    if name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(tr!("file.name_only").into());
    }
    app.tree_cache.clear();
    let io = |e: std::io::Error| e.to_string();
    match what {
        Prompt::NewFile(dir) => {
            let path = dir.join(name);
            std::fs::create_dir_all(dir).map_err(io)?;
            new_item::write_new(&path, "")?;
            show_created(app, dir, &[path]);
        }
        Prompt::New { dir, kind, ext } => {
            let files = new_item::create(*kind, dir, name, ext, &app.settings.style)?;
            show_created(app, dir, &files);
        }
        Prompt::NewDir(dir) => {
            std::fs::create_dir_all(dir).map_err(io)?;
            let path = dir.join(name);
            std::fs::create_dir(&path).map_err(io)?;
            app.expanded.insert(dir.clone());
            if !name.starts_with('.') {
                app.add_to_cmake(&path, List::Includes);
            }
        }
        Prompt::Move(from) => {
            let to = from.with_file_name(name);
            if to == *from {
                return Ok(());
            }
            if to.exists() {
                return Err(tr!("file.name_taken").into());
            }
            if !app.save_all() {
                return Err(tr!("file.save_open_failed").into());
            }
            // The `#include` lines and CMake paths must be recognized while the file still has its old name.
            let root = app.dir();
            let dirs = |f: &Path| crate::lsp::include_dirs(&root, f).0;
            let includes = crate::symbols::renamed_includes(&root, from, name, dirs);
            let sources = crate::symbols::renamed_sources(&root, from, name);
            std::fs::rename(from, &to).map_err(io)?;
            app.local_history().moved(from, &to);
            let renamed = |old: &Path| match old.strip_prefix(from) {
                Ok(r) if r.as_os_str().is_empty() => to.clone(),
                Ok(r) => to.join(r),
                Err(_) => old.to_owned(),
            };
            let moved: Vec<PathBuf> = app.docs.iter().filter(|d| d.path.starts_with(from)).map(|d| d.path.clone()).collect();
            for old in moved {
                if let Some(i) = app.docs.iter().position(|d| d.path == old) {
                    app.close_doc(i);
                }
                app.open_file(&renamed(&old));
            }
            for (changes, cmake) in [(includes, false), (sources, true)] {
                app.update_paths(changes.into_iter().map(|(p, text, n)| (renamed(&p), text, n)).collect(), cmake);
            }
        }
        Prompt::Component => {
            if !project::valid_name(name) {
                return Err(tr!("file.component_name").into());
            }
            let dir = app.dir().join("components");
            std::fs::create_dir_all(&dir).map_err(io)?;
            app.expanded.insert(dir);
            if app.family() != Family::Esp32 {
                let file = esp8266::create_component(&app.dir().join("components"), name, app.family())?;
                app.tree_cache.clear();
                app.open_file(&file);
                return Ok(());
            }
            app.idf(TaskKind::Other, tr!("file.new_component"), &["create-component", "-C", "components", name]);
        }
    }
    Ok(())
}

fn delete(app: &mut App, ui: &mut Ui, path: PathBuf) -> Next {
    let msg = if path.is_dir() {
        tr!("delete.folder_text", path = path.display())
    } else {
        tr!("delete.file_text", path = path.display())
    };
    match confirm(ui, tr!("delete.title"), &msg, tr!("delete.button"), crate::ui::DANGER) {
        Some(true) => {
            if !path.starts_with(app.dir().join("build")) {
                app.local_history().record_tree(&path);
            }
            // The editor may have newer text than the disk.
            for d in app.docs.iter().filter(|d| d.dirty() && d.path.starts_with(&path)) {
                d.keep();
            }
            let r = if path.is_dir() && !path.is_symlink() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            app.tree_cache.clear();
            match r {
                Ok(()) => {
                    while let Some(i) = app.docs.iter().position(|d| d.path.starts_with(&path)) {
                        app.forget_doc(i);
                    }
                    app.remove_from_cmake(&path);
                }
                Err(e) => app.toast(tr!("delete.failed", error = e), true),
            }
            Next::Close
        }
        Some(false) => Next::Close,
        None => Next::Keep(Dialog::Delete(path)),
    }
}

fn unsaved(app: &mut App, ui: &mut Ui) -> Next {
    ui.set_width(420.0);
    title(ui, tr!("unsaved.title"));
    for d in app.docs.iter().filter(|d| d.dirty() && !d.readonly) {
        ui.label(format!("• {}", d.name()));
    }
    ui.add_space(8.0);
    let mut next = Next::Keep(Dialog::Unsaved);
    ui.horizontal(|ui| {
        if ui.button(tr!("unsaved.save")).clicked() {
            if app.save_all() {
                app.allow_close = true;
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            next = Next::Close;
        }
        if ui.button(tr!("unsaved.discard")).clicked() {
            app.allow_close = true;
            // Saving on exit is to skip the rejected changes.
            for d in app.docs.iter().filter(|d| d.dirty()) {
                d.keep();
            }
            app.docs.retain(|d| !d.dirty());
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
            next = Next::Close;
        }
        if ui.button(tr!("common.cancel")).clicked() {
            next = Next::Close;
        }
    });
    next
}

/// The window with menuconfig, moved by the title bar. Esc and a click beside it do not close it: Esc belongs to menuconfig.
fn menuconfig(app: &mut App, ui: &mut Ui) {
    if !app.menuconfig_open {
        return;
    }
    // Half of the program window, but in a small window enough for the menu to be readable.
    let max = ui.ctx().content_rect().size() * 0.94 - egui::Vec2::splat(24.0);
    let size = (max / 2.0).max(egui::vec2(760.0, 460.0)).min(max).floor();
    let frame = egui::Frame::popup(ui.style()).inner_margin(12);
    let (mut close, mut abort) = (false, false);
    modal(ui, "menuconfig", frame, |ui| {
        ui.set_min_size(size);
        ui.set_max_size(size);
        let Some(t) = &mut app.task else { return };
        close = title_bar(ui, "MenuConfig", tr!("menuconfig.close_hint"), |ui| {
            if t.term.running() {
                let b = ui.button(tr!("console.abort")).on_hover_text(tr!("menuconfig.abort_hint"));
                abort = b.on_hover_cursor(egui::CursorIcon::Default).clicked();
            }
        });
        ui.add_space(8.0);
        let r = t.term.show(ui, &crate::terminal::Look::console(&app.settings));
        let free = app.dialog.is_none() && ui.memory(|m| m.focused()).is_none();
        if std::mem::take(&mut app.focus_terminal) || free {
            r.request_focus();
        }
    });
    if close {
        app.close_menuconfig();
    } else if abort {
        app.stop_task();
    }
}

fn rename(app: &mut App, ui: &mut Ui) {
    if app.rename.is_none() {
        return;
    }
    let dir = app.dir();
    let has_lsp = app.lsp.is_some();
    let indexing = app.index_status.is_some();
    let (mut compute, mut apply, mut cancel) = (false, false, false);
    let frame = egui::Frame::popup(ui.style()).inner_margin(20);
    let modal = modal(ui, "rename", frame, |ui| {
        let Some(r) = &mut app.rename else { return };
        ui.set_width(560.0);
        title(ui, tr!("rename.title"));
        ui.horizontal(|ui| {
            ui.label(RichText::new(&r.old).monospace().strong());
            ui.label("→");
            let edit = TextEdit::singleline(&mut r.new).font(egui::TextStyle::Monospace).desired_width(300.0);
            let e = ui.add_enabled_ui(!r.busy, |ui| text_field(ui, edit)).inner;
            if std::mem::take(&mut r.focus) {
                e.request_focus();
            }
            if e.changed() {
                r.preview = None;
                r.error = None;
            }
            compute = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && r.preview.is_none();
        });
        let mode = r.semantic;
        ui.add_enabled_ui(!r.busy, |ui| {
            ui.add_enabled(has_lsp, egui::RadioButton::new(r.semantic, tr!("rename.semantic")))
                .clicked()
                .then(|| r.semantic = true);
            if ui.radio(!r.semantic, tr!("rename.textual")).clicked() {
                r.semantic = false;
            }
        });
        if mode != r.semantic {
            r.preview = None;
            r.error = None;
        }
        if r.semantic && indexing {
            ui.colored_label(ui.visuals().warn_fg_color, tr!("rename.indexing"));
        }
        error(ui, r.error.as_ref());
        if let Some(p) = &mut r.preview {
            let n: usize = p.iter().filter(|e| e.enabled).map(|e| e.ranges.len()).sum();
            ui.add_space(6.0);
            ui.label(tr!("rename.count", count = n));
            let semantic = r.semantic;
            if !r.missed.is_empty() {
                let list: Vec<_> = r.missed.iter().map(|p| p.strip_prefix(&dir).unwrap_or(p).display().to_string()).collect();
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr!("rename.missed", files = list.join(", ")),
                );
            }
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for e in p {
                    let name = e.path.strip_prefix(&dir).unwrap_or(&e.path).display();
                    let text = format!("{name}  ({})", e.ranges.len());
                    // A partial change of one symbol would break the code, so files can be chosen only in the text mode.
                    ui.add_enabled(!semantic, egui::Checkbox::new(&mut e.enabled, text));
                }
            });
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if r.busy {
                ui.spinner();
            } else if r.preview.is_some() {
                apply = ui.add(Button::new(RichText::new(tr!("rename.apply")).color(egui::Color32::WHITE)).fill(crate::ui::ACCENT)).clicked();
            } else {
                compute |= ui.button(tr!("rename.show")).clicked();
            }
            cancel = ui.button(tr!("common.cancel")).clicked();
        });
    });
    if cancel || modal.should_close() {
        app.rename = None;
    } else if apply {
        app.apply_rename();
    } else if compute {
        app.compute_rename();
    }
}
