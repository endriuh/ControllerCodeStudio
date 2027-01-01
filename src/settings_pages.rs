//! Editor settings pages: colors, code style, warnings and keyboard shortcuts.

use crate::editor;
use crate::highlight::{BRACES, Colors, Kind, Lang, Paint};
use crate::naming::Case;
use crate::fonts::{self, Font};
use crate::settings::{Settings, TerminalSettings};
use crate::shortcuts::{Chord, Command, Group};
use crate::terminal::Look;
use crate::ui::{ACTION_HEIGHT, row_action, slider};
use egui::{Button, Color32, ComboBox, Event, FontId, Frame, Grid, Key, RichText, Role, ScrollArea, Sense, StrokeKind, Ui, WidgetInfo, vec2};

/// The width of the code preview next to the options.
const PREVIEW: f32 = 300.0;

/// A code preview with the current colors and style.
/// `every`: also show braces of all levels and disabled code.
fn preview(ui: &mut Ui, s: &Settings, dark: bool, every: bool) {
    let font = FontId::monospace(12.0);
    let mut text = s.style.preview();
    let mut inactive = vec![];
    if every {
        const OFF: &str = "int level = 1;\n";
        const START: &str = "int tab[1][1][1][1][1] = {{{{{0}}}}};\n\n#if 0\n";
        // After `#include`, so that they are visible without scrolling.
        let at = text.find("\n\n").map_or(0, |i| i + 2);
        text.insert_str(at, &format!("{START}{OFF}#endif\n\n"));
        inactive.push(at + START.len()..at + START.len() + OFF.len());
    }
    let pairs = crate::code::bracket_pairs(&text, Lang::C);
    let job = editor::code_job(&text, Lang::C, &font, 16.0, &s.colors, dark, &inactive, &pairs);
    Frame::new().fill(editor::background(dark)).stroke(ui.visuals().widgets.noninteractive.bg_stroke).inner_margin(8).show(ui, |ui| {
        ui.set_width(PREVIEW - 18.0);
        ScrollArea::horizontal().id_salt("preview").show(ui, |ui| ui.add(egui::Label::new(job).extend()));
    });
}

/// Options on the left, the preview on the right.
fn with_preview(ui: &mut Ui, s: &mut Settings, dark: bool, every: bool, options: impl FnOnce(&mut Ui, &mut Settings)) {
    let left = (ui.available_width() - PREVIEW - 24.0).max(200.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(left);
            options(ui, s);
        });
        ui.vertical(|ui| preview(ui, s, dark, every));
    });
}

/// The title of a group of options.
pub fn group_title(text: &str) -> RichText {
    RichText::new(text).size(16.0).strong()
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(group_title(text));
}

fn paint_label(paint: Paint) -> &'static str {
    let Paint::Kind(kind) = paint else { return tr!("colors.inactive") };
    match kind {
        Kind::Text => tr!("colors.text"),
        Kind::Ident => tr!("colors.variable"),
        Kind::Keyword => tr!("colors.keyword"),
        Kind::Type => tr!("colors.type"),
        Kind::Function => tr!("colors.function"),
        Kind::Constant => tr!("colors.constant"),
        Kind::Number => tr!("colors.number"),
        Kind::Str => tr!("colors.string"),
        Kind::Comment => tr!("colors.comment"),
        Kind::Preproc => tr!("colors.preprocessor"),
    }
}

/// `dark`: the theme whose colors are being changed.
pub fn colors(ui: &mut Ui, s: &mut Settings, dark: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(tr!("colors.for_theme"));
        for (name, value) in [(tr!("settings.light"), false), (tr!("settings.dark"), true)] {
            if ui.add(Button::new(name).selected(*dark == value).min_size(vec2(80.0, 0.0))).clicked() {
                *dark = value;
            }
        }
    });
    ui.add_space(8.0);
    let dark = *dark;
    with_preview(ui, s, dark, true, |ui, s| {
        // The whole list fits in the window.
        crate::ui::compact_rows(ui);
        // The rows have room for the button, so that they do not move when it appears.
        Grid::new("colors").num_columns(3).spacing([12.0, 1.0]).min_row_height(ACTION_HEIGHT).show(ui, |ui| {
            for paint in Colors::LIST {
                let mut rgb = s.colors.rgb(paint, dark);
                let name = ui.label(paint_label(paint));
                if ui.color_edit_button_srgb(&mut rgb).labelled_by(name.id).changed() {
                    s.colors.set(paint, dark, Some(rgb));
                }
                if !s.colors.is_default(paint, dark) && row_action(ui, tr!("settings.reset")).clicked() {
                    s.colors.set(paint, dark, None);
                }
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.checkbox(&mut s.colors.braces, tr!("colors.braces")).on_hover_text(tr!("colors.braces_hint"));
        ui.add_enabled_ui(s.colors.braces, |ui| {
            ui.horizontal(|ui| {
                for brace in (0..BRACES).map(Paint::Brace) {
                    let mut rgb = s.colors.rgb(brace, dark);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        s.colors.set(brace, dark, Some(rgb));
                    }
                }
                let changed = (0..BRACES).any(|i| !s.colors.is_default(Paint::Brace(i), dark));
                if changed && row_action(ui, tr!("settings.reset")).clicked() {
                    (0..BRACES).for_each(|i| s.colors.set(Paint::Brace(i), dark, None));
                }
            });
        });
    });
}

pub fn style(ui: &mut Ui, s: &mut Settings, project_file: Option<&std::path::Path>) {
    if let Some(p) = project_file {
        ui.colored_label(ui.visuals().warn_fg_color, tr!("style.project_file", file = p.display()));
        ui.add_space(4.0);
    }
    let dark = s.dark;
    with_preview(ui, s, dark, false, |ui, s| {
        let s = &mut s.style;
        heading(ui, tr!("style.braces"));
        Grid::new("braces").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            for (label, below) in [
                (tr!("style.after_function"), &mut s.brace_function),
                (tr!("style.after_class"), &mut s.brace_class),
                (tr!("style.after_control"), &mut s.brace_control),
                (tr!("style.else"), &mut s.else_new_line),
            ] {
                ui.label(label);
                let text = |b| if b { tr!("style.new_line") } else { tr!("style.same_line") };
                ComboBox::from_id_salt(label).selected_text(text(*below)).show_ui(ui, |ui| {
                    for v in [false, true] {
                        ui.selectable_value(below, v, text(v));
                    }
                });
                ui.end_row();
            }
        });
        heading(ui, tr!("style.layout"));
        slider(ui, &mut s.indent, 1..=8, 1.0, tr!("style.indent"), |v| v.to_string());
        ui.checkbox(&mut s.tabs, tr!("style.tabs"));
        let mut limited = s.column_limit != 0;
        if ui.checkbox(&mut limited, tr!("style.limit")).changed() {
            s.column_limit = if limited { 120 } else { 0 };
        }
        if limited {
            ui.scope(|ui| {
                // A long range needs a long slider to choose every value.
                ui.spacing_mut().slider_width = 200.0;
                slider(ui, &mut s.column_limit, 40..=300, 1.0, tr!("style.columns"), |v| v.to_string());
            });
        }
        ui.horizontal(|ui| {
            ui.label(tr!("style.pointer"));
            ui.radio_value(&mut s.pointer_left, false, RichText::new("int *p").monospace());
            ui.radio_value(&mut s.pointer_left, true, RichText::new("int* p").monospace());
        });
        ui.checkbox(&mut s.space_before_paren, tr!("style.space_before_paren"));
        ui.checkbox(&mut s.indent_case, tr!("style.indent_case"));
        ui.checkbox(&mut s.short_functions, tr!("style.short_functions"));
        ui.checkbox(&mut s.sort_includes, tr!("style.sort_includes"));
        ui.checkbox(&mut s.format_on_save, tr!("style.format_on_save")).on_hover_text(tr!("style.format_on_save_hint"));
        heading(ui, tr!("style.classes"));
        ui.checkbox(&mut s.constructor, tr!("style.constructor"));
        ui.checkbox(&mut s.destructor, tr!("style.destructor"));
        ui.add_enabled_ui(s.constructor || s.destructor, |ui| {
            ui.checkbox(&mut s.complete_class, tr!("style.complete_class")).on_hover_text(tr!("style.complete_class_hint"));
        });
        ui.checkbox(&mut s.ifndef_guard, tr!("style.ifndef_guard"));
        heading(ui, tr!("style.typing"));
        ui.checkbox(&mut s.auto_close, tr!("style.auto_close"));
    });
}

pub fn warnings(ui: &mut Ui, s: &mut Settings) {
    let w = &mut s.warnings;
    ui.checkbox(&mut w.enabled, RichText::new(tr!("warnings.enabled")).strong()).on_hover_text(tr!("warnings.enabled_hint"));
    ui.add_enabled_ui(w.enabled, |ui| {
        heading(ui, tr!("warnings.names"));
        ui.checkbox(&mut w.joined_words, tr!("warnings.joined_words"));
        ui.weak(tr!("warnings.case_hint"));
        Grid::new("names").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            for (label, case) in [
                (tr!("warnings.variables"), &mut w.variables),
                (tr!("warnings.functions"), &mut w.functions),
                (tr!("warnings.types"), &mut w.types),
            ] {
                ui.label(label);
                ComboBox::from_id_salt(label).selected_text(case.label()).show_ui(ui, |ui| {
                    for c in Case::ALL {
                        ui.selectable_value(case, c, c.label());
                    }
                });
                ui.end_row();
            }
        });
        heading(ui, tr!("warnings.errors"));
        for (on, label) in [
            (&mut w.unused, tr!("warnings.unused")),
            (&mut w.uninitialized, tr!("warnings.uninitialized")),
            (&mut w.assignment, tr!("warnings.assignment")),
            (&mut w.format, tr!("warnings.format")),
            (&mut w.fallthrough, tr!("warnings.fallthrough")),
            (&mut w.shadow, tr!("warnings.shadow")),
            (&mut w.conversion, tr!("warnings.conversion")),
            (&mut w.deprecated, tr!("warnings.deprecated")),
            (&mut w.likely_bugs, tr!("warnings.likely_bugs")),
        ] {
            ui.checkbox(on, label);
        }
        heading(ui, tr!("warnings.advice"));
        for (on, label) in [
            (&mut w.performance, tr!("warnings.performance")),
            (&mut w.modern, tr!("warnings.modern")),
            (&mut w.magic_numbers, tr!("warnings.magic_numbers")),
            (&mut w.missing_braces, tr!("warnings.missing_braces")),
        ] {
            ui.checkbox(on, label);
        }
    });
}

/// The brightest background of the terminal to choose, a light gray; the darkest one is black.
const BRIGHTEST: f32 = 192.0;

/// The text colors of the terminal to choose.
fn text_colors() -> [([u8; 3], &'static str); 8] {
    [
        ([0xFF, 0xFF, 0xFF], tr!("terminal.color_white")),
        ([0xD4, 0xD7, 0xDD], tr!("terminal.color_gray")),
        ([0x8F, 0xE3, 0x88], tr!("terminal.color_green")),
        ([0xFF, 0xC8, 0x57], tr!("terminal.color_amber")),
        ([0x7F, 0xDB, 0xF0], tr!("terminal.color_cyan")),
        ([0x8A, 0xB4, 0xFF], tr!("terminal.color_blue")),
        ([0xFF, 0xA6, 0xC9], tr!("terminal.color_pink")),
        ([0x00, 0x00, 0x00], tr!("terminal.color_black")),
    ]
}

/// A square with a color to choose.
fn swatch(ui: &mut Ui, color: Color32, name: &str, chosen: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ACTION_HEIGHT, ACTION_HEIGHT), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), chosen, name));
    let v = ui.visuals();
    if chosen || r.hovered() || r.has_focus() {
        let color = if chosen { v.selection.stroke.color } else { v.weak_text_color() };
        ui.painter().rect_stroke(rect, 4.0, (2.0, color), StrokeKind::Inside);
    }
    ui.painter().rect(rect.shrink(5.0), 2.0, color, (1.0, v.weak_text_color()), StrokeKind::Inside);
    r.on_hover_text(name)
}

/// The font, its size, the text color and the background of the “Terminal” and “AI” tabs.
pub fn terminal(ui: &mut Ui, s: &mut Settings, fonts: &[Font]) {
    ui.weak(tr!("terminal.settings_hint"));
    ui.add_space(8.0);
    let text = Look::terminal(s).text;
    let t = &mut s.terminal;
    Grid::new("terminal").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
        let l = ui.label(tr!("terminal.font"));
        ComboBox::from_id_salt("terminal-font")
            .width(260.0)
            .selected_text(&t.font.name)
            .show_ui(ui, |ui| {
                for f in fonts {
                    ui.selectable_value(&mut t.font, f.clone(), &f.name);
                }
            })
            .response
            .labelled_by(l.id);
        ui.end_row();
        let l = ui.label(tr!("terminal.font_size"));
        slider(ui, &mut t.font_size, 7.0..=24.0, 1.0, "", |v| v.to_string()).labelled_by(l.id);
        ui.end_row();
        ui.label(tr!("terminal.text_color"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (rgb, name) in text_colors() {
                let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                if swatch(ui, color, name, color == text).clicked() {
                    t.text = Some(rgb);
                }
            }
            if t.text.is_some() && row_action(ui, tr!("settings.reset")).clicked() {
                t.text = None;
            }
        });
        ui.end_row();
        let l = ui.label(tr!("terminal.background"));
        ui.horizontal(|ui| {
            ui.label(tr!("terminal.gray"));
            let gray = t.background.unwrap_or(TerminalSettings::BACKGROUND).min(BRIGHTEST as u8);
            let mut black = (100.0 - f32::from(gray) / BRIGHTEST * 100.0).round();
            if slider(ui, &mut black, 0.0..=100.0, 1.0, "", |v| format!("{v}%")).labelled_by(l.id).changed() {
                t.background = Some(((100.0 - black) / 100.0 * BRIGHTEST).round() as u8);
            }
            ui.label(tr!("terminal.black"));
            if t.background.is_some() && row_action(ui, tr!("settings.reset")).clicked() {
                t.background = None;
            }
        });
        ui.end_row();
    });
    ui.add_space(10.0);
    let look = Look::terminal(s);
    let font = FontId::new(look.font.size, egui::FontFamily::Name(fonts::PREVIEW.into()));
    Frame::new().fill(look.background).stroke(ui.visuals().widgets.noninteractive.bg_stroke).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        const SAMPLE: &str = "$ idf.py build\n[1/12] Building C object main.c.obj\n0123456789  0O 1lI  {}[]()  ąćęłńóśźż";
        ui.add(egui::Label::new(RichText::new(SAMPLE).font(font).color(look.text)).extend());
    });
}

/// The state of the shortcuts page.
#[derive(Default)]
pub struct Capture {
    /// The command waiting for a new shortcut.
    pub command: Option<Command>,
    pub note: Option<String>,
}

/// Takes the keys pressed for the new shortcut before the window does (Esc would close it).
fn capture(ui: &Ui, s: &mut Settings, state: &mut Capture) {
    let Some(command) = state.command else { return };
    let events = ui.input_mut(|i| {
        let keys = |e: &Event| matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_));
        let (taken, rest) = std::mem::take(&mut i.events).into_iter().partition(keys);
        i.events = rest;
        taken
    });
    for e in events {
        match e {
            Event::Key { key, pressed: true, modifiers, .. } => {
                let chord = Chord::new(key, modifiers);
                let plain = !(chord.ctrl || chord.shift || chord.alt);
                let new = match key {
                    Key::Escape if plain => {
                        state.command = None;
                        return;
                    }
                    Key::Delete | Key::Backspace if plain => None,
                    _ if chord.allowed() => Some(chord),
                    _ => {
                        state.note = Some(tr!("shortcuts.not_allowed", keys = chord.label()));
                        continue;
                    }
                };
                let other = s.shortcuts.set(command, new);
                state.note = other.map(|o| tr!("shortcuts.taken", command = o.label()));
                state.command = None;
                return;
            }
            Event::Copy | Event::Cut | Event::Paste(_) => state.note = Some(tr!("shortcuts.reserved").into()),
            _ => {}
        }
    }
}

pub fn shortcuts(ui: &mut Ui, s: &mut Settings, state: &mut Capture) {
    capture(ui, s, state);
    ui.weak(tr!("shortcuts.hint"));
    // Above the scrolled list, so that the message is always visible.
    ui.colored_label(ui.visuals().warn_fg_color, state.note.as_deref().unwrap_or(" "));
    ScrollArea::vertical().id_salt("shortcuts").auto_shrink(false).show(ui, |ui| shortcut_list(ui, s, state));
}

fn shortcut_list(ui: &mut Ui, s: &mut Settings, state: &mut Capture) {
    Grid::new("shortcuts").num_columns(3).spacing([14.0, 6.0]).show(ui, |ui| {
        for (group, commands) in Command::ALL {
            ui.label(group_title(match group {
                Group::Project => tr!("menu.project"),
                Group::Debug => tr!("debug.title"),
                Group::Navigation => tr!("shortcuts.navigation"),
                Group::Code => tr!("shortcuts.code"),
                Group::Search => tr!("panel.search"),
                Group::Files => tr!("menu.file"),
                Group::Git => "Git",
            }));
            ui.end_row();
            for &c in commands {
                ui.label(c.label());
                let waiting = state.command == Some(c);
                let text = if waiting {
                    tr!("shortcuts.press").to_owned()
                } else {
                    Some(s.shortcuts.label(c)).filter(|t| !t.is_empty()).unwrap_or_else(|| tr!("shortcuts.none").into())
                };
                let r = ui.add(Button::new(text).selected(waiting).min_size(vec2(190.0, 0.0)));
                if r.clicked() {
                    *state = Capture { command: (!waiting).then_some(c), note: None };
                    // Without focus Space and Enter do not press the button.
                    r.surrender_focus();
                }
                if !s.shortcuts.is_default(c) && row_action(ui, tr!("settings.reset")).clicked() {
                    let other = s.shortcuts.reset(c);
                    *state = Capture { command: None, note: other.map(|o| tr!("shortcuts.taken", command = o.label())) };
                }
                ui.end_row();
            }
        }
    });
}
