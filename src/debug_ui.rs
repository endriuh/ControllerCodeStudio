//! The debugger panel and menu.

use crate::app::App;
use crate::debug::{DebugView, State, Step, UART, Var};
use crate::icons::Icon;
use crate::idf::{Env, Family};
use crate::memory::{self, Memory};
use crate::registers::{Access, Lookup, Peripheral, Values};
use crate::shortcuts::Command;
use crate::ui::{row_button, row_list};
use egui::{Align, Button, ComboBox, Key, Layout, RichText, ScrollArea, TextEdit, Ui, vec2};

/// Choosing the connection with the board.
pub fn link_combo(ui: &mut Ui, env: Option<&Env>, target: &str, link: &mut String) {
    let name = |l: &str| match l {
        "" => tr!("debug.link_auto").to_owned(),
        UART => tr!("debug.link_uart").to_owned(),
        b => format!("JTAG: {}", b.trim_start_matches("board/").trim_end_matches(".cfg")),
    };
    ComboBox::from_id_salt("connection").selected_text(name(link)).show_ui(ui, |ui| {
        let mut all = vec![String::new(), UART.to_owned()];
        all.extend(env.map(|e| crate::probe::boards(e, target)).unwrap_or_default());
        for l in all {
            let label = name(&l);
            ui.selectable_value(link, l, label);
        }
    });
}

impl App {
    /// ESP8266_RTOS_SDK has only a stub that answers GDB after a crash: without breakpoints, steps and resuming.
    pub(crate) fn can_debug(&self) -> bool {
        self.family() != Family::Esp8266
    }

    /// Whether a debugger command makes sense now.
    fn debug_can(&self, c: Command) -> bool {
        let state = self.debug.as_ref().map(|s| s.state);
        let steps = self.debug.as_ref().is_some_and(|s| s.can_step());
        match c {
            Command::Debug => self.can_debug() && (self.debug.is_none() || steps),
            Command::DebugPause => state == Some(State::Running),
            Command::DebugStop => state.is_some_and(|s| s != State::Ending),
            Command::ToggleBreak => self.doc().is_some_and(|d| crate::symbols::is_code(&d.path)),
            _ => steps,
        }
    }

    pub fn debug_command(&mut self, c: Command) {
        if !self.debug_can(c) {
            return;
        }
        match (c, &mut self.debug) {
            (Command::Debug, _) => self.debug(),
            (Command::DebugStop, _) => self.stop_debug(),
            (Command::ToggleBreak, _) => self.toggle_break_at_cursor(),
            (Command::RunToCursor, _) => self.run_to_cursor(),
            (Command::DebugPause, Some(s)) => s.pause(),
            (Command::StepOver, Some(s)) => s.step(Step::Over),
            (Command::StepInto, Some(s)) => s.step(Step::Into),
            (Command::StepOut, Some(s)) => s.step(Step::Out),
            _ => {}
        }
    }

    pub fn debug_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(260.0);
        let start = if self.debug.is_some() { tr!("debug.resume") } else { tr!("debug.start") };
        let mut item = |ui: &mut Ui, c: Command, text: &str| {
            let button = Button::new(text).shortcut_text(self.settings.shortcuts.label(c));
            if ui.add_enabled(self.debug_can(c), button).clicked() {
                self.debug_command(c);
                ui.close();
            }
        };
        item(ui, Command::Debug, start);
        item(ui, Command::DebugPause, Command::DebugPause.label());
        item(ui, Command::DebugStop, Command::DebugStop.label());
        ui.separator();
        for c in [Command::StepOver, Command::StepInto, Command::StepOut, Command::RunToCursor] {
            item(ui, c, c.label());
        }
        ui.separator();
        item(ui, Command::ToggleBreak, Command::ToggleBreak.label());
        if ui.add_enabled(!self.breaks.is_empty(), Button::new(tr!("debug.clear_breaks"))).clicked() {
            self.clear_breaks();
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(self.debug.is_none() && self.can_debug(), Button::new(tr!("debug.attach"))).on_hover_text(tr!("debug.attach_hint")).clicked() {
            self.debug_attach();
            ui.close();
        }
    }

    pub fn debug_panel(&mut self, ui: &mut Ui) {
        self.debug_bar(ui);
        ui.add_space(2.0);
        if self.debug.is_none() {
            return self.break_list(ui);
        }
        let full = ui.available_rect_before_wrap();
        let gap = 8.0;
        // Eight bytes per row are to fit in the smallest window too.
        let parts = if self.debug_view != DebugView::Output { [0.22, 0.32, 0.46] } else { [0.28, 0.36, 0.36] };
        let widths = parts.map(|part| part * (full.width() - 2.0 * gap));
        let mut left = full.left();
        for (i, width) in widths.into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(left, full.top()), vec2(width, full.height()));
            left += width + gap;
            let mut column = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("debug", i)).layout(Layout::top_down(Align::Min)));
            // The list rows reach the edge of the drawing area.
            column.set_clip_rect(rect.intersect(ui.clip_rect()));
            match i {
                0 => self.stack(&mut column),
                1 => self.variables(&mut column),
                _ => self.right_column(&mut column),
            }
            if i > 0 {
                ui.painter().vline(rect.left() - gap / 2.0, rect.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
            }
        }
        ui.advance_cursor_after_rect(full);
    }

    /// The session buttons and its state.
    fn debug_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let shortcuts = self.settings.shortcuts.clone();
            let start = if self.debug.is_some() { tr!("debug.resume") } else { tr!("debug.start") };
            let mut button = |ui: &mut Ui, icon: Icon, c: Command, text: &str| {
                let keys = shortcuts.label(c);
                let hint = if keys.is_empty() { text.to_owned() } else { format!("{text} ({keys})") };
                let r = ui.add_enabled(self.debug_can(c), icon.only());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, ui.is_enabled(), text));
                if r.on_hover_text(&hint).on_disabled_hover_text(hint).clicked() {
                    self.debug_command(c);
                }
            };
            button(ui, Icon::PLAY, Command::Debug, start);
            for (icon, c) in [
                (Icon::PAUSE, Command::DebugPause),
                (Icon::STOP, Command::DebugStop),
                (Icon::STEP_OVER, Command::StepOver),
                (Icon::STEP_INTO, Command::StepInto),
                (Icon::STEP_OUT, Command::StepOut),
            ] {
                button(ui, icon, c, c.label());
            }
            ui.separator();
            match &self.debug {
                Some(s) => {
                    let text = match (s.state, &s.reason) {
                        (State::Starting, _) => tr!("debug.starting").to_owned(),
                        (State::Running, _) => tr!("debug.running").to_owned(),
                        (State::Ending, _) => tr!("debug.ending").to_owned(),
                        (State::Stopped, Some(reason)) => tr!("debug.crashed", reason),
                        (State::Stopped, None) => tr!("debug.stopped").to_owned(),
                    };
                    if s.reason.is_some() && s.state == State::Stopped {
                        ui.colored_label(ui.visuals().error_fg_color, text);
                    } else {
                        ui.label(text);
                    }
                }
                None => {
                    let Some(mut p) = self.project.clone() else { return };
                    ui.label(tr!("debug.link"));
                    let before = p.debug.clone();
                    link_combo(ui, self.env.as_ref(), &p.target, &mut p.debug);
                    if p.debug != before {
                        self.project = Some(p);
                        self.store_project();
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(s) = &mut self.debug
                    && ui.add_enabled(!s.lines.is_empty(), Button::new(tr!("console.clear"))).on_hover_text(tr!("debug.clear_hint")).clicked()
                {
                    s.clear_lines();
                }
            });
        });
    }

    /// Without a session the panel shows the breakpoints.
    fn break_list(&mut self, ui: &mut Ui) {
        if self.breaks.is_empty() {
            ui.weak(tr!("debug.no_breaks"));
            return;
        }
        let dir = self.dir();
        let mut go = None;
        row_list(ui, |ui| {
            for b in &self.breaks {
                let file = b.path.strip_prefix(&dir).unwrap_or(&b.path).display();
                if row_button(ui, |ui| { ui.label(format!("{file}:{}", b.line + 1)); }).clicked() {
                    go = Some((b.path.clone(), b.line));
                }
            }
        });
        if let Some((path, line)) = go {
            self.goto(&path, line, 0);
        }
    }

    fn stack(&mut self, ui: &mut Ui) {
        ui.strong(tr!("debug.stack"));
        let Some(s) = &self.debug else { return };
        let mut chosen = None;
        ui.add_enabled_ui(s.is_fresh(), |ui| {
            row_list(ui, |ui| {
                for (i, f) in s.frames.iter().enumerate() {
                    let r = row_button(ui, |ui| {
                        let name = RichText::new(&f.function).monospace();
                        ui.label(if i == s.frame { name.strong() } else { name });
                        ui.add_space(10.0);
                        ui.weak(match &f.place {
                            Some((p, line)) => format!("{}:{}", p.file_name().unwrap_or_default().to_string_lossy(), line + 1),
                            None => f.address.clone(),
                        });
                    });
                    let r = match &f.place {
                        Some((p, _)) => r.on_hover_text(p.display().to_string()),
                        None => r,
                    };
                    if r.clicked() {
                        chosen = Some(i);
                    }
                }
            });
        });
        if let Some(i) = chosen {
            self.select_frame(i);
        }
    }

    fn variables(&mut self, ui: &mut Ui) {
        let mut add = false;
        ui.horizontal(|ui| {
            ui.strong(tr!("debug.variables"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                add = ui.add(Icon::PLUS.only()).on_hover_text(tr!("debug.watch_hint")).clicked();
                let field = TextEdit::singleline(&mut self.new_watch).hint_text(tr!("debug.watch")).desired_width(ui.available_width().min(170.0));
                let r = ui.add(field).on_hover_text(tr!("debug.watch_hint"));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    add = true;
                    r.request_focus();
                }
            });
        });
        if add {
            let e = std::mem::take(&mut self.new_watch);
            self.add_watch(&e);
        }
        let Some(s) = &mut self.debug else { return };
        let (mut toggle, mut remove, mut memory) = (None, None, None);
        ui.add_enabled_ui(s.is_fresh(), |ui| {
            row_list(ui, |ui| {
                let mut rows = vec![];
                flatten(&s.vars, 0, &|k| s.is_open(k), &mut rows);
                for (v, depth) in rows {
                    let r = row_button(ui, |ui| {
                        ui.add_space(depth as f32 * 14.0);
                        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 12.0), egui::Sense::hover());
                        if v.expandable {
                            let icon = if s.is_open(&v.key) { Icon::DOWN } else { Icon::RIGHT };
                            icon.mark(9.0, ui.visuals().text_color()).paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(9.0, 9.0)));
                        }
                        ui.label(RichText::new(&v.name).monospace().strong());
                        if let Some(value) = &v.value {
                            ui.label(RichText::new(format!(" = {}", value.replace('\n', " "))).monospace());
                        }
                        ui.add_space(10.0);
                        ui.weak(&v.kind);
                    });
                    if !v.key.is_empty() {
                        r.context_menu(|ui| {
                            if ui.button(tr!("debug.show_memory")).clicked() {
                                memory = Some(v.key.clone());
                                ui.close();
                            }
                            if v.watch && ui.button(tr!("debug.remove_watch")).clicked() {
                                remove = Some(v.name.clone());
                                ui.close();
                            }
                        });
                    }
                    if r.clicked() && v.expandable {
                        toggle = Some(v.key.clone());
                    }
                }
            });
        });
        if let Some(k) = toggle {
            s.toggle_var(&k);
        }
        if let Some(k) = memory {
            s.show_variable(&k);
            // The effect is picked up only by the next drawing.
            ui.ctx().request_repaint();
        }
        if let Some(e) = remove {
            self.remove_watch(&e);
        }
    }

    /// The program output, memory or the chip registers.
    fn right_column(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let all = [(DebugView::Output, tr!("debug.output")), (DebugView::Memory, tr!("debug.memory")), (DebugView::Registers, tr!("registers.title"))];
            for (view, name) in all {
                ui.selectable_value(&mut self.debug_view, view, RichText::new(name).strong());
            }
        });
        match self.debug_view {
            DebugView::Output => self.debug_output(ui),
            DebugView::Memory => self.memory_view(ui),
            DebugView::Registers => self.registers_view(ui),
        }
    }

    fn registers_view(&mut self, ui: &mut Ui) {
        self.find_registers();
        let Some(s) = &mut self.debug else { return };
        let view = &mut self.registers;
        let Some(chip) = &view.chip else {
            if view.lookup == Lookup::Busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!("registers.loading"));
                });
                return;
            }
            if let Some(e) = &view.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.label(tr!("registers.missing", target = &view.target));
            if ui.add(Icon::DOWNLOAD.button(tr!("registers.download"))).clicked() {
                self.download_registers();
            }
            return;
        };
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("registers").width(130.0).selected_text(&view.peripheral).show_ui(ui, |ui| {
                for p in &chip.peripherals {
                    ui.selectable_value(&mut view.peripheral, p.name.clone(), &p.name).on_hover_text(&p.about);
                }
            });
            ui.add(TextEdit::singleline(&mut view.filter).hint_text(tr!("registers.filter")).desired_width(ui.available_width()));
        });
        let Some(p) = chip.peripherals.iter().find(|p| p.name == view.peripheral) else { return };
        s.refresh_registers(p);
        if let Some(e) = &s.registers.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let filter = view.filter.trim().to_uppercase();
        ui.add_enabled_ui(s.is_fresh(), |ui| {
            if let Some(address) = register_rows(ui, p, &s.registers, &filter, &view.open)
                && !view.open.remove(&address)
            {
                view.open.insert(address);
            }
        });
    }

    fn memory_view(&mut self, ui: &mut Ui) {
        let Some(s) = &mut self.debug else { return };
        let fresh = s.is_fresh();
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (next, icon, hint) in [(true, Icon::DOWN, tr!("debug.memory_next")), (false, Icon::UP, tr!("debug.memory_previous"))] {
                    let r = ui.add_enabled(fresh && s.memory.page(next).is_some(), icon.only());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, ui.is_enabled(), hint));
                    if r.on_hover_text(hint).clicked() {
                        s.memory_page(next);
                    }
                }
                let name = |unit: usize| tr!("debug.memory_bits", bits = unit * 8);
                ComboBox::from_id_salt("width").width(70.0).selected_text(name(self.memory.unit)).show_ui(ui, |ui| {
                    for unit in [1, 2, 4] {
                        ui.selectable_value(&mut self.memory.unit, unit, name(unit));
                    }
                });
                let field = TextEdit::singleline(&mut self.memory.text).hint_text(tr!("debug.memory_address")).desired_width(ui.available_width());
                let r = ui.add(field).on_hover_text(tr!("debug.memory_hint"));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    s.show_memory(&self.memory.text);
                }
            });
        });
        s.refresh_memory();
        let m = &s.memory;
        if let Some(e) = &m.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        } else if m.expression.is_empty() {
            ui.weak(tr!("debug.memory_hint"));
        }
        if m.bytes.is_empty() {
            return;
        }
        ui.add_enabled_ui(fresh, |ui| memory_rows(ui, m, self.memory.unit, self.settings.console_font_size));
    }

    fn debug_output(&mut self, ui: &mut Ui) {
        let Some(s) = &self.debug else { return };
        let font = egui::FontId::monospace(self.settings.console_font_size);
        let height = ui.fonts_mut(|f| f.row_height(&font));
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::both().auto_shrink(false).stick_to_bottom(true).show_rows(ui, height, s.lines.len(), |ui, rows| {
            for line in s.lines.range(rows) {
                ui.add(egui::Label::new(RichText::new(line).font(font.clone())).extend());
            }
        });
    }
}

/// Registers and the fields of the expanded ones. Returns the address of the clicked register.
fn register_rows(ui: &mut Ui, p: &Peripheral, values: &Values, filter: &str, open: &std::collections::HashSet<u64>) -> Option<u64> {
    let mut clicked = None;
    row_list(ui, |ui| {
        let (normal, changed) = (ui.visuals().text_color(), ui.visuals().warn_fg_color);
        for r in p.registers.iter() {
            let address = p.base + r.offset;
            let named = r.name.to_uppercase().contains(filter);
            // A field found by the filter is visible right away, without expanding the register.
            let shown = |name: &str| if named { open.contains(&address) } else { name.to_uppercase().contains(filter) };
            let expanded = r.fields.iter().any(|f| shown(&f.name));
            if !named && !expanded {
                continue;
            }
            let value = values.words.get(&address).copied();
            let color = if values.changed.contains(&address) { changed } else { normal };
            let row = row_button(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 12.0), egui::Sense::hover());
                if !r.fields.is_empty() {
                    let icon = if expanded { Icon::DOWN } else { Icon::RIGHT };
                    icon.mark(9.0, ui.visuals().text_color()).paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(9.0, 9.0)));
                }
                ui.label(RichText::new(&r.name).monospace().strong());
                match (r.access, value) {
                    (Access::Read, Some(v)) => {
                        ui.label(RichText::new(format!(" = 0x{v:08x}")).monospace().color(color));
                    }
                    (Access::Read, None) => {}
                    (access, _) => {
                        ui.add_space(10.0);
                        ui.weak(if access == Access::WriteOnly { tr!("registers.write_only") } else { tr!("registers.not_read") });
                    }
                }
            });
            let row = row.on_hover_ui(|ui| {
                ui.label(RichText::new(format!("0x{address:08x}")).monospace());
                if !r.about.is_empty() {
                    ui.label(&r.about);
                }
                if r.access == Access::Destructive {
                    ui.label(tr!("registers.not_read_hint"));
                }
            });
            if row.clicked() && !r.fields.is_empty() {
                clicked = Some(address);
            }
            for f in r.fields.iter().filter(|f| shown(&f.name)) {
                let row = row_button(ui, |ui| {
                    ui.add_space(28.0);
                    ui.label(RichText::new(&f.name).monospace());
                    ui.weak(RichText::new(format!(" [{}]", f.bits())).monospace());
                    if let Some(v) = value.map(|v| f.value(v)) {
                        let text = if v > 9 { format!(" = {v} (0x{v:x})") } else { format!(" = {v}") };
                        ui.label(RichText::new(text).monospace().color(color));
                    }
                });
                if !f.about.is_empty() {
                    row.on_hover_text(&f.about);
                }
            }
        }
    });
    clicked
}

/// A row with the address, values and characters; changed values have a different color.
fn memory_rows(ui: &mut Ui, m: &Memory, unit: usize, font_size: f32) {
    let font = egui::FontId::monospace(font_size);
    let (height, char_width) = ui.fonts_mut(|f| (f.row_height(&font), f.glyph_width(&font, '0')));
    let space = ui.available_width() - ui.spacing().scroll.allocated_width();
    let width = memory::row_width((space / char_width) as usize, unit);
    let start = m.start.unwrap_or_default();
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both().auto_shrink(false).show_rows(ui, height, m.bytes.len().div_ceil(width), |ui, rows| {
        let (weak, normal, changed) = (ui.visuals().weak_text_color(), ui.visuals().text_color(), ui.visuals().warn_fg_color);
        for row in rows {
            let mut job = egui::text::LayoutJob::default();
            let mut add = |text: &str, color| job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
            add(&format!("{:08x} ", start + (row * width) as u64), weak);
            let values = m.values(row, width, unit);
            // We pad a shorter last row, so that the characters are aligned.
            let missing = (width / unit - values.len()) * (2 * unit + 1);
            for (value, new) in values {
                add(&format!(" {value}"), if new { changed } else { normal });
            }
            add(&format!("{:missing$}  {}", "", m.ascii(row, width)), weak);
            ui.add(egui::Label::new(job).extend());
        }
    });
}

/// Visible rows of the variable tree and their indentation.
fn flatten<'a>(vars: &'a [Var], depth: usize, open: &impl Fn(&str) -> bool, out: &mut Vec<(&'a Var, usize)>) {
    for v in vars {
        out.push((v, depth));
        if v.expandable && open(&v.key) {
            flatten(v.children.as_deref().unwrap_or_default(), depth + 1, open, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{App, Tab};
    use crate::debug::DebugView;
    use crate::debug::tests::{numbered, reply, session, uart};
    use crate::mi;
    use crate::registers::Lookup;
    use std::sync::mpsc::Receiver;
    use egui_kittest::{Harness, kittest::Queryable};

    const STOP: &str = r#"*stopped,reason="breakpoint-hit""#;
    const FRAMES: &str = r#"^done,stack=[frame={level="0",func="add"}]"#;

    /// An open project and a session stopped at a breakpoint.
    fn stopped(dir: &std::path::Path) -> (Harness<'static, App>, Receiver<String>) {
        let cfg = dir.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        // The language is shared by the process, so it is the same one the other tests expect.
        std::fs::write(cfg.join("settings.json"), r#"{"language": "en"}"#).unwrap();
        let project = dir.join("p");
        std::fs::create_dir_all(project.join("main")).unwrap();
        std::fs::write(project.join("CMakeLists.txt"), "project(p)\n").unwrap();
        let mut b = Harness::builder().with_size(crate::ui::WINDOW_SIZE);
        if std::env::var_os("CCS_SHOTS").is_some() {
            b = b.wgpu();
        }
        let mut h = b.build_eframe(move |cc| App::new(&cc.egui_ctx, &cfg));
        assert!(h.state_mut().open_project(&project));
        let (mut s, rx) = session(uart(), Some(2), &[]);
        s.connected();
        s.record(mi::parse(STOP));
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list", FRAMES);
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list-variables", r#"^done,variables=[{name="tab",type="char [6]"}]"#);
        h.state_mut().debug = Some(s);
        h.state_mut().open_tab(Tab::Debug);
        h.state_mut().show_bottom = true;
        h.run_steps(3);
        (h, rx)
    }

    fn shot(h: &mut Harness<'static, App>, name: &str) {
        if let Some(d) = std::env::var_os("CCS_SHOTS") {
            h.render().unwrap().save(std::path::Path::new(&d).join(name)).unwrap();
        }
    }

    #[test]
    fn registers_in_the_panel() {
        let t = tempfile::tempdir().unwrap();
        let (mut h, rx) = stopped(t.path());
        h.state_mut().debug_view = DebugView::Registers;
        let wait = |h: &mut Harness<'static, App>, lookup| {
            for _ in 0..500 {
                h.step();
                if h.state().registers.lookup == lookup {
                    return h.run_steps(2);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("{lookup:?}");
        };
        wait(&mut h, Lookup::Missing);
        h.get_by_label("Download register descriptions");
        shot(&mut h, "registers-missing.png");
        // A description downloaded earlier loads by itself.
        let target = h.state().registers.target.clone();
        let svd = t.path().join("cfg/svd");
        std::fs::create_dir_all(&svd).unwrap();
        std::fs::write(svd.join(format!("{target}.svd")), crate::registers::tests::SVD).unwrap();
        h.state_mut().registers = Default::default();
        h.state_mut().registers.target = target;
        h.state_mut().registers.peripheral = "UART1".into();
        wait(&mut h, Lookup::Missing);
        let all = numbered(&rx);
        let commands: Vec<_> = all.iter().map(|(_, c)| c.as_str()).collect();
        assert_eq!(commands, ["0x3ff50004 4", "0x3ff50010 16", "0x3ff50030 8"].map(|a| format!("-data-read-memory-bytes {a}")));
        let answer = |s: &mut crate::debug::Session, all: &[(u64, String)], first: &str| {
            for (i, (start, hex)) in [("0x3ff50004", first), ("0x3ff50010", "000102030405060708090a0b0c0d0e0f"), ("0x3ff50030", "0000000000000000")].iter().enumerate() {
                let text = format!(r#"^done,memory=[{{begin="{start}",offset="0x0",end="0x0",contents="{hex}"}}]"#);
                reply(s, &all[i..=i], "-data", &text);
            }
        };
        answer(h.state_mut().debug.as_mut().unwrap(), &all, "54000000");
        h.run_steps(3);
        h.get_by_label_contains("0x03020100");
        h.get_by_label("not read");
        h.get_by_label("write only");
        h.get_by_label_contains("0x00000054").click();
        h.run_steps(3);
        h.get_by_label_contains("[6:4]");
        h.get_by_label(" = 5");
        // The next stop reads again and marks the change; late answers change nothing.
        let s = h.state_mut().debug.as_mut().unwrap();
        s.resume();
        answer(s, &all, "ff000000");
        s.record(mi::parse(STOP));
        let all = numbered(&rx);
        reply(s, &all, "-stack-list", FRAMES);
        numbered(&rx);
        h.run_steps(2);
        let all = numbered(&rx);
        let s = h.state_mut().debug.as_mut().unwrap();
        assert_eq!((all.len(), s.registers.words[&0x3ff5_0004]), (3, 0x54));
        answer(s, &all, "64000000");
        assert_eq!(s.registers.changed, [0x3ff5_0004].into());
        h.run_steps(3);
        h.get_by_label(" = 6");
        shot(&mut h, "registers.png");
        // The filter also finds the fields of collapsed registers.
        h.state_mut().registers.open.clear();
        h.state_mut().registers.filter = "ch1".into();
        h.run_steps(3);
        h.get_by_label("CH1_EN");
        assert!(h.query_by_label("MODE").is_none() && h.query_by_label("KEY[0]").is_none());
        // Another peripheral has its own addresses.
        h.state_mut().registers.peripheral = "UART0".into();
        h.run_steps(2);
        let all = numbered(&rx);
        assert_eq!(all[0].1, "-data-read-memory-bytes 0x3ff40004 4");
        reply(h.state_mut().debug.as_mut().unwrap(), &all[..1], "-data", r#"^error,msg="Unable to read memory.""#);
        h.run_steps(2);
        h.get_by_label_contains("Unable to read memory.");
        assert!(h.state().debug.as_ref().unwrap().registers.words.is_empty());
    }

    #[test]
    fn memory_in_the_panel() {
        let t = tempfile::tempdir().unwrap();
        let (mut h, rx) = stopped(t.path());
        // The variable menu opens the memory view with its address.
        h.get_by_label_contains("tab").click_secondary();
        h.run_steps(3);
        h.get_by_label("Show in memory").click();
        h.run_steps(4);
        assert!(h.state().debug_view == DebugView::Memory && h.state().memory.text == "&tab");
        let all = numbered(&rx);
        assert!(all[0].1.ends_with(r#""(unsigned long)(&tab)""#), "{all:?}");
        let s = h.state_mut().debug.as_mut().unwrap();
        reply(s, &all, "-data", r#"^done,value="1073414144""#);
        let read = |text: &[u8]| {
            let hex: String = (0..512).map(|i| format!("{:02x}", text.get(i).copied().unwrap_or(i as u8))).collect();
            format!(r#"^done,memory=[{{begin="0x3ffb0000",offset="0x0",end="0x3ffb0200",contents="{hex}"}}]"#)
        };
        let all = numbered(&rx);
        reply(s, &all, "-data", &read(b"Hello\0"));
        h.run_steps(3);
        h.get_by_label_contains("3ffb0000  48 65 6c 6c 6f 00");
        // The next stop: a new read and a marked change.
        let s = h.state_mut().debug.as_mut().unwrap();
        s.resume();
        s.record(mi::parse(STOP));
        let all = numbered(&rx);
        reply(s, &all, "-stack-list", FRAMES);
        h.run_steps(2);
        let all = numbered(&rx);
        let s = h.state_mut().debug.as_mut().unwrap();
        reply(s, &all, "-data", &read(b"Jello\0"));
        assert_eq!(s.memory.changed.iter().filter(|c| **c).count(), 1);
        h.run_steps(3);
        h.get_by_label_contains("Jello");
        shot(&mut h, "memory.png");
        h.state_mut().memory.unit = 4;
        h.get_by_label("Next memory block").click();
        h.run_steps(3);
        let all = numbered(&rx);
        assert_eq!(all[0].1, "-data-read-memory-bytes 0x3ffb0200 512");
        let s = h.state_mut().debug.as_mut().unwrap();
        reply(s, &all, "-data", &read(b"").replace("3ffb0000", "3ffb0200"));
        h.run_steps(3);
        h.get_by_label_contains("3ffb0200  03020100");
        shot(&mut h, "memory-32.png");
    }
}
