//! Debugger: GDB session, breakpoints, stepping, call stack and variables.

use crate::app::{App, Msg, Tab, TaskKind};
use crate::dialogs::Dialog;
use crate::idf::{self, Env, Family};
use crate::memory::{self, Memory};
use crate::mi::{self, Record, quote};
use crate::registers::{self, Lookup, Values};
use crate::probe::{self, Event, Events, Link};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// The value of the project's `debug` field meaning GDB Stub over the serial port; an empty one is the automatic choice.
pub const UART: &str = "uart";

const STUB: &str = "CONFIG_ESP_SYSTEM_GDBSTUB_RUNTIME";
const MAX_LINES: usize = 3000;
const MAX_CHILDREN: usize = 100;

/// A breakpoint; the line is counted from zero.
#[derive(Clone, Debug, PartialEq)]
pub struct Break {
    pub id: u64,
    pub path: PathBuf,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Running,
    Stopped,
    /// The session is ending, but the port is still in use.
    Ending,
}

/// What the right column of the panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DebugView {
    #[default]
    Output,
    Memory,
    Registers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Over,
    Into,
    Out,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub function: String,
    /// The file and the line from zero; code without debug information, e.g. from ROM, has neither.
    pub place: Option<(PathBuf, usize)>,
    pub address: String,
}

/// A variable or its field.
#[derive(Clone, Debug, Default)]
pub struct Var {
    /// The position in the tree, the same after the next stop.
    pub key: String,
    pub name: String,
    pub kind: String,
    /// Structures and arrays have no value, only fields.
    pub value: Option<String>,
    pub expandable: bool,
    pub children: Option<Vec<Var>>,
    /// An expression added by the user.
    pub watch: bool,
    /// The name of the object in GDB, needed for reading the fields.
    object: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Error(String),
    /// Show the place of the stop.
    Show(PathBuf, usize),
    /// Show the memory at this expression.
    Memory(String),
    Ended,
}

pub struct Config {
    pub gdb: PathBuf,
    pub elf: PathBuf,
    pub dir: PathBuf,
    pub link: Link,
    /// Start the program on the board from the beginning.
    pub reset: bool,
    /// How many breakpoints the chip can hold; `None` when OpenOCD takes care of it.
    pub limit: Option<usize>,
    /// Memory that can be read safely; an empty list means all of it.
    pub regions: Vec<memory::Region>,
}

/// What the GDB answer is for.
enum Ask {
    Nothing,
    Connect,
    Exec,
    Break(u64),
    /// A temporary breakpoint the program is to reach.
    RunTo,
    Frames,
    Variables(u64),
    Create(u64, String),
    Children(u64, String),
    /// The notation of a variable's field in C; `true` means a pointer.
    Path(u64, bool),
    Address(u64),
    Memory(u64),
    Registers(u64, memory::Region),
}

pub struct Session {
    config: Config,
    env: Env,
    events: Events,
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
    gdb: Option<Child>,
    commands: Option<Sender<String>>,
    token: u64,
    asked: HashMap<u64, Ask>,
    pub state: State,
    /// The program has already started after the session was launched; earlier stops belong to connecting.
    started: bool,
    /// A stop was requested: by the user or, with `resume`, for the time of changing breakpoints.
    interrupting: bool,
    resume: bool,
    /// The program was stopped by an error after which it cannot be resumed over UART.
    pub crashed: bool,
    /// The reason of the stop, e.g. `SIGSEGV`.
    pub reason: Option<String>,
    /// Breakpoints that are to work and their numbers in GDB; `None` when GDB has not accepted them yet.
    breaks: Vec<(Break, Option<String>)>,
    /// The GDB numbers of breakpoints removed while the program was running.
    deleted: Vec<String>,
    /// A breakpoint disabled for the time of a step, to free a place in the chip.
    parked: Option<String>,
    changed: bool,
    pub frames: Vec<Frame>,
    /// The stack comes from the current stop, not from the previous one.
    fresh: bool,
    pub frame: usize,
    pub vars: Vec<Var>,
    expanded: HashSet<String>,
    watches: Vec<String>,
    /// The number of the variable read: late answers from a previous one are skipped.
    round: u64,
    objects: Vec<String>,
    next_object: u64,
    pub memory: Memory,
    /// The number of the last memory read.
    memory_round: u64,
    pub registers: Values,
    /// The number of the last register read.
    registers_round: u64,
    /// GDB messages since the last command: the answer itself is often only “Command aborted”.
    complaints: String,
    pub lines: VecDeque<String>,
    /// The last line has no end yet.
    open_line: bool,
    effects: Vec<Effect>,
}

impl Session {
    pub fn start(config: Config, env: Env, breaks: &[Break], watches: &[String], repaint: impl Fn() + Send + Sync + 'static) -> Self {
        let mut s = Self::new(config, env, watches, repaint);
        let (link, reset, env, stop, events) = (s.config.link.clone(), s.config.reset, s.env.clone(), s.stop.clone(), s.events.clone());
        std::thread::spawn(move || probe::run(&link, reset, &env, &stop, &events));
        for b in breaks {
            s.add_break(b);
        }
        s
    }

    fn new(config: Config, env: Env, watches: &[String], repaint: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let events = Events { tx, repaint: Arc::new(repaint) };
        let stop = Arc::new(AtomicBool::new(false));
        let memory = Memory { regions: config.regions.clone(), ..Default::default() };
        Self {
            config, env, events, rx, stop, gdb: None, commands: None, token: 0, asked: HashMap::new(), state: State::Starting, started: false,
            interrupting: false, resume: false, crashed: false, reason: None, breaks: vec![], deleted: vec![], parked: None, changed: false, frames: vec![], fresh: false, frame: 0,
            vars: vec![], expanded: HashSet::new(), watches: watches.to_vec(), round: 0, objects: vec![], next_object: 0, memory, memory_round: 0, registers: Values::default(), registers_round: 0,
            complaints: String::new(), lines: VecDeque::new(), open_line: false, effects: vec![],
        }
    }

    fn ask(&mut self, command: &str, what: Ask) {
        let Some(tx) = &self.commands else { return };
        self.token += 1;
        self.asked.insert(self.token, what);
        let _ = tx.send(format!("{}{command}\n", self.token));
    }

    fn tell(&mut self, command: &str) {
        self.ask(command, Ask::Nothing);
    }

    /// Ends the session. The port is released a moment later, which [`Effect::Ended`] reports.
    pub fn stop(&mut self) {
        self.state = State::Ending;
        self.stop.store(true, Ordering::Relaxed);
        self.commands = None;
        if let Some(mut child) = self.gdb.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Ends the session and waits for the board to be released; only when closing the program.
    pub fn close(mut self) {
        self.stop();
        while let Ok(e) = self.rx.recv_timeout(Duration::from_secs(3)) {
            if matches!(e, Event::Closed) {
                break;
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Effect> {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Text(t) => self.print(&t),
                Event::Ready(port) if self.state == State::Starting => {
                    if let Err(e) = self.connect(port) {
                        self.fail(tr!("debug.gdb_failed", error = e));
                    }
                }
                Event::Gdb(r) if self.state != State::Ending => self.record(r),
                Event::GdbExited if self.state != State::Ending => self.fail(tr!("debug.gdb_exited").into()),
                Event::Failed(e) => self.fail(e),
                Event::Closed => {
                    self.stop();
                    self.effects.push(Effect::Ended);
                }
                Event::Ready(_) | Event::Gdb(_) | Event::GdbExited => {}
            }
        }
        std::mem::take(&mut self.effects)
    }

    fn fail(&mut self, error: String) {
        self.effects.push(Effect::Error(error));
        self.stop();
    }

    fn print(&mut self, text: &str) {
        for part in text.split_inclusive('\n') {
            let (line, ended) = part.strip_suffix('\n').map_or((part, false), |l| (l, true));
            match self.lines.back_mut().filter(|_| self.open_line) {
                Some(last) => last.push_str(line),
                None => self.lines.push_back(line.to_owned()),
            }
            self.open_line = !ended;
        }
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }

    pub fn clear_lines(&mut self) {
        self.lines.clear();
        self.open_line = false;
    }

    // ------------------------------------------------------------ GDB

    fn connect(&mut self, port: u16) -> std::io::Result<()> {
        let mut cmd = Command::new(&self.config.gdb);
        // Without the user's `.gdbinit`, which could change how commands work.
        cmd.args(["--interpreter=mi3", "-q", "-nx"]).arg(&self.config.elf).current_dir(&self.config.dir);
        cmd.envs(self.env.vars.iter().map(|(k, v)| (k, v))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = probe::quiet(&mut cmd).spawn()?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let (tx, commands) = channel::<String>();
        std::thread::spawn(move || {
            let Some(mut stdin) = stdin else { return };
            for c in commands {
                if stdin.write_all(c.as_bytes()).and_then(|()| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        let events = self.events.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout.expect("stdout is a pipe")).split(b'\n').map_while(Result::ok) {
                match mi::parse(String::from_utf8_lossy(&line).trim_end()) {
                    Record::Other => {}
                    r => events.send(Event::Gdb(r)),
                }
            }
            events.send(Event::GdbExited);
        });
        self.gdb = Some(child);
        self.commands = Some(tx);

        for setting in ["mi-async on", "confirm off", "pagination off", "remotetimeout 10"] {
            self.tell(&format!("-gdb-set {setting}"));
        }
        if matches!(self.config.link, Link::Uart { .. }) {
            // The stub reports a stop by the Ctrl+C character as a signal, and does not handle resuming with a signal properly.
            self.console("handle all nopass");
        } else {
            // Symbols of the program in ROM and the paths stored in the ELF file, prepared by ESP-IDF.
            for file in ["prefix_map", "symbols"] {
                let path = self.config.dir.join("build/gdbinit").join(file);
                if path.is_file() {
                    self.console(&format!("source {}", path.display()));
                }
            }
        }
        self.ask(&format!("-target-select remote 127.0.0.1:{port}"), Ask::Connect);
        Ok(())
    }

    fn console(&mut self, command: &str) {
        self.tell(&format!("-interpreter-exec console {}", quote(command)));
    }

    /// GDB has connected to the board: sets the breakpoints and lets the program run.
    pub(crate) fn connected(&mut self) {
        let jtag = matches!(self.config.link, Link::Jtag(_));
        if jtag && self.config.reset {
            self.console("monitor reset halt");
            self.console("maintenance flush register-cache");
        }
        self.send_breaks();
        // Without breakpoints the session starts at the beginning of the program. Over UART `app_main` is already running by then.
        if jtag && self.config.reset && self.breaks.is_empty() {
            self.tell("-break-insert -t app_main");
        }
        self.started = true;
        self.exec("-exec-continue");
    }

    pub(crate) fn record(&mut self, r: Record) {
        match r {
            Record::Target(t) => self.print(&t),
            Record::Log(t) => self.complaints.push_str(&t),
            Record::Exec { class, data } => match class.as_str() {
                "running" => {
                    if self.started {
                        self.state = State::Running;
                    }
                }
                "stopped" => self.stopped(&data),
                _ => {}
            },
            Record::Result { token, class, data } => {
                let Some(what) = self.asked.remove(&token) else { return };
                self.answer(what, &class, &data);
            }
            Record::Other => {}
        }
    }

    fn stopped(&mut self, data: &Value) {
        if !self.started {
            return;
        }
        let reason = data["reason"].as_str().unwrap_or_default();
        let signal = reason == "signal-received";
        let asked = std::mem::take(&mut self.interrupting) && signal;
        let resume = std::mem::take(&mut self.resume) && asked;
        self.state = State::Stopped;
        self.unpark();
        if self.changed {
            self.send_breaks();
        }
        if resume {
            return self.exec("-exec-continue");
        }
        // The stub reports a requested stop the same way as a program error, so what counts is whether we asked for it.
        self.reason = (signal && !asked).then(|| data["signal-name"].as_str().unwrap_or("?").to_owned());
        self.crashed = self.reason.is_some() && matches!(self.config.link, Link::Uart { .. });
        self.ask(&format!("-stack-list-frames 0 {}", MAX_CHILDREN - 1), Ask::Frames);
    }

    fn answer(&mut self, what: Ask, class: &str, data: &Value) {
        let error = (class == "error").then(|| data["msg"].as_str().unwrap_or("?").to_owned());
        match what {
            Ask::Nothing => {}
            Ask::Connect => match error {
                None => self.connected(),
                Some(error) => self.fail(tr!("debug.connect_failed", error)),
            },
            Ask::Exec => {
                if let Some(e) = error {
                    self.state = State::Stopped;
                    self.unpark();
                    let error = if self.complaints.contains("Cannot insert") {
                        tr!("debug.no_free_break").into()
                    } else {
                        tr!("debug.command_failed", error = if e == "Command aborted." { self.complaints.trim() } else { &e })
                    };
                    self.effects.push(Effect::Error(error));
                    // The program has not moved, so the previous stack is still true, provided there was one.
                    self.fresh = !self.frames.is_empty();
                    if !self.fresh {
                        self.ask(&format!("-stack-list-frames 0 {}", MAX_CHILDREN - 1), Ask::Frames);
                    }
                }
            }
            Ask::Break(id) => {
                let number = data["bkpt"]["number"].as_str().map(str::to_owned);
                match self.breaks.iter_mut().find(|(b, _)| b.id == id) {
                    Some((_, n)) => *n = number,
                    // In the meantime the user removed it.
                    None => {
                        if let Some(n) = number {
                            self.tell(&format!("-break-delete {n}"));
                        }
                    }
                }
            }
            Ask::RunTo => match error {
                None => self.exec("-exec-continue"),
                Some(error) => self.effects.push(Effect::Error(tr!("debug.command_failed", error))),
            },
            Ask::Frames => {
                let list = data["stack"].as_array().map(Vec::as_slice).unwrap_or_default();
                self.frames = list.iter().map(frame).collect();
                self.fresh = true;
                self.frame = 0;
                if let Some((path, line)) = self.frames.first().and_then(|f| f.place.clone()) {
                    self.effects.push(Effect::Show(path, line));
                }
                self.read_variables();
            }
            Ask::Variables(round) if round == self.round => {
                let list = data["variables"].as_array().map(Vec::as_slice).unwrap_or_default();
                let mut vars: Vec<Var> = vec![];
                for v in list {
                    let text = |k: &str| v[k].as_str().map(str::to_owned);
                    let (name, kind, value) = (text("name").unwrap_or_default(), text("type").unwrap_or_default(), text("value"));
                    // A variable of an outer block with the same name is shadowed.
                    if vars.iter().any(|v| v.name == name) {
                        continue;
                    }
                    let expandable = value.is_none() || kind.ends_with('*') && !kind.contains("void");
                    vars.push(Var { key: format!("l:{name}"), name, kind, value, expandable, ..Default::default() });
                }
                let watches = self.vars.drain(..).filter(|v| v.watch);
                vars.extend(watches);
                self.vars = vars;
                let open: Vec<_> = self.vars.iter().filter(|v| !v.watch && self.expanded.contains(&v.key)).map(|v| v.key.clone()).collect();
                for key in open {
                    self.load(&key);
                }
            }
            Ask::Create(round, key) if round == self.round => {
                let open = self.expanded.contains(&key);
                let Some(v) = find(&mut self.vars, &key) else { return };
                if v.watch {
                    v.value = data["value"].as_str().map(str::to_owned).or(error.as_ref().map(|_| tr!("debug.no_value").into()));
                    v.kind = data["type"].as_str().unwrap_or_default().into();
                    v.expandable = data["numchild"].as_str().is_some_and(|n| n != "0");
                }
                v.object = data["name"].as_str().map(str::to_owned);
                if let Some(o) = v.object.clone() {
                    self.objects.push(o);
                    if open {
                        self.load(&key);
                    }
                } else {
                    v.children = Some(vec![]);
                }
            }
            Ask::Children(round, key) if round == self.round => {
                let Some(v) = find(&mut self.vars, &key) else { return };
                let list = data["children"].as_array().map(Vec::as_slice).unwrap_or_default();
                let mut children: Vec<Var> = list
                    .iter()
                    .map(|c| {
                        let text = |k: &str| c[k].as_str().map(str::to_owned);
                        let name = text("exp").unwrap_or_default();
                        let expandable = text("numchild").is_some_and(|n| n != "0");
                        let value = text("value").filter(|v| !expandable || !v.is_empty() && !v.starts_with(['{', '[']));
                        Var { key: format!("{key}/{name}"), name, kind: text("type").unwrap_or_default(), value, expandable, object: text("name"), ..Default::default() }
                    })
                    .collect();
                if data["has_more"].as_str() == Some("1") {
                    children.push(Var { name: "…".into(), ..Default::default() });
                }
                let open: Vec<_> = children.iter().filter(|c| self.expanded.contains(&c.key)).map(|c| c.key.clone()).collect();
                v.children = Some(children);
                for key in open {
                    self.load(&key);
                }
            }
            Ask::Path(round, pointer) if round == self.round => match (data["path_expr"].as_str(), error) {
                (Some(path), _) => self.effects.push(Effect::Memory(address_of(path, pointer))),
                (None, error) => self.effects.push(Effect::Error(tr!("debug.command_failed", error = error.as_deref().unwrap_or("?")))),
            },
            Ask::Address(round) if self.memory.pending == Some(round) => {
                self.memory.pending = None;
                let address = data["value"].as_str().and_then(memory::number);
                match address.ok_or(error) {
                    Ok(a) if self.memory.go(a) => self.read_memory(),
                    Ok(a) => self.memory.error = Some(tr!("debug.memory_outside", address = format!("0x{a:08x}"))),
                    Err(e) => self.memory.error = Some(tr!("debug.memory_expression", error = e.as_deref().unwrap_or("?"))),
                }
            }
            Ask::Memory(round) if self.memory.pending == Some(round) => {
                self.memory.pending = None;
                match error {
                    None => self.memory.read(data),
                    Some(error) => {
                        self.memory.bytes.clear();
                        self.memory.error = Some(tr!("debug.memory_failed", error));
                    }
                }
            }
            Ask::Registers(round, range) if self.registers_round == round => {
                let data = error.map_or(Ok(data), |error| Err(tr!("registers.failed", error)));
                self.registers.read(range, data);
            }
            Ask::Variables(_) | Ask::Create(..) | Ask::Children(..) | Ask::Path(..) | Ask::Address(_) | Ask::Memory(_) | Ask::Registers(..) => {}
        }
    }

    // ------------------------------------------------------------ user commands

    fn exec(&mut self, command: &str) {
        self.complaints.clear();
        self.reason = None;
        self.fresh = false;
        self.memory.stale = true;
        self.memory.pending = None;
        self.registers.stale = true;
        // From now on the answers of the interrupted read are late.
        self.registers_round += 1;
        // Right away, so that a second key press does not send another step.
        self.state = State::Running;
        self.ask(command, Ask::Exec);
    }

    /// The program is stopped and can be resumed.
    pub fn can_step(&self) -> bool {
        self.state == State::Stopped && !self.crashed
    }

    pub fn resume(&mut self) {
        if self.can_step() {
            self.exec("-exec-continue");
        }
    }

    pub fn pause(&mut self) {
        if self.state == State::Running {
            // A stop for the time of changing breakpoints becomes a stop for the user.
            self.resume = false;
            self.interrupt();
        }
    }

    fn interrupt(&mut self) {
        if !self.interrupting {
            self.interrupting = true;
            self.tell("-exec-interrupt");
        }
    }

    pub fn step(&mut self, step: Step) {
        if !self.can_step() {
            return;
        }
        // A step concerns the place where the program is stopped, not the function viewed on the stack.
        if self.frame != 0 {
            self.tell("-stack-select-frame 0");
        }
        self.park();
        self.exec(match step {
            Step::Over => "-exec-next",
            Step::Into => "-exec-step",
            Step::Out => "-exec-finish",
        });
    }

    fn is_full(&self) -> bool {
        self.config.limit.is_some_and(|l| self.breaks.len() >= l)
    }

    /// GDB ends a step with its own breakpoint. When there is no room for it, the stub reports no error and the program runs on. The
    /// breakpoint of the current line makes way for it, because that one has already been hit, and when there is none here, the first one.
    fn park(&mut self) {
        if !self.is_full() {
            return;
        }
        let here = self.frames.first().and_then(|f| f.place.as_ref());
        let at_place = |b: &Break| here.is_some_and(|(p, l)| *p == b.path && *l == b.line);
        let chosen = self.breaks.iter().find(|(b, n)| n.is_some() && at_place(b)).or(self.breaks.iter().find(|(_, n)| n.is_some()));
        if let Some(n) = chosen.and_then(|(_, n)| n.clone()) {
            self.tell(&format!("-break-disable {n}"));
            self.parked = Some(n);
        }
    }

    fn unpark(&mut self) {
        if let Some(n) = self.parked.take() {
            self.tell(&format!("-break-enable {n}"));
        }
    }

    pub fn run_to(&mut self, path: &Path, line: usize) {
        if self.can_step() && self.is_full() {
            // Reaching the cursor may take long, so no breakpoint may disappear in the meantime.
            self.effects.push(Effect::Error(tr!("debug.no_free_break").into()));
        } else if self.can_step() {
            self.ask(&format!("-break-insert -t {}", location(path, line)), Ask::RunTo);
        }
    }

    pub fn select_frame(&mut self, i: usize) {
        if self.is_fresh() && i < self.frames.len() {
            self.frame = i;
            self.tell(&format!("-stack-select-frame {i}"));
            self.read_variables();
        }
    }

    /// The program is stopped and the call stack already shows it.
    pub fn is_fresh(&self) -> bool {
        self.state == State::Stopped && self.fresh
    }

    /// All variables have been read too.
    pub fn is_ready(&self) -> bool {
        self.is_fresh() && !self.asked.values().any(|a| matches!(a, Ask::Variables(r) | Ask::Create(r, _) | Ask::Children(r, _) if *r == self.round))
    }

    /// The place selected on the call stack when the program is stopped.
    pub fn place(&self) -> Option<(&Path, usize)> {
        let f = self.frames.get(self.frame).filter(|_| self.is_fresh())?;
        f.place.as_ref().map(|(p, l)| (p.as_path(), *l))
    }

    // ------------------------------------------------------------ breakpoints

    /// Returns `false` when the chip cannot hold another breakpoint.
    pub fn add_break(&mut self, b: &Break) -> bool {
        if self.is_full() {
            return false;
        }
        self.breaks.push((b.clone(), None));
        self.breaks_changed();
        true
    }

    pub fn remove_break(&mut self, id: u64) {
        let Some(i) = self.breaks.iter().position(|(b, _)| b.id == id) else { return };
        if let (_, Some(n)) = self.breaks.remove(i) {
            // GDB accepts changes only when the program is stopped.
            if self.state == State::Stopped {
                self.tell(&format!("-break-delete {n}"));
            } else {
                self.deleted.push(n);
                self.breaks_changed();
            }
        }
    }

    pub fn has_break(&self, id: u64) -> bool {
        self.breaks.iter().any(|(b, _)| b.id == id)
    }

    fn breaks_changed(&mut self) {
        self.changed = true;
        match self.state {
            State::Stopped => self.send_breaks(),
            State::Running if !self.interrupting => {
                self.resume = true;
                self.interrupt();
            }
            _ => {}
        }
    }

    fn send_breaks(&mut self) {
        self.changed = false;
        for n in std::mem::take(&mut self.deleted) {
            self.tell(&format!("-break-delete {n}"));
        }
        let new: Vec<_> = self.breaks.iter().filter(|(b, n)| n.is_none() && !self.asked.values().any(|a| matches!(a, Ask::Break(id) if *id == b.id))).map(|(b, _)| b.clone()).collect();
        for b in new {
            // `-f`: in a file outside the program the breakpoint waits instead of being an error.
            self.ask(&format!("-break-insert -f {}", location(&b.path, b.line)), Ask::Break(b.id));
        }
    }

    // ------------------------------------------------------------ variables

    fn read_variables(&mut self) {
        self.round += 1;
        for o in std::mem::take(&mut self.objects) {
            self.tell(&format!("-var-delete {o}"));
        }
        self.ask("-stack-list-variables --simple-values", Ask::Variables(self.round));
        self.vars.retain(|v| !v.watch);
        for w in self.watches.clone() {
            self.read_watch(&w);
        }
    }

    fn read_watch(&mut self, expression: &str) {
        let key = format!("w:{expression}");
        self.vars.push(Var { key: key.clone(), name: expression.into(), watch: true, ..Default::default() });
        self.create(key, expression);
    }

    fn create(&mut self, key: String, expression: &str) {
        self.next_object += 1;
        self.ask(&format!("-var-create ccs{} * {}", self.next_object, quote(expression)), Ask::Create(self.round, key));
    }

    /// Reads the fields of a variable, creating its object in GDB first if needed.
    fn load(&mut self, key: &str) {
        let Some(v) = find(&mut self.vars, key) else { return };
        match (v.object.clone(), v.name.clone()) {
            (Some(o), _) => self.ask(&format!("-var-list-children --all-values {o} 0 {MAX_CHILDREN}"), Ask::Children(self.round, key.into())),
            (None, name) => self.create(key.into(), &name),
        }
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.expanded.contains(key)
    }

    pub fn toggle_var(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.into());
            if self.state == State::Stopped && find(&mut self.vars, key).is_some_and(|v| v.children.is_none()) {
                self.load(key);
            }
        }
    }

    // ------------------------------------------------------------ memory

    /// Selects the expression whose address is to be shown. The read is started by [`Self::refresh_memory`].
    pub fn show_memory(&mut self, expression: &str) {
        let regions = std::mem::take(&mut self.memory.regions);
        self.memory = Memory { expression: expression.trim().into(), stale: true, regions, ..Default::default() };
    }

    pub fn memory_page(&mut self, next: bool) {
        if let Some(a) = self.memory.page(next).filter(|_| self.is_fresh()) {
            self.memory.go(a);
            self.read_memory();
        }
    }

    /// Reads the memory after every stop; it is called by the memory view, so a hidden one does not slow down stepping.
    pub fn refresh_memory(&mut self) {
        if !self.is_fresh() || !self.memory.stale || self.memory.pending.is_some() || self.memory.expression.is_empty() {
            return;
        }
        if self.memory.start.is_some() {
            return self.read_memory();
        }
        self.memory.stale = false;
        self.memory_round += 1;
        self.memory.pending = Some(self.memory_round);
        let address = quote(&format!("(unsigned long)({})", self.memory.expression));
        self.ask(&format!("-data-evaluate-expression {address}"), Ask::Address(self.memory_round));
    }

    fn read_memory(&mut self) {
        let Some((start, len)) = self.memory.window() else { return };
        self.memory.stale = false;
        self.memory_round += 1;
        self.memory.pending = Some(self.memory_round);
        self.ask(&format!("-data-read-memory-bytes 0x{start:x} {len}"), Ask::Memory(self.memory_round));
    }

    /// Reads the registers of the selected peripheral after every stop; like the memory, only when they are visible.
    pub fn refresh_registers(&mut self, p: &registers::Peripheral) {
        if self.registers.base != Some(p.base) {
            self.registers = Values::new(p.base, p.ranges());
            self.registers_round += 1;
        }
        if !self.is_fresh() || !self.registers.stale {
            return;
        }
        self.registers.begin();
        self.registers_round += 1;
        for range in self.registers.ranges.clone() {
            self.ask(&format!("-data-read-memory-bytes 0x{:x} {}", range.0, range.1 - range.0), Ask::Registers(self.registers_round, range));
        }
    }

    /// Shows the memory of a variable, and for a pointer the place it points to.
    pub fn show_variable(&mut self, key: &str) {
        let Some(v) = find(&mut self.vars, key) else { return };
        let pointer = v.kind.ends_with('*');
        match v.object.clone().filter(|_| key.contains('/') && !v.watch) {
            // The field name is not enough: GDB gives the whole path to it.
            Some(o) => self.ask(&format!("-var-info-path-expression {o}"), Ask::Path(self.round, pointer)),
            None => {
                let expression = address_of(&v.name, pointer);
                self.effects.push(Effect::Memory(expression));
            }
        }
    }

    pub fn set_watches(&mut self, watches: &[String]) {
        self.vars.retain(|v| !v.watch || watches.contains(&v.name));
        let new: Vec<_> = watches.iter().filter(|w| !self.watches.contains(w)).cloned().collect();
        self.watches = watches.to_vec();
        if self.state == State::Stopped {
            for w in new {
                self.read_watch(&w);
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn location(path: &Path, line: usize) -> String {
    format!("--source {} --line {}", quote(&path.to_string_lossy()), line + 1)
}

fn address_of(expression: &str, pointer: bool) -> String {
    let simple = expression.chars().all(|c| c.is_alphanumeric() || c == '_');
    match (pointer, simple) {
        (true, _) => expression.into(),
        (false, true) => format!("&{expression}"),
        (false, false) => format!("&({expression})"),
    }
}

fn frame(v: &Value) -> Frame {
    let text = |k: &str| v[k].as_str();
    let line = text("line").and_then(|l| l.parse::<usize>().ok()).and_then(|l| l.checked_sub(1));
    Frame {
        function: text("func").unwrap_or("??").into(),
        place: text("fullname").map(PathBuf::from).zip(line),
        address: text("addr").unwrap_or_default().into(),
    }
}

fn find<'a>(vars: &'a mut [Var], key: &str) -> Option<&'a mut Var> {
    for v in vars {
        if v.key == key {
            return Some(v);
        }
        if key.strip_prefix(&v.key).is_some_and(|rest| rest.starts_with('/'))
            && let Some(found) = v.children.as_mut().and_then(|c| find(c, key))
        {
            return Some(found);
        }
    }
    None
}

// ---------------------------------------------------------------- project and settings

/// Whether the program in this configuration answers GDB over the serial port.
pub fn stub_enabled(sdkconfig: &str) -> bool {
    sdkconfig.lines().any(|l| l.strip_prefix(STUB) == Some("=y"))
}

pub fn enable_stub(sdkconfig: &str) -> String {
    let own = |l: &&str| l.strip_prefix("# ").unwrap_or(l).strip_prefix(STUB).is_some_and(|r| r.starts_with(['=', ' ']));
    let mut out: Vec<&str> = sdkconfig.lines().filter(|l| !own(l)).collect();
    let on = format!("{STUB}=y");
    out.push(&on);
    out.join("\n") + "\n"
}

/// The number of hardware breakpoints of the chip, from the ESP-IDF files.
fn hardware_breaks(idf: &Path, target: &str) -> usize {
    let caps = idf.join("components/soc").join(target).join("include/soc/soc_caps.h");
    std::fs::read_to_string(caps).ok().and_then(|t| breaks_in_caps(&t)).unwrap_or(2)
}

fn breaks_in_caps(text: &str) -> Option<usize> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("#define")?.trim_start().strip_prefix("SOC_CPU_BREAKPOINTS_NUM"))?;
    line.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// A chip connected by its built-in USB with JTAG (Espressif, `303a:1001`).
fn has_builtin_jtag() -> bool {
    serialport::available_ports().unwrap_or_default().iter().any(|p| {
        matches!(&p.port_type, serialport::SerialPortType::UsbPort(u) if (u.vid, u.pid) == (0x303a, 0x1001))
    })
}

fn gdb(env: &Env, target: &str) -> Option<PathBuf> {
    if idf::is_xtensa(target) { env.find(&format!("xtensa-{target}-elf-gdb")) } else { env.find("riscv32-esp-elf-gdb") }
}

impl App {
    /// The connection with the board: selected in the project or matched to the connected device.
    fn debug_link(&mut self) -> Result<Link, String> {
        let (Some(p), Some(env)) = (self.project.clone(), self.env.clone()) else {
            return Err(self.env_error.clone().unwrap_or(tr!("idf.env_still_loading").into()));
        };
        let boards = probe::boards(&env, &p.target);
        let board = match p.debug.as_str() {
            UART => None,
            b if boards.iter().any(|x| x == b) => Some(b.to_owned()),
            // Also when the selected probe is for a chip the project no longer uses.
            _ => boards.into_iter().find(|b| b.ends_with("-builtin.cfg")).filter(|_| has_builtin_jtag()),
        };
        if let Some(b) = board {
            return Ok(Link::Jtag(b));
        }
        let port = self.port().ok_or(tr!("task.no_port"))?;
        let config = std::fs::read_to_string(p.dir().join("sdkconfig")).unwrap_or_default();
        let baud = config.lines().find_map(|l| l.strip_prefix("CONFIG_ESP_CONSOLE_UART_BAUDRATE=")?.parse().ok()).unwrap_or(115_200);
        Ok(Link::Uart { port, baud: if p.monitor_baud > 0 { p.monitor_baud } else { baud } })
    }

    /// Resumes a stopped program, and without a session builds, flashes and starts the debugger.
    pub fn debug(&mut self) {
        if let Some(s) = &mut self.debug {
            return s.resume();
        }
        if self.family() == Family::Esp8266 {
            return self.toast(tr!("esp8266.no_debugger"), true);
        }
        if self.family() == Family::Avr {
            return self.toast(tr!("avr.no_debugger"), true);
        }
        match self.debug_ready() {
            Ok(true) => self.idf(TaskKind::Debug, tr!("debug.task"), &["flash"]),
            Ok(false) => self.dialog = Some(Dialog::GdbStub),
            Err(e) => self.toast(e, true),
        }
    }

    /// Attaches to a program already running on the board, without flashing.
    pub fn debug_attach(&mut self) {
        if self.debug.is_some() {
            return;
        }
        if let Some(t) = self.task.as_ref().filter(|t| t.term.running()) {
            if t.kind != TaskKind::Monitor {
                return self.toast(tr!("task.still_running"), true);
            }
            self.stop_task();
        }
        self.debug_next = Some(false);
    }

    /// `false` when the program does not have GDB Stub enabled yet and the board has no JTAG.
    fn debug_ready(&mut self) -> Result<bool, String> {
        Ok(match self.debug_link()? {
            Link::Jtag(_) => true,
            Link::Uart { .. } => std::fs::read_to_string(self.dir().join("sdkconfig")).is_ok_and(|t| stub_enabled(&t)),
        })
    }

    /// Enables GDB Stub in `sdkconfig` and starts debugging.
    pub fn enable_gdb_stub(&mut self) {
        let file = self.dir().join("sdkconfig");
        for d in self.docs.iter_mut().filter(|d| d.path == file) {
            d.check_disk();
            if d.conflict.is_some() || d.dirty() {
                return self.toast(tr!("app.resolve_conflict_first"), true);
            }
        }
        let changed = std::fs::read_to_string(&file).and_then(|t| {
            self.local_history().record_disk(&file, crate::history::Kind::Before);
            crate::settings::write_atomic(&file, enable_stub(&t).as_bytes())
        });
        if let Err(error) = changed {
            return self.toast(tr!("file.save_failed", file = file.display(), error), true);
        }
        for d in &mut self.docs {
            d.check_disk();
        }
        self.idf(TaskKind::Debug, tr!("debug.task"), &["flash"]);
    }

    fn start_debug(&mut self, reset: bool) {
        let link = match self.debug_link() {
            Ok(l) => l,
            Err(e) => return self.toast(e, true),
        };
        let (Some(p), Some(env)) = (self.project.clone(), self.env.clone()) else { return };
        let dir = p.dir().to_owned();
        let uart = matches!(link, Link::Uart { .. });
        // The build removes the option when the component with the stub is not part of the program.
        if uart && !std::fs::read_to_string(dir.join("sdkconfig")).is_ok_and(|t| stub_enabled(&t)) {
            return self.toast(tr!("debug.stub_missing"), true);
        }
        let about = std::fs::read_to_string(dir.join("build/project_description.json")).ok();
        let elf = about
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| Some(dir.join("build").join(v["app_elf"].as_str()?)))
            .filter(|f| f.is_file());
        let Some(elf) = elf else { return self.toast(tr!("debug.no_elf"), true) };
        let Some(gdb) = gdb(&env, &p.target) else { return self.toast(tr!("debug.no_gdb"), true) };
        let limit = uart.then(|| hardware_breaks(&env.idf, &p.target));
        let sdkconfig = std::fs::read_to_string(dir.join("sdkconfig")).unwrap_or_default();
        let regions = if uart { memory::stub_regions(&env.idf, &p.target, &elf, &sdkconfig) } else { vec![] };
        let config = Config { gdb, elf, dir, link, reset, limit, regions };
        let mut session = Session::start(config, env, &self.breaks, &self.watches, self.repainter());
        session.show_memory(&self.memory.text);
        self.debug = Some(session);
        if let Some(l) = limit.filter(|l| self.breaks.len() > *l) {
            self.toast(tr!("debug.break_limit", count = l), true);
        }
        self.open_tab(Tab::Debug);
        self.show_bottom = true;
    }

    /// Loads the register description of the project's chip if it has already been downloaded.
    pub(crate) fn find_registers(&mut self) {
        let Some(target) = self.project.as_ref().map(|p| p.target.clone()) else { return };
        if self.registers.target != target {
            self.registers = registers::View { target, ..Default::default() };
        }
        if self.registers.lookup == Lookup::Unknown {
            self.registers.lookup = Lookup::Busy;
            let (dir, target) = (self.settings.dir.clone(), self.registers.target.clone());
            self.job(move || {
                let chip = registers::load(&dir, &target);
                Msg::Registers(target, Ok(chip))
            });
        }
    }

    pub(crate) fn download_registers(&mut self) {
        self.registers.lookup = Lookup::Busy;
        self.registers.error = None;
        let (dir, target) = (self.settings.dir.clone(), self.registers.target.clone());
        self.job(move || {
            let chip = registers::download(&dir, &target);
            Msg::Registers(target, chip.map(Some))
        });
    }

    pub fn stop_debug(&mut self) {
        self.debug_next = None;
        if let Some(s) = self.debug.as_mut().filter(|s| s.state != State::Ending) {
            s.stop();
        }
    }

    /// Handles the session before every drawing.
    pub fn debug_poll(&mut self) {
        if self.debug.is_none() && !self.task_running() && let Some(reset) = self.debug_next.take() {
            self.start_debug(reset);
        }
        let effects = self.debug.as_mut().map(Session::poll).unwrap_or_default();
        for e in effects {
            match e {
                Effect::Error(e) => self.toast(e, true),
                Effect::Ended => self.debug = None,
                Effect::Show(path, line) => self.show_stop(&path, line),
                Effect::Memory(expression) => {
                    if let Some(s) = &mut self.debug {
                        s.show_memory(&expression);
                    }
                    self.memory.text = expression;
                    self.debug_view = DebugView::Memory;
                }
            }
        }
    }

    /// Opens the file with the place of the stop, provided it exists on this computer.
    pub fn show_stop(&mut self, path: &Path, line: usize) {
        if path.is_file() {
            self.goto(path, line, 0);
            if let Some(d) = self.docs.get_mut(self.active) {
                // The line already has its own background, and the brief highlight of the jump would cover it.
                d.end_flash();
            }
        }
    }

    pub fn select_frame(&mut self, i: usize) {
        let Some(s) = &mut self.debug else { return };
        s.select_frame(i);
        if let Some((path, line)) = s.place().map(|(p, l)| (p.to_owned(), l)) {
            self.show_stop(&path, line);
        }
    }

    /// Adds or removes a breakpoint in a line counted from zero.
    pub fn toggle_break(&mut self, path: &Path, line: usize) {
        // Without a debugger a breakpoint would only mislead.
        if self.family() == Family::Avr {
            return;
        }
        self.project_dirty = true;
        if let Some(i) = self.breaks.iter().position(|b| b.path == path && b.line == line) {
            let b = self.breaks.remove(i);
            if let Some(s) = &mut self.debug {
                s.remove_break(b.id);
                // The freed place is taken by a breakpoint that did not fit before.
                if let Some(next) = self.breaks.iter().find(|b| !s.has_break(b.id)) {
                    s.add_break(next);
                }
            }
            return;
        }
        self.break_id += 1;
        let b = Break { id: self.break_id, path: path.to_owned(), line };
        if let Some(s) = &mut self.debug
            && !s.add_break(&b)
        {
            let count = s.config.limit.unwrap_or(0);
            self.toast(tr!("debug.break_limit", count), true);
        }
        self.breaks.push(b);
        self.breaks.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    }

    pub fn toggle_break_at_cursor(&mut self) {
        if let Some((path, line)) = self.cursor_line() {
            self.toggle_break(&path, line);
        }
    }

    pub fn run_to_cursor(&mut self) {
        if let Some((path, line)) = self.cursor_line()
            && let Some(s) = &mut self.debug
        {
            s.run_to(&path, line);
        }
    }

    /// The code file and the line with the cursor.
    fn cursor_line(&self) -> Option<(PathBuf, usize)> {
        let d = self.doc().filter(|d| crate::symbols::is_code(&d.path))?;
        Some((d.path.clone(), d.text[..d.cursor.min(d.text.len())].matches('\n').count()))
    }

    pub fn clear_breaks(&mut self) {
        self.project_dirty = true;
        for b in std::mem::take(&mut self.breaks) {
            if let Some(s) = &mut self.debug {
                s.remove_break(b.id);
            }
        }
    }

    /// Passes the breakpoints and the place of the stop to the editor.
    pub fn mark_doc(&mut self, i: usize) {
        let d = &mut self.docs[i];
        let session = self.debug.as_ref();
        d.breaks.clear();
        d.breaks.extend(self.breaks.iter().filter(|b| b.path == d.path).map(|b| crate::editor::BreakMark {
            id: b.id,
            line: b.line,
            active: session.is_none_or(|s| s.has_break(b.id)),
        }));
        d.stopped = session.and_then(|s| s.place().filter(|(p, _)| *p == d.path).map(|(_, l)| (l, s.frame == 0)));
    }

    /// Takes from the editor the breakpoints moved together with the text.
    pub fn take_marks(&mut self, i: usize) {
        let d = &self.docs[i];
        let mut seen = HashSet::new();
        let before = self.breaks.len();
        let (mut moved, mut gone) = (false, vec![]);
        self.breaks.retain_mut(|b| {
            if b.path != d.path {
                return true;
            }
            let line = d.breaks.iter().find(|m| m.id == b.id).map(|m| m.line);
            match line.filter(|l| seen.insert(*l)) {
                Some(l) => {
                    moved |= std::mem::replace(&mut b.line, l) != l;
                    true
                }
                None => {
                    gone.push(b.id);
                    false
                }
            }
        });
        self.project_dirty |= moved || self.breaks.len() != before;
        if let Some(s) = &mut self.debug {
            for id in gone {
                s.remove_break(id);
            }
        }
    }

    pub fn add_watch(&mut self, expression: &str) {
        let e = expression.trim().to_owned();
        if !e.is_empty() && !self.watches.contains(&e) {
            self.watches.push(e);
            self.watches_changed();
        }
    }

    pub fn remove_watch(&mut self, expression: &str) {
        self.watches.retain(|w| w != expression);
        self.watches_changed();
    }

    fn watches_changed(&mut self) {
        if let Some(s) = &mut self.debug {
            s.set_watches(&self.watches);
        }
    }

    /// Breakpoints from the project file.
    pub(crate) fn load_breaks(&mut self) {
        let Some(p) = &self.project else { return };
        let all = p.breakpoints.iter().flat_map(|(f, lines)| lines.iter().map(move |l| (p.dir().join(f), *l)));
        self.breaks = all.filter(|(_, l)| *l > 0).zip(1..).map(|((path, l), id)| Break { id, path, line: l - 1 }).collect();
        self.break_id = self.breaks.len() as u64;
    }

    /// Breakpoints to save: the file relative to the project and lines counted from one.
    pub(crate) fn saved_breaks(&self, dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<usize>> {
        let mut out = std::collections::BTreeMap::<_, Vec<_>>::new();
        for b in &self.breaks {
            out.entry(b.path.strip_prefix(dir).unwrap_or(&b.path).to_owned()).or_default().push(b.line + 1);
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A session without a board: commands for GDB go to a channel, and the test gives the answers.
    pub(crate) fn session(link: Link, limit: Option<usize>, watches: &[&str]) -> (Session, Receiver<String>) {
        let config = Config { gdb: "gdb".into(), elf: "a.elf".into(), dir: "/p".into(), link, reset: true, limit, regions: vec![] };
        let watches: Vec<_> = watches.iter().map(|w| (*w).to_owned()).collect();
        let mut s = Session::new(config, Env::default(), &watches, || {});
        let (tx, rx) = channel();
        s.commands = Some(tx);
        (s, rx)
    }

    pub(crate) fn uart() -> Link {
        Link::Uart { port: "x".into(), baud: 115_200 }
    }

    fn sent(rx: &Receiver<String>) -> Vec<String> {
        rx.try_iter().map(|c| c.trim().trim_start_matches(|c: char| c.is_ascii_digit()).to_owned()).collect()
    }

    /// Answers the last command starting with `command`.
    pub(crate) fn reply(s: &mut Session, all: &[(u64, String)], command: &str, text: &str) {
        let (token, _) = all.iter().rev().find(|(_, c)| c.starts_with(command)).expect(command);
        s.record(mi::parse(&format!("{token}{text}")));
    }

    pub(crate) fn numbered(rx: &Receiver<String>) -> Vec<(u64, String)> {
        rx.try_iter()
            .map(|c| {
                let n = c.bytes().take_while(u8::is_ascii_digit).count();
                (c[..n].parse().unwrap(), c[n..].trim().to_owned())
            })
            .collect()
    }

    fn at(id: u64, line: usize) -> Break {
        Break { id, path: "/p/main/a b.c".into(), line }
    }

    #[test]
    fn breakpoints_wait_for_a_stopped_program() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        assert!(s.add_break(&at(1, 10)) && s.add_break(&at(2, 20)) && !s.add_break(&at(3, 30)));
        s.connected();
        let all = numbered(&rx);
        let commands: Vec<_> = all.iter().map(|(_, c)| c.as_str()).collect();
        assert_eq!(commands, [r#"-break-insert -f --source "/p/main/a b.c" --line 11"#, r#"-break-insert -f --source "/p/main/a b.c" --line 21"#, "-exec-continue"]);
        reply(&mut s, &all[..1], "-break", r#"^done,bkpt={number="1"}"#);
        reply(&mut s, &all[1..2], "-break", r#"^done,bkpt={number="2"}"#);
        s.record(mi::parse("*running,thread-id=\"all\""));
        // A change in a running program: a short stop that the user does not see.
        s.remove_break(1);
        assert_eq!(sent(&rx), ["-exec-interrupt"]);
        assert!(s.add_break(&at(3, 30)));
        assert!(sent(&rx).is_empty());
        s.record(mi::parse(r#"*stopped,reason="signal-received",signal-name="SIGSEGV""#));
        assert_eq!(sent(&rx), ["-break-delete 1", r#"-break-insert -f --source "/p/main/a b.c" --line 31"#, "-exec-continue"]);
        assert!(s.state == State::Running && !s.crashed);
        // A breakpoint hit during such a change really stops the program.
        s.remove_break(2);
        s.record(mi::parse(r#"*stopped,reason="breakpoint-hit",bkptno="3""#));
        assert_eq!(sent(&rx), ["-exec-interrupt", "-break-delete 2", "-stack-list-frames 0 99"]);
        assert!(s.can_step());
    }

    #[test]
    fn pause_is_not_a_crash() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        s.connected();
        s.pause();
        s.pause();
        assert_eq!(sent(&rx), ["-exec-continue", "-exec-interrupt"]);
        let stop = r#"*stopped,reason="signal-received",signal-name="SIGSEGV""#;
        s.record(mi::parse(stop));
        assert!(s.can_step() && s.reason.is_none());
        s.resume();
        s.record(mi::parse(stop));
        assert!(s.crashed && !s.can_step() && s.reason.as_deref() == Some("SIGSEGV"));
        // Over JTAG the program can be run further after an error.
        let (mut s, _rx) = session(Link::Jtag("board/x.cfg".into()), None, &[]);
        s.connected();
        s.record(mi::parse(stop));
        assert!(s.can_step() && s.reason.is_some());
    }

    #[test]
    fn jtag_starts_from_reset_and_stops_in_main_without_breakpoints() {
        let (mut s, rx) = session(Link::Jtag("board/x.cfg".into()), None, &[]);
        s.record(mi::parse("*stopped,frame={}"));
        assert_eq!(s.state, State::Starting);
        s.connected();
        let c = sent(&rx);
        assert_eq!(c, [r#"-interpreter-exec console "monitor reset halt""#, r#"-interpreter-exec console "maintenance flush register-cache""#, "-break-insert -t app_main", "-exec-continue"]);
    }

    #[test]
    fn stack_and_variables_after_a_stop() {
        let (mut s, rx) = session(uart(), Some(2), &["counter"]);
        s.connected();
        s.record(mi::parse(r#"*stopped,reason="breakpoint-hit""#));
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list", r#"^done,stack=[frame={level="0",addr="0x1",func="add",fullname="/p/main/main.c",line="11"},frame={level="1",addr="0x40",func="??"}]"#);
        assert_eq!(s.place(), Some((Path::new("/p/main/main.c"), 10)));
        assert_eq!(s.effects, [Effect::Show("/p/main/main.c".into(), 10)]);
        assert_eq!(s.frames[1].place, None);
        let all = numbered(&rx);
        reply(&mut s, &all, "-var-create", r#"^done,name="ccs1",numchild="0",value="7",type="int",has_more="0""#);
        reply(&mut s, &all, "-stack-list-variables", r#"^done,variables=[{name="p",arg="1",type="point_t *",value="0x3ffb"},{name="tab",type="int [3]"},{name="i",type="int",value="1"},{name="i",type="int",value="2"}]"#);
        let names: Vec<_> = s.vars.iter().map(|v| (v.name.as_str(), v.value.as_deref(), v.expandable)).collect();
        assert_eq!(names, [("p", Some("0x3ffb"), true), ("tab", None, true), ("i", Some("1"), false), ("counter", Some("7"), false)]);
        // Expanding: first the object, then its fields.
        s.toggle_var("l:p");
        let all = numbered(&rx);
        reply(&mut s, &all, "-var-create", r#"^done,name="ccs2",numchild="2",value="0x3ffb",type="point_t *""#);
        let all = numbered(&rx);
        let fields = r#"^done,numchild="2",children=[child={name="ccs2.x",exp="x",numchild="0",value="1",type="int"},child={name="ccs2.in",exp="in",numchild="1",value="{...}",type="in_t"}],has_more="0""#;
        reply(&mut s, &all, "-var-list-children --all-values ccs2", fields);
        let p = s.vars[0].children.clone().unwrap();
        assert_eq!((p[0].key.as_str(), p[0].value.as_deref(), p[1].expandable, p[1].value.as_deref()), ("l:p/x", Some("1"), true, None));
        // After the next stop an expanded variable reads its fields itself, and a late answer changes nothing.
        s.step(Step::Over);
        s.step(Step::Over);
        assert_eq!(sent(&rx), ["-exec-next"]);
        s.record(mi::parse(r#"*stopped,reason="end-stepping-range""#));
        let old = all;
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list", r#"^done,stack=[frame={level="0",func="add"}]"#);
        reply(&mut s, &old, "-var-list", fields);
        let all = numbered(&rx);
        assert!(all.iter().any(|(_, c)| c == "-var-delete ccs2"));
        reply(&mut s, &all, "-stack-list-variables", r#"^done,variables=[{name="p",type="point_t *",value="0x3ffb"}]"#);
        assert!(numbered(&rx).iter().any(|(_, c)| c.starts_with("-var-create") && c.ends_with(r#""p""#)));
    }

    #[test]
    fn memory_is_read_after_every_stop() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        s.memory.regions = vec![(0x3ffb_0000, 0x3ffc_0000)];
        s.connected();
        let stop = |s: &mut Session| {
            s.record(mi::parse(r#"*stopped,reason="breakpoint-hit""#));
            let all = numbered(&rx);
            reply(s, &all, "-stack-list", r#"^done,stack=[frame={level="0",func="add"}]"#);
            numbered(&rx)
        };
        s.show_memory(" tab ");
        // We do not ask a running program about memory.
        s.refresh_memory();
        assert!(!sent(&rx).iter().any(|c| c.starts_with("-data")));
        stop(&mut s);
        s.refresh_memory();
        s.refresh_memory();
        let all = numbered(&rx);
        assert_eq!(all.iter().map(|(_, c)| c.as_str()).collect::<Vec<_>>(), [r#"-data-evaluate-expression "(unsigned long)(tab)""#]);
        reply(&mut s, &all, "-data", r#"^done,value="1073414144""#);
        let all = numbered(&rx);
        assert_eq!(all[0].1, "-data-read-memory-bytes 0x3ffb0000 512");
        reply(&mut s, &all, "-data", r#"^done,memory=[{begin="0x3ffb0000",offset="0x0",end="0x3ffb0002",contents="0102"}]"#);
        assert_eq!(s.memory.bytes[..3], [Some(1), Some(2), None]);
        s.refresh_memory();
        assert!(sent(&rx).is_empty());
        // After a step the same place, and the answer to an abandoned read changes nothing.
        s.memory_page(true);
        s.step(Step::Over);
        let late = numbered(&rx);
        reply(&mut s, &late, "-data", r#"^error,msg="late""#);
        assert!(s.memory.error.is_none());
        stop(&mut s);
        s.refresh_memory();
        let all = numbered(&rx);
        assert_eq!(all[0].1, "-data-read-memory-bytes 0x3ffb0200 512");
        reply(&mut s, &all, "-data", r#"^error,msg="Unable to read memory.""#);
        assert!(s.memory.error.take().unwrap().contains("Unable to read memory."));
        // The stub does not get an address outside the memory.
        s.show_memory("0x60000000");
        s.refresh_memory();
        let all = numbered(&rx);
        reply(&mut s, &all, "-data", r#"^done,value="1610612736""#);
        assert!(sent(&rx).is_empty() && s.memory.error.as_ref().unwrap().contains("0x60000000"));
    }

    #[test]
    fn memory_of_a_variable() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        let var = |key: &str, name: &str, kind: &str| Var { key: key.into(), name: name.into(), kind: kind.into(), object: Some("ccs1".into()), ..Default::default() };
        let field = var("l:p/name", "name", "const char *");
        let watch = |e: &str, kind: &str| Var { watch: true, ..var(&format!("w:{e}"), e, kind) };
        s.vars = vec![Var { children: Some(vec![field]), ..var("l:p", "p", "point_t *") }, var("l:tab", "tab", "int [3]"), watch("a/b", "int")];
        for key in ["l:p", "l:tab", "w:a/b", "x"] {
            s.show_variable(key);
        }
        let shown = ["p", "&tab", "&(a/b)"].map(|e| Effect::Memory(e.into()));
        assert_eq!(std::mem::take(&mut s.effects), shown);
        s.show_variable("l:p/name");
        let all = numbered(&rx);
        assert_eq!(all[0].1, "-var-info-path-expression ccs1");
        reply(&mut s, &all, "-var-info", r#"^done,path_expr="(p)->name""#);
        assert_eq!(s.effects, [Effect::Memory("(p)->name".into())]);
    }

    #[test]
    fn failed_step_leaves_the_program_stopped() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        s.connected();
        s.record(mi::parse(r#"*stopped,reason="breakpoint-hit""#));
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list", r#"^done,stack=[frame={level="0",func="add"}]"#);
        s.step(Step::Out);
        let all = numbered(&rx);
        s.record(mi::parse("*running,thread-id=\"all\""));
        s.record(mi::parse(r#"&"Cannot insert breakpoint 0.\n""#));
        reply(&mut s, &all, "-exec-finish", r#"^error,msg="Command aborted.""#);
        assert!(s.can_step());
        assert_eq!(s.effects, [Effect::Error(tr!("debug.no_free_break").into())]);
    }

    #[test]
    fn step_borrows_a_breakpoint_when_the_chip_is_full() {
        let (mut s, rx) = session(uart(), Some(2), &[]);
        s.add_break(&at(1, 10));
        s.add_break(&at(2, 20));
        s.connected();
        let all = numbered(&rx);
        reply(&mut s, &all[..1], "-break", r#"^done,bkpt={number="1"}"#);
        reply(&mut s, &all[1..2], "-break", r#"^done,bkpt={number="2"}"#);
        s.record(mi::parse(r#"*stopped,reason="breakpoint-hit""#));
        let all = numbered(&rx);
        reply(&mut s, &all, "-stack-list", r#"^done,stack=[frame={level="0",func="add",fullname="/p/main/a b.c",line="21"}]"#);
        sent(&rx);
        s.run_to(Path::new("/p/main/a b.c"), 30);
        assert!(sent(&rx).is_empty() && s.effects.pop() == Some(Effect::Error(tr!("debug.no_free_break").into())));
        s.step(Step::Out);
        assert_eq!(sent(&rx), ["-break-disable 2", "-exec-finish"]);
        s.record(mi::parse(r#"*stopped,reason="function-finished""#));
        assert_eq!(sent(&rx)[0], "-break-enable 2");
        // With a free place nothing makes way.
        s.remove_break(1);
        s.step(Step::Over);
        assert!(!sent(&rx).iter().any(|c| c.starts_with("-break-disable")));
    }

    #[test]
    fn output_is_split_into_lines() {
        let (mut s, _rx) = session(uart(), None, &[]);
        for t in ["Hel", "lo\n", "esp> ", "a\n\nb"] {
            s.print(t);
        }
        assert_eq!(s.lines, ["Hello", "esp> a", "", "b"]);
    }

    #[test]
    fn stub_option_in_sdkconfig() {
        let off = "CONFIG_A=y\n# CONFIG_ESP_SYSTEM_GDBSTUB_RUNTIME is not set\n# CONFIG_ESP_SYSTEM_GDBSTUB_RUNTIMES is not set\n";
        assert!(!stub_enabled(off));
        let on = enable_stub(off);
        assert!(stub_enabled(&on) && on.contains("RUNTIMES is not set") && !on.contains("RUNTIME is not set"), "{on}");
        assert_eq!(enable_stub(&on), on);
    }

    #[test]
    fn hardware_breakpoints_from_idf_files() {
        assert_eq!(breaks_in_caps("#define SOC_X 1\n#define SOC_CPU_BREAKPOINTS_NUM             (8U)\n"), Some(8));
        assert_eq!(breaks_in_caps("#define SOC_CPU_BREAKPOINTS_NUM  2\n"), Some(2));
        assert_eq!(breaks_in_caps(""), None);
    }
}
