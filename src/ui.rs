//! The main window: start screen, menu, toolbar, file tree, editor and panels.

use crate::help;
use crate::app::{ListedProblem, App, Msg, Pick, Tab, Task, TaskKind};
use crate::dialogs::{self, Dialog};
use crate::editor::{self, Action, Conflict, severity_color};
use crate::git_ui;
use crate::icons::Icon;
use crate::avr;
use crate::idf::{self, Family};
use crate::new_item::{self, Kind};
use crate::recent::{self, RowAction};
use crate::shortcuts::Command;
use crate::symbols::Location;
use crate::terminal::{Look, Severity};
use crate::text_menu::text_field;
use egui::containers::menu::MenuButton;
use egui::containers::scroll_area::{ScrollBarVisibility, ScrollSource};
use egui::{
    Align, Atom, AtomExt, Button, CentralPanel, Color32, ComboBox, Frame, Key, Layout, Margin,
    Modifiers, Panel, RichText, ScrollArea, TextEdit, Ui, vec2,
};
use std::path::{Path, PathBuf};

/// The indentation of the next level of the file tree.
const TREE_INDENT: f32 = 14.0;
/// The toolbar starts this far to the left of the former place of “Monitor”.
const TOOLBAR_BACK: f32 = 15.0;
/// The side of the square ✖ on a tab.
const CLOSE_SIZE: f32 = 18.0;
/// The height of the tabs of open files.
const TAB_HEIGHT: f32 = 24.0;
/// The background of the main buttons.
pub const ACCENT: Color32 = Color32::from_rgb(0x2B, 0x6B, 0x40);
/// The background of buttons that delete something irreversibly.
pub const DANGER: Color32 = Color32::from_rgb(0xB0, 0x38, 0x30);
/// The background and the letter of an enabled console level button, in the order of [`crate::monitor::LEVELS`].
/// `None` leaves the blue of the theme.
fn level_colors(level: usize, dark: bool) -> Option<(Color32, Color32)> {
    let (dark_theme, light_theme) = match level {
        0 => ((0xA83A34, 0xFFFFFF), (0xF5A9A3, 0x6B1410)),
        1 => ((0xD9B430, 0x1E1A08), (0xF5D84E, 0x4A3A00)),
        2 => ((0x2F7A45, 0xFFFFFF), (0x9CDCAB, 0x0F4A20)),
        4 => ((0x7546A8, 0xFFFFFF), (0xD0B2F2, 0x43206B)),
        _ => return None,
    };
    let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let (back, letter) = if dark { dark_theme } else { light_theme };
    Some((rgb(back), rgb(letter)))
}

/// The heavier font of the light theme; the default one is too thin on a light background.
pub(crate) const LIGHT_FONT: &str = "light";

/// The initial window size.
pub const WINDOW_SIZE: [f32; 2] = [MIN_WINDOW_SIZE[0], 820.0];
/// The margin of the theme button and the smallest margin between the button row and the window edges.
const MIN_SIDE: f32 = 12.0;
/// A narrower window would wrap the toolbar to a new line.
pub const MIN_WINDOW_SIZE: [f32; 2] = [940.0, 480.0];

/// The icon reduced by half, so that it is not jagged on the start screen.
pub fn load_icon(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the built-in icon is a valid PNG file");
    let size = [icon.width as usize, icon.height as usize];
    let full = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    let half = [size[0] / 2, size[1] / 2];
    let pixels = (0..half[0] * half[1])
        .map(|i| {
            let (x, y) = (i % half[0] * 2, i / half[0] * 2);
            let part = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)].map(|p| full[p].to_array());
            let [r, g, b, a] = std::array::from_fn(|c| (part.iter().map(|p| u32::from(p[c])).sum::<u32>() / 4) as u8);
            Color32::from_rgba_premultiplied(r, g, b, a)
        })
        .collect();
    ctx.load_texture("icon", egui::ColorImage::new(half, pixels), egui::TextureOptions::LINEAR)
}

/// Buttons of the windows are larger than in the main window, where the toolbar must fit in its width.
pub(crate) fn window_buttons(ui: &mut Ui) {
    ui.spacing_mut().button_padding = vec2(12.0, 7.0);
    ui.spacing_mut().interact_size.y = 26.0;
}

/// Rows of lists, of the file tree and of the status bar are closer together than ordinary buttons.
pub(crate) fn compact_rows(ui: &mut Ui) {
    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
    ui.spacing_mut().interact_size.y = 20.0;
}

/// The height of `row_action`.
pub(crate) const ACTION_HEIGHT: f32 = 26.0;

/// A button next to a setting or in a row of a list: lower than the main buttons of a window, but easy to hit.
pub(crate) fn row_action(ui: &mut Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(10.0, 4.0);
        ui.add(Button::new(text).min_size(vec2(0.0, ACTION_HEIGHT)))
    })
    .inner
}

/// A slider with its value as plain text and a description after it. The value of `egui::Slider` is a field that can be dragged and
/// edited, so a click meant for the slider would change it. The slider moves by `step`, and `show` gives the text of the value.
pub(crate) fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui, value: &mut N, range: std::ops::RangeInclusive<N>, step: f64, text: &str, show: impl Fn(f64) -> String,
) -> egui::Response {
    ui.horizontal(|ui| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let layout = |ui: &Ui, value: N| ui.painter().layout_no_wrap(show(value.to_f64()), font.clone(), ui.visuals().text_color());
        // The place for the longest value, so that the description does not move.
        let width = layout(ui, *range.start()).size().x.max(layout(ui, *range.end()).size().x);
        let r = ui.add(egui::Slider::new(value, range).step_by(step).show_value(false));
        let shown = layout(ui, *value);
        let (place, label) = ui.allocate_exact_size(vec2(width, shown.size().y), egui::Sense::hover());
        label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, show(value.to_f64())));
        ui.painter().galley(egui::pos2(place.right() - shown.size().x, place.top()), shown, ui.visuals().text_color());
        if text.is_empty() {
            return r;
        }
        let l = ui.add(egui::Label::new(text).selectable(false));
        r.labelled_by(l.id)
    })
    .inner
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.panel_fill = Color32::from_rgb(0x21, 0x25, 0x2C);
        v.window_fill = Color32::from_rgb(0x28, 0x2C, 0x34);
        v.extreme_bg_color = Color32::from_rgb(0x18, 0x1B, 0x20);
        v.selection.bg_fill = Color32::from_rgb(0x2F, 0x5D, 0x8C);
        v.override_text_color = Some(Color32::from_rgb(0xD4, 0xD7, 0xDD));
    });
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.visuals.panel_fill = Color32::from_rgb(0xF3, 0xF4, 0xF6);
        s.visuals.override_text_color = Some(Color32::from_rgb(0x24, 0x29, 0x2F));
        let w = &mut s.visuals.widgets;
        w.inactive.weak_bg_fill = Color32::from_rgb(0xCF, 0xD5, 0xDD);
        w.hovered.weak_bg_fill = Color32::from_rgb(0xBF, 0xC7, 0xD1);
        w.active.weak_bg_fill = Color32::from_rgb(0xAE, 0xB8, 0xC4);
        w.open.weak_bg_fill = w.hovered.weak_bg_fill;
        // `egui` draws buttons with the `Body` style, so ordinary texts are heavier too.
        for style in [egui::TextStyle::Body, egui::TextStyle::Button] {
            if let Some(f) = s.text_styles.get_mut(&style) {
                f.family = egui::FontFamily::Name(LIGHT_FONT.into());
            }
        }
    });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(7.0, 5.0);
        s.spacing.button_padding = vec2(8.0, 6.0);
        // Texts next to the buttons are in the middle of their height.
        s.spacing.interact_size.y = 24.0;
        s.url_in_tooltip = true;
    });
}

/// Corrects the position from eframe, which centers just the inside of the window. It is done before the window is created, because
/// moving a visible window looks like a jump. The system gives the real height of the title bar only later, so we take a typical one.
pub fn place_window(mut window: egui::ViewportBuilder) -> egui::ViewportBuilder {
    const TITLE_BAR: f32 = 32.0;
    // On a small screen the title bar must not go beyond the edge.
    window.position = window.position.map(|p| egui::pos2(p.x.max(0.0), (p.y - TITLE_BAR / 2.0).max(0.0)));
    window
}

impl App {
    /// The start screen has a window of the initial size that cannot be maximized, a project has a maximized one.
    fn arrange_window(&mut self, ctx: &egui::Context, x11: bool) {
        use egui::ViewportCommand as C;
        // While a project is being renamed it is closed only for a moment.
        let renaming = matches!(&self.dialog, Some(Dialog::RenameProject(w)) if w.busy);
        let project = self.project.is_some() || renaming;
        let send = |c| ctx.send_viewport_cmd(c);
        if self.window_for != Some(project) {
            let before = self.window_for.replace(project);
            if project {
                if before.is_some() {
                    send(C::EnableButtons { close: true, minimized: true, maximize: true });
                    if x11 {
                        send(C::Resizable(true));
                    }
                }
            } else {
                self.maximize_until = None;
                // First, because the system may ignore it in a window that cannot be maximized.
                if before.is_some() {
                    send(C::Maximized(false));
                }
                send(C::EnableButtons { close: true, minimized: true, maximize: false });
                // On X11 winit ignores the command above and takes the button away only together with changing the size. The limits
                // sent below give the size back, and the button stays off.
                if x11 {
                    send(C::Resizable(false));
                }
                if before.is_some() {
                    send(C::InnerSize(WINDOW_SIZE.into()));
                }
                if x11 {
                    send(C::MinInnerSize(self.min_window));
                    send(C::MaxInnerSize(egui::Vec2::INFINITY));
                }
            }
        }
        if project {
            return self.maximize_window(ctx);
        }
        // Some systems (e.g. Wayland) have no way to turn maximizing off. Not in every frame, because a tiling system may refuse.
        const AGAIN: std::time::Duration = std::time::Duration::from_millis(300);
        if ctx.input(|i| i.viewport().maximized) == Some(true) {
            if self.restored.is_none_or(|t| t.elapsed() >= AGAIN) {
                self.restored = Some(std::time::Instant::now());
                send(C::Maximized(false));
            }
            ctx.request_repaint_after(AGAIN);
        }
    }

    /// Enlarges the window after a project is opened. The system ignores the request until the window is visible (a project given at
    /// start), so we repeat it until it works.
    fn maximize_window(&mut self, ctx: &egui::Context) {
        let Some(until) = self.maximize_until else { return };
        if ctx.input(|i| i.viewport().maximized) == Some(true) || std::time::Instant::now() > until {
            self.maximize_until = None;
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle as Raw};
        self.arrange_window(ctx, frame.window_handle().is_ok_and(|h| matches!(h.as_raw(), Raw::Xlib(_) | Raw::Xcb(_))));
        self.tick();
        self.update_fonts();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.close_request(ui);
        self.shortcuts(ui);
        if self.project.is_some() {
            self.workspace(ui);
        } else {
            self.start_screen(ui);
        }
        dialogs::show(self, ui);
        self.store_panels();
        self.show_toasts(ui);
    }

    fn on_exit(&mut self) {
        if let Some(s) = self.debug.take() {
            s.close();
        }
        if self.project.is_some() {
            if self.settings.autosave {
                self.save_all();
            }
            self.store_project();
        }
    }
}

impl App {
    fn close_request(&mut self, ui: &Ui) {
        if !ui.input(|i| i.viewport().close_requested()) || self.allow_close || !self.has_unsaved() {
            return;
        }
        if self.settings.autosave && self.save_all() {
            return;
        }
        ui.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.dialog = Some(Dialog::Unsaved);
    }

    fn cursor(&self) -> usize {
        self.doc().map_or(0, |d| d.cursor)
    }

    fn shortcuts(&mut self, ui: &Ui) {
        if self.project.is_none() || self.dialog.is_some() || self.rename.is_some() || self.menuconfig_open {
            return;
        }
        // In the console the function keys and Ctrl+letter belong to the running program.
        let in_terminal = ui.memory(|m| m.focused()).is_some_and(|f| {
            ui.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("console-focus"))) == Some(f)
        });
        if in_terminal {
            return;
        }
        let finding = self.find.open && self.completion.is_none();
        let hits = self.settings.shortcuts.take(ui, |c| match c {
            // These shortcuts belong to the editor with the cursor.
            Command::Complete | Command::QuickFix | Command::Templates | Command::Comment => false,
            c if c.line_op().is_some() => false,
            Command::FindNext | Command::FindPrevious => finding,
            _ => true,
        });
        for c in hits {
            let at = self.cursor();
            match c {
                Command::RunAll => self.run_all(),
                Command::Build => self.build(),
                Command::Flash => self.flash(),
                Command::Monitor => self.monitor(),
                Command::Reset => self.reset_board(),
                Command::Debug
                | Command::DebugPause
                | Command::DebugStop
                | Command::StepOver
                | Command::StepInto
                | Command::StepOut
                | Command::RunToCursor
                | Command::ToggleBreak => self.debug_command(c),
                Command::Definition => self.action(Action::Definition(at)),
                Command::Declaration => self.action(Action::Declaration(at)),
                Command::References => self.action(Action::References(at)),
                Command::FindAll => self.action(Action::FindAll(at)),
                Command::Back => self.go_back(),
                Command::OpenFile => self.open_file_dialog(),
                Command::GotoLine => self.goto_line_dialog(),
                Command::Structure => self.structure_dialog(),
                Command::SwitchHeader => self.switch_header(),
                Command::Parameters => self.action(Action::Parameters(at)),
                Command::Rename => self.action(Action::Rename(at)),
                Command::Format => self.action(Action::Format),
                Command::Find => {
                    self.find.open = true;
                    self.find.focus = true;
                }
                Command::FindNext => self.find_next(false),
                Command::FindPrevious => self.find_next(true),
                Command::FindInProject => self.show_search(false),
                Command::FindInFile => {
                    if self.doc().is_some() {
                        self.show_search(true);
                    }
                }
                Command::SaveAll => self.save_command(),
                Command::LocalHistory => self.file_history(),
                Command::CloseTab => self.close_doc(self.active),
                Command::Settings => self.settings_dialog(),
                Command::GitCommit
                | Command::GitPush
                | Command::GitUpdate
                | Command::GitBranches
                | Command::GitOperations
                | Command::GitAdd
                | Command::GitRollback => self.git_shortcut(c),
                // The editor performs them.
                _ => {}
            }
        }
        if finding && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.find.open = false;
        }
    }

    /// The local history of the open file.
    fn file_history(&mut self) {
        if let Some(path) = self.doc().filter(|d| !d.readonly).map(|d| d.path.clone()) {
            self.history_dialog(&path);
        }
    }

    fn show_search(&mut self, in_file: bool) {
        self.search.in_file = in_file;
        // Searching for references without clangd changes these options only for itself.
        (self.search.case, self.search.word) = (self.settings.search_case, self.settings.search_word);
        self.open_tab(Tab::Search);
        self.show_bottom = true;
        self.search.focus = true;
        if let Some(d) = self.doc()
            && let Some(w) = crate::symbols::word_at(&d.text, d.cursor)
        {
            self.search.query = d.text[w].to_owned();
        }
    }

    // ------------------------------------------------------------ start screen

    fn start_screen(&mut self, ui: &mut Ui) {
        if self.task.is_some() {
            if self.show_start_console {
                let max = (ui.available_height() - 240.0).max(120.0);
                let panel = |id| Panel::bottom(id).resizable(true).min_size(120.0).max_size(max);
                self.start_console_height = sized_panel(ui, "console", true, self.start_console_height, panel, |ui| {
                    ui.set_min_height(ui.available_height());
                    ui.add_space(2.0);
                    self.task_bar(ui);
                    ui.add_space(2.0);
                    self.task_terminal(ui);
                });
            } else {
                self.collapsed_task(ui);
            }
        }
        if self.task.is_none() {
            // The line is where the progress bar starts during a repair.
            Panel::bottom("footer").exact_size(34.0).show(ui, |_| {});
        }
        CentralPanel::default().frame(Frame::new().fill(ui.visuals().panel_fill)).show(ui, |ui| {
            // The theme and “Help” buttons in the corner of the window, outside the content column.
            let size = vec2(40.0, 40.0);
            let corner = ui.max_rect().right_top() + vec2(-MIN_SIDE, MIN_SIDE);
            let corner = egui::Rect::from_min_max(corner - vec2(240.0, 0.0), corner + vec2(0.0, size.y));
            // `new_child` does not move the cursor, so the content stays in its place.
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(corner).layout(Layout::right_to_left(Align::Center)));
            self.theme_button(&mut child, size, 20.0, true);
            let help = start_button(Icon::HELP, tr!("menu.help"), false, ui.visuals().text_color())
                .stroke(ui.visuals().widgets.noninteractive.fg_stroke)
                .min_size(vec2(0.0, size.y));
            MenuButton::from_button(help).ui(&mut child, |ui| self.help_menu(ui));
            // The column is as wide as the button row and is in the center of the window. The width of the texts depends on the language,
            // so we take it from the previous frame.
            let row_id = egui::Id::unique("button-row");
            let gaps = 4.0 * ui.spacing().item_spacing.x;
            let row = ui.data(|d| d.get_temp(row_id)).unwrap_or(5.0 * 160.0 + gaps);
            let side = ((ui.available_width() - row) / 2.0).floor().max(MIN_SIDE);
            let column = |ui: &Ui, top: f32| {
                let area = ui.available_rect_before_wrap();
                let area = egui::Rect::from_min_max(area.min + vec2(side, top), area.max - vec2(side, 0.0));
                egui::UiBuilder::new().max_rect(area)
            };
            ui.scope_builder(column(ui, 32.0), |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(&self.icon).fit_to_exact_size(vec2(60.0, 60.0)).alt_text(tr!("start.icon")));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(RichText::new("ControllerCodeStudio").size(18.0).strong());
                        ui.label(tr!("start.tagline"));
                        ui.weak(tr!("start.version", version = crate::VERSION));
                    });
                });
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    let new = start_button(Icon::PLUS, tr!("start.new_project"), true, Color32::WHITE)
                        .fill(ACCENT)
                        .min_size(vec2(160.0, 36.0));
                    let mut width = gaps;
                    let mut add = |ui: &mut Ui, b: Button<'_>| {
                        let r = ui.add(b);
                        width += r.rect.width();
                        r
                    };
                    // Project kinds; further platforms are added here and in the “File” menu.
                    let (new, _) = MenuButton::from_button(new).ui(ui, |ui| {
                        if let Some(f) = family_buttons(ui) {
                            self.new_project(f);
                        }
                    });
                    let color = ui.visuals().text_color();
                    let big = |icon, t: &str, menu| start_button(icon, t, menu, color).min_size(vec2(160.0, 36.0));
                    if add(ui, big(Icon::OPEN, tr!("start.open_project"), false)).clicked() {
                        self.pick(Pick::OpenProject, &self.settings.projects_dir);
                    }
                    if add(ui, big(Icon::IMPORT, tr!("start.import_project"), false)).on_hover_text(tr!("start.import_hint")).clicked() {
                        self.import_dialog();
                    }
                    // The list of configuration tools; further platforms are added here.
                    let (tools, _) = MenuButton::from_button(big(Icon::TOOLS, tr!("start.tools"), true)).ui(ui, |ui| {
                        if let Some(f) = family_buttons(ui) {
                            self.sdk_dialog(f);
                        }
                    });
                    if add(ui, big(Icon::SETTINGS, tr!("start.settings"), false)).clicked() {
                        self.settings_dialog();
                    }
                    let width = width + new.rect.width() + tools.rect.width();
                    if (width - row).abs() > 0.1 {
                        ui.data_mut(|d| d.insert_temp(row_id, width));
                        // In another language the texts may be longer.
                        let min = vec2((width + 2.0 * MIN_SIDE).ceil().max(MIN_WINDOW_SIZE[0]), MIN_WINDOW_SIZE[1]);
                        self.min_window = min;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
                        ui.ctx().request_discard("button width");
                    }
                });
                ui.add_space(8.0);
                if self.installs.is_empty() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        tr!("start.no_idf"),
                    );
                }
                ui.add_space(12.0);
            });
            // Outside the frame with margins, so across the whole width of the window.
            ui.separator();
            if self.settings.recent.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(tr!("start.empty")).size(15.0).weak());
                });
                return;
            }
            ui.scope_builder(column(ui, 8.0), |ui| {
                let mut chosen = None;
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, r) in self.settings.recent.iter().enumerate() {
                        if let Some(a) = recent::row(ui, r, self.settings.icon_colors.get(&r.path).copied(), &ago(r.opened)) {
                            chosen = Some((i, a));
                        }
                    }
                });
                let Some((i, action)) = chosen else { return };
                let file = self.settings.recent[i].path.clone();
                let dir = file.parent().unwrap_or(&file).to_owned();
                match action {
                    RowAction::Open => {
                        self.open_project(&file);
                    }
                    RowAction::Color(c) => {
                        match c {
                            Some(c) => self.settings.icon_colors.insert(file, c),
                            None => self.settings.icon_colors.remove(&file),
                        };
                        self.save_settings();
                    }
                    RowAction::CopyPath => {
                        ui.copy_text(dir.display().to_string());
                        self.toast(tr!("start.path_copied"), false);
                    }
                    RowAction::OpenFolder => self.job(move || Msg::FolderOpened(recent::open_folder(&dir))),
                    RowAction::Forget => {
                        self.settings.recent.remove(i);
                        self.save_settings();
                    }
                }
            });
        });
    }

    fn collapsed_task(&mut self, ui: &mut Ui) {
        Panel::bottom("console-collapsed")
            .frame(Frame::side_top_panel(ui.style()).inner_margin(Margin::symmetric(8, 5)))
            .show(ui, |ui| self.task_bar(ui));
    }

    /// Drawn manually: an ordinary button centers the text row instead of the character itself and changes its size on hover.
    fn theme_button(&mut self, ui: &mut Ui, size: egui::Vec2, icon_size: f32, framed: bool) {
        let (icon, tip) = if self.settings.dark { (Icon::SUN, tr!("theme.to_light")) } else { (Icon::MOON, tr!("theme.to_dark")) };
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
        let look = *ui.style().interact(&response);
        if framed || response.hovered() || response.has_focus() {
            let stroke = if framed { ui.visuals().widgets.noninteractive.fg_stroke } else { egui::Stroke::NONE };
            ui.painter().rect(rect, look.corner_radius, look.weak_bg_fill, stroke, egui::StrokeKind::Inside);
        }
        let color = ui.visuals().text_color();
        icon.mark(icon_size, color).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(icon_size)));
        if response.on_hover_text(tip).clicked() {
            self.settings.dark = !self.settings.dark;
            apply_theme(ui.ctx(), self.settings.dark);
            self.save_settings();
        }
    }

    // ------------------------------------------------------------ workspace

    fn workspace(&mut self, ui: &mut Ui) {
        Panel::top("menu").show(ui, |ui| self.menu(ui));
        Panel::top("toolbar")
            .frame(Frame::side_top_panel(ui.style()).inner_margin(Margin::symmetric(8, 6)))
            .show(ui, |ui| self.toolbar(ui));
        if self.project.is_none() {
            return;
        }
        Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.show_tree {
            self.tree_width = sized_panel(ui, "files", false, self.tree_width, Panel::left, |ui| self.file_tree(ui));
        } else {
            Panel::left("files-collapsed")
                .resizable(false)
                .exact_size(44.0)
                .show(ui, |ui| ui.horizontal(|ui| self.tree_arrow(ui)));
        }
        if self.show_bottom {
            let max = (ui.available_height() - 120.0).max(120.0);
            let panel = |id| Panel::bottom(id).resizable(true).min_size(100.0).max_size(max);
            self.bottom_height = sized_panel(ui, "panels", true, self.bottom_height, panel, |ui| self.bottom(ui));
        } else if self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Eim && t.term.running()) {
            // An installation takes long, so its progress is visible also with the panel hidden.
            self.collapsed_task(ui);
        }
        CentralPanel::default()
            .frame(Frame::new().fill(ui.visuals().panel_fill))
            .show(ui, |ui| self.editor_area(ui));
    }

    fn menu(&mut self, ui: &mut Ui) {
        let shortcuts = self.settings.shortcuts.clone();
        let keys = |c| shortcuts.label(c);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr!("menu.file"), |ui| {
                ui.set_min_width(220.0);
                ui.menu_button(tr!("menu.new_project"), |ui| {
                    for f in Family::ALL {
                        if item(ui, true, f.name(), "") {
                            self.new_project(f);
                        }
                    }
                });
                if item(ui, true, tr!("menu.open_project"), "") {
                    self.pick(Pick::OpenProject, &self.settings.projects_dir);
                }
                if item(ui, true, tr!("menu.import_project"), "") {
                    self.import_dialog();
                }
                if item(ui, true, tr!("menu.rename_project"), "") {
                    self.rename_project_dialog();
                }
                // The first project is the open one, so a list with nothing else would be an empty menu.
                ui.add_enabled_ui(self.settings.recent.len() > 1, |ui| {
                    ui.menu_button(tr!("menu.recent"), |ui| {
                        let mut open = None;
                        for r in self.settings.recent.iter().skip(1).take(10) {
                            if item(ui, r.path.is_file(), &r.name, "") {
                                open = Some(r.path.clone());
                            }
                        }
                        if let Some(p) = open {
                            self.open_project(&p);
                        }
                    });
                });
                ui.separator();
                if item(ui, true, tr!("menu.save_all"), &keys(Command::SaveAll)) {
                    self.save_command();
                }
                ui.separator();
                let editable = self.doc().is_some_and(|d| !d.readonly);
                if item(ui, editable, tr!("menu.local_history"), &keys(Command::LocalHistory)) {
                    self.file_history();
                }
                if item(ui, true, tr!("menu.deleted_files"), "") {
                    self.deleted_dialog(&self.dir());
                }
                ui.separator();
                if item(ui, true, tr!("menu.settings"), &keys(Command::Settings)) {
                    self.settings_dialog();
                }
                if item(ui, true, tr!("menu.close_project"), "") {
                    self.close_project();
                }
                ui.separator();
                if item(ui, true, tr!("menu.quit"), "") {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            let has = self.doc().is_some();
            ui.menu_button(tr!("menu.edit"), |ui| {
                ui.set_min_width(260.0);
                if item(ui, has, tr!("menu.find"), &keys(Command::Find)) {
                    self.find.open = true;
                    self.find.focus = true;
                }
                if item(ui, true, tr!("menu.find_in_project"), &keys(Command::FindInProject)) {
                    self.show_search(false);
                }
                if item(ui, has, tr!("menu.find_in_file"), &keys(Command::FindInFile)) {
                    self.show_search(true);
                }
                ui.separator();
                if item(ui, true, tr!("menu.open_file"), &keys(Command::OpenFile)) {
                    self.open_file_dialog();
                }
                if item(ui, has, tr!("menu.goto_line"), &keys(Command::GotoLine)) {
                    self.goto_line_dialog();
                }
                let code = self.doc().is_some_and(|d| crate::symbols::is_code(&d.path));
                if item(ui, code, tr!("menu.structure"), &keys(Command::Structure)) {
                    self.structure_dialog();
                }
                if item(ui, code, tr!("menu.switch_header"), &keys(Command::SwitchHeader)) {
                    self.switch_header();
                }
                ui.separator();
                let editable = self.doc().is_some_and(|d| !d.readonly);
                ui.add_enabled_ui(editable, |ui| {
                    ui.menu_button(tr!("menu.lines"), |ui| {
                        ui.set_min_width(230.0);
                        for c in [Command::DuplicateLine, Command::DeleteLine, Command::LineUp, Command::LineDown, Command::JoinLines] {
                            if item(ui, true, c.label(), &keys(c))
                                && let (Some(d), Some(op)) = (self.docs.get_mut(self.active), c.line_op())
                            {
                                d.edit_lines(op);
                            }
                        }
                    });
                });
                if item(ui, code && editable, tr!("menu.quick_fixes"), &keys(Command::QuickFix))
                    && let Some(d) = self.docs.get_mut(self.active)
                {
                    d.show_fixes();
                }
                if item(ui, code && editable, tr!("menu.templates"), &keys(Command::Templates))
                    && let Some(d) = self.docs.get_mut(self.active)
                {
                    d.refocus();
                    let at = d.cursor;
                    self.action(Action::Templates(at));
                }
                if item(ui, code, tr!("menu.parameters"), &keys(Command::Parameters))
                    && let Some(d) = self.docs.get_mut(self.active)
                {
                    d.refocus();
                    let at = d.cursor;
                    self.action(Action::Parameters(at));
                }
                ui.separator();
                let c = self.cursor();
                let name = self.doc().is_some_and(|d| crate::symbols::name_at(&d.path, &d.text, c).is_some());
                let header = self.doc().is_some_and(|d| crate::symbols::header_at(&d.path, &d.text, c).is_some());
                if header && item(ui, true, tr!("menu.goto_file"), &keys(Command::Definition)) {
                    self.action(Action::Definition(c));
                }
                for (on, t, k, a) in [
                    (name, tr!("menu.definition"), Command::Definition, Action::Definition(c)),
                    (name, tr!("menu.declaration"), Command::Declaration, Action::Declaration(c)),
                    (name, tr!("menu.references"), Command::References, Action::References(c)),
                    (name, tr!("menu.find_all"), Command::FindAll, Action::FindAll(c)),
                    (name, tr!("menu.rename_symbol"), Command::Rename, Action::Rename(c)),
                    (has, tr!("menu.format"), Command::Format, Action::Format),
                ] {
                    // On an `#include` line there is only the file to go to.
                    if header && k != Command::Format {
                        continue;
                    }
                    if item(ui, on, t, &keys(k)) {
                        self.action(a);
                    }
                }
                if item(ui, self.can_go_back(), tr!("menu.back"), &keys(Command::Back)) {
                    self.go_back();
                }
            });
            ui.menu_button(tr!("menu.view"), |ui| {
                for (tab, label) in [
                    (Tab::Cmake, "CMake"),
                    (Tab::Shell, tr!("task.terminal")),
                    (Tab::Problems, tr!("panel.problems")),
                    (Tab::Symbols, tr!("panel.symbols")),
                    (Tab::Git, "Git"),
                    (Tab::Debug, "Debug"),
                    (Tab::Ai, "AI"),
                ] {
                    if tab == Tab::Debug && self.family() == Family::Avr {
                        continue;
                    }
                    let mut on = self.tab_open(tab);
                    if !ui.checkbox(&mut on, label).clicked() {
                        continue;
                    }
                    if on {
                        self.open_tab(tab);
                        self.show_bottom = true;
                        self.focus_terminal = matches!(tab, Tab::Shell | Tab::Ai);
                    } else {
                        self.close_tab(tab);
                    }
                    ui.close();
                }
            });
            ui.menu_button(tr!("menu.project"), |ui| {
                ui.set_min_width(250.0);
                if item(ui, true, tr!("menu.build"), &keys(Command::Build)) {
                    self.build();
                }
                if item(ui, true, tr!("menu.run_all"), &keys(Command::RunAll)) {
                    self.run_all();
                }
                if item(ui, self.can_reset(), tr!("menu.reset"), &keys(Command::Reset)) {
                    self.reset_board();
                }
                if item(ui, true, tr!("menu.configure"), "") {
                    self.configure();
                }
                let family = self.family();
                // These chips have neither sdkconfig nor partitions.
                let avr = self.project.as_ref().filter(|_| family == Family::Avr).map(crate::project::Project::avr);
                if avr.is_none() {
                    if item(ui, true, "MenuConfig", "") {
                        self.idf(TaskKind::Menuconfig, "MenuConfig", &["menuconfig"]);
                    }
                    if item(ui, true, tr!("partitions.title"), "") {
                        self.partitions_dialog();
                    }
                }
                // A bootloader cannot do everything that a separate programmer can.
                let clocks = self.project.as_ref().map(|p| avr::bootloader_clocks(&p.target)).unwrap_or_default();
                let possible = |command: &str| {
                    avr.as_ref().is_none_or(|o| {
                        (!avr::needs_programmer(command) || !o.programmer().bootloader) && (command != "bootloader-flash" || !clocks.is_empty())
                    })
                };
                ui.separator();
                // Without irreversible commands (writing eFuse, keys) and those that require parameters.
                for (group, kind, commands) in [
                    (tr!("menu.build_part"), TaskKind::Build, &[
                        (tr!("menu.part_app"), "app", ""),
                        (tr!("menu.part_bootloader"), "bootloader", ""),
                        (tr!("menu.part_partitions"), "partition-table", ""),
                    ][..]),
                    (tr!("menu.flash_part"), TaskKind::Flash, &[
                        (tr!("menu.part_app"), "app-flash", ""),
                        (tr!("menu.part_bootloader"), "bootloader-flash", ""),
                        (tr!("menu.part_partitions"), "partition-table-flash", ""),
                        ("EEPROM", "eeprom-flash", tr!("avr.eeprom_hint")),
                    ]),
                    (tr!("menu.size"), TaskKind::Other, &[
                        (tr!("menu.size_total"), "size", ""),
                        (tr!("menu.size_components"), "size-components", ""),
                        (tr!("menu.size_files"), "size-files", ""),
                    ]),
                    (tr!("menu.export"), TaskKind::Other, &[
                        (tr!("menu.merge_bin"), "merge-bin", tr!("menu.merge_bin_hint")),
                        (tr!("menu.uf2"), "uf2", ""),
                        (tr!("menu.save_defconfig"), "save-defconfig", tr!("menu.save_defconfig_hint")),
                    ]),
                    (tr!("menu.diagnostics"), TaskKind::Other, &[
                        (tr!("avr.fuses"), "fuses", tr!("avr.fuses_hint")),
                        (tr!("menu.efuse"), "efuse-summary", tr!("menu.efuse_hint")),
                        (tr!("menu.coredump"), "coredump-info", tr!("menu.coredump_hint")),
                        (tr!("menu.read_ota"), "read-otadata", ""),
                        (tr!("menu.erase_ota"), "erase-otadata", tr!("menu.erase_ota_hint")),
                        (tr!("menu.diag"), "diag", tr!("menu.diag_hint")),
                    ]),
                ] {
                    let commands: Vec<_> = commands.iter().filter(|(_, c, _)| possible(c)).filter_map(|(n, c, h)| Some((n, c, family.command(c)?, h))).collect();
                    if commands.is_empty() {
                        continue;
                    }
                    ui.menu_button(group, |ui| {
                        for (name, command, shown, hint) in commands {
                            // A ready bootloader works only with the clock it was made for.
                            let burn = avr.as_ref().filter(|_| *command == "bootloader-flash");
                            let fits = burn.is_none_or(|o| clocks.contains(&o.clock));
                            let mut r = ui.add_enabled(fits, Button::new(*name).shortcut_text(shown));
                            if !fits {
                                let list: Vec<_> = clocks.iter().map(|c| avr::clock_label(*c)).collect();
                                r = r.on_disabled_hover_text(tr!("avr.bootloader_clock", clocks = list.join(", ")));
                            } else if burn.is_some() {
                                r = r.on_hover_text(tr!("avr.bootloader_hint"));
                            } else if !hint.is_empty() {
                                r = r.on_hover_text(*hint);
                            }
                            if r.clicked() && burn.is_some() {
                                self.dialog = Some(Dialog::AvrBootloader);
                                ui.close();
                            } else if r.clicked() {
                                self.idf(kind, &format!("{group}: {name}"), &[command]);
                                ui.close();
                            }
                        }
                    });
                }
                let (docs, page) = match family {
                    Family::Esp32 => (tr!("menu.docs"), None),
                    Family::Esp8266 => (tr!("esp8266.docs"), Some(crate::esp8266::DOCS)),
                    Family::Avr => (tr!("avr.docs"), Some(avr::DOCS)),
                };
                if item(ui, true, docs, "") {
                    if let Some(page) = page {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(page));
                        return;
                    }
                    self.idf(TaskKind::Other, tr!("menu.docs"), &["docs"]);
                }
                ui.separator();
                if item(ui, true, tr!("menu.clean"), "") {
                    self.idf(TaskKind::Other, tr!("task.clean"), &["clean"]);
                }
                if item(ui, true, tr!("menu.fullclean"), "") {
                    self.idf(TaskKind::Other, tr!("task.fullclean"), &["fullclean"]);
                }
                if possible("erase-flash") && item(ui, true, tr!("menu.erase_flash"), "") {
                    self.dialog = Some(Dialog::EraseFlash);
                }
                ui.separator();
                let built = crate::flash_file::built_app(&self.dir());
                let r = ui.add_enabled(built.is_some(), Button::new(tr!("menu.show_output"))).on_disabled_hover_text(tr!("menu.no_output"));
                if let Some(file) = built
                    && r.on_hover_text(file.display().to_string()).clicked()
                {
                    let dir = file.parent().unwrap_or(&file).to_owned();
                    self.job(move || Msg::FolderOpened(recent::open_folder(&dir)));
                    ui.close();
                }
                if item(ui, true, tr!("menu.flash_file"), "") {
                    self.dialog = Some(Dialog::FlashFile(Box::new(crate::flash_file::Window::new(self))));
                }
                ui.separator();
                if item(ui, true, tr!("menu.new_component"), "") {
                    self.dialog = Some(Dialog::prompt(dialogs::Prompt::Component, ""));
                }
                if item(ui, self.configured(), tr!("menu.restart_analysis"), "") {
                    self.start_lsp();
                }
                if item(ui, true, tr!("menu.project_settings"), "") {
                    self.dialog = self.project.clone().map(|p| Dialog::Project(Box::new(p)));
                }
            });
            if self.family() != Family::Avr {
                ui.menu_button("Debug", |ui| self.debug_menu(ui));
            }
            ui.menu_button("Git", |ui| self.git_menu(ui));
            ui.menu_button(tr!("menu.help"), |ui| self.help_menu(ui));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.theme_button(ui, vec2(28.0, ui.spacing().interact_size.y), 14.0, false);
            });
        });
    }

    /// The “Help” menu in the menu bar and on the start screen.
    fn help_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(220.0);
        if item(ui, true, tr!("help.guide"), "") {
            help::open(ui, help::GUIDE);
        }
        // Without a project the settings have no page with the shortcuts.
        if self.project.is_some() && item(ui, true, tr!("help.shortcuts"), "") {
            self.settings_dialog();
            if let Some(Dialog::Settings(w)) = &mut self.dialog {
                w.page = dialogs::SettingsPage::Shortcuts;
            }
        }
        if item(ui, true, tr!("help.report"), "") {
            help::open(ui, help::ISSUES);
        }
        ui.separator();
        if item(ui, true, tr!("help.license"), "") {
            self.dialog = Some(Dialog::License);
        }
        if item(ui, true, tr!("help.about"), "") {
            self.dialog = Some(Dialog::About);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        // Space for the separator and the spacing before the Git buttons.
        const RESERVE: f32 = 16.0;
        let Some(p) = self.project.clone() else { return };
        ui.horizontal_wrapped(|ui| {
            // Tighter, so that in a window of the minimum width everything is in one row.
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui.available_width() < 1000.0 {
                ui.spacing_mut().button_padding.x = 4.0;
            }
            // The row is moved to the right by the width of the buttons before “Monitor”, and in a narrow window by as much space as is
            // left. The widths depend on the language, so they come from the previous drawing.
            let id = ui.scope_id().with("toolbar-offset");
            let (indent, width) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or((0.0, f32::INFINITY));
            // With a smaller margin the shift would push the Git buttons to the next row, and the toolbar would flicker.
            ui.add_space(indent.min(ui.available_width() - width - RESERVE).max(0.0));
            let busy = self.task_running();
            let monitor = self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Monitor);
            let debugging = self.debug.is_some();
            let free = (!busy || monitor) && !debugging;
            let shortcuts = self.settings.shortcuts.clone();
            let hint = |text: &str, c| match shortcuts.label(c) {
                k if k.is_empty() => text.to_owned(),
                k => format!("{text} ({k})"),
            };
            let run = Button::new((Icon::PLAY.mark_atom(Color32::WHITE), RichText::new(tr!("toolbar.run")).color(Color32::WHITE))).gap(crate::icons::GAP).fill(ACCENT);
            let run = ui.add_enabled(free, run).on_hover_text(hint(tr!("toolbar.run_hint"), Command::RunAll));
            let avr = p.family() == Family::Avr;
            let tool = if avr { "avr.py" } else { "idf.py" };
            if run.clicked() {
                self.run_all();
            }
            if ui.add_enabled(free, Icon::BUILD.button(tr!("toolbar.build"))).on_hover_text(hint(&format!("{tool} build"), Command::Build)).clicked() {
                self.build();
            }
            if ui.add_enabled(free, Icon::DOWNLOAD.button(tr!("toolbar.flash"))).on_hover_text(hint(&format!("{tool} flash"), Command::Flash)).clicked() {
                self.flash();
            }
            let monitor = ui.add_enabled(free, Icon::MONITOR.button(tr!("toolbar.monitor"))).on_hover_text(hint(if avr { tr!("avr.monitor_hint") } else { tr!("toolbar.monitor_hint") }, Command::Monitor));
            if monitor.clicked() {
                self.monitor();
            }
            if ui.add_enabled(self.can_reset(), Icon::RESET.button(tr!("toolbar.reset"))).on_hover_text(hint(tr!("toolbar.reset_hint"), Command::Reset)).clicked() {
                self.reset_board();
            }
            // These chips have neither a debugger nor sdkconfig.
            if !avr && ui.add_enabled(free && self.can_debug(), Icon::DEBUG.button(tr!("debug.start")))
                .on_hover_text(hint(tr!("debug.start_hint"), Command::Debug))
                .on_disabled_hover_text(if self.can_debug() { tr!("debug.start_hint") } else { tr!("esp8266.no_debugger") })
                .clicked() {
                self.debug();
            }
            if !avr && ui.add_enabled(free, Icon::SETTINGS.button("MenuConfig")).on_hover_text(tr!("toolbar.menuconfig_hint")).clicked() {
                self.idf(TaskKind::Menuconfig, "MenuConfig", &["menuconfig"]);
            }
            if ui.add_enabled(busy || debugging, Icon::STOP.button(tr!("toolbar.stop"))).clicked() {
                self.stop_debug();
                self.stop_task();
            }
            ui.separator();
            ui.label(tr!("toolbar.chip"));
            let mut chosen = None;
            ui.add_enabled_ui(free, |ui| {
                let combo = ComboBox::from_id_salt("chip").width(0.0);
                chosen = dialogs::chip_combo(ui, combo, &p.target, || {
                    // The chips are read from a file of the SDK, so only when the list is open.
                    let mut targets = self.installation().map(|i| idf::targets(&i.path)).unwrap_or_default();
                    // The other family is at the end, if its SDK is installed.
                    for f in Family::ALL.into_iter().filter(|f| *f != p.family() && f.compatible(p.family())) {
                        targets.extend(self.default_installation(f).map(|i| idf::targets(&i.path)).unwrap_or_default());
                    }
                    targets
                }).1;
            });
            if let Some(t) = chosen {
                if p.dir().join("sdkconfig").exists() {
                    self.dialog = Some(Dialog::ChangeTarget(t));
                } else {
                    self.set_target(&t);
                }
            }
            ui.label(tr!("toolbar.port"));
            let short = |p: &str| p.strip_prefix("/dev/").unwrap_or(p).to_owned();
            let auto = format!("{}{}", tr!("toolbar.port_auto"), self.ports.first().map(|p| format!(" ({})", short(p))).unwrap_or_default());
            let mut port = p.port.clone();
            let combo = ComboBox::from_id_salt("port")
                .selected_text(if port.is_empty() { auto.clone() } else { short(&port) })
                .width(0.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut port, String::new(), auto);
                    for x in self.ports.clone() {
                        ui.selectable_value(&mut port, x.clone(), x);
                    }
                });
            if avr {
                self.programmer_combo(ui, &p, free);
            }
            // When the Git buttons do not fit in the row, all of them move to the next one.
            let git_id = id.with("git");
            let git_width = ui.data(|d| d.get_temp::<f32>(git_id)).unwrap_or(0.0);
            if ui.max_rect().right() - ui.cursor().left() < git_width {
                ui.end_row();
            } else {
                ui.separator();
            }
            let git = self.git_toolbar(ui);
            let git_now = git.width() + RESERVE;
            if (git_now - git_width).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(git_id, git_now));
                ui.ctx().request_repaint();
            }
            let (first, last) = (run.rect, git);
            let one_row = (first.center().y - last.center().y).abs() < first.height() / 2.0;
            let now = if one_row {
                (monitor.rect.left() - first.left() - TOOLBAR_BACK, last.right() - first.left())
            } else {
                (0.0, f32::INFINITY)
            };
            // A tolerance, so that rounding to pixels does not refresh the window endlessly.
            if (now.0 - indent).abs() > 0.5 || (now.1 - width).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(id, now));
                ui.ctx().request_repaint();
            }
            if combo.response.clicked() {
                self.refresh_ports();
            }
            if port != p.port {
                if let Some(p) = &mut self.project {
                    p.port = port;
                }
                self.store_project();
            }
        });
    }

    /// The choice of the way to flash an AVR chip: only those that work with it.
    fn programmer_combo(&mut self, ui: &mut Ui, p: &crate::project::Project, free: bool) {
        let Some(chip) = avr::find_chip(&p.target) else { return };
        let (mut options, before) = (p.avr(), p.avr());
        ui.add_enabled_ui(free, |ui| dialogs::programmer_combo(ui, chip, &mut options));
        if options != before {
            if let Some(p) = &mut self.project {
                p.avr = Some(options);
            }
            self.store_project();
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        compact_rows(ui);
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        // The right side comes first, so that long texts from the left do not overlap it.
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            // A hidden bottom panel is opened from this bar, because this one is always visible. The place for the arrow is always taken,
            // so that the texts next to it do not move.
            let arrow = Icon::UP.only().min_size(arrow_size(ui));
            if ui.add_visible(!self.show_bottom, arrow).on_hover_text(tr!("panel.expand_hint")).clicked() {
                self.show_bottom = true;
            }
            if let Some(d) = self.doc() {
                let before = &d.text[..d.cursor.min(d.text.len())];
                let line = before.matches('\n').count() + 1;
                let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                ui.label(tr!("status.position", line, column = col));
                ui.separator();
                ui.label(match (d.readonly, d.dirty(), self.settings.autosave) {
                    (true, ..) => tr!("status.readonly"),
                    (_, true, true) => tr!("status.saving"),
                    (_, true, false) => tr!("status.unsaved"),
                    _ => tr!("app.saved"),
                });
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(b) = &self.git.branch {
                    const LONG: usize = 40;
                    let mut text: String = b.chars().take(LONG).collect();
                    if b.chars().nth(LONG).is_some() {
                        text.push('…');
                    }
                    let button = Icon::BRANCH.button(&text).frame_when_inactive(false);
                    if ui.add(button).on_hover_text(tr!("status.branch")).clicked() {
                        self.git_shortcut(Command::GitBranches);
                    }
                    ui.separator();
                }
                let name = self.installation().map(|i| format!("{} {}", i.family().sdk_name(), i.name));
                if let Some(e) = self.env_error.clone() {
                    let color = ui.visuals().error_fg_color;
                    let problem = match self.family() {
                        Family::Esp32 => tr!("status.idf_problem"),
                        Family::Esp8266 => tr!("esp8266.problem"),
                        Family::Avr => tr!("avr.problem"),
                    };
                    let problem = Button::new((Icon::WARNING.mark_atom(color), RichText::new(problem).color(color))).gap(crate::icons::GAP);
                    if ui.add(problem).on_hover_text(e).clicked() {
                        self.sdk_dialog(self.family());
                    }
                } else if self.env_loading {
                    ui.spinner();
                    ui.label(tr!("status.env_loading"));
                } else if let Some(n) = name {
                    ui.label(n);
                }
                ui.separator();
                if self.lsp.is_some() {
                    match &self.index_status {
                        // Without animation: indexing takes minutes and should not force drawing.
                        Some(s) => {
                            ui.label(s);
                        }
                        None => {
                            Icon::CHECK.label(ui, ui.visuals().text_color(), tr!("status.analysis_on"));
                        }
                    }
                } else if self.env.is_some() && !self.configured() && !self.task_running() {
                    if ui.add(Icon::WARNING.button(tr!("status.analysis_waits"))).clicked() {
                        self.configure();
                    }
                } else {
                    ui.weak(tr!("status.analysis_off"));
                }
                // After a successful task the text disappears.
                if let Some(t) = self.task.as_ref().filter(|t| t.needs_attention()) {
                    ui.separator();
                    task_state(ui, t, self.settings.dark);
                } else if let Some(s) = &self.size {
                    crate::size::status(ui, s);
                }
            });
        });
    }

    // ------------------------------------------------------------ file tree

    /// The arrow hiding and showing the tree; in both states it is in the same place.
    fn tree_arrow(&mut self, ui: &mut Ui) {
        let (icon, hint) = if self.show_tree { (Icon::LEFT, tr!("tree.collapse_hint")) } else { (Icon::RIGHT, tr!("tree.expand_hint")) };
        if ui.add(icon.only().small().min_size(vec2(28.0, 0.0))).on_hover_text(hint).clicked() {
            self.show_tree = !self.show_tree;
        }
    }

    fn file_tree(&mut self, ui: &mut Ui) {
        let Some(p) = &self.project else { return };
        let (name, file, dir) = (p.name.clone(), p.file.clone(), p.dir().to_owned());
        let idf = self.installation().map(|i| i.path.clone());
        ui.horizontal(|ui| {
            self.tree_arrow(ui);
            ui.label(tr!("menu.project"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let dots = dots_button(ui);
                egui::Popup::menu(&dots).show(|ui| {
                    // The monitor makes way for the configuration, and another task must be finished first.
                    let free = !self.task_running() || self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Monitor);
                    if ui.add_enabled(free, Button::new(tr!("tree.reload_cmake"))).clicked() {
                        self.configure();
                        ui.close();
                    }
                    if ui.button(tr!("tree.rebuild_cmake")).on_hover_text(tr!("tree.rebuild_cmake_hint")).clicked() {
                        self.rebuild_main_cmake();
                        ui.close();
                    }
                });
                let shown = self.settings.show_hidden;
                let hint = if shown { tr!("tree.hide_hidden") } else { tr!("tree.show_hidden") };
                if eye_button(ui, shown, hint).clicked() {
                    self.settings.show_hidden = !shown;
                    self.save_settings();
                }
            });
        });
        ui.separator();
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            // One pixel above and below the icon.
            let s = ui.spacing_mut();
            (s.button_padding, s.interact_size.y, s.item_spacing.y) = (vec2(8.0, 1.0), 18.0, 1.0);
            // The project node is not a directory, so in `expanded` it is marked by the `.ccsproj` file.
            if self.tree_root(ui, &file, &name, 0, None) {
                let sdk = |idf: &Path| match Family::of_sdk(idf) {
                    Family::Esp32 => "esp-idf",
                    Family::Esp8266 => "esp8266-rtos-sdk",
                    Family::Avr => "avr-sdk",
                };
                let gcc = idf.as_deref().and_then(avr::compiler_dir);
                if let Some(idf) = idf
                    && self.tree_root(ui, &idf, sdk(&idf), 1, Some(false))
                {
                    self.tree_dir(ui, &idf, 2, false);
                }
                // The headers of AVR chips are with the compiler and not in the SDK.
                if let Some(gcc) = gcc
                    && self.tree_root(ui, &gcc, "avr-gcc", 1, Some(false))
                {
                    self.tree_dir(ui, &gcc, 2, false);
                }
                let folder = dir.file_name().map_or(name, |n| n.to_string_lossy().into_owned());
                if self.tree_root(ui, &dir, &folder, 1, Some(true)) {
                    self.tree_dir(ui, &dir, 2, true);
                }
            }
        });
    }

    /// The main node of the tree; returns whether it is expanded. `editable` is `None` for the project itself, and for a directory tells
    /// whether files may be created in it.
    fn tree_root(&mut self, ui: &mut Ui, path: &Path, name: &str, depth: usize, editable: Option<bool>) -> bool {
        let open = self.expanded.contains(path);
        let mut text = RichText::new(name);
        if editable.is_none() {
            text = text.strong();
        }
        let r = ui
            .horizontal(|ui| {
                ui.add_space(depth as f32 * TREE_INDENT);
                tree_button(ui, false, Some(open), Icon::FOLDER, text, egui::TextWrapMode::Truncate)
            })
            .inner
            .on_hover_text(path.display().to_string());
        if r.clicked() && !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        if let Some(editable) = editable {
            r.context_menu(|ui| {
                if editable {
                    self.new_items_menu(ui, path);
                    ui.separator();
                    self.history_item(ui, path, true);
                    self.git_tree_menu(ui, path);
                }
                copy_path_button(ui, path);
            });
        }
        open
    }

    /// The local history of a file or the deleted files of a folder.
    fn history_item(&mut self, ui: &mut Ui, path: &Path, is_dir: bool) {
        if ui.button(if is_dir { tr!("menu.deleted_files") } else { tr!("menu.local_history") }).clicked() {
            ui.close();
            if is_dir {
                self.deleted_dialog(path);
            } else {
                self.history_dialog(path);
            }
        }
    }

    /// The “New” submenu, opened on hover.
    fn new_items_menu(&mut self, ui: &mut Ui, dir: &Path) {
        use dialogs::Prompt;
        ui.menu_button(tr!("tree.new"), |ui| {
            let groups = [
                [
                    (tr!("tree.new_class"), Prompt::new_item(dir, Kind::Class)),
                    (tr!("tree.new_instance"), Prompt::new_item(dir, Kind::Instance)),
                ],
                [
                    (tr!("tree.new_source"), Prompt::new_item(dir, Kind::Source)),
                    (tr!("tree.new_header"), Prompt::new_item(dir, Kind::Header)),
                ],
                [
                    (tr!("tree.new_file"), Prompt::NewFile(dir.to_owned())),
                    (tr!("tree.new_folder"), Prompt::NewDir(dir.to_owned())),
                ],
            ];
            for group in groups {
                for (label, what) in group {
                    self.new_item_button(ui, label, what);
                }
                ui.separator();
            }
            self.new_item_button(ui, tr!("tree.new_html"), Prompt::new_item(dir, Kind::Html));
            // An existing file must not be replaced, so the item is then inactive.
            let free = !dir.join(new_item::CMAKE).exists();
            let r = ui.add_enabled(free, Button::new(new_item::CMAKE)).on_disabled_hover_text(tr!("file.exists"));
            if r.clicked() {
                dialogs::create_cmake(self, dir);
                ui.close();
            }
        });
    }

    fn new_item_button(&mut self, ui: &mut Ui, label: &str, what: dialogs::Prompt) {
        if ui.button(label).clicked() {
            self.dialog = Some(Dialog::prompt(what, ""));
            ui.close();
        }
    }

    /// The contents of a directory; without `editable` (ESP-IDF) files cannot be changed or deleted.
    fn tree_dir(&mut self, ui: &mut Ui, dir: &Path, depth: usize, editable: bool) {
        let entries = self
            .tree_cache
            .entry(dir.to_owned())
            .or_insert_with(|| {
                let mut v: Vec<(PathBuf, bool)> = std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| !e.file_name().to_string_lossy().ends_with(".ccs-tmp"))
                    .map(|e| (e.path(), e.path().is_dir()))
                    .collect();
                v.sort_by_key(|(p, d)| (!d, p.file_name().map(|n| n.to_string_lossy().to_lowercase())));
                v
            })
            .clone();
        let top = self.project.as_ref().is_some_and(|p| p.dir() == dir);
        for (path, is_dir) in entries {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name.starts_with('.') && !self.settings.show_hidden {
                continue;
            }
            let open = self.expanded.contains(&path);
            let active = self.doc().is_some_and(|d| d.path == path);
            let icon = if is_dir { Icon::folder(&name, top) } else { Icon::file(&name) };
            let bad = self.diagnostics.iter().any(|(p, d)| {
                (p == &path || (is_dir && !open && p.starts_with(&path)))
                    && d.iter().any(|d| d.severity == Severity::Error)
            });
            // An expanded folder shows its changed files itself.
            let change = self.git.marks.of(&path, is_dir && !open);
            let mut text = RichText::new(&name);
            if bad {
                text = text.color(severity_color(Severity::Error, self.settings.dark));
            } else if let Some(letter) = change {
                text = text.color(git_ui::change_color(ui, letter, active));
            } else if name == "build" || name.starts_with('.') {
                text = text.weak();
            } else if !is_dir && ui.visuals().dark_mode {
                // An ordinary file. White would be invisible in the light theme.
                text = text.color(Color32::WHITE);
            }
            let r = ui
                .horizontal(|ui| {
                    ui.add_space(depth as f32 * TREE_INDENT);
                    tree_button(ui, active, is_dir.then_some(open), icon, text, egui::TextWrapMode::Extend)
                })
                .inner;
            let r = match change {
                Some(_) if is_dir => r.on_hover_text(tr!("git.folder_changed")),
                Some(letter) => r.on_hover_text(git_ui::change_hint(letter)),
                None => r,
            };
            if r.clicked() {
                if !is_dir {
                    self.open_file(&path);
                } else if !self.expanded.remove(&path) {
                    self.expanded.insert(path.clone());
                }
            }
            r.context_menu(|ui| {
                if editable {
                    self.new_items_menu(ui, if is_dir { &path } else { dir });
                    ui.separator();
                    let (rename, delete) = if is_dir {
                        (tr!("tree.rename_folder"), tr!("tree.delete_folder"))
                    } else {
                        (tr!("tree.rename_file"), tr!("tree.delete_file"))
                    };
                    for (label, d) in [
                        (rename, Dialog::prompt(dialogs::Prompt::Move(path.clone()), &name)),
                        (delete, Dialog::Delete(path.clone())),
                    ] {
                        if ui.button(label).clicked() {
                            self.dialog = Some(d);
                            ui.close();
                        }
                    }
                    ui.separator();
                    self.history_item(ui, &path, is_dir);
                    self.git_tree_menu(ui, &path);
                }
                copy_path_button(ui, &path);
            });
            if is_dir && open {
                self.tree_dir(ui, &path, depth + 1, editable);
            }
        }
    }

    // ------------------------------------------------------------ editor

    /// The tab bar scrolled with the wheel, by dragging and with the arrows; returns the index of the tab to close.
    fn doc_tabs(&mut self, ui: &mut Ui) -> Option<usize> {
        const STEP: f32 = 200.0;
        let mut close = None;
        // An ordinary mouse wheel scrolls horizontally, without Shift.
        ui.style_mut().always_scroll_the_only_direction = true;
        // The tabs are lower than ordinary buttons, as tall as rows of the lists.
        ui.spacing_mut().button_padding.y = (TAB_HEIGHT - CLOSE_SIZE) / 2.0;
        ui.spacing_mut().interact_size.y = TAB_HEIGHT;
        let id = ui.scope_id().with("tab-scroll");
        // The offset and the width of all tabs from the previous frame.
        let (offset, content) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or_default();
        let overflow = content > ui.available_width() + 0.5;
        let mut delta = 0.0;
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let out = ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            if overflow {
                ui.spacing_mut().item_spacing.x = 2.0;
                let size = vec2(22.0, ui.spacing().interact_size.y);
                let end = offset + ui.available_width() - 2.0 * (size.x + 2.0) >= content - 0.5;
                if ui.add_enabled(!end, Icon::NEXT.only().min_size(size)).on_hover_text(tr!("editor.tabs_right")).clicked() {
                    delta = -STEP;
                }
                if ui.add_enabled(offset > 0.5, Icon::PREVIOUS.only().min_size(size)).on_hover_text(tr!("editor.tabs_left")).clicked() {
                    delta = STEP;
                }
            }
            // The open tab is to be visible after a change of the file and of the bar width, but it does not block scrolling.
            let shown = (self.doc().map(|d| d.path.clone()), ui.available_width());
            let reveal = ui.data_mut(|d| {
                let last = d.get_temp_mut_or_default::<(Option<PathBuf>, f32)>(id);
                let changed = *last != shown;
                *last = shown;
                changed
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let area = ScrollArea::horizontal()
                    .id_salt("tabs")
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                    .scroll_source(ScrollSource::ALL);
                area.show(ui, |ui| {
                    if delta != 0.0 {
                        ui.scroll_with_delta(vec2(delta, 0.0));
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                    for i in 0..self.docs.len() {
                        let d = &self.docs[i];
                        let mut t = RichText::new(d.name());
                        if d.diagnostics.iter().any(|d| d.severity == Severity::Error) {
                            t = t.color(severity_color(Severity::Error, self.settings.dark));
                        } else if let Some(letter) = self.git.marks.of(&d.path, false) {
                            t = t.color(git_ui::change_color(ui, letter, i == self.active));
                        }
                        let mut content = egui::Atoms::new(Icon::file(&d.name()).atom());
                        if d.readonly {
                            content.push_right(Icon::LOCK.mark_atom(ui.visuals().text_color()));
                        }
                        content.push_right(t);
                        let (r, on_cross) = closable_tab(ui, i == self.active, content, 6.0, egui::Vec2::ZERO, false, d.dirty() && !d.readonly);
                        let r = if on_cross {
                            r.on_hover_text(tr!("editor.close_tab"))
                        } else {
                            r.on_hover_text(d.path.display().to_string())
                        };
                        let closing = closes_tab(&r, on_cross);
                        if i == self.active && reveal {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() && !closing {
                            self.active = i;
                            self.completion = None;
                        }
                        if closing {
                            close = Some(i);
                        }
                    }
                    });
                })
            })
            .inner
        });
        let out = out.inner;
        let now = (out.state.clamped_offset().x, out.content_size.x);
        if now != (offset, content) {
            ui.data_mut(|d| d.insert_temp(id, now));
            ui.ctx().request_repaint();
        }
        close
    }

    fn editor_area(&mut self, ui: &mut Ui) {
        if self.docs.is_empty() {
            ui.centered_and_justified(|ui| ui.weak(tr!("editor.pick_file")));
            return;
        }
        let close = Frame::new()
            .inner_margin(Margin { left: 6, right: 6, top: 4, bottom: 0 })
            .show(ui, |ui| self.doc_tabs(ui))
            .inner;
        if let Some(i) = close {
            self.close_doc(i);
            if self.docs.is_empty() {
                return;
            }
        }
        self.active = self.active.min(self.docs.len() - 1);
        let i = self.active;
        if let Some(c) = self.docs[i].conflict {
            Frame::new().inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (msg, other) = match c {
                        Conflict::Changed => (tr!("editor.changed_on_disk"), tr!("editor.load_from_disk")),
                        Conflict::Deleted => (tr!("editor.deleted_on_disk"), tr!("editor.close_tab")),
                    };
                    ui.colored_label(ui.visuals().warn_fg_color, msg);
                    if ui.button(tr!("editor.keep_mine")).clicked() {
                        self.resolve_conflict(i, true);
                    }
                    if ui.button(other).clicked() {
                        self.resolve_conflict(i, false);
                    }
                });
            });
        }
        if self.docs.get(i).is_none() {
            return;
        }
        if self.find.open {
            self.find_bar(ui);
        }
        self.update_find();
        self.mark_doc(self.active);
        let opts = editor::Options {
            font_size: self.settings.font_size,
            dark: self.settings.dark,
            matches: &self.find.matches,
            colors: &self.settings.colors,
            style: &self.settings.style,
            shortcuts: &self.settings.shortcuts,
        };
        let i = self.active;
        self.docs[i].family = self.family();
        let actions = editor::show(ui, &mut self.docs[i], &mut self.completion, &mut self.parameters, &opts);
        self.take_marks(i);
        for a in actions {
            self.action(a);
        }
        self.update_parameters();
        self.update_occurrences();
        if let Some(h) = &self.hover
            && let Some(text) = &h.text
        {
            egui::Popup::new(egui::Id::unique("tooltip"), ui.ctx().clone(), h.pos + vec2(0.0, 6.0), ui.layer_id())
                .kind(egui::PopupKind::Tooltip)
                .gap(8.0)
                .show(|ui| {
                    ui.set_max_width(640.0);
                    let short: String = text.chars().take(1500).collect();
                    ui.add(egui::Label::new(RichText::new(short).monospace().size(13.0)).wrap());
                });
        }
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let r = text_field(ui, TextEdit::singleline(&mut self.find.query).hint_text(tr!("find.find")).desired_width(200.0));
                if std::mem::take(&mut self.find.focus) {
                    r.request_focus();
                }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.find_next(ui.input(|i| i.modifiers.shift));
                }
                if ui.add(Icon::UP.only()).on_hover_text(tr!("find.previous")).clicked() {
                    self.find_next(true);
                }
                if ui.add(Icon::DOWN.only()).on_hover_text(tr!("find.next")).clicked() {
                    self.find_next(false);
                }
                ui.checkbox(&mut self.find.case, tr!("find.case"));
                ui.label(tr!("find.results", count = self.find.matches.len()));
                text_field(ui, TextEdit::singleline(&mut self.find.replace).hint_text(tr!("find.replace_with")).desired_width(160.0));
                let can = !self.find.matches.is_empty() && self.doc().is_some_and(|d| !d.readonly);
                if ui.add_enabled(can, Button::new(tr!("find.replace_all"))).clicked() {
                    self.replace_all();
                }
                if ui.add(Icon::CLOSE.only()).on_hover_text(tr!("find.close")).clicked() {
                    self.find.open = false;
                }
            });
        });
    }

    // ------------------------------------------------------------ bottom panels

    fn bottom(&mut self, ui: &mut Ui) {
        // Without this the panel would shrink to the height of its content.
        ui.set_min_height(ui.available_height());
        ui.add_space(2.0);
        let stage = self.bottom_tabs(ui);
        task_stage(ui, stage);
        ui.add_space(2.0);
        match self.tab {
            Tab::Build | Tab::Cmake => self.task_terminal(ui),
            Tab::Shell => {
                if self.shell.is_none() && !self.env_loading {
                    self.open_shell();
                }
                let focus = std::mem::take(&mut self.focus_terminal);
                let mut restart = false;
                if let Some(t) = &mut self.shell {
                    if !t.running() {
                        restart = ui.button(tr!("panel.restart_terminal")).clicked();
                    }
                    let r = t.show(ui, &Look::terminal(&self.settings));
                    note_terminal(ui, &r, focus);
                }
                if restart {
                    self.shell = None;
                }
            }
            Tab::Problems => self.problems(ui),
            Tab::Symbols => self.symbols(ui),
            Tab::Search => self.search_panel(ui),
            Tab::Git => self.git_panel(ui),
            Tab::Debug => self.debug_panel(ui),
            Tab::Ai => self.ai_panel(ui),
        }
    }

    /// The tab row; the arrow at the right edge hides the panel.
    fn bottom_tabs(&mut self, ui: &mut Ui) -> Option<(String, f32)> {
        let errors = self.diagnostics.values().flatten().filter(|d| d.severity == Severity::Error).count()
            + self.build_problems.iter().filter(|p| p.severity == Severity::Error).count();
        let mut stage = None;
        let mut hide = false;
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            let arrow = Icon::DOWN.only().min_size(arrow_size(ui));
            hide = ui.add(arrow).on_hover_text(tr!("panel.collapse_hint")).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let problems = if errors > 0 { tr!("panel.problems_count", count = errors) } else { tr!("panel.problems").into() };
                // Tighter, so that the console buttons fit in the smallest window too.
                let old = ui.spacing().clone();
                let s = ui.spacing_mut();
                (s.item_spacing.x, s.button_padding.x, s.icon_spacing) = (2.0, 6.0, 2.0);
                let mut tabs = vec![
                    (Tab::Build, tr!("panel.console").to_owned()),
                    (Tab::Cmake, "CMake".into()),
                    (Tab::Shell, tr!("task.terminal").into()),
                    (Tab::Problems, problems),
                    (Tab::Symbols, tr!("panel.symbols").into()),
                    (Tab::Search, tr!("panel.search").into()),
                    (Tab::Git, "Git".into()),
                    (Tab::Debug, "Debug".into()),
                    (Tab::Ai, "AI".into()),
                ];
                tabs.retain(|(t, _)| self.tab_open(*t));
                // The tabs are equally wide. When there is too little room next to the console buttons, only the selected one has room for ✖.
                let font = egui::TextStyle::Button.resolve(ui.style());
                let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE).size().x;
                let s = ui.spacing();
                let (gap, edges) = (s.item_spacing.x, 2.0 * s.button_padding.x);
                let cross = CLOSE_SIZE + 2.0 * s.icon_spacing;
                // The room for the buttons of any tab, so that the widths do not depend on the selected one. Two of them also have an icon.
                let button = |w: f32| w + 2.0 * old.button_padding.x + old.item_spacing.x;
                let first = (width(tr!("monitor.save")).max(width(tr!("toolbar.stop"))).max(width(tr!("monitor.resume"))) + 15.0).max(width(tr!("console.abort")));
                let buttons = button(first) + button(width(tr!("console.clear")));
                let labels: Vec<_> = tabs.iter().map(|(_, label)| width(label)).collect();
                let widest = labels.iter().copied().fold(0.0, f32::max);
                let room = ui.available_width() - buttons - gap * tabs.len() as f32;
                // On the left there is as much room as ✖ takes on the right, so that the text is in the middle of the tab.
                let tight = (widest + edges + 2.0 * cross) * tabs.len() as f32 > room;
                let sides = if labels.iter().map(|w| w + edges).sum::<f32>() + 2.0 * cross > room { cross } else { 2.0 * cross };
                let needed = tabs.iter().zip(&labels).map(|((t, _), w)| w + edges + if !tight || self.tab == *t && *t != Tab::Build { sides } else { 0.0 });
                let tab_width = even_width(needed.collect(), room).min(widest + edges + 2.0 * cross).ceil();
                let size = vec2(tab_width, CLOSE_SIZE + 2.0 * ui.spacing().button_padding.y);
                for ((t, label), text) in tabs.into_iter().zip(labels) {
                    let active = self.tab == t;
                    // The console has no ✖.
                    let r = if t == Tab::Build {
                        ui.add(Button::selectable(active, label).min_size(size))
                    } else {
                        let (r, on_cross) = if tight && !active {
                            (ui.add(Button::selectable(false, label).min_size(size)), false)
                        } else {
                            // In a very narrow window there may be too little room on the left.
                            let left = (tab_width.max(text + edges + sides) - edges - text - cross - 2.0 * ui.spacing().icon_spacing).clamp(0.0, CLOSE_SIZE);
                            let left = Atom { size: Some(vec2(left, 1.0)), ..Atom::default() };
                            closable_tab(ui, active, (left, Atom::grow(), label, Atom::grow()), 0.0, size, active, false)
                        };
                        let r = if on_cross { r.on_hover_text(tr!("editor.close_tab")) } else { r };
                        if closes_tab(&r, on_cross) {
                            self.close_tab(t);
                            continue;
                        }
                        r
                    };
                    if r.clicked() {
                        self.tab = t;
                        self.focus_terminal = matches!(t, Tab::Shell | Tab::Build | Tab::Cmake | Tab::Ai);
                    }
                }
                *ui.spacing_mut() = old;
                if matches!(self.tab, Tab::Build | Tab::Cmake) {
                    stage = self.task_header(ui);
                }
                if self.tab == Tab::Shell && let Some(t) = &mut self.shell {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if clear_button(ui, t) {
                            t.clear(t.running());
                            self.focus_terminal = true;
                        }
                    });
                }
                if matches!(self.tab, Tab::Problems | Tab::Symbols | Tab::Search | Tab::Git | Tab::Debug) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.clear_list(ui));
                }
            });
        });
        if hide {
            self.show_bottom = false;
        }
        stage
    }

    /// The button clearing the list of problems, symbols or search results, or the output of Git and of the debugged program.
    fn clear_list(&mut self, ui: &mut Ui) {
        let (full, hint) = match self.tab {
            Tab::Problems => (!self.build_problems.is_empty() || self.diagnostics.values().any(|d| !d.is_empty()), tr!("problems.clear_hint")),
            Tab::Search => (self.search.shown, tr!("find.clear_hint")),
            Tab::Git => (self.git.can_clear(), tr!("console.clear_hint")),
            Tab::Debug => (self.debug.as_ref().is_some_and(|s| !s.lines.is_empty()), tr!("debug.clear_hint")),
            _ => (self.lookup.is_some(), tr!("symbols.clear_hint")),
        };
        let clear = ui.add_enabled(full, Button::new(tr!("console.clear"))).on_hover_text(hint).clicked();
        if self.tab == Tab::Problems
            && ui.add_enabled(full, Icon::DOWNLOAD.button(tr!("monitor.save"))).on_hover_text(tr!("problems.save_hint")).clicked()
        {
            self.pick(Pick::Problems, &self.dir());
        }
        if !clear {
            return;
        }
        match self.tab {
            Tab::Problems => {
                // The underlines in the editor stay, because the errors in the code have not disappeared.
                self.build_problems.clear();
                self.diagnostics.clear();
            }
            Tab::Search => self.clear_search(),
            Tab::Git => self.git.clear(),
            Tab::Debug => {
                if let Some(s) = &mut self.debug {
                    s.clear_lines();
                }
            }
            _ => self.lookup = None,
        }
    }

    /// The task console bar at the bottom of the window: collapsing, progress, interrupting. It also works when collapsed.
    fn task_bar(&mut self, ui: &mut Ui) {
        let stage = ui.horizontal(|ui| {
            let (text, tip) = if *self.console_shown() { (Icon::DOWN.button(tr!("console.collapse")), tr!("console.collapse_hint")) } else { (Icon::UP.button(tr!("console.expand")), tr!("console.expand_hint")) };
            if ui.add(text).on_hover_text(tip).clicked() {
                self.toggle_console();
                self.tab = Tab::Build;
            }
            self.task_header(ui)
        });
        task_stage(ui, stage.inner);
    }

    /// Returns the stage description and the left edge of the progress bar for [`task_stage`].
    fn task_header(&mut self, ui: &mut Ui) -> Option<(String, f32)> {
        let shown = *self.console_shown();
        let on_start = self.project.is_none();
        let (cmake, dark) = (self.tab == Tab::Cmake, self.settings.dark);
        let t = self.shown_task(cmake)?;
        // In an open project the name and state of the task are on the status bar.
        if on_start {
            task_state(ui, t, dark);
        }
        let exit = t.term.exit_code();
        // While the project is still being built before the monitor, the button interrupts the build.
        let monitor = t.kind == TaskKind::Monitor && t.term.monitor_started();
        let progress = (t.kind == TaskKind::Eim).then(|| t.term.eim_progress());
        let offline = t.offline;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if shown && let Some(t) = self.shown_task(cmake) && clear_button(ui, &t.term) {
                t.term.clear(false);
            }
            if exit.is_none() {
                let stop = if monitor {
                    ui.add(Icon::STOP.button(tr!("toolbar.stop"))).on_hover_text(tr!("monitor.stop_hint"))
                } else {
                    ui.button(tr!("console.abort"))
                };
                if stop.clicked() {
                    self.stop_task();
                }
            } else if on_start && ui.add(Icon::CLOSE.only()).on_hover_text(tr!("console.close")).clicked() {
                self.task = None;
            } else if monitor {
                // Another task or the debugger may be using the port.
                let free = !self.task_running() && self.debug.is_none();
                let resume = ui.add_enabled(free, Icon::PLAY.button(tr!("monitor.resume"))).on_hover_text(tr!("monitor.resume_hint"));
                if resume.clicked() {
                    self.resume_monitor();
                }
            }
            if exit.is_some_and(|c| c != 0) && progress.is_some() && ui.button(tr!("console.retry")).on_hover_text(tr!("console.retry_hint")).clicked() {
                self.retry_task();
            }
            progress.map(|p| {
                let percent = ((p.fraction * 100.0) as u32).min(99);
                let (fraction, text) = match exit {
                    Some(0) => (1.0, "100%".to_owned()),
                    Some(_) if offline => {
                        (p.fraction, tr!("console.offline").to_owned())
                    }
                    Some(_) => (p.fraction, tr!("console.stopped", stage = p.stage(), percent)),
                    // We show one hundred percent only after a successful end.
                    _ => (p.fraction, format!("{percent}% · {}", p.stage())),
                };
                let bar = ui.add(egui::ProgressBar::new(fraction).desired_width(ui.available_width()));
                (text, bar.rect.left())
            })
        })
        .inner
    }

    fn task_terminal(&mut self, ui: &mut Ui) {
        let cmake = self.tab == Tab::Cmake;
        // The same terminal in two places would change its size in every frame.
        if !cmake && self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Menuconfig) {
            ui.weak(if self.menuconfig_open { tr!("menuconfig.in_window") } else { tr!("console.empty") });
            return;
        }
        if self.shown_task(cmake).is_some_and(|t| t.kind == TaskKind::Monitor) {
            self.monitor_bar(ui);
        }
        let focus = std::mem::take(&mut self.focus_terminal);
        let look = Look::console(&self.settings);
        let options = self.monitor.clone();
        match self.shown_task(cmake) {
            Some(t) => {
                t.term.set_log_options(&options);
                let r = t.term.show(ui, &look);
                note_terminal(ui, &r, focus);
            }
            None => {
                ui.weak(if cmake { tr!("console.cmake_empty") } else { tr!("console.empty") });
            }
        }
    }

    /// The time, the filter and log recording above the serial monitor.
    fn monitor_bar(&mut self, ui: &mut Ui) {
        let (saving, any) = self.monitor_log().map_or((None, false), |l| (l.saving().map(Path::to_owned), l.has_lines()));
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        // The button comes first, because in a narrow panel the tag field gets shorter.
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            // After a click the keys go to the board again.
            let mut back = false;
            match saving {
                Some(path) => {
                    let hint = tr!("monitor.stop_saving_hint", path = path.display());
                    if ui.add(Icon::STOP.button(tr!("monitor.stop_saving"))).on_hover_text(hint).clicked() {
                        if let Some(mut l) = self.monitor_log() {
                            l.stop_saving();
                        }
                        back = true;
                    }
                }
                None => {
                    let running = self.task_running();
                    if ui.add_enabled(any || running, Icon::DOWNLOAD.button(tr!("monitor.save"))).on_hover_text(tr!("monitor.save_hint")).clicked() {
                        self.pick(Pick::Log, &self.dir());
                    }
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if ui.checkbox(&mut self.monitor.time, tr!("monitor.time")).on_hover_text(tr!("monitor.time_hint")).changed() {
                    self.settings.monitor_time = self.monitor.time;
                    self.save_settings();
                    back = true;
                }
                ui.separator();
                ui.label(tr!("monitor.levels"));
                let names = [tr!("monitor.errors"), tr!("monitor.warnings"), tr!("monitor.info"), tr!("monitor.debug"), tr!("monitor.verbose")];
                ui.scope(|ui| {
                    // Equal squares: with the usual margins the width would depend on the letter.
                    ui.spacing_mut().button_padding = vec2(2.0, 2.0);
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.spacing_mut().interact_size.y = 22.0;
                    let blue = ui.visuals().selection.bg_fill;
                    // The order on the screen: I, W, E, D, V.
                    for i in [2, 1, 0, 3, 4] {
                        let (on, name) = (&mut self.monitor.levels[i], names[i]);
                        let mut letter = RichText::new(crate::monitor::LEVELS[i].to_string());
                        if let Some((back, color)) = level_colors(i, self.settings.dark).filter(|_| *on) {
                            ui.visuals_mut().selection.bg_fill = back;
                            letter = letter.color(color);
                        } else {
                            ui.visuals_mut().selection.bg_fill = blue;
                        }
                        let b = Button::selectable(*on, letter);
                        if ui.add_sized(vec2(22.0, 22.0), b).on_hover_text(tr!("monitor.level_hint", name)).clicked() {
                            *on = !*on;
                            back = true;
                        }
                    }
                });
                ui.separator();
                let l = ui.label(tr!("monitor.tag"));
                let field = TextEdit::singleline(&mut self.monitor.tags).hint_text(tr!("monitor.tag_example")).desired_width(ui.available_width().min(170.0));
                let r = text_field(ui, field).labelled_by(l.id).on_hover_text(tr!("monitor.tag_hint"));
                back |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            self.focus_terminal |= back;
        });
    }

    fn problems(&mut self, ui: &mut Ui) {
        let dark = self.settings.dark;
        let list = self.problem_list();
        if list.is_empty() {
            ui.weak(tr!("problems.none"));
        }
        let mut go = None;
        row_list(ui, |ui| {
            for ListedProblem { severity, path, line, col, message: msg } in &list {
                let source = if col.is_some() { tr!("problems.compiler") } else { tr!("problems.analysis") };
                let icon = match severity {
                    Severity::Error => Icon::CLOSE,
                    Severity::Warning => Icon::WARNING,
                    Severity::Info => Icon::INFO,
                };
                let first = msg.lines().next().unwrap_or("");
                let r = row_button(ui, |ui| {
                    ui.add(icon.mark(13.0, severity_color(*severity, dark)));
                    ui.add_space(8.0);
                    ui.label(format!("{first}   {}  ({source})", file_line(path, *line)));
                });
                let full = path.display();
                // Further lines of the message are visible only in the tooltip.
                let hint = if msg.trim_end() == first { full.to_string() } else { format!("{full}\n\n{msg}") };
                if r.on_hover_text(hint).clicked() {
                    go = Some((path.to_path_buf(), *line, *col, (*msg).to_owned()));
                }
            }
        });
        match go {
            // clangd diagnostics have an exact position in the open document.
            Some((p, l, None, msg)) => self.goto_problem(&p, l, &msg),
            Some((p, l, Some(c), _)) => self.goto(&p, l, c),
            None => {}
        }
    }

    fn symbols(&mut self, ui: &mut Ui) {
        let Some(l) = &self.lookup else {
            ui.weak(tr!("symbols.hint"));
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&l.name).monospace().strong());
            if l.textual {
                ui.weak(tr!("symbols.textual"));
            }
            if !l.done {
                ui.spinner();
            }
        });
        let (mut go, mut toggle) = (None, None);
        row_list(ui, |ui| {
            let titles = [tr!("symbols.definitions"), tr!("symbols.declarations"), tr!("symbols.references")];
            let lists = l.lists();
            // A common width of file names, so that the code in all lists starts in the same place.
            let shown = lists.iter().zip(l.closed).filter(|(_, closed)| !closed).filter_map(|(list, _)| *list);
            let width = names_width(ui, shown.flatten());
            for (i, (title, list)) in titles.into_iter().zip(lists).enumerate() {
                let Some(list) = list else { continue };
                let closed = l.closed[i];
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.add_space(LIST_LEFT);
                    let (arrow, hint) = if closed { (Icon::UP, tr!("symbols.expand_hint")) } else { (Icon::DOWN, tr!("symbols.collapse_hint")) };
                    let arrow = arrow.only().min_size(arrow_size(ui));
                    if ui.add_enabled(!list.is_empty(), arrow).on_hover_text(hint).clicked() {
                        toggle = Some(i);
                    }
                    ui.label(RichText::new(format!("{title} ({})", list.len())).strong());
                });
                ui.add_space(3.0);
                if !closed {
                    symbol_list(ui, list, width, &mut go);
                }
            }
        });
        if let (Some(i), Some(l)) = (toggle, &mut self.lookup) {
            l.closed[i] = !l.closed[i];
        }
        if let Some(l) = go {
            self.goto(&l.path, l.line, l.col);
        }
    }

    fn search_panel(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let hint = if self.search.in_file { tr!("menu.find_in_file") } else { tr!("menu.find_in_project") };
            let r = text_field(ui, TextEdit::singleline(&mut self.search.query).hint_text(hint).desired_width(260.0));
            if std::mem::take(&mut self.search.focus) {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.button(tr!("panel.search")).clicked() || enter {
                self.run_search();
            }
            if ui.checkbox(&mut self.search.case, tr!("find.case")).changed() {
                self.settings.search_case = self.search.case;
                self.save_settings();
            }
            if ui.checkbox(&mut self.search.word, tr!("find.whole_words")).changed() {
                self.settings.search_word = self.search.word;
                self.save_settings();
            }
            ui.checkbox(&mut self.search.in_file, tr!("find.only_open_file"));
            if self.search.running {
                ui.spinner();
            } else if self.search.shown {
                ui.label(tr!("find.results", count = self.search.results.len()));
            }
        });
        let mut go = None;
        row_list(ui, |ui| {
            let width = names_width(ui, self.search.results.iter());
            symbol_list(ui, &self.search.results, width, &mut go);
        });
        if let Some(l) = go {
            self.goto_found(&l);
        }
    }

    fn show_toasts(&mut self, ui: &Ui) {
        if self.toasts.is_empty() {
            return;
        }
        let mut close = None;
        egui::Area::new(egui::Id::unique("notifications"))
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-14.0, -36.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                for (i, t) in self.toasts.iter().enumerate() {
                    let color = if t.error { ui.visuals().error_fg_color } else { ui.visuals().widgets.noninteractive.bg_stroke.color };
                    Frame::popup(ui.style()).stroke((1.0, color)).show(ui, |ui| {
                        ui.set_max_width(440.0);
                        ui.horizontal(|ui| {
                            let w = ui.available_width() - 34.0;
                            ui.scope(|ui| {
                                ui.set_max_width(w);
                                ui.add(egui::Label::new(&t.text).wrap());
                            });
                            if ui.add(Icon::CLOSE.only().small()).clicked() {
                                close = Some(i);
                            }
                        });
                    });
                }
            });
        if let Some(i) = close {
            self.toasts.remove(i);
        }
    }

    pub fn new_project_dialog(&mut self) {
        self.new_project(Family::Esp32);
    }

    pub fn new_project(&mut self, family: Family) {
        self.dialog = Some(Dialog::NewProject(Box::new(dialogs::NewProject::new(self, family))));
    }

    pub fn settings_dialog(&mut self) {
        // A translation may have been added while the program was running.
        let (languages, errors) = crate::lang::available(&self.settings.dir);
        self.languages = languages;
        for e in errors {
            self.toast(e, true);
        }
        self.dialog = Some(Dialog::Settings(Box::new(dialogs::SettingsWindow::new(self))));
    }

    pub fn import_dialog(&mut self) {
        self.dialog = Some(Dialog::Import(Box::new(dialogs::Import::new(self))));
    }

    pub fn fetch_releases(&mut self) {
        self.releases = None;
        self.job(|| crate::app::Msg::Releases(idf::fetch_releases()));
    }

    /// Downloads the list of ESP-IDF versions if it is not there yet.
    pub fn need_releases(&mut self) {
        if !matches!(self.releases, Some(Ok(_))) {
            self.fetch_releases();
        }
    }

    pub fn idf_dialog(&mut self) {
        self.sdk_dialog(Family::Esp32);
    }

    /// The window with the SDK versions of the given family.
    pub fn sdk_dialog(&mut self, family: Family) {
        if family == Family::Esp32 {
            self.need_releases();
        }
        self.dialog = Some(Dialog::Idf(dialogs::IdfManager::new(family)));
    }
}

/// The list of chip families in the menus of the start screen.
fn family_buttons(ui: &mut Ui) -> Option<Family> {
    let chip = || Icon::CHIP.mark(16.0, Color32::WHITE).atom_size(vec2(16.0, 16.0));
    let item = |f: &Family| {
        let b = Button::new((chip(), RichText::new(f.name()).size(16.0))).image_tint_follows_text_color(true);
        b.gap(8.0).min_size(vec2(160.0, 32.0))
    };
    Family::ALL.into_iter().filter(|f| ui.add(item(f)).clicked()).last()
}

/// The stage description is in a separate row, so as not to cover the progress bar.
fn task_stage(ui: &mut Ui, stage: Option<(String, f32)>) {
    if let Some((text, left)) = stage {
        ui.horizontal(|ui| {
            // A long message starts further to the left, so that it fits in the window.
            let font = egui::TextStyle::Body.resolve(ui.style());
            let width = ui.painter().layout_no_wrap(text.clone(), font, Color32::WHITE).size().x;
            let left = left.min(ui.max_rect().right() - width - 2.0);
            ui.add_space((left - ui.cursor().left()).max(0.0));
            ui.label(text);
        });
    }
}

/// A panel with a size chosen by the user; returns that size, or a new one after the edge is dragged. egui itself would remember the size
/// limited in a small window, e.g. before it is enlarged after the start.
fn sized_panel(
    ui: &mut Ui,
    name: &'static str,
    vertical: bool,
    size: f32,
    panel: impl FnOnce(&'static str) -> Panel,
    content: impl FnOnce(&mut Ui),
) -> f32 {
    use egui::containers::panel::PanelState;
    let id = ui.scope_id().with(name);
    // This is the identifier of the edge handle in egui; the panel size test takes care of this.
    let (dragged, stopped) = ui.read_response(id.with("__resize")).map_or((false, false), |r| (r.dragged(), r.drag_stopped()));
    if !dragged && !stopped {
        let outer_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(size, size));
        ui.data_mut(|d| d.insert_persisted(id, PanelState { outer_rect }));
    }
    panel(name).show(ui, content);
    match PanelState::load(ui.ctx(), id).filter(|_| stopped) {
        Some(s) if vertical => s.size().y,
        Some(s) => s.size().x,
        None => size,
    }
}

/// A menu item with its shortcut; a click closes the menu.
fn item(ui: &mut Ui, on: bool, text: &str, key: &str) -> bool {
    let hit = ui.add_enabled(on, Button::new(text).shortcut_text(key)).clicked();
    if hit {
        ui.close();
    }
    hit
}

/// A large button of the start screen; `menu` adds a drop-down list arrow.
fn start_button(icon: Icon, text: &str, menu: bool, color: Color32) -> Button<'static> {
    let mut atoms = egui::Atoms::new(icon.mark(16.0, color).atom_size(vec2(16.0, 16.0)));
    atoms.push_right(RichText::new(text).size(16.0).color(color));
    if menu {
        atoms.push_right(Icon::DOWN.mark_atom(color));
    }
    Button::new(atoms).gap(6.0)
}

/// The arrows hiding and showing the bottom panel have the same size and distance from the right edge.
fn arrow_size(ui: &Ui) -> egui::Vec2 {
    vec2(28.0, ui.spacing().interact_size.y)
}

/// The task name and its state: the duration or the result.
fn task_state(ui: &mut Ui, t: &Task, dark: bool) {
    // When there is not enough space, the name is shortened, not the state.
    let width = (ui.available_width() - 110.0).max(0.0);
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Label::new(&t.term.title).truncate());
    });
    match t.term.exit_code() {
        None => {
            let s = t.term.started.elapsed().as_secs();
            ui.label(if s < 60 { tr!("console.seconds", seconds = s) } else { tr!("console.minutes", minutes = s / 60, seconds = s % 60) });
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
        Some(0) => {
            let green = if dark { Color32::from_rgb(0xA8, 0xD6, 0x7E) } else { Color32::from_rgb(0x11, 0x63, 0x29) };
            Icon::CHECK.label(ui, green, tr!("console.ok"));
        }
        Some(c) => {
            Icon::CLOSE.label(ui, ui.visuals().error_fg_color, tr!("console.code", code = c));
        }
    }
}

fn clear_button(ui: &mut Ui, t: &crate::terminal::Terminal) -> bool {
    ui.add_enabled(t.can_clear(), Button::new(tr!("console.clear"))).on_hover_text(tr!("console.clear_hint")).clicked()
}

/// Remembers the identifier of the console, so that the keyboard shortcuts of the IDE do not interfere with it.
pub fn note_terminal(ui: &Ui, r: &egui::Response, focus: bool) {
    if focus {
        r.request_focus();
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("console-focus"), r.id));
    }
}

/// A row of the file tree: the expanding arrow (`open`), an icon and a name. A file has no arrow and no empty place for it.
fn tree_button(ui: &mut Ui, active: bool, open: Option<bool>, icon: Icon, name: RichText, wrap: egui::TextWrapMode) -> egui::Response {
    const ARROW: egui::Vec2 = vec2(10.0, 10.0);
    // Both callers give a separate `Ui` for the row, so the other buttons keep their padding.
    ui.spacing_mut().button_padding.x = 3.0;
    let mut atoms = egui::Atoms::new((icon.atom(), name.clone().atom_shrink(true)));
    let state = if let Some(open) = open {
        let arrow = if open { Icon::DOWN } else { Icon::RIGHT };
        atoms.push_left(arrow.mark(ARROW.x, ui.visuals().text_color()).atom_size(ARROW));
        if open { "⏷" } else { "⏵" }
    } else {
        "   "
    };
    // A screen reader tells by the name whether the folder is expanded.
    let label = format!("{state} {}", name.text());
    let r = ui.add(Button::selectable(active, atoms).wrap_mode(wrap));
    r.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, ui.is_enabled(), active, &label));
    r
}

/// A tab with ✖ visible under the pointer, and with `pinned` always. `gap` is additional spacing before ✖. An unsaved file has a dot in
/// place of ✖, so the tab does not change its width. Also returns whether the pointer is over ✖.
fn closable_tab<'a>(ui: &mut Ui, active: bool, content: impl egui::IntoAtoms<'a>, gap: f32, min: egui::Vec2, pinned: bool, unsaved: bool) -> (egui::Response, bool) {
    // The place for ✖ is always taken, so that the tabs do not change their width under the pointer.
    let slot = egui::IdSalt::new("close");
    let mut atoms = content.into_atoms();
    atoms.push_right(Atom::custom(slot, vec2(CLOSE_SIZE + gap, CLOSE_SIZE)));
    let tab = Button::selectable(active, atoms).min_size(min).atom_ui(ui);
    let cross = tab.rect(slot);
    let r = tab.response;
    // ✖ is a part of the tab, so under the pointer it is highlighted together with it.
    let shown = pinned || r.contains_pointer();
    if unsaved && !shown && let Some(slot) = cross {
        let color = ui.style().interact_selectable(&r, active).text_color();
        ui.painter().circle_filled(egui::pos2(slot.right() - CLOSE_SIZE / 2.0, slot.center().y), 2.5, color);
    }
    let on_cross = cross.filter(|_| shown).is_some_and(|slot| close_cross(ui, slot, &r));
    (r, on_cross)
}

/// The common width of tabs filling `room`. Tabs that need more (`needed`) get what they need, and the others share the rest.
fn even_width(mut needed: Vec<f32>, mut room: f32) -> f32 {
    needed.sort_unstable_by(f32::total_cmp);
    while let Some(widest) = needed.pop() {
        let share = room / (needed.len() + 1) as f32;
        if widest <= share {
            return share;
        }
        room -= widest;
    }
    0.0
}

/// A tab is closed by ✖ or by the middle mouse button.
fn closes_tab(r: &egui::Response, on_cross: bool) -> bool {
    r.middle_clicked() || (on_cross && r.clicked_by(egui::PointerButton::Primary))
}

/// Draws a square ✖ at the right edge of `slot`; returns whether it is under the pointer. It does not accept clicks itself, because it
/// would take the highlight away from the tab.
fn close_cross(ui: &Ui, slot: egui::Rect, tab: &egui::Response) -> bool {
    let size = egui::Vec2::splat(CLOSE_SIZE);
    let rect = egui::Rect::from_center_size(egui::pos2(slot.right() - CLOSE_SIZE / 2.0, slot.center().y), size);
    let r = ui.interact(rect, tab.id.with("close"), egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, "✖"));
    let on = r.contains_pointer();
    let v = ui.visuals();
    if on {
        // A translucent background is visible both on an ordinary and on the active tab.
        ui.painter().rect_filled(rect, 4.0, v.strong_text_color().gamma_multiply(0.2));
    }
    let (c, d) = (rect.center(), 4.0);
    let stroke = egui::Stroke::new(1.5, if on { v.strong_text_color() } else { v.text_color() });
    ui.painter().line_segment([c - vec2(d, d), c + vec2(d, d)], stroke);
    ui.painter().line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
    on
}

/// A button with an eye, crossed out when hidden files are not visible.
fn eye_button(ui: &mut Ui, on: bool, hint: &str) -> egui::Response {
    let r = ui.add(Button::new("").small().min_size(vec2(28.0, 0.0)));
    r.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, on, hint));
    let color = ui.style().interact(&r).fg_stroke.color;
    let stroke = egui::Stroke::new(1.3, color);
    let c = r.rect.center();
    for dy in [-8.0, 8.0] {
        let points = [c - vec2(7.0, 0.0), c + vec2(0.0, dy), c + vec2(7.0, 0.0)];
        ui.painter().add(egui::epaint::QuadraticBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
    }
    ui.painter().circle_filled(c, 1.9, color);
    if !on {
        ui.painter().line_segment([c + vec2(-5.5, 5.5), c + vec2(5.5, -5.5)], stroke);
    }
    r.on_hover_text(hint)
}

/// A button with three horizontal dots; drawn, so that they do not depend on the font.
fn dots_button(ui: &mut Ui) -> egui::Response {
    let r = ui.add(Button::new("").small().min_size(vec2(28.0, 0.0)));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, "…"));
    let color = ui.style().interact(&r).fg_stroke.color;
    for dx in [-5.0, 0.0, 5.0] {
        ui.painter().circle_filled(r.rect.center() + vec2(dx, 0.0), 1.6, color);
    }
    r
}

fn copy_path_button(ui: &mut Ui, path: &Path) {
    if ui.button(tr!("tree.copy_path")).clicked() {
        ui.copy_text(path.display().to_string());
        ui.close();
    }
}

fn file_line(path: &Path, line: usize) -> String {
    format!("{}:{}", path.file_name().unwrap_or_default().to_string_lossy(), line + 1)
}

/// The distance of the list content from the left edge of the panel, the same as above the list.
const LIST_LEFT: f32 = 8.0;

/// A scrolled list across the whole width of the panel, including its margins, with [`row_button`] rows.
pub fn row_list(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let area = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), ui.available_rect_before_wrap().y_range());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
    ScrollArea::both().auto_shrink(false).show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

/// A list row that is a button as a whole, from edge to edge.
pub fn row_button(ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let back = ui.painter().add(egui::Shape::Noop);
    let row = ui.horizontal(|ui| {
        // Selecting text would take the clicks away from the row.
        ui.style_mut().interaction.selectable_labels = false;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(LIST_LEFT + ui.spacing().button_padding.x);
        add(ui);
        ui.add_space(LIST_LEFT);
    });
    // The visible width, so also after long lines are scrolled sideways.
    let rect = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), row.response.rect.y_range());
    let r = ui.interact(rect, row.response.id.with("row"), egui::Sense::click());
    if r.hovered() || r.has_focus() {
        let fill = ui.style().interact(&r).weak_bg_fill;
        ui.painter().set(back, egui::Shape::rect_filled(rect, 0.0, fill));
    }
    r
}

/// The width of the longest file name with a line number.
fn names_width<'a>(ui: &Ui, list: impl Iterator<Item = &'a Location>) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    list.map(|l| ui.painter().layout_no_wrap(file_line(&l.path, l.line), font.clone(), Color32::WHITE).size().x)
        .fold(0.0, f32::max)
}

/// Two columns: the file name with the text width `width`, with the full path in the tooltip, and the code from that line.
fn symbol_list(ui: &mut Ui, list: &[Location], width: f32, go: &mut Option<Location>) {
    const GAP: f32 = 24.0;
    // With short names the code always starts in the same place, regardless of the width of the tabs.
    const MIN: f32 = 330.0;
    for l in list {
        let r = row_button(ui, |ui| {
            let name = ui.label(file_line(&l.path, l.line)).rect.width();
            ui.add_space((width + GAP).max(MIN) - name);
            ui.label(RichText::new(&l.preview).monospace().size(12.5));
        });
        if r.on_hover_text(l.path.display().to_string()).clicked() {
            *go = Some(l.clone());
        }
    }
}

pub(crate) fn ago(time: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match now.saturating_sub(time) / 60 {
        0 => tr!("time.now").into(),
        m @ 1..60 => tr!("time.minutes", count = m),
        m if m < 24 * 60 => tr!("time.hours", count = m / 60),
        m if m < 48 * 60 => tr!("time.yesterday").into(),
        m => tr!("time.days", count = m / 60 / 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_share_the_room_evenly() {
        assert_eq!(even_width(vec![50.0, 80.0, 60.0], 300.0), 100.0);
        // The widest one does not fit in an equal share, so the others get less.
        assert_eq!(even_width(vec![50.0, 120.0, 60.0], 300.0), 90.0);
        assert_eq!(even_width(vec![], 300.0), 0.0);
    }

    #[test]
    fn window_is_centered_with_its_title_bar() {
        let place = |x: f32, y: f32| place_window(egui::ViewportBuilder::default().with_position([x, y])).position;
        assert_eq!(place(480.0, 130.0), Some(egui::pos2(480.0, 114.0)));
        assert_eq!(place(203.0, -26.0), Some(egui::pos2(203.0, 0.0)));
        assert_eq!(place_window(egui::ViewportBuilder::default()).position, None);
    }
}
