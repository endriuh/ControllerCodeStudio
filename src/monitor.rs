//! The serial monitor log: time at the lines, a level and tag filter, writing to a file.
//!
//! [`Log`] stands between the program and the terminal screen. It remembers the lines unchanged, so after a filter change the screen is
//! made anew from [`Log::replay`].

use chrono::{DateTime, Local};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The number of lines we remember; the terminal history has the same limit.
pub const MAX_LINES: usize = 10_000;
const MAX_LINE: usize = 8192;

/// ESP-IDF log levels, starting with the most important.
pub const LEVELS: [char; 5] = ['E', 'W', 'I', 'D', 'V'];

/// The number of columns taken by the time with its space.
const TIME_WIDTH: usize = 13;

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Time before every line.
    pub time: bool,
    /// Visible levels, in the order of [`LEVELS`].
    pub levels: [bool; 5],
    /// Parts of tags separated by commas; an empty text means all of them.
    pub tags: String,
}

impl Default for Options {
    fn default() -> Self {
        Self { time: false, levels: [true; 5], tags: String::new() }
    }
}

#[derive(Clone)]
struct Line {
    time: DateTime<Local>,
    /// It comes from the board and not from the earlier build or flashing.
    board: bool,
    bytes: Vec<u8>,
}

impl Line {
    fn text(&self) -> String {
        crate::terminal::strip_ansi(&self.bytes)
    }

    fn complete(&self) -> bool {
        self.bytes.last() == Some(&b'\n')
    }

    /// A line of the log file.
    fn saved(&self) -> String {
        format!("{}  {}\n", self.time.format("%Y-%m-%d %H:%M:%S%.3f"), self.text().trim_end_matches('\n'))
    }
}

#[derive(Default)]
pub struct Log {
    options: Options,
    /// Tags from `options`, in lowercase.
    tags: Vec<String>,
    lines: VecDeque<Line>,
    /// Whether the last, unfinished line is visible. `None`: not known yet.
    shown: Option<bool>,
    /// The monitor has started, so the following lines are from the board.
    board: bool,
    saving: Option<(PathBuf, Sender<String>)>,
    /// The task has ended, so there will be no new lines.
    finished: bool,
}

/// The `idf.py` line after which the output of the board starts.
pub fn starts_monitor(line: &str) -> bool {
    line.trim() == "Executing action: monitor"
}

/// The level (an index in [`LEVELS`]) and the tag of a line `I (123) tag: message`. The time in parentheses may be missing.
fn header(text: &str) -> Option<(usize, &str)> {
    let level = LEVELS.iter().position(|l| text.starts_with(*l))?;
    let rest = text[1..].strip_prefix(' ')?;
    match rest.strip_prefix('(') {
        Some(r) => Some((level, r.split_once(") ")?.1.split_once(": ")?.0)),
        // Without the time the beginning of an ordinary sentence looks similar, so the tag must be a single word.
        None => rest.split_once(": ").filter(|(tag, _)| !tag.is_empty() && !tag.contains(' ')).map(|(tag, _)| (level, tag)),
    }
}

/// The level (an index in [`LEVELS`]) of a line on the screen, also with the time from [`Log`] before it.
pub fn line_level(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let timed = b.len() > TIME_WIDTH && [(2, b':'), (5, b':'), (8, b'.'), (12, b' ')].iter().all(|(i, c)| b[*i] == *c);
    header(if timed { text.get(TIME_WIDTH..)? } else { text }).map(|(level, _)| level)
}

/// Unfinished text may still turn out to be the beginning of a log line.
fn may_be_header(text: &str) -> bool {
    let mut c = text.chars();
    c.next().is_none_or(|c| LEVELS.contains(&c)) && c.next().is_none_or(|c| c == ' ')
}

/// Messages of the monitor itself and program crashes are visible with every tag.
fn important(text: &str) -> bool {
    ["---", "Guru Meditation Error", "Backtrace:", "abort() was called", "assert failed:"].iter().any(|p| text.starts_with(p))
}

impl Log {
    pub fn new(options: Options) -> Self {
        let mut log = Self::default();
        log.set_options(options);
        log
    }

    /// The log of a monitor started again: it begins with the lines of this one.
    pub fn resumed(&self) -> Self {
        Self { lines: self.lines.clone(), ..Self::new(self.options.clone()) }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    pub fn set_options(&mut self, options: Options) {
        self.tags = options.tags.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
        self.options = options;
    }

    /// Whether the line is visible; `None` when its continuation must be waited for.
    fn visible(&self, line: &Line) -> Option<bool> {
        let all = self.tags.is_empty() && self.options.levels == [true; 5];
        if !line.board || (all && !self.options.time) {
            return Some(true);
        }
        let (text, complete) = (line.text(), line.complete());
        // A program with its own console waits for the terminal's answer before it prints anything.
        if !complete && line.bytes.windows(4).any(|w| matches!(w, b"\x1b[5n" | b"\x1b[6n")) {
            return Some(true);
        }
        if !complete && text.is_empty() {
            return None;
        }
        if all {
            return Some(true);
        }
        if let Some((level, tag)) = header(&text) {
            let tag = tag.to_lowercase();
            return Some(self.options.levels[level] && (self.tags.is_empty() || self.tags.iter().any(|t| tag.contains(t))));
        }
        if !complete && (!self.tags.is_empty() || may_be_header(&text)) {
            return None;
        }
        Some(self.tags.is_empty() || important(&text))
    }

    /// Appends a part of a line to `out`. `first` means its beginning.
    fn draw(&self, line: &Line, part: &[u8], first: bool, out: &mut Vec<u8>) {
        if !line.board || !self.options.time {
            // A hidden line may have ended a color that will no longer be turned off.
            if first && line.board && self.options != Options::default() {
                out.extend(b"\x1b[0m");
            }
            return out.extend(part);
        }
        let mut part = part;
        if first {
            let _ = write!(out, "\x1b[0;2m{}\x1b[0m ", line.time.format("%H:%M:%S%.3f"));
            while let [b'\r', rest @ ..] = part {
                part = rest;
            }
        }
        for &b in part {
            match b {
                // A return to the beginning of the line must not overwrite the time.
                b'\r' => {
                    let _ = write!(out, "\r\x1b[{TIME_WIDTH}C");
                }
                b'\n' => out.extend(b"\r\n"),
                b => out.push(b),
            }
        }
    }

    /// Accepts the program output and returns what is to go to the screen.
    pub fn feed(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        for part in data.split_inclusive(|b| *b == b'\n') {
            let mut line = match self.lines.pop_back_if(|l| !l.complete()) {
                Some(l) => l,
                None => {
                    self.shown = None;
                    Line { time: Local::now(), board: self.board, bytes: vec![] }
                }
            };
            let before = line.bytes.len();
            let room = MAX_LINE.saturating_sub(before).min(part.len());
            line.bytes.extend(&part[..room]);
            if room < part.len() && part.ends_with(b"\n") {
                line.bytes.push(b'\n');
            }
            match self.shown {
                Some(true) => self.draw(&line, part, false, &mut out),
                Some(false) => {}
                None => {
                    self.shown = self.visible(&line);
                    if self.shown == Some(true) {
                        // The remembered line may be cut, and the whole one goes to the screen.
                        self.draw(&line, &[&line.bytes[..before], part].concat(), true, &mut out);
                    }
                }
            }
            if line.complete() {
                if !line.board {
                    self.board |= starts_monitor(&line.text());
                } else if let Some((_, file)) = &self.saving
                    && file.send(line.saved()).is_err()
                {
                    // Writing failed; the error is reported by `Writer::run`.
                    self.saving = None;
                }
            }
            self.lines.push_back(line);
            if self.lines.len() > MAX_LINES {
                self.lines.pop_front();
            }
        }
        out
    }

    /// Appends a message about the end of the task and ends writing to the file.
    pub fn finish(&mut self, message: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        if self.lines.back().is_some_and(|l| !l.complete()) {
            out = self.feed(b"\r\n");
        }
        self.board = false;
        out.extend(b"\x1b[0m");
        out.extend(self.feed(message));
        self.saving = None;
        self.finished = true;
        out
    }

    /// All remembered lines according to the current settings.
    pub fn replay(&mut self) -> Vec<u8> {
        let mut out = vec![];
        self.shown = None;
        for line in &self.lines {
            self.shown = self.visible(line);
            if self.shown == Some(true) {
                self.draw(line, &line.bytes, true, &mut out);
            }
        }
        out
    }

    /// Forgets the lines. An unfinished one stays, so that its continuation does not pretend to be a new one.
    pub fn clear(&mut self) {
        let open = self.lines.pop_back().filter(|l| !l.complete());
        self.lines.clear();
        self.lines.extend(open);
    }

    pub fn has_lines(&self) -> bool {
        self.lines.iter().any(|l| l.board)
    }

    /// The file the log is being written to now.
    pub fn saving(&self) -> Option<&Path> {
        self.saving.as_ref().map(|(path, _)| path.as_path())
    }

    /// Starts recording: the lines already there, and then every following one until the task ends. The writing is done by [`Writer::run`]
    /// in a thread.
    pub fn save(&mut self, path: PathBuf) -> Writer {
        let (tx, lines) = channel();
        let _ = tx.send(self.lines.iter().filter(|l| l.board && l.complete()).map(Line::saved).collect());
        self.saving = (!self.finished).then(|| (path.clone(), tx));
        Writer { path, lines }
    }

    pub fn stop_saving(&mut self) {
        self.saving = None;
    }
}

/// Writing the log to a file.
pub struct Writer {
    pub path: PathBuf,
    lines: Receiver<String>,
}

impl Writer {
    /// Writes until the recording ends. Every line is in the file right away, also when the program is closed suddenly.
    pub fn run(self) -> std::io::Result<()> {
        let mut file = File::create(&self.path)?;
        while let Ok(mut text) = self.lines.recv() {
            // We write lines that are already waiting together.
            text.extend(self.lines.try_iter());
            file.write_all(text.as_bytes())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &[u8] = b"Executing action: monitor\r\n";

    fn log(options: Options) -> Log {
        let mut l = Log::new(options);
        l.feed(START);
        l
    }

    fn plain(bytes: &[u8]) -> String {
        crate::terminal::strip_ansi(bytes)
    }

    fn levels(shown: &str) -> [bool; 5] {
        LEVELS.map(|l| shown.contains(l))
    }

    #[test]
    fn headers() {
        for (text, want) in [
            ("I (123) main: x", Some((2, "main"))),
            ("E (12:01:02.123) wifi:init: x", Some((0, "wifi:init"))),
            ("V nvs: x", Some((4, "nvs"))),
            ("I think so: x", None),
            ("Info: x", None),
            ("I (123) main", None),
            ("", None),
            ("żółw", None),
        ] {
            assert_eq!(header(text), want, "{text}");
            for line in [text.to_owned(), format!("12:01:02.123 {text}")] {
                assert_eq!(line_level(&line), want.map(|(level, _)| level), "{line}");
            }
        }
    }

    #[test]
    fn default_options_change_nothing() {
        let data = b"\x1b[32mI (1) a: x\r\nzwyk\x1b[0m\rly";
        assert_eq!(log(Options::default()).feed(data), data);
    }

    #[test]
    fn filters_levels_and_tags() {
        let data = b"\x1b[0;31mE (1) wifi: a\x1b[0m\r\nI (2) main: b\r\nprintf\r\n--- monitor\r\nI (3) WiFi_init: c\r\nBacktrace: 0x1\r\n";
        let shown = |options| plain(&log(options).feed(data)).lines().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            shown(Options { levels: levels("E"), ..Default::default() }),
            ["E (1) wifi: a", "printf", "--- monitor", "Backtrace: 0x1"]
        );
        assert_eq!(
            shown(Options { tags: " wifi ,".into(), ..Default::default() }),
            ["E (1) wifi: a", "--- monitor", "I (3) WiFi_init: c", "Backtrace: 0x1"]
        );
        assert_eq!(shown(Options { tags: "main,init".into(), levels: levels("I"), ..Default::default() }).len(), 4);
        // The filter does not apply to building and flashing.
        let mut before = Log::new(Options { tags: "x".into(), ..Default::default() });
        assert_eq!(before.feed(b"ninja\r\n"), b"ninja\r\n");
    }

    /// The result does not depend on how the output is split into parts, and `replay` gives the same.
    #[test]
    fn parts_and_replay_give_the_same() {
        let data = "\x1b[0;32mI (1) main: a\x1b[0m\r\nD (2) x: b\r\n\r\nI żółw\r\nesp> ".as_bytes();
        for options in [
            Options { levels: levels("I"), ..Default::default() },
            Options { tags: "main".into(), ..Default::default() },
            Options::default(),
        ] {
            let whole = log(options.clone()).feed(data);
            let mut l = log(options.clone());
            let parts: Vec<u8> = data.iter().flat_map(|b| l.feed(&[*b])).collect();
            assert_eq!(whole, parts, "{options:?}");
            assert_eq!(l.replay(), [START, &whole].concat(), "{options:?}");
        }
    }

    /// The prompt of a console on the board has no newline, and still it must be visible.
    #[test]
    fn prompt_is_shown_at_once() {
        let mut l = log(Options { levels: levels("E"), ..Default::default() });
        assert_eq!(plain(&l.feed(b"esp> ")), "esp> ");
        assert_eq!(plain(&l.feed(b"help")), "help");
        assert!(l.feed(b"\r\nI (1").is_empty() || l.shown.is_none());
        assert_eq!(plain(&l.feed(b"2) main: x\r\n")), "");
        assert!(!l.feed(b"\x1b[6n").is_empty());
    }

    #[test]
    fn time_stays_in_its_columns() {
        let mut l = log(Options { time: true, ..Default::default() });
        let mut p = vt100::Parser::new(5.try_into().unwrap(), 40.try_into().unwrap(), 10);
        p.process(&l.feed(b"\rprogr. 10%"));
        p.process(&l.feed(b"\rprogr. 20%\r\nafter\n"));
        let rows: Vec<_> = p.screen().rows(0, 40).collect();
        let time = l.lines[1].time.format("%H:%M:%S%.3f").to_string();
        assert_eq!(time.len() + 1, TIME_WIDTH);
        assert_eq!(rows[0], format!("{time} progr. 20%"));
        assert!(rows[1].ends_with(" after") && rows[1].len() == TIME_WIDTH + 5, "{rows:?}");
    }

    #[test]
    fn resumed_log_keeps_the_lines() {
        let mut old = log(Options { levels: levels("E"), ..Default::default() });
        old.feed(b"I (1) a: x\r\nE (2) a: y\r\nesp> ");
        old.finish(b"[end]\r\n");
        let mut new = old.resumed();
        // The new output is not from the board until the monitor starts.
        new.feed(b"I (1) b: build\r\n");
        new.feed(START);
        new.feed(b"I (1) a: z\r\nE (3) a: w\r\n");
        let text = plain(&new.replay());
        for (line, shown) in [("a: x", false), ("a: y", true), ("esp> ", true), ("[end]", true), ("b: build", true), ("a: z", false), ("a: w", true)] {
            assert_eq!(text.contains(line), shown, "{line}: {text}");
        }
        assert!(!new.finished && new.saving().is_none());
    }

    #[test]
    fn long_output_is_limited() {
        let mut l = log(Options::default());
        let long = [vec![b'x'; 3 * MAX_LINE], b"\r\nfinish\r\n".to_vec()].concat();
        assert!(l.feed(&long) == long);
        assert!(l.lines[1].complete() && l.lines[1].bytes.len() <= MAX_LINE + 1);
        assert_eq!(l.lines.len(), 3);
        l.feed("a\n".repeat(MAX_LINES + 5).as_bytes());
        assert_eq!(l.lines.len(), MAX_LINES);
        l.feed(b"rest");
        l.clear();
        assert_eq!(l.replay(), b"rest");
    }

    #[test]
    fn saves_whole_log_without_colors() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("log.txt");
        let mut l = log(Options { levels: levels("E"), ..Default::default() });
        l.feed(b"\x1b[32mI (1) main: a\x1b[0m\r\n");
        let writer = l.save(path.clone());
        assert_eq!(l.saving(), Some(path.as_path()));
        let thread = std::thread::spawn(|| writer.run());
        l.feed(b"E (2) main: b\r\nno newline");
        l.finish(b"\r\n[finish]\r\n");
        assert!(l.saving().is_none());
        thread.join().unwrap().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let texts: Vec<_> = text.lines().map(|l| l.split_once("  ").unwrap().1).collect();
        assert_eq!(texts, ["I (1) main: a", "E (2) main: b", "no newline"]);
        // After the task ends, the recording covers what is there and ends right away.
        l.save(path.clone()).run().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // A failed write does not interrupt the monitor.
        let mut l = log(Options::default());
        assert!(l.save(d.path().join("missing/log.txt")).run().is_err());
        assert_eq!(l.feed(b"x\r\n"), b"x\r\n");
        assert!(l.saving().is_none());
    }
}
