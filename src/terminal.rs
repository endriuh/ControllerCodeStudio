//! The PTY terminal: build tasks, the serial monitor, menuconfig and an ordinary shell.

use crate::idf::{EimProgress, Family};
use crate::monitor::{self, Log};
use crate::settings::{Settings, TerminalSettings};
use egui::{Color32, Event, EventFilter, FontId, Key, Modifiers, Pos2, Rect, Sense, Ui, vec2};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::borrow::Cow;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const SCROLLBACK: usize = monitor::MAX_LINES;
const MAX_PROBLEMS: usize = 500;

/// The terminal's answers to queries of programs (cursor position, terminal type).
#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        match (c, i1, params.first().and_then(|p| p.first())) {
            ('n', None, Some(6)) => {
                let (r, c) = screen.cursor_position();
                self.0.extend(format!("\x1b[{};{}R", r + 1, c + 1).bytes());
            }
            ('n', None, Some(5)) => self.0.extend(b"\x1b[0n"),
            ('c', None, _) => self.0.extend(b"\x1b[?6c"),
            _ => {}
        }
    }
}

type Parser = vt100::Parser<Replies>;

/// The name of the console font, registered in `fonts::install`.
pub const FONT: &str = "console";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// A compiler error or warning found in the task output.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub file: PathBuf,
    /// From 1.
    pub line: usize,
    pub col: usize,
    pub severity: Severity,
    pub message: String,
}

#[derive(Default)]
struct Shared {
    exit: Option<u32>,
    problems: Vec<Problem>,
    eim: EimProgress,
    /// `idf.py` has finished the earlier commands and started the serial monitor.
    monitor: bool,
}

/// Replaces the VT100 line drawing characters, which the `vt100` library does not know. Menuconfig from ESP8266_RTOS_SDK draws frames with them.
#[derive(Default)]
struct Frames {
    on: bool,
    state: Escape,
}

/// The place in an escape sequence, which may be split between two reads.
#[derive(Clone, Copy, Default, PartialEq)]
enum Escape {
    #[default]
    None,
    Start,
    Charset,
    Csi,
}

impl Frames {
    fn convert<'a>(&mut self, data: &'a [u8]) -> Cow<'a, [u8]> {
        if !self.on && self.state == Escape::None && !data.contains(&0x1b) {
            return Cow::Borrowed(data);
        }
        let mut out = Vec::with_capacity(data.len() + 64);
        for &b in data {
            let (state, shown) = match (self.state, b) {
                (_, 0x1b) => (Escape::Start, None),
                (Escape::Start, b'(') => (Escape::Charset, None),
                (Escape::Start, b'[') => (Escape::Csi, None),
                (Escape::Charset, _) => {
                    self.on = b == b'0';
                    (Escape::None, None)
                }
                (Escape::Csi, 0x20..=0x3f) => (Escape::Csi, None),
                (Escape::None, _) if self.on => (Escape::None, frame(b)),
                _ => (Escape::None, None),
            };
            self.state = state;
            match shown {
                Some(c) => out.extend_from_slice(c.as_bytes()),
                None => out.push(b),
            }
        }
        Cow::Owned(out)
    }
}

fn frame(b: u8) -> Option<&'static str> {
    Some(match b {
        b'j' => "┘",
        b'k' => "┐",
        b'l' => "┌",
        b'm' => "└",
        b'n' => "┼",
        b'q' => "─",
        b't' => "├",
        b'u' => "┤",
        b'v' => "┴",
        b'w' => "┬",
        b'x' => "│",
        b'a' => "▒",
        // Arrows at lists longer than the window.
        b'.' => "v",
        b'-' => "^",
        _ => return None,
    })
}

pub struct Terminal {
    pub title: String,
    parser: Arc<Mutex<Parser>>,
    shared: Arc<Mutex<Shared>>,
    /// The lines of the serial monitor; other tasks do not have it. We always lock it before `parser`.
    log: Option<Arc<Mutex<Log>>>,
    master: Box<dyn MasterPty + Send>,
    /// Writing in a separate thread, so that a clogged PTY does not hang the interface.
    input: mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    pub started: Instant,
    size: (u16, u16),
    /// The selection: (absolute line, column) of the start and the end.
    selection: Option<[(usize, u16); 2]>,
    scroll_rest: f32,
}

/// The background of the dark theme.
const DARK_BACKGROUND: Color32 = Color32::from_rgb(0x16, 0x18, 0x1D);

/// The font and the colors of a console.
pub struct Look {
    pub font: FontId,
    pub background: Color32,
    pub text: Color32,
    /// The colors chosen by programs are for a dark background.
    dark: bool,
}

impl Look {
    /// Build tasks, the serial monitor and Git.
    pub fn console(s: &Settings) -> Self {
        Self {
            font: FontId::new(s.console_font_size, egui::FontFamily::Name(FONT.into())),
            background: if s.dark { DARK_BACKGROUND } else { Color32::from_rgb(0xFB, 0xFB, 0xFC) },
            text: if s.dark { Color32::from_rgb(0xD4, 0xD7, 0xDD) } else { Color32::from_rgb(0x24, 0x29, 0x2F) },
            dark: s.dark,
        }
    }

    /// The “Terminal” and “AI” tabs.
    pub fn terminal(s: &Settings) -> Self {
        let theme = Self::console(s);
        let light = !s.dark && s.terminal.background.is_none();
        let gray = s.terminal.background.unwrap_or(TerminalSettings::BACKGROUND);
        Self {
            font: FontId::new(s.terminal.font_size, egui::FontFamily::Name(crate::fonts::TERMINAL.into())),
            background: if light { theme.background } else { Color32::from_gray(gray) },
            text: match s.terminal.text {
                Some([r, g, b]) => Color32::from_rgb(r, g, b),
                None if light => Color32::BLACK,
                None => Color32::WHITE,
            },
            dark: !light && gray <= 128,
        }
    }
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

impl Terminal {
    /// Columns and rows until the first drawing.
    pub const SIZE: (u16, u16) = (120, 30);

    pub fn spawn(
        title: &str,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        Self::spawn_with(title, argv, cwd, env, "", None, repaint)
    }

    /// Like [`Self::spawn`], but with the line `intro` visible before the program prints anything, and the serial monitor log with the size of its screen.
    /// The lines already in the log are visible from the beginning.
    pub fn spawn_with(
        title: &str,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        intro: &str,
        log: Option<(Log, (u16, u16))>,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let (log, (cols, rows)) = log.map_or((None, Self::SIZE), |(log, size)| (Some(log), size));
        let err = |e: anyhow::Error| tr!("terminal.start_failed", title, error = e);
        let pair = native_pty_system()
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(err)?;
        let mut cmd = CommandBuilder::new(&argv[0]);
        cmd.args(&argv[1..]);
        cmd.cwd(cwd);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let mut child = pair.slave.spawn_command(cmd).map_err(err)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let pid = child.process_id();
        let mut reader = pair.master.try_clone_reader().map_err(err)?;
        let mut writer = pair.master.take_writer().map_err(err)?;

        let parser = Arc::new(Mutex::new(Parser::new_with_callbacks(
            nz(rows), nz(cols), SCROLLBACK, Replies::default(),
        )));
        if !intro.is_empty() {
            parser.lock().unwrap().process(format!("\x1b[36m{intro}\x1b[0m\r\n\r\n").as_bytes());
        }
        let shared = Arc::new(Mutex::new(Shared::default()));
        let log = log.map(|mut log| {
            let mut p = parser.lock().unwrap();
            p.process(&log.replay());
            // The earlier terminal has already answered these queries.
            p.callbacks_mut().0.clear();
            Arc::new(Mutex::new(log))
        });
        let repaint = Arc::new(repaint);
        let (input, input_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for data in input_rx {
                if writer.write_all(&data).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        });

        let (done_tx, done_rx) = mpsc::channel::<()>();
        {
            let (parser, shared, repaint, input, log) =
                (parser.clone(), shared.clone(), repaint.clone(), input.clone(), log.clone());
            let cwd = cwd.to_owned();
            std::thread::spawn(move || {
                let _done = done_tx;
                let mut buf = [0u8; 16384];
                let mut line = vec![];
                let mut part = vec![];
                let mut frames = Frames::default();
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let reply = {
                        let mut log = log.as_ref().map(|l| l.lock().unwrap());
                        let data = match &mut log {
                            Some(l) => l.feed(&buf[..n]).into(),
                            None => frames.convert(&buf[..n]),
                        };
                        let mut p = parser.lock().unwrap();
                        p.process(&data);
                        std::mem::take(&mut p.callbacks_mut().0)
                    };
                    if !reply.is_empty() {
                        let _ = input.send(reply);
                    }
                    for &b in &buf[..n] {
                        // Progress bars refresh with `\r` alone, without a new line.
                        if matches!(b, b'\r' | b'\n') {
                            if !part.is_empty() {
                                shared.lock().unwrap().eim.feed(&strip_ansi(&part));
                                part.clear();
                            }
                        } else if part.len() < 8192 {
                            part.push(b);
                        }
                        if b != b'\n' {
                            if line.len() < 8192 {
                                line.push(b);
                            }
                            continue;
                        }
                        let text = strip_ansi(&line);
                        if monitor::starts_monitor(&text) {
                            shared.lock().unwrap().monitor = true;
                        }
                        if let Some(p) = parse_problem(&text, &cwd) {
                            let mut s = shared.lock().unwrap();
                            if s.problems.len() < MAX_PROBLEMS && !s.problems.contains(&p) {
                                s.problems.push(p);
                            }
                        }
                        line.clear();
                    }
                    repaint();
                }
            });
        }
        {
            let (parser, shared, log) = (parser.clone(), shared.clone(), log.clone());
            let started = Instant::now();
            std::thread::spawn(move || {
                let code = child.wait().map_or(1, |s| s.exit_code());
                // We wait for the rest of the output; background processes may keep the PTY open, though.
                let _ = done_rx.recv_timeout(Duration::from_millis(500));
                let color = if code == 0 { 32 } else { 31 };
                let msg = format!(
                    "\r\n\x1b[0;{color}m[{}]\x1b[0m\r\n",
                    tr!("terminal.finished", code, time = format!("{:.1}", started.elapsed().as_secs_f32()))
                );
                {
                    let mut log = log.as_ref().map(|l| l.lock().unwrap());
                    let msg = log.as_mut().map_or(Cow::Borrowed(msg.as_bytes()), |l| l.finish(msg.as_bytes()).into());
                    parser.lock().unwrap().process(&msg);
                }
                shared.lock().unwrap().exit = Some(code);
                repaint();
            });
        }
        Ok(Self {
            title: title.into(),
            parser,
            shared,
            log,
            master: pair.master,
            input,
            killer,
            pid,
            started: Instant::now(),
            size: (cols, rows),
            selection: None,
            scroll_rest: 0.0,
        })
    }

    pub fn exit_code(&self) -> Option<u32> {
        self.shared.lock().unwrap().exit
    }

    pub fn running(&self) -> bool {
        self.exit_code().is_none()
    }

    /// The serial monitor has started, so any building and flashing have already succeeded.
    pub fn monitor_started(&self) -> bool {
        self.shared.lock().unwrap().monitor
    }

    pub fn problems(&self) -> Vec<Problem> {
        self.shared.lock().unwrap().problems.clone()
    }

    /// The EIM progress; meaningless for other programs.
    pub fn eim_progress(&self) -> EimProgress {
        self.shared.lock().unwrap().eim.clone()
    }

    pub fn write(&self, data: &[u8]) {
        let _ = self.input.send(data.to_vec());
    }

    /// Ends the task together with its child processes (ninja, compilers, monitor).
    pub fn kill(&mut self) {
        if !self.running() {
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            // The process is the leader of the PTY session, so its PID is also the group number.
            for sig in ["-HUP", "-TERM"] {
                let _ = std::process::Command::new("kill")
                    .args([sig, "--", &format!("-{pid}")])
                    .stderr(std::process::Stdio::null())
                    .status();
            }
            return;
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .output();
        }
        let _ = self.killer.kill();
    }

    /// Asks menuconfig to end; with unsaved changes it will ask itself whether to save them.
    pub fn quit_menuconfig(&self, family: Family) {
        if family == Family::Esp8266 {
            return self.quit_old_menuconfig();
        }
        // Esc closes a popup with a text field, in which “q” would be an ordinary letter.
        self.write(b"\x1b");
        let input = self.input.clone();
        std::thread::spawn(move || {
            // Sent together they would mean Alt+q.
            std::thread::sleep(Duration::from_millis(300));
            let _ = input.send(b"q".to_vec());
        });
    }

    /// Menuconfig from ESP8266_RTOS_SDK leaves one level of the menu after Esc pressed twice.
    fn quit_old_menuconfig(&self) {
        const MAX_LEVELS: usize = 12;
        let (input, parser) = (self.input.clone(), self.parser.clone());
        std::thread::spawn(move || {
            for _ in 0..MAX_LEVELS {
                let asks = {
                    let p = parser.lock().unwrap();
                    !p.screen().alternate_screen() || p.screen().contents().contains("save your new configuration")
                };
                // At this question Esc would return to the menu.
                if asks || input.send(b"\x1b\x1b".to_vec()).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        });
    }

    /// A full-screen program (e.g. menuconfig) controls the screen itself, so we do not clear it.
    pub fn can_clear(&self) -> bool {
        !self.full_screen()
    }

    pub fn full_screen(&self) -> bool {
        self.parser.lock().unwrap().screen().alternate_screen()
    }

    /// The serial monitor log. Hold it briefly: the thread reading the output is waiting for it.
    pub fn log(&self) -> Option<std::sync::MutexGuard<'_, Log>> {
        self.log.as_ref().map(|l| l.lock().unwrap())
    }

    /// The log and the screen size for a monitor started again in place of this one.
    pub fn resumed_log(&self) -> Option<(Log, (u16, u16))> {
        self.log().map(|l| (l.resumed(), self.size))
    }

    /// Changes the time and the filter of the monitor, and lays out the screen anew from the remembered lines.
    pub fn set_log_options(&mut self, options: &monitor::Options) {
        let Some(log) = &self.log else { return };
        let mut log = log.lock().unwrap();
        if log.options() == options {
            return;
        }
        log.set_options(options.clone());
        let mut p = self.parser.lock().unwrap();
        let (rows, cols) = p.screen().size();
        *p = Parser::new_with_callbacks(rows, cols, SCROLLBACK, Replies::default());
        p.process(&log.replay());
        // The terminal has already answered the queries from before the change.
        p.callbacks_mut().0.clear();
        self.selection = None;
        self.scroll_rest = 0.0;
    }

    /// Clears the screen and the history. `keep_line` leaves the row with the cursor, i.e. the shell prompt.
    pub fn clear(&mut self, keep_line: bool) {
        let mut log = self.log.as_ref().map(|l| l.lock().unwrap());
        let mut p = self.parser.lock().unwrap();
        if p.screen().alternate_screen() {
            return;
        }
        clear_screen(p.screen_mut(), keep_line);
        if let Some(l) = &mut log {
            l.clear();
        }
        self.selection = None;
        self.scroll_rest = 0.0;
    }

    /// The whole text with the history.
    pub fn text(&self) -> String {
        let mut p = self.parser.lock().unwrap();
        let total = p.screen().scrollback_len() + self.size.1 as usize;
        lines(p.screen_mut(), 0, total).join("\n").trim_end().to_owned()
    }

    fn selected_text(&self) -> Option<String> {
        let [a, b] = self.selection?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a == b {
            return None;
        }
        Some(text_between(self.parser.lock().unwrap().screen_mut(), a, b))
    }

    pub fn show(&mut self, ui: &mut Ui, look: &Look) -> egui::Response {
        let (font, dark) = (look.font.clone(), look.dark);
        let (cw, ch) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
        let (_, rect) = ui.allocate_space(ui.available_size());
        let id = ui.scope_id().with("terminal");
        let response = ui.interact(rect, id, Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Terminal, true, tr!("terminal.label", title = self.title))
        });
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        let (bg, fg) = (look.background, look.text);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, bg);
        let origin = rect.min + vec2(6.0, 4.0);
        let cols = (((rect.width() - 12.0) / cw) as u16).clamp(10, 1000);
        let rows = (((rect.height() - 8.0) / ch) as u16).clamp(2, 500);
        let mut p = self.parser.lock().unwrap();
        if (cols, rows) != self.size {
            // Full-screen programs (menuconfig) redraw themselves.
            if cols != self.size.0 && !p.screen().alternate_screen() {
                let screen = reflow(p.screen_mut(), rows, cols);
                // We replace just the screen: the parser may be in the middle of a control sequence.
                *p.screen_mut() = screen;
                self.selection = None;
            } else {
                p.set_size(nz(rows), nz(cols));
            }
            self.size = (cols, rows);
            let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }

        if response.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta().y);
            self.scroll_rest += dy / ch;
            let n = self.scroll_rest.trunc();
            self.scroll_rest -= n;
            if n != 0.0 {
                if p.screen().alternate_screen() {
                    // In the other mode of the arrows `curses` would take the sequence for Esc, which closes menuconfig.
                    let key = if n > 0.0 { Key::ArrowUp } else { Key::ArrowDown };
                    let seq = key_bytes(key, Modifiers::NONE, p.screen().application_cursor());
                    let _ = self.input.send(seq.repeat(n.abs() as usize));
                } else {
                    let now = p.screen().scrollback() as f32;
                    p.screen_mut().set_scrollback((now + n).max(0.0) as usize);
                }
            }
        }
        let top = p.screen().scrollback_len() - p.screen().scrollback().min(p.screen().scrollback_len());

        let cell_at = |pos: Pos2| {
            let r = ((pos.y - origin.y) / ch).floor().clamp(0.0, rows as f32 - 1.0) as usize;
            let c = ((pos.x - origin.x) / cw).round().clamp(0.0, cols as f32) as u16;
            (top + r, c)
        };
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.selection = ui.input(|i| i.pointer.press_origin()).map(|p| [cell_at(p); 2]);
        } else if response.dragged_by(egui::PointerButton::Primary) {
            if let (Some(s), Some(pos)) = (&mut self.selection, response.interact_pointer_pos()) {
                s[1] = cell_at(pos);
            }
        } else if response.clicked() {
            self.selection = None;
        }

        let levels = if self.log.is_some() && self.monitor_started() && !p.screen().alternate_screen() {
            row_levels(p.screen_mut())
        } else {
            vec![]
        };
        let screen = p.screen();
        let sel = self.selection.map(|[a, b]| if a <= b { (a, b) } else { (b, a) });
        for row in 0..rows {
            let y = origin.y + row as f32 * ch;
            let line_fg = levels.get(row as usize).copied().flatten().map_or(fg, |l| palette(LEVEL_COLORS[l], dark));
            // The time before the line is dim and keeps the usual color.
            let style_of = |c: &vt100::Cell| cell_style(c, if c.dim() { fg } else { line_fg }, bg, dark);
            let mut col = 0;
            while col < cols {
                let Some(cell) = screen.cell(row, col) else { break };
                let style = style_of(cell);
                let start = col;
                let mut text = String::new();
                // We draw non-ASCII characters separately, so that the width of the fallback font does not spoil the grid.
                while col < cols {
                    let Some(c) = screen.cell(row, col) else { break };
                    if col > start && style_of(c) != style {
                        break;
                    }
                    let s = if c.has_contents() { c.contents() } else { " " };
                    if !s.is_ascii() && col > start {
                        break;
                    }
                    text.push_str(s);
                    col += if c.is_wide() { 2 } else { 1 };
                    if !s.is_ascii() {
                        break;
                    }
                }
                let x = origin.x + start as f32 * cw;
                if style.1 != bg {
                    let r = Rect::from_min_size(Pos2::new(x, y), vec2((col - start) as f32 * cw, ch));
                    painter.rect_filled(r, 0.0, style.1);
                }
                if let Some(dots) = braille_dots(&text) {
                    for (dx, dy) in dots {
                        painter.circle_filled(Pos2::new(x + cw * (0.3 + 0.4 * dx), y + ch * (0.2 + 0.2 * dy)), cw * 0.13, style.0);
                    }
                } else if let Some((alpha, parts)) = block_parts(&text) {
                    let at = |px: f32, py: f32| Pos2::new(x + cw * px, y + ch * py);
                    for [x0, y0, x1, y1] in parts {
                        painter.rect_filled(Rect::from_min_max(at(*x0, *y0), at(*x1, *y1)), 0.0, style.0.gamma_multiply(alpha));
                    }
                } else if !text.trim().is_empty() {
                    let text = if text.is_ascii() { text } else { ui.fonts_mut(|f| drawable(&text, |c| f.has_glyph(&font, c))) };
                    painter.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, text, font.clone(), style.0);
                }
            }
            if let Some((a, b)) = sel {
                let line = top + row as usize;
                if (a.0..=b.0).contains(&line) {
                    let from = if line == a.0 { a.1 } else { 0 };
                    let to = if line == b.0 { b.1 } else { cols };
                    let r = Rect::from_min_max(
                        Pos2::new(origin.x + from as f32 * cw, y),
                        Pos2::new(origin.x + to as f32 * cw, y + ch),
                    );
                    painter.rect_filled(r, 0.0, ui.visuals().selection.bg_fill.gamma_multiply(0.45));
                }
            }
        }
        let focused = response.has_focus();
        if !screen.hide_cursor() && screen.scrollback() == 0 {
            let (r, c) = screen.cursor_position();
            let cur = Rect::from_min_size(
                origin + vec2(c as f32 * cw, r as f32 * ch),
                vec2(cw, ch),
            );
            if focused {
                painter.rect_filled(cur, 0.0, fg.gamma_multiply(0.6));
            } else {
                painter.rect_stroke(cur, 0.0, (1.0, fg.gamma_multiply(0.6)), egui::StrokeKind::Inside);
            }
        }
        let (app_cursor, bracketed) = (screen.application_cursor(), screen.bracketed_paste());
        let scroll = (screen.scrollback(), screen.scrollback_len());
        drop(p);
        if scroll.0 > 0 {
            painter.text(
                rect.right_top() + vec2(-8.0, 4.0),
                egui::Align2::RIGHT_TOP,
                format!("↑ {} / {}", scroll.0, scroll.1),
                FontId::proportional(12.0),
                fg.gamma_multiply(0.7),
            );
        }

        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                )
            });
            let events = ui.input(|i| i.events.clone());
            let mut out = vec![];
            for e in events {
                match e {
                    Event::Copy => match self.selected_text() {
                        Some(t) => ui.copy_text(t),
                        None => out.push(3),
                    },
                    Event::Cut => out.push(0x18),
                    Event::Paste(t) => {
                        let t = t.replace('\n', "\r");
                        if bracketed {
                            out.extend(format!("\x1b[200~{}\x1b[201~", t.replace('\x1b', "")).bytes());
                        } else {
                            out.extend(t.bytes());
                        }
                    }
                    Event::Text(t) => out.extend(t.bytes()),
                    Event::Key { key: Key::C, pressed: true, modifiers, .. }
                        if modifiers.ctrl && modifiers.shift =>
                    {
                        if let Some(t) = self.selected_text() {
                            ui.copy_text(t);
                        }
                    }
                    Event::Key { key: Key::V, pressed: true, modifiers, .. }
                        if modifiers.ctrl && modifiers.shift =>
                    {
                        ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    }
                    Event::Key { key, pressed: true, modifiers, .. } => {
                        out.extend(key_bytes(key, modifiers, app_cursor));
                    }
                    _ => {}
                }
            }
            if !out.is_empty() {
                self.parser.lock().unwrap().screen_mut().set_scrollback(0);
                self.write(&out);
            }
        }
        response.context_menu(|ui| {
            if ui.button(tr!("terminal.copy_selection")).clicked() {
                if let Some(t) = self.selected_text() {
                    ui.copy_text(t);
                }
                ui.close();
            }
            if ui.button(tr!("terminal.copy_all")).clicked() {
                ui.copy_text(self.text());
                ui.close();
            }
            if ui.add_enabled(self.running(), egui::Button::new(tr!("menu.paste"))).clicked() {
                // The contents will come as an event, and only to the focused console.
                response.request_focus();
                ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                ui.close();
            }
        });
        response
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The palette colors of log lines, in the order of [`monitor::LEVELS`]: red, yellow, green, blue and purple.
const LEVEL_COLORS: [u8; 5] = [1, 3, 2, 4, 5];

/// The log level of each visible row. Rows of a wrapped line have the level of the whole line.
fn row_levels(s: &mut vt100::Screen) -> Vec<Option<usize>> {
    let (rows, cols) = (s.size().0.get(), s.size().1.get());
    let view = s.scrollback();
    // The first visible row may continue a line that begins above it, at most one screen higher.
    s.set_scrollback(view + rows as usize);
    let above = (s.scrollback() - view) as u16;
    let mut all: Vec<(String, bool)> = s.rows(0, cols).zip(0..above).map(|(text, r)| (text, s.row_wrapped(r))).collect();
    s.set_scrollback(view);
    all.extend(s.rows(0, cols).zip(0..rows).map(|(text, r)| (text, s.row_wrapped(r))));
    let mut out = Vec::with_capacity(all.len());
    for line in all.split_inclusive(|(_, wrapped)| !wrapped) {
        let text: String = line.iter().map(|(text, _)| text.as_str()).collect();
        out.resize(out.len() + line.len(), monitor::line_level(&text));
    }
    out.split_off(above as usize)
}

fn clear_screen(s: &mut vt100::Screen, keep_line: bool) {
    s.set_scrollback(0);
    let (row, col) = s.cursor_position();
    let seq = if keep_line {
        // A long command may take several wrapped rows.
        let first = (0..row).rev().take_while(|r| s.row_wrapped(*r)).last().unwrap_or(row);
        if first > 0 { format!("\x1b[{first}S\x1b[{};{}H", row - first + 1, col + 1) } else { String::new() }
    } else {
        format!("\x1b[m\x1b[H\x1b[2J{}", s.attributes_formatted())
    };
    // A separate parser, because the proper one may be in the middle of a control sequence.
    let (rows, cols) = s.size();
    let mut p = vt100::Parser::new(rows, cols, SCROLLBACK);
    *p.screen_mut() = s.clone();
    p.process(seq.as_bytes());
    p.screen_mut().clear_scrollback();
    *s = p.screen().clone();
}

/// Lays out the history and the screen anew for a different width; `vt100` itself only cuts the rows.
fn reflow(s: &mut vt100::Screen, rows: u16, cols: u16) -> vt100::Screen {
    use std::fmt::Write;
    let view = s.scrollback();
    let len = s.scrollback_len();
    let height = s.size().0.get() as usize;
    let (cur_row, cur_col) = s.cursor_position();
    let cursor = len + cur_row as usize;

    // Logical lines: rows joined where the terminal wrapped them. Each is a text and a width.
    let mut lines: Vec<(String, usize)> = vec![];
    let mut at = (0, 0);
    let mut last_used = 0;
    let mut joined = false;
    let mut style = String::new();
    let mut row = 0;
    while row < len + height {
        let top = row.min(len);
        s.set_scrollback(len - top);
        for r in (row - top)..height {
            if !joined {
                lines.push((String::new(), 0));
            }
            let index = lines.len() - 1;
            let line = &mut lines[index];
            let r = r as u16;
            let used = |c: &vt100::Cell| c.has_contents() || c.bgcolor() != vt100::Color::Default || c.inverse();
            let mut end = (0..).map_while(|c| s.cell(r, c)).enumerate()
                .filter(|(_, c)| used(c) || c.is_wide_continuation())
                .last()
                .map_or(0, |(i, _)| i + 1);
            if row == cursor {
                end = end.max(cur_col as usize);
                at = (index, line.1 + cur_col as usize);
            }
            if end > 0 || row == cursor {
                last_used = index;
            }
            for c in 0..end {
                let Some(cell) = s.cell(r, c as u16) else {
                    line.0.push(' ');
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let new = sgr(cell);
                if new != style {
                    line.0.push_str(&new);
                    style = new;
                }
                line.0.push_str(if cell.has_contents() { cell.contents() } else { " " });
            }
            line.1 += end;
            joined = s.row_wrapped(r);
            row += 1;
        }
    }
    lines.truncate(last_used + 1);

    let mut p = vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK);
    for (i, (text, _)) in lines.iter().enumerate() {
        if i > 0 {
            p.process(b"\r\n");
        }
        p.process(text.as_bytes());
    }
    let mut end = String::new();
    // A cursor at the very end of the text is already in the right place.
    if at != (last_used, lines[last_used].1) {
        let width = cols as usize;
        let height = |l: &(String, usize)| l.1.div_ceil(width).max(1);
        let own = (at.1 / width).min(height(&lines[at.0]) - 1);
        let up = lines[at.0..].iter().map(height).sum::<usize>() - 1 - own;
        if up > 0 {
            let _ = write!(end, "\x1b[{up}A");
        }
        let _ = write!(end, "\x1b[{}G", (at.1 - own * width).min(width - 1) + 1);
    }
    end += &s.attributes_formatted();
    end += &s.input_mode_formatted();
    if s.hide_cursor() {
        end += "\x1b[?25l";
    }
    p.process(end.as_bytes());
    // A view scrolled up stays more or less in the same place.
    let new_len = p.screen().scrollback_len();
    p.screen_mut().set_scrollback((view * new_len).checked_div(len).unwrap_or(0));
    p.screen().clone()
}

/// A sequence that sets the look of a cell.
fn sgr(c: &vt100::Cell) -> String {
    let mut out = "\x1b[0".to_owned();
    for (on, code) in [(c.bold(), ";1"), (c.dim(), ";2"), (c.italic(), ";3"), (c.underline(), ";4"), (c.inverse(), ";7")] {
        if on {
            out += code;
        }
    }
    for (color, base) in [(c.fgcolor(), 38), (c.bgcolor(), 48)] {
        match color {
            vt100::Color::Default => {}
            vt100::Color::Idx(i) => out += &format!(";{base};5;{i}"),
            vt100::Color::Rgb(r, g, b) => out += &format!(";{base};2;{r};{g};{b}"),
        }
    }
    out + "m"
}

/// The text between two places: (absolute line, column). A wide character takes two columns, so the columns are not characters.
fn text_between(s: &mut vt100::Screen, a: (usize, u16), b: (usize, u16)) -> String {
    let width = s.size().1.get();
    let mut out = if a.0 == b.0 {
        columns(s, a.0, a.0 + 1, a.1..b.1)
    } else {
        let mut all = columns(s, a.0, a.0 + 1, a.1..width);
        all.extend(lines(s, a.0 + 1, b.0));
        all.extend(columns(s, b.0, b.0 + 1, 0..b.1));
        all
    };
    out.iter_mut().for_each(|l| l.truncate(l.trim_end().len()));
    out.join("\n")
}

/// Lines with absolute numbers (0 = the oldest in the history).
fn lines(s: &mut vt100::Screen, from: usize, to: usize) -> Vec<String> {
    let width = s.size().1.get();
    columns(s, from, to, 0..width)
}

/// Like [`lines`], but only the given columns.
fn columns(s: &mut vt100::Screen, from: usize, to: usize, cols: std::ops::Range<u16>) -> Vec<String> {
    let saved = s.scrollback();
    let len = s.scrollback_len();
    let rows = s.size().0.get() as usize;
    let mut out = vec![];
    let mut line = from;
    while line < to && line < len + rows {
        let top = line.min(len);
        s.set_scrollback(len - top);
        let skip = line - top;
        let take = (to - line).min(rows - skip);
        out.extend(s.rows(cols.start, cols.end.saturating_sub(cols.start)).skip(skip).take(take));
        line += take;
    }
    s.set_scrollback(saved);
    out
}

fn cell_style(c: &vt100::Cell, fg: Color32, bg: Color32, dark: bool) -> (Color32, Color32) {
    let mut f = match c.fgcolor() {
        vt100::Color::Idx(i) if c.bold() && i < 8 => palette(i + 8, dark),
        other => convert(other, fg, dark),
    };
    let mut b = convert(c.bgcolor(), bg, dark);
    if c.inverse() {
        std::mem::swap(&mut f, &mut b);
    }
    (if c.dim() { f.gamma_multiply(0.65) } else { f }, b)
}

fn convert(c: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => palette(i, dark),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

fn palette(i: u8, dark: bool) -> Color32 {
    const DARK: [u32; 16] = [
        0x2A2E37, 0xF07178, 0xA8D67E, 0xE5C07B, 0x82AAFF, 0xC792EA, 0x5CCFE6, 0xC8CCD4, 0x6B7484,
        0xFF8B92, 0xBFE89A, 0xFFD68A, 0xA1C0FF, 0xDDB0FF, 0x8BE5F5, 0xFFFFFF,
    ];
    const LIGHT: [u32; 16] = [
        0x24292F, 0xCF222E, 0x116329, 0x7D5600, 0x0550AE, 0x8250DF, 0x0B6E88, 0x6E7781, 0x57606A,
        0xA40E26, 0x1A7F37, 0x633C01, 0x0969DA, 0x6639BA, 0x1B7C83, 0xD0D7DE,
    ];
    let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    match i {
        0..=15 => rgb(if dark { DARK } else { LIGHT }[i as usize]),
        16..=231 => {
            let i = i - 16;
            let f = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(f(i / 36), f(i / 6 % 6), f(i % 6))
        }
        _ => Color32::from_gray(8 + (i - 232) * 10),
    }
}

fn key_bytes(key: Key, m: Modifiers, app_cursor: bool) -> Vec<u8> {
    let arrow = |c: char| match (m.ctrl, m.shift, m.alt) {
        (false, false, false) if app_cursor => format!("\x1bO{c}"),
        (false, false, false) => format!("\x1b[{c}"),
        (ctrl, shift, alt) => {
            format!("\x1b[1;{}{c}", 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl))
        }
    };
    match key {
        Key::Enter => "\r".into(),
        Key::Backspace => "\x7f".into(),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Escape => "\x1b".into(),
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::PageUp => "\x1b[5~".into(),
        Key::PageDown => "\x1b[6~".into(),
        Key::Insert => "\x1b[2~".into(),
        Key::Delete => "\x1b[3~".into(),
        _ if m.ctrl && !m.alt => {
            return match key {
                Key::OpenBracket => vec![0x1b],
                Key::Backslash => vec![0x1c],
                // Ctrl+] ends the ESP-IDF monitor.
                Key::CloseBracket => vec![0x1d],
                Key::Space => vec![0],
                _ => match key.name().as_bytes() {
                    [c @ b'A'..=b'Z'] => vec![c - b'A' + 1],
                    _ => vec![],
                },
            };
        }
        _ => return vec![],
    }
    .into_bytes()
}

pub fn strip_ansi(line: &[u8]) -> String {
    let s = String::from_utf8_lossy(line);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                Some('[') => {
                    while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
                }
                Some(']') => {
                    let end = it.find(|c| matches!(c, '\x07' | '\x1b'));
                    // The sequence may also end with `ESC \`.
                    if end == Some('\x1b') {
                        it.next_if_eq(&'\\');
                    }
                }
                // For example the choice of a character set: `ESC ( B`.
                Some(' '..='/') => {
                    while it.next().is_some_and(|c| (' '..='/').contains(&c)) {}
                }
                _ => {}
            },
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The dots of a Braille character (column 0–1, row 0–3). The fonts do not have them, and EIM draws its activity indicator with them.
fn braille_dots(text: &str) -> Option<impl Iterator<Item = (f32, f32)> + use<>> {
    let mut it = text.chars();
    let bits = it.next().map(u32::from).filter(|c| (0x2800..=0x28FF).contains(c) && it.next().is_none())? - 0x2800;
    let at = [(0., 0.), (0., 1.), (0., 2.), (1., 0.), (1., 1.), (1., 2.), (0., 3.), (1., 3.)];
    Some(at.into_iter().enumerate().filter(move |(i, _)| bits >> i & 1 == 1).map(|(_, p)| p))
}

/// The rectangles of a block character (left, top, right, bottom, as parts of the cell) and their opacity. Drawn with a font, such
/// characters would have gaps between them, so a picture made of them would have stripes.
fn block_parts(text: &str) -> Option<(f32, &'static [[f32; 4]])> {
    const UL: [f32; 4] = [0.0, 0.0, 0.5, 0.5];
    const UR: [f32; 4] = [0.5, 0.0, 1.0, 0.5];
    const LL: [f32; 4] = [0.0, 0.5, 0.5, 1.0];
    const LR: [f32; 4] = [0.5, 0.5, 1.0, 1.0];
    const FULL: &[[f32; 4]] = &[[0.0, 0.0, 1.0, 1.0]];
    let mut it = text.chars();
    let c = it.next().filter(|_| it.next().is_none())?;
    let parts: &[[f32; 4]] = match c {
        '▀' => &[[0.0, 0.0, 1.0, 0.5]],
        '▁' => &[[0.0, 0.875, 1.0, 1.0]],
        '▂' => &[[0.0, 0.75, 1.0, 1.0]],
        '▃' => &[[0.0, 0.625, 1.0, 1.0]],
        '▄' => &[[0.0, 0.5, 1.0, 1.0]],
        '▅' => &[[0.0, 0.375, 1.0, 1.0]],
        '▆' => &[[0.0, 0.25, 1.0, 1.0]],
        '▇' => &[[0.0, 0.125, 1.0, 1.0]],
        '█' => FULL,
        '▉' => &[[0.0, 0.0, 0.875, 1.0]],
        '▊' => &[[0.0, 0.0, 0.75, 1.0]],
        '▋' => &[[0.0, 0.0, 0.625, 1.0]],
        '▌' => &[[0.0, 0.0, 0.5, 1.0]],
        '▍' => &[[0.0, 0.0, 0.375, 1.0]],
        '▎' => &[[0.0, 0.0, 0.25, 1.0]],
        '▏' => &[[0.0, 0.0, 0.125, 1.0]],
        '▐' => &[[0.5, 0.0, 1.0, 1.0]],
        '░' => return Some((0.25, FULL)),
        '▒' => return Some((0.5, FULL)),
        '▓' => return Some((0.75, FULL)),
        '▔' => &[[0.0, 0.0, 1.0, 0.125]],
        '▕' => &[[0.875, 0.0, 1.0, 1.0]],
        '▖' => &[LL],
        '▗' => &[LR],
        '▘' => &[UL],
        '▙' => &[UL, LL, LR],
        '▚' => &[UL, LR],
        '▛' => &[UL, UR, LL],
        '▜' => &[UL, UR, LR],
        '▝' => &[UR],
        '▞' => &[UR, LL],
        '▟' => &[UR, LL, LR],
        _ => return None,
    };
    Some((1.0, parts))
}

/// The text without characters missing from the fonts. Claude Code draws its activity indicator with asterisks of various shapes.
fn drawable(text: &str, mut has: impl FnMut(char) -> bool) -> String {
    let stand_in = |c| match c {
        _ if has(c) => Some(c),
        // Only chooses the look of the previous character.
        '\u{FE00}'..='\u{FE0F}' => None,
        '\u{2722}'..='\u{274B}' => Some('*'),
        _ => Some('?'),
    };
    text.chars().filter_map(stand_in).collect()
}

/// Recognizes GCC messages: `file:line:column: error: message`.
pub fn parse_problem(line: &str, cwd: &Path) -> Option<Problem> {
    let (at, len, severity) = [
        (": fatal error: ", Severity::Error),
        (": error: ", Severity::Error),
        (": warning: ", Severity::Warning),
    ]
    .iter()
    .find_map(|(p, s)| line.find(p).map(|i| (i, p.len(), *s)))?;
    let mut parts = line[..at].rsplitn(3, ':');
    let last = parts.next()?.trim().parse::<usize>().ok()?;
    let mid = parts.next()?;
    let (file, line_no, col) = match (mid.trim().parse::<usize>(), parts.next()) {
        (Ok(l), Some(f)) => (f.to_owned(), l, last),
        // Without the column; on Windows the path contains the drive colon.
        (_, Some(f)) => (format!("{f}:{mid}"), last, 1),
        (_, None) => (mid.to_owned(), last, 1),
    };
    let file = Path::new(file.trim());
    let file = [cwd.join(file), cwd.join("build").join(file)].into_iter().find(|p| p.is_file())?;
    // `idf.py` gives relative paths such as `../main/x.c`.
    let file = std::fs::canonicalize(&file).map(crate::lsp::strip_verbatim).unwrap_or(file);
    Some(Problem { file, line: line_no.max(1), col: col.max(1), severity, message: line[at + len..].trim().into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_rows_have_levels() {
        let mut p = vt100::Parser::new(nz(4), nz(20), 50);
        p.process(b"E (1) a: a long line that takes three rows\r\nplain\r\nD (2) b: x\r\n12:01:02.123 V (3) tag: y\r\nW (4) c: z\r\nI (5) d: q");
        let s = p.screen_mut();
        assert_eq!(row_levels(s), [Some(4), Some(4), Some(1), Some(2)]);
        // The beginning of a line above the screen.
        for (view, want) in [(1, [Some(3), Some(4), Some(4), Some(1)]), (4, [Some(0), Some(0), None, Some(3)]), (5, [Some(0), Some(0), Some(0), None])] {
            s.set_scrollback(view);
            assert_eq!(row_levels(s), want, "{view}");
            assert_eq!(s.scrollback(), view);
        }
    }

    #[test]
    fn frames_are_drawn_with_lines() {
        let mut f = Frames::default();
        let parts: [&[u8]; 5] = [b"qx \x1b", b"(0lq\x1b[1;3", b"4mqk\x1b(", b"Bq\x1b[m", b"x"];
        let out: Vec<u8> = parts.iter().flat_map(|p| f.convert(p).into_owned()).collect();
        assert_eq!(String::from_utf8(out).unwrap(), "qx \x1b(0┌─\x1b[1;34m─┐\x1b(Bq\x1b[mx");
        assert!(matches!(f.convert(b"plain q"), Cow::Borrowed(_)));
    }

    #[test]
    fn gcc_messages() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::write(root.join("a.c"), "").unwrap();
        let raw = strip_ansi(b"\x1b[01m\x1b[K../a.c:12:5:\x1b[m\x1b[K \x1b[01;31m\x1b[Kerror: \x1b[m\x1b[Kexpected ';'\r");
        let p = parse_problem(&raw, &root).unwrap();
        assert_eq!((p.file, p.line, p.col, p.severity), (root.join("a.c"), 12, 5, Severity::Error));
        assert_eq!(p.message, "expected ';'");
        assert_eq!(parse_problem("a.c:3: warning: x", &root).unwrap().line, 3);
        assert!(parse_problem("ninja: error: loading", &root).is_none());
    }

    #[test]
    fn block_characters_are_drawn_without_a_font() {
        // All of them, and nothing else.
        for c in '\u{2570}'..='\u{25AF}' {
            let parts = block_parts(&c.to_string());
            assert_eq!(parts.is_some(), ('\u{2580}'..='\u{259F}').contains(&c), "{c}");
            assert!(parts.is_none_or(|(_, p)| p.iter().all(|[l, t, r, b]| l < r && t < b && *r <= 1.0 && *b <= 1.0)), "{c}");
        }
        assert!(block_parts("").is_none() && block_parts("██").is_none());
    }

    #[test]
    fn characters_missing_from_the_fonts_are_replaced() {
        let draw = |text: &str| drawable(text, |c| c == 'ą');
        assert_eq!(["ą", "✢", "✻", "漢", "ą\u{FE0F}"].map(draw), ["ą", "*", "*", "?", "ą"]);
    }

    #[test]
    fn terminal_codes_leave_no_characters() {
        assert_eq!(strip_ansi(b"\x1b]0;title\x07a\x1b]8;;file:///x\x1b\\b\x1b(B\x1b[mc\x1b=d\\"), "abcd\\");
    }

    #[cfg(unix)]
    #[test]
    fn runs_command_and_reports_exit() {
        let argv: Vec<String> =
            ["sh", "-c", "for i in $(seq 1 200); do echo row-$i; done; exit 3"].map(str::to_owned).into();
        let t = Terminal::spawn("test", &argv, Path::new("/"), &[], || {}).unwrap();
        let start = Instant::now();
        while t.running() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(t.exit_code(), Some(3));
        let text = t.text();
        let all: Vec<_> = text.lines().filter(|l| l.starts_with("row-")).collect();
        assert_eq!(all.len(), 200);
        assert_eq!(all[199], "row-200");
    }

    #[cfg(unix)]
    #[test]
    fn kill_stops_whole_group() {
        let argv: Vec<String> = ["sh", "-c", "sleep 100 & sleep 100"].map(str::to_owned).into();
        let mut t = Terminal::spawn("test", &argv, Path::new("/"), &[], || {}).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        t.kill();
        let start = Instant::now();
        while t.running() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!t.running());
    }

    fn all(s: &mut vt100::Screen) -> String {
        let total = s.scrollback_len() + s.size().0.get() as usize;
        lines(s, 0, total).join("\n").trim_end().to_owned()
    }

    #[test]
    fn reflow_wraps_and_joins_lines() {
        let mut p = vt100::Parser::new(nz(3), nz(10), 100);
        p.process(b"start\r\n\r\n\x1b[31mabcdefghijklmno\x1b[0m\r\nkoniec\r\n$ ");
        let before = all(p.screen_mut());
        let mut narrow = reflow(p.screen_mut(), 3, 6);
        assert_eq!(all(&mut narrow), "start\n\nabcdef\nghijkl\nmno\nkoniec\n$");
        assert_eq!(narrow.cursor_position(), (2, 2));
        let mut wide = reflow(&mut narrow, 4, 20);
        assert_eq!(all(&mut wide), "start\n\nabcdefghijklmno\nkoniec\n$");
        assert_eq!(wide.cell(1, 14).unwrap().fgcolor(), vt100::Color::Idx(1));
        assert_eq!(wide.cell(2, 0).unwrap().fgcolor(), vt100::Color::Default);
        assert_eq!(all(&mut reflow(&mut wide, 3, 10)), before);
    }

    #[test]
    fn reflow_keeps_cursor_and_modes() {
        let mut p = vt100::Parser::new(nz(5), nz(10), 100);
        p.process("zażółć\r\n0123456789abc\x1b[2D\x1b[?2004h\x1b[?25l\x1b[32m".as_bytes());
        let s = reflow(p.screen_mut(), 5, 5);
        // The character “b” of the logical line has the index 11, i.e. the third row of this line and column 1.
        assert_eq!(s.cell(4, 1).unwrap().contents(), "b");
        assert_eq!(s.cursor_position(), (4, 1));
        assert!(s.bracketed_paste() && s.hide_cursor());
        assert_eq!(s.fgcolor(), vt100::Color::Idx(2));
        // An empty screen and extreme sizes must not crash the program.
        let mut empty = vt100::Parser::new(nz(2), nz(10), 100);
        assert_eq!(all(&mut reflow(empty.screen_mut(), 2, 1000)), "");
    }

    #[test]
    fn reflow_of_long_history_is_quick() {
        let mut p = vt100::Parser::new(nz(30), nz(120), SCROLLBACK);
        for i in 0..SCROLLBACK {
            p.process(format!("\x1b[32m[{i}]\x1b[0m {}\r\n", "x".repeat(90)).as_bytes());
        }
        let start = Instant::now();
        let s = reflow(p.screen_mut(), 30, 119);
        println!("{:?}", start.elapsed());
        assert!(s.scrollback_len() > 9_000);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn clear_empties_screen_and_history() {
        let mut p = vt100::Parser::new(nz(4), nz(10), 100);
        for i in 0..20 {
            p.process(format!("row {i}\r\n").as_bytes());
        }
        p.process(b"$ abcdefghijkl");
        let mut prompt = p.screen().clone();
        clear_screen(&mut prompt, true);
        assert_eq!((all(&mut prompt).as_str(), prompt.scrollback_len()), ("$ abcdefgh\nijkl", 0));
        assert_eq!(prompt.cursor_position(), (1, 4));
        clear_screen(p.screen_mut(), false);
        assert_eq!((all(p.screen_mut()).as_str(), p.screen().scrollback_len()), ("", 0));
        assert_eq!(p.screen().cursor_position(), (0, 0));
    }

    /// The `clear` command in a real shell erases the history too.
    #[cfg(unix)]
    #[test]
    fn clear_command_works() {
        let t = Terminal::spawn("test", &["/bin/sh".to_owned()], Path::new("/"), &[], || {}).unwrap();
        let until = |what: &str, ok: &dyn Fn(&str) -> bool| {
            let start = Instant::now();
            while !ok(&t.text()) {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}: {}", t.text());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        t.write(b"seq 1000 1100\r");
        until("output", &|x| x.contains("1100\n"));
        t.write(b"clear\r");
        until("clear", &|x| !x.contains("10") && !x.contains("clear"));
        t.write(b"echo $((40+2))\r");
        // The prompt may appear only after the command is typed: “$ 42”.
        until("further work", &|x| x.contains("42"));
    }

    #[test]
    fn selection_counts_columns() {
        let mut p = vt100::Parser::new(nz(2), nz(10), 100);
        p.process("old\r\n漢字abc\r\nend".as_bytes());
        let s = p.screen_mut();
        // Each of the first two characters takes two columns.
        assert_eq!(text_between(s, (1, 4), (1, 6)), "ab");
        assert_eq!(text_between(s, (1, 2), (2, 2)), "字abc\nen");
        assert_eq!(text_between(s, (0, 1), (2, 1)), "ld\n漢字abc\ne");
    }

    #[test]
    fn braille_is_drawn_as_dots() {
        let dots = |s: &str| braille_dots(s).map(|d| d.collect::<Vec<_>>());
        assert_eq!(dots("⠙"), Some(vec![(0., 0.), (1., 0.), (1., 1.)]));
        assert_eq!(dots("\u{28ff}").unwrap().len(), 8);
        assert_eq!((dots("a"), dots(""), dots("⠙⠙")), (None, None, None));
    }

    #[test]
    fn keys() {
        assert_eq!(key_bytes(Key::CloseBracket, Modifiers::CTRL, false), [0x1d]);
        assert_eq!(key_bytes(Key::T, Modifiers::CTRL, false), [20]);
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, true), b"\x1bOA");
        assert!(key_bytes(Key::A, Modifiers::NONE, false).is_empty());
    }
}
