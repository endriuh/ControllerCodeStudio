//! Program state and logic: project, documents, tasks, clangd.

use crate::dialogs::Dialog;
use crate::code::{self, Call, Parameters};
use crate::editor::{Action, Completion, CompletionItem, Conflict, Diagnostic, Doc, Include, IncludeFix, include_at, Word};
use crate::history::{Kind, Window};
use crate::{avr, esp8266};
use crate::idf::{self, Env, Family, Installation};
use crate::import::Plan;
use crate::fixes::{self, Change, QuickFix};
use crate::lsp::{self, Client, Incoming};
use crate::project::{self, Project};
use crate::fonts::Font;
use crate::monitor::Log;
use crate::settings::{PanelTabs, Settings};
use crate::snippets;
use crate::symbols::{self, Location, word_at};
use crate::terminal::{Problem, Severity, Terminal};
use crate::workspace::Workspace;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Build,
    /// Result of reloading CMake.
    Cmake,
    Shell,
    Problems,
    Symbols,
    Search,
    Git,
    Debug,
    Ai,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    Configure,
    Build,
    Flash,
    /// Building and flashing, after which the debugger starts.
    Debug,
    Monitor,
    Menuconfig,
    Eim,
    Other,
}

pub struct Task {
    pub kind: TaskKind,
    pub term: Terminal,
    handled: bool,
    /// Interrupted by the user.
    stopped: bool,
    /// EIM did not download the files, most likely because there is no network.
    pub offline: bool,
    /// The program size after this task has already been measured.
    measured: bool,
    /// The same command, to be run again.
    again: PendingTask,
}

#[derive(Clone)]
struct PendingTask {
    kind: TaskKind,
    title: String,
    argv: Vec<String>,
    cwd: PathBuf,
    /// The serial port for the tools that `idf.py` starts without giving it to them (ESP8266_RTOS_SDK).
    port: Option<String>,
}

/// `idf.py` commands that connect to the board.
fn needs_port(command: &str) -> bool {
    command.ends_with("flash") || matches!(command, "monitor" | "efuse-summary" | "coredump-info" | "read-otadata" | "erase-otadata")
}

impl Task {
    /// The task is still running or has ended with an error. A monitor that is running or was interrupted by the user is neither.
    pub fn needs_attention(&self) -> bool {
        match self.term.exit_code() {
            None => !self.term.monitor_started(),
            Some(code) => code != 0 && !(self.stopped && self.term.monitor_started()),
        }
    }
}

/// Work for EIM that waits until it is downloaded.
#[derive(Clone, Debug, PartialEq)]
pub enum EimJob {
    Install { version: String, targets: Vec<String>, root: PathBuf },
    /// The repair of the installation from this folder.
    Fix(PathBuf),
}

/// Results of the helper threads.
pub enum Msg {
    /// Result of checking the association of `.ccsproj` files.
    Associated(Result<bool, String>),
    /// A created shortcut to the program.
    Launcher(Result<crate::launcher::Created, String>),
    FolderOpened(Result<(), String>),
    /// The monospaced fonts of the system.
    Fonts(Vec<Font>),
    /// The conversation to resume in the “AI” chat started at the given time.
    AiSession(SystemTime, crate::ai::Session),
    /// Someone started the program a second time, possibly with a project.
    SecondStart(Option<PathBuf>),
    Env(PathBuf, Result<Env, String>),
    Db(PathBuf, Result<bool, String>),
    Installs(Vec<Installation>),
    Releases(Result<Vec<idf::Release>, String>),
    Eim(Result<PathBuf, String>),
    Examples(PathBuf, Vec<PathBuf>),
    ImportPlan(PathBuf, Result<Plan, String>),
    Imported(Result<Project, String>),
    /// The `.ccsproj` file and the project files that contain the project name.
    ProjectMentions(PathBuf, Vec<crate::rename_project::Found>),
    /// The `.ccsproj` file from before renaming the project and the result.
    ProjectRenamed(PathBuf, Result<crate::rename_project::Renamed, String>),
    Picked(Pick, PathBuf),
    Search(u64, Vec<Location>),
    Headers(PathBuf, Vec<(String, Vec<String>)>),
    Nested(PathBuf, Vec<String>),
    Reach(Reach),
    /// Project files for the open file window.
    Files(PathBuf, Vec<PathBuf>),
    /// A file and its `.c`/`.h` counterpart.
    Counterpart(PathBuf, Option<PathBuf>),
    /// The file with `#include`, the header from that line and the file found for it.
    Header(PathBuf, String, Option<PathBuf>),
    Symbol(u64, Vec<Location>, Vec<Location>),
    AllReferences(u64, (Vec<Location>, Vec<Location>, Vec<Location>)),
    TextRename(String, Vec<(PathBuf, Vec<Range<usize>>)>),
    /// The new name, the changes determined by clangd and all files with the old name.
    Renamed(String, Result<Vec<RenameEdit>, String>, Vec<PathBuf>),
    Git(crate::git_ui::Reply),
    /// The port and the result of resetting the board.
    Reset(String, Result<(), String>),
    /// The monitor log file and the result of the finished recording.
    LogSaved(PathBuf, Result<(), String>),
    Size(PathBuf, Option<crate::size::Report>),
    /// Description of the chip registers; `None` when it has not been downloaded yet.
    Registers(String, Result<Option<crate::registers::Chip>, String>),
    /// Deleted files of a folder for the history window and the time of their last version.
    Deleted(PathBuf, Vec<(PathBuf, u64)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    OpenProject,
    ProjectParent,
    ImportSource,
    EspressifRoot,
    InstallRoot,
    /// The `.ccsl` file to import.
    Language,
    /// The Git patch file to create and the one to apply.
    NewPatch,
    Patch,
    /// The file for the serial monitor log.
    Log,
    /// The file for the list from the “Problems” tab.
    Problems,
    /// The `.bin` file to flash.
    Firmware,
}

/// A row of the “Problems” tab. The order of the fields is the order of sorting.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ListedProblem<'a> {
    pub severity: Severity,
    pub path: &'a Path,
    /// Counted from 0, like the column.
    pub line: usize,
    /// `None` for a problem from the code analysis: its exact position is in the open document.
    pub col: Option<usize>,
    pub message: &'a str,
}

impl ListedProblem<'_> {
    /// A line of the saved list; further lines of the message are indented.
    fn text(&self) -> String {
        let kind = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "note",
        };
        let col = self.col.map(|c| format!(":{}", c + 1)).unwrap_or_default();
        let source = if self.col.is_some() { "compiler" } else { "analysis" };
        let mut lines = self.message.trim_end().lines();
        let mut out = format!("{}:{}{col}: {kind}: {} ({source})\n", self.path.display(), self.line + 1, lines.next().unwrap_or_default());
        for l in lines {
            out += if l.is_empty() { "\n".to_owned() } else { format!("    {l}\n") }.as_str();
        }
        out
    }
}

/// Names from the headers included in the file.
pub struct Reach {
    path: PathBuf,
    /// The `#include` lines the list was made for.
    includes: Vec<String>,
    /// Sum of the versions of the other open files: included headers may be among them.
    others: i64,
    names: HashSet<String>,
    when: Instant,
}

enum Pending {
    Definition(u64),
    Declaration(u64),
    References(String),
    AllReferences(u64),
    Hover(usize),
    Parameters(egui::Id, Call),
    Occurrences(egui::Id, Word),
    Complete { doc: egui::Id, rev: i64, start: usize, include: Option<Include> },
    /// `save`: save the file after formatting.
    Format { doc: egui::Id, rev: i64, save: bool },
    Rename(String),
    /// The structure of the file in the given version.
    Structure(egui::Id, i64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Definition,
    Declaration,
    References,
    All,
}

/// A running or finished symbol search.
pub struct Lookup {
    id: u64,
    pub name: String,
    want: Want,
    origin: (PathBuf, usize),
    pub defs: Option<Vec<Location>>,
    pub decls: Option<Vec<Location>>,
    pub refs: Option<Vec<Location>>,
    /// Definitions and declarations found among the references.
    extra: (Vec<Location>, Vec<Location>),
    /// The result comes from a text search, not from clangd.
    pub textual: bool,
    /// The base class function is searched for, not the one with the given name.
    base: bool,
    pub done: bool,
    /// Collapsed lists: definitions, declarations, references. A new search shows them all.
    pub closed: [bool; 3],
}

impl Lookup {
    /// Lists to show: definitions, declarations, references. Only those that were asked for.
    pub fn lists(&self) -> [Option<&Vec<Location>>; 3] {
        let show = |want| self.want == want || self.want == Want::All;
        [
            self.defs.as_ref().filter(|_| show(Want::Definition)),
            self.decls.as_ref().filter(|_| show(Want::Declaration)),
            self.refs.as_ref().filter(|_| show(Want::References)),
        ]
    }
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub case: bool,
    pub word: bool,
    /// Only the file in the active tab instead of the whole project.
    pub in_file: bool,
    /// There was a search whose results have not been cleared.
    pub shown: bool,
    pub id: u64,
    pub running: bool,
    pub results: Vec<Location>,
    pub focus: bool,
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub focus: bool,
    pub query: String,
    pub replace: String,
    pub case: bool,
    pub matches: Vec<Range<usize>>,
    /// The key `matches` was computed for.
    pub key: Option<(egui::Id, i64, String, bool)>,
}

pub struct RenameEdit {
    pub path: PathBuf,
    /// Byte ranges in the text the change was computed for.
    pub ranges: Vec<Range<usize>>,
    pub enabled: bool,
}

pub struct Rename {
    pub old: String,
    pub new: String,
    pub semantic: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub preview: Option<Vec<RenameEdit>>,
    pub focus: bool,
    /// Files with the same name that the change determined by clangd does not cover.
    pub missed: Vec<PathBuf>,
    path: PathBuf,
    byte: usize,
}

pub struct Hover {
    pub byte: usize,
    pub pos: egui::Pos2,
    pub text: Option<String>,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: Instant,
}

pub struct App {
    pub ctx: egui::Context,
    pub settings: Settings,
    /// Languages to choose from in the settings.
    pub languages: Vec<crate::lang::Language>,
    pub installs: Vec<Installation>,
    pub icon: egui::TextureHandle,
    pub ports: Vec<String>,
    pub project: Option<Project>,
    pub docs: Vec<Doc>,
    pub active: usize,
    pub env: Option<Env>,
    pub env_error: Option<String>,
    pub env_loading: bool,
    pub task: Option<Task>,
    /// The finished task of the other of the “Console” and “CMake” tabs, so that its result does not disappear.
    other_task: Option<Task>,
    next_task: Option<PendingTask>,
    /// A board reset is in progress.
    resetting: bool,
    /// The size of the most recently built program.
    pub size: Option<crate::size::Report>,
    pub shell: Option<Terminal>,
    /// The fonts to choose from for the terminal, read when its settings are opened.
    pub fonts: Vec<Font>,
    /// The fonts given to `egui`: of the terminal and of its preview in the settings.
    installed_fonts: (Font, Font),
    /// The earlier lines for the monitor that is about to start.
    resumed_log: Option<(Log, (u16, u16))>,
    /// The assistant started in the “AI” tab.
    pub ai: Option<crate::ai::Chat>,
    pub focus_terminal: bool,
    /// Whether the MenuConfig task has its window.
    pub menuconfig_open: bool,
    pub tab: Tab,
    pub show_bottom: bool,
    /// Whether the file tree is expanded.
    pub show_tree: bool,
    pub panel_tabs: PanelTabs,
    /// The “Search” tab appears only when searching.
    pub search_open: bool,
    /// The “Git” tab appears only with the first command.
    pub git_open: bool,
    pub git: crate::git_ui::State,
    /// The “Debug” tab appears only with the first debugging session.
    pub debug_open: bool,
    pub debug: Option<crate::debug::Session>,
    /// The debugger to start when the current task ends; `true` means starting the program from the beginning.
    pub(crate) debug_next: Option<bool>,
    /// Breakpoints in the whole project, ordered by file and line.
    pub breaks: Vec<crate::debug::Break>,
    pub(crate) break_id: u64,
    /// Expressions whose values the debugger shows.
    pub watches: Vec<String>,
    pub new_watch: String,
    pub debug_view: crate::debug::DebugView,
    pub memory: crate::memory::View,
    pub registers: crate::registers::View,
    pub bottom_height: f32,
    pub tree_width: f32,
    pub start_console_height: f32,
    /// Whether the console on the start screen is expanded now. An error expands it only until the next task, and the user's choice is in
    /// the settings.
    pub show_start_console: bool,
    pub lsp: Option<Client>,
    pending: HashMap<u64, Pending>,
    /// clangd diagnostics: positions (line from 0) and message, per file.
    pub diagnostics: HashMap<PathBuf, Vec<Diagnostic>>,
    pub build_problems: Vec<Problem>,
    pub index_status: Option<String>,
    pub completion: Option<Completion>,
    /// The popup with function parameters.
    pub parameters: Option<Parameters>,
    /// The file, text version and cursor for which the popup was last checked to be up to date.
    parameters_at: Option<(egui::Id, i64, usize)>,
    /// The word whose occurrences clangd has already been asked about.
    occurrences_asked: Option<(egui::Id, Word)>,
    complete_id: u64,
    /// The project has its own naming rules in `.clang-tidy`, so the program does not judge names.
    own_names: bool,
    /// Headers found for unknown names in the file and the time of the search.
    headers: HashMap<(PathBuf, String), (Vec<String>, Instant)>,
    headers_busy: bool,
    /// Headers from subdirectories available in the file and the time they were read.
    nested: HashMap<PathBuf, (Vec<String>, Instant)>,
    nested_busy: bool,
    reach: Option<Reach>,
    reach_busy: bool,
    pub hover: Option<Hover>,
    pub lookup: Option<Lookup>,
    lookup_id: u64,
    /// Time display and filter of the serial monitor. The filter stays until the program is closed, also after the monitor is started
    /// again.
    pub monitor: crate::monitor::Options,
    pub search: Search,
    pub find: Find,
    pub rename: Option<Rename>,
    pub dialog: Option<Dialog>,
    pub toasts: Vec<Toast>,
    pub expanded: BTreeSet<PathBuf>,
    pub tree_cache: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    history: Vec<(PathBuf, usize)>,
    pub releases: Option<Result<Vec<idf::Release>, String>>,
    pub eim: Option<PathBuf>,
    /// What to do after EIM is downloaded; present only during the download.
    pub eim_next: Option<EimJob>,
    pub examples: HashMap<PathBuf, Vec<PathBuf>>,
    db_mtime: Option<SystemTime>,
    /// The modification time of `sdkconfig.h` for which clangd knows the `CONFIG_…` options.
    config_mtime: Option<SystemTime>,
    pub(crate) db_busy: bool,
    configure_on_env: bool,
    last_poll: Instant,
    pub(crate) project_dirty: bool,
    pub allow_close: bool,
    /// Until when to retry enlarging the window after opening a project.
    pub maximize_until: Option<Instant>,
    /// Whether the window is set for a project (`true`) or for the start screen; `None` before the first frame.
    pub(crate) window_for: Option<bool>,
    /// The smallest window in which the buttons of the start screen fit in one row.
    pub(crate) min_window: egui::Vec2,
    /// When the start screen was last taken back from being maximized.
    pub(crate) restored: Option<Instant>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl App {
    pub fn new(ctx: &egui::Context, settings_dir: &Path) -> Self {
        let mut settings = Settings::load(settings_dir);
        esp8266::remove_old_installer(settings_dir);
        crate::lang::install(settings_dir);
        let (languages, lang_errors) = crate::lang::start(settings_dir, &mut settings.language);
        let (tx, rx) = channel();
        let font = settings.terminal.font.clone();
        crate::fonts::install(ctx, &font, &font);
        // SVG support for file icons.
        egui_extras::install_image_loaders(ctx);
        crate::ui::apply_theme(ctx, settings.dark);
        let mut app = Self {
            ctx: ctx.clone(),
            eim: idf::find_eim(&idf::eim_dir(), settings_dir),
            show_bottom: settings.show_bottom,
            show_tree: settings.show_tree,
            panel_tabs: settings.panel_tabs,
            search_open: false,
            git_open: false,
            git: Default::default(),
            debug_open: false,
            debug: None,
            debug_next: None,
            breaks: vec![],
            break_id: 0,
            watches: vec![],
            new_watch: String::new(),
            debug_view: Default::default(),
            memory: Default::default(),
            registers: Default::default(),
            bottom_height: settings.bottom_height,
            tree_width: settings.tree_width,
            start_console_height: settings.start_console_height,
            show_start_console: settings.show_start_console,
            monitor: crate::monitor::Options { time: settings.monitor_time, ..Default::default() },
            installs: idf::discover(&settings.idf_roots),
            icon: crate::ui::load_icon(ctx),
            fonts: vec![],
            installed_fonts: (font.clone(), font),
            resumed_log: None,
            settings,
            languages,
            ports: vec![],
            project: None,
            docs: vec![],
            active: 0,
            env: None,
            env_error: None,
            env_loading: false,
            task: None,
            other_task: None,
            next_task: None,
            resetting: false,
            size: None,
            shell: None,
            ai: None,
            focus_terminal: false,
            menuconfig_open: false,
            tab: Tab::Build,
            lsp: None,
            pending: HashMap::new(),
            diagnostics: HashMap::new(),
            build_problems: vec![],
            index_status: None,
            completion: None,
            parameters: None,
            parameters_at: None,
            occurrences_asked: None,
            complete_id: 0,
            own_names: false,
            headers: HashMap::new(),
            headers_busy: false,
            nested: HashMap::new(),
            nested_busy: false,
            reach: None,
            reach_busy: false,
            hover: None,
            lookup: None,
            lookup_id: 0,
            search: Search::default(),
            find: Find::default(),
            rename: None,
            dialog: None,
            toasts: vec![],
            expanded: BTreeSet::new(),
            tree_cache: HashMap::new(),
            history: vec![],
            releases: None,
            eim_next: None,
            examples: HashMap::new(),
            db_mtime: None,
            config_mtime: None,
            db_busy: false,
            configure_on_env: false,
            last_poll: Instant::now(),
            project_dirty: false,
            allow_close: false,
            maximize_until: None,
            window_for: None,
            min_window: crate::ui::MIN_WINDOW_SIZE.into(),
            restored: None,
            tx,
            rx,
        };
        app.refresh_ports();
        let history = app.local_history();
        std::thread::spawn(move || history.clean());
        for e in lang_errors {
            app.toast(e, true);
        }
        app
    }

    pub fn job(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    /// Receives messages from further copies of the program in a thread.
    pub fn listen(&self, server: crate::instance::Server) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            server.serve(|project| {
                let sent = tx.send(Msg::SecondStart(project)).is_ok();
                ctx.request_repaint();
                sent
            });
        });
    }

    pub fn second_start(&mut self, project: Option<PathBuf>) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        let Some(path) = project else { return };
        let real = |p: &Path| std::fs::canonicalize(p).map(lsp::strip_verbatim).unwrap_or_else(|_| p.into());
        if self.project.as_ref().is_some_and(|p| real(&path) == p.file || real(&path) == p.dir()) {
            return;
        }
        // Changing the project interrupts the task, and interrupted flashing leaves the board without a program.
        if self.project.is_some() && self.task.as_ref().is_some_and(|t| t.kind != TaskKind::Monitor && t.term.running()) {
            self.toast(tr!("task.still_running"), true);
            return;
        }
        self.open_project(&path);
    }

    pub(crate) fn repainter(&self) -> impl Fn() + Send + Sync + 'static {
        let ctx = self.ctx.clone();
        move || ctx.request_repaint()
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let secs = if error { 10 } else { 4 };
        let text = text.into();
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, error, until: Instant::now() + Duration::from_secs(secs) });
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.toast(tr!("app.save_settings_failed", error = e), true);
        }
    }

    /// Console state on the current screen: the start screen or the project.
    pub fn console_shown(&mut self) -> &mut bool {
        if self.project.is_some() { &mut self.show_bottom } else { &mut self.show_start_console }
    }

    /// Collapses or expands the console at the user's request.
    pub fn toggle_console(&mut self) {
        let shown = self.console_shown();
        *shown = !*shown;
        if self.project.is_none() {
            self.settings.show_start_console = self.show_start_console;
            self.save_settings();
        }
    }

    /// Whether the bottom panel tab is visible; `None` for the console, which cannot be closed.
    fn tab_flag(&mut self, tab: Tab) -> Option<&mut bool> {
        match tab {
            Tab::Build => None,
            Tab::Cmake => Some(&mut self.panel_tabs.cmake),
            Tab::Shell => Some(&mut self.panel_tabs.terminal),
            Tab::Problems => Some(&mut self.panel_tabs.problems),
            Tab::Symbols => Some(&mut self.panel_tabs.symbols),
            Tab::Search => Some(&mut self.search_open),
            Tab::Git => Some(&mut self.git_open),
            Tab::Debug => Some(&mut self.debug_open),
            Tab::Ai => Some(&mut self.panel_tabs.ai),
        }
    }

    pub fn tab_open(&mut self, tab: Tab) -> bool {
        self.tab_flag(tab).is_none_or(|on| *on)
    }

    /// Switches to a tab, restoring it first if it was closed.
    pub fn open_tab(&mut self, tab: Tab) {
        if let Some(on) = self.tab_flag(tab) {
            *on = true;
        }
        self.tab = tab;
    }

    /// Closes a tab. The terminal keeps running in the background, so as not to interrupt the program started in it.
    pub fn close_tab(&mut self, tab: Tab) {
        let Some(on) = self.tab_flag(tab) else { return };
        *on = false;
        if self.tab == tab {
            self.tab = Tab::Build;
        }
    }

    /// Saves the panel state right after a change, so that it survives a restart.
    pub fn store_panels(&mut self) {
        let s = &mut self.settings;
        let now = (self.show_bottom, self.show_tree, self.panel_tabs, self.bottom_height, self.tree_width, self.start_console_height);
        if (s.show_bottom, s.show_tree, s.panel_tabs, s.bottom_height, s.tree_width, s.start_console_height) != now {
            (s.show_bottom, s.show_tree, s.panel_tabs, s.bottom_height, s.tree_width, s.start_console_height) = now;
            self.save_settings();
        }
    }

    /// Imports a language and selects it in the open settings.
    pub fn import_language(&mut self, from: &Path) {
        let dir = self.settings.dir.clone();
        let lang = match crate::lang::import(&dir, from) {
            Ok(l) => l,
            Err(error) => return self.toast(tr!("lang.bad_file", file = from.display(), error), true),
        };
        self.languages = crate::lang::available(&dir).0;
        if lang.code == self.settings.language {
            crate::lang::set(&dir, &lang.code);
        }
        if let Some(Dialog::Settings(w)) = &mut self.dialog {
            w.options.language = lang.code;
        }
        self.toast(tr!("lang.imported", name = lang.name), false);
    }

    pub fn refresh_ports(&mut self) {
        self.ports = serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.port_name)
            // Linux also reports the built-in ports of the motherboard, which are not ESP chips.
            .filter(|p| !p.contains("ttyS"))
            .collect();
        self.ports.sort();
    }

    /// The file selection window runs in the background so as not to block drawing.
    pub fn pick(&self, what: Pick, start: &Path) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_directory(if start.is_dir() { start } else { Path::new("/") });
        let firmware: &[&str] = if self.family() == Family::Avr { &["hex", "bin", "elf"] } else { &["bin"] };
        let future: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>> = match what {
            Pick::OpenProject => Box::pin(dialog.set_title(tr!("pick.open_project")).pick_folder()),
            Pick::ProjectParent => Box::pin(dialog.set_title(tr!("pick.project_parent")).pick_folder()),
            Pick::ImportSource => Box::pin(dialog.set_title(tr!("pick.import_source")).pick_folder()),
            Pick::EspressifRoot => {
                Box::pin(dialog.set_title(tr!("pick.espressif")).pick_folder())
            }
            Pick::InstallRoot => Box::pin(dialog.set_title(tr!("pick.install_root")).pick_folder()),
            Pick::Language => {
                Box::pin(dialog.set_title(tr!("pick.language")).add_filter("CCSL", &["ccsl"]).pick_file())
            }
            Pick::Firmware => Box::pin(dialog.set_title(tr!("flash_file.pick")).add_filter("BIN", firmware).pick_file()),
            Pick::NewPatch => Box::pin(dialog.set_title(tr!("git.create_patch")).set_file_name("changes.patch").save_file()),
            Pick::Patch => Box::pin(dialog.set_title(tr!("git.apply_patch")).pick_file()),
            Pick::Log => {
                let name = chrono::Local::now().format("monitor-%Y-%m-%d-%H%M%S.log").to_string();
                Box::pin(dialog.set_title(tr!("monitor.save_title")).set_file_name(name).save_file())
            }
            Pick::Problems => {
                let name = chrono::Local::now().format("problems-%Y-%m-%d-%H%M%S.log").to_string();
                Box::pin(dialog.set_title(tr!("problems.save_title")).set_file_name(name).save_file())
            }
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            if let Some(f) = pollster::block_on(future) {
                let _ = tx.send(Msg::Picked(what, f.path().to_owned()));
                ctx.request_repaint();
            }
        });
    }

    // ------------------------------------------------------------ project

    pub fn open_project(&mut self, path: &Path) -> bool {
        let path = std::fs::canonicalize(path).map(lsp::strip_verbatim).unwrap_or_else(|_| path.into());
        match Project::open(&path) {
            Ok(p) => self.set_project(p, false),
            Err(e) => {
                self.toast(e, true);
                false
            }
        }
    }

    /// Sets the project as open. `configure` starts the configuration right away (new project).
    pub fn set_project(&mut self, mut p: Project, configure: bool) -> bool {
        if !self.close_project() {
            return false;
        }
        // A canonical path, because CMake and clangd use such paths.
        if let Ok(f) = std::fs::canonicalize(&p.file) {
            p.file = lsp::strip_verbatim(f);
        }
        self.settings.add_recent(&p.name, &p.file);
        self.settings.recent[0].target.clone_from(&p.target);
        self.save_settings();
        let dir = p.dir().to_owned();
        self.expanded = [p.file.clone(), dir.clone(), dir.join("main")].into();
        let open = Workspace::load(&self.settings.dir, &p.file).unwrap_or_else(|| {
            // For example a project downloaded from a repository.
            let files = if p.open_files.is_empty() { project::main_source(&dir).into_iter().collect() } else { p.open_files.clone() };
            Workspace::new(files, p.active_file.clone())
        });
        self.project = Some(p);
        self.load_breaks();
        self.git_refresh();
        for f in open.open_files {
            let f = dir.join(f);
            if f.is_file() {
                self.open_file(&f);
            }
        }
        if let Some(i) = open.active_file.and_then(|a| self.docs.iter().position(|d| d.path == dir.join(&a))) {
            self.active = i;
        }
        self.maximize_until = Some(Instant::now() + Duration::from_secs(2));
        self.configure_on_env = configure;
        self.db_mtime = None;
        self.load_env();
        true
    }

    /// Saves and closes the project. Returns `false` when there are changes that could not be saved.
    pub fn close_project(&mut self) -> bool {
        if self.project.is_none() {
            return true;
        }
        if !self.save_all() {
            self.toast(tr!("app.project_stays_open"), true);
            return false;
        }
        self.store_project();
        self.project = None;
        self.docs.clear();
        self.active = 0;
        self.stop_lsp();
        self.task = None;
        self.other_task = None;
        self.menuconfig_open = false;
        self.next_task = None;
        self.size = None;
        self.shell = None;
        self.ai = None;
        self.env = None;
        self.env_error = None;
        self.env_loading = false;
        self.build_problems.clear();
        self.lookup = None;
        self.search = Search::default();
        self.close_tab(Tab::Search);
        self.close_tab(Tab::Git);
        self.close_tab(Tab::Debug);
        self.debug = None;
        self.debug_next = None;
        self.breaks.clear();
        self.watches.clear();
        self.debug_view = Default::default();
        self.memory = Default::default();
        self.registers = Default::default();
        self.git = Default::default();
        self.find = Find::default();
        self.rename = None;
        self.tree_cache.clear();
        self.history.clear();
        true
    }

    pub fn store_project(&mut self) {
        let dir = self.dir();
        let breakpoints = self.saved_breaks(&dir);
        let Some(p) = &mut self.project else { return };
        p.breakpoints = breakpoints;
        let rel = |d: &Doc| d.path.strip_prefix(&dir).unwrap_or(&d.path).to_owned();
        let open = Workspace::new(self.docs.iter().map(rel).collect(), self.docs.get(self.active).map(rel));
        self.project_dirty = false;
        let opened = open.save(&self.settings.dir, &p.file).map_err(|e| tr!("app.save_settings_failed", error = e));
        for e in [p.save(), opened].into_iter().filter_map(Result::err) {
            self.toast(e, true);
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.project.as_ref().map(|p| p.dir().to_owned()).unwrap_or_default()
    }

    pub fn installation(&self) -> Option<&Installation> {
        let find = |p: &PathBuf| self.installs.iter().find(|i| i.path == *p);
        let wanted = self.project.as_ref().and_then(|p| p.idf_path.as_ref());
        match wanted {
            // We do not silently replace the version selected in the project.
            Some(p) => find(p),
            None => self.default_installation(self.family()),
        }
    }

    /// The chip family of the open project.
    pub fn family(&self) -> Family {
        self.project.as_ref().map(Project::family).unwrap_or_default()
    }

    /// Installations of the SDK for the given family.
    pub fn family_installs(&self, family: Family) -> impl Iterator<Item = &Installation> {
        self.installs.iter().filter(move |i| i.family() == family)
    }

    pub fn default_installation(&self, family: Family) -> Option<&Installation> {
        let chosen = match family {
            Family::Esp32 => &self.settings.default_idf,
            Family::Esp8266 => &self.settings.default_esp8266,
            Family::Avr => &self.settings.default_avr,
        };
        let installs = || self.family_installs(family);
        chosen
            .as_ref()
            .and_then(|p| installs().find(|i| i.path == *p))
            .or_else(|| installs().find(|i| i.is_finished()))
            .or_else(|| installs().next())
    }

    pub fn load_env(&mut self) {
        self.env = None;
        self.env_error = None;
        self.shell = None;
        self.env_loading = false;
        self.stop_lsp();
        let Some(inst) = self.installation().cloned() else {
            self.env_error = Some(match self.project.as_ref().and_then(|p| p.idf_path.as_ref()) {
                Some(p) => tr!("idf.project_idf_missing", path = p.display()),
                None => match self.family() {
                    Family::Esp32 => tr!("idf.none_found"),
                    Family::Esp8266 => tr!("esp8266.none_found"),
                    Family::Avr => tr!("avr.none_found"),
                }
                .into(),
            });
            return;
        };
        self.env_loading = true;
        self.job(move || Msg::Env(inst.path.clone(), idf::load_env(&inst)));
    }

    pub fn rescan(&self) {
        let roots = self.settings.idf_roots.clone();
        self.job(move || Msg::Installs(idf::discover(&roots)));
    }

    pub fn add_root(&mut self, root: PathBuf) {
        let found = idf::scan_root(&root);
        if found.is_empty() {
            self.toast(tr!("idf.not_in_dir", path = root.display()), true);
            return;
        }
        self.toast(tr!("idf.found", count = found.len()), false);
        if !self.settings.idf_roots.contains(&root) {
            self.settings.idf_roots.push(root);
            self.save_settings();
        }
        self.installs = idf::discover(&self.settings.idf_roots);
        if self.project.is_some() && self.env.is_none() {
            self.load_env();
        }
    }

    // ------------------------------------------------------------ documents

    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.active)
    }

    pub fn open_file(&mut self, path: &Path) -> bool {
        let path = std::fs::canonicalize(path).map(lsp::strip_verbatim).unwrap_or_else(|_| path.into());
        if let Some(i) = self.docs.iter().position(|d| d.path == path) {
            self.active = i;
            return true;
        }
        // Files outside the project (e.g. ESP-IDF headers) are protected against accidental changes.
        let readonly = !path.starts_with(self.dir());
        match Doc::open(&path, readonly) {
            Ok(mut d) => {
                d.history = (!readonly).then(|| self.local_history());
                if let Some(diags) = self.diagnostics.get(&path) {
                    d.diagnostics.clone_from(diags);
                }
                let at = (self.active + 1).min(self.docs.len());
                self.docs.insert(at, d);
                self.active = at;
                self.project_dirty = true;
                true
            }
            Err(e) => {
                self.toast(e, true);
                false
            }
        }
    }

    pub fn close_doc(&mut self, i: usize) {
        let Some(d) = self.docs.get_mut(i) else { return };
        if d.dirty() && !d.readonly {
            if d.conflict.is_some() {
                self.active = i;
                self.toast(tr!("app.resolve_conflict_first"), true);
                return;
            }
            if let Err(e) = d.save() {
                self.toast(e, true);
                return;
            }
        }
        self.forget_doc(i);
    }

    /// Closes the file without saving it.
    pub fn forget_doc(&mut self, i: usize) {
        let d = self.docs.remove(i);
        if d.synced.is_some()
            && let Some(l) = &self.lsp
        {
            l.notify("textDocument/didClose", json!({"textDocument": {"uri": lsp::to_uri(&d.path)}}));
        }
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.completion = None;
        self.project_dirty = true;
    }

    /// Saves all changed files; `false` if any of them failed.
    pub fn save_all(&mut self) -> bool {
        let mut errors = vec![];
        for d in &mut self.docs {
            if !d.dirty() || d.readonly {
                continue;
            }
            d.check_disk();
            if d.conflict.is_some() {
                errors.push(tr!("app.file_conflict", file = d.name()));
            } else if d.dirty()
                && let Err(e) = d.save()
            {
                errors.push(e);
            }
        }
        let ok = errors.is_empty();
        for e in errors {
            self.toast(e, true);
        }
        ok
    }

    fn autosave(&mut self) {
        if !self.settings.autosave {
            return;
        }
        let wait = Duration::from_millis(self.settings.autosave_ms);
        let mut errors = vec![];
        for d in &mut self.docs {
            if !d.dirty() || d.readonly || d.save_failed || d.conflict.is_some() {
                continue;
            }
            let age = d.edited.elapsed();
            if age < wait {
                self.ctx.request_repaint_after(wait - age);
                continue;
            }
            // An external change must not be silently overwritten.
            d.check_disk();
            if d.dirty()
                && d.conflict.is_none()
                && let Err(e) = d.save()
            {
                errors.push(e);
            }
        }
        for e in errors {
            self.toast(e, true);
        }
    }

    pub fn goto(&mut self, path: &Path, line: usize, col: usize) {
        self.jump(path, |d| d.goto_line(line, col));
    }

    /// Goes to a problem reported by code analysis.
    pub fn goto_problem(&mut self, path: &Path, line: usize, message: &str) {
        self.jump(path, |d| d.goto_problem(line, message));
    }

    fn jump(&mut self, path: &Path, to: impl FnOnce(&mut Doc)) {
        if let Some(d) = self.doc() {
            let here = (d.path.clone(), d.cursor);
            if self.history.last() != Some(&here) {
                self.history.push(here);
            }
        }
        if self.open_file(path) {
            self.completion = None;
            to(&mut self.docs[self.active]);
        }
    }

    /// Opens a file and gives it the keyboard; in an already open file the cursor stays where it was.
    pub fn show_file(&mut self, path: &Path) {
        self.jump(path, Doc::refocus);
    }

    /// Opens a file with a search result and selects the found phrase in it.
    pub fn goto_found(&mut self, l: &Location) {
        self.goto(&l.path, l.line, l.col);
        // The file may have been deleted since the search, and then another one stays active.
        let Some(d) = self.docs.get_mut(self.active).filter(|d| d.path == l.path) else { return };
        // The phrase or the text may have changed since the search.
        let line = d.text[d.cursor..].lines().next().unwrap_or("");
        if let Some(r) = symbols::find_text(line, &self.search.query, false, false).first().filter(|r| r.start == 0) {
            d.goto(d.cursor..d.cursor + r.end);
        }
    }

    pub fn go_back(&mut self) {
        if let Some((path, byte)) = self.history.pop()
            && self.open_file(&path)
        {
            let d = &mut self.docs[self.active];
            let mut b = byte.min(d.text.len());
            while !d.text.is_char_boundary(b) {
                b -= 1;
            }
            d.goto(b..b);
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.is_empty()
    }

    // ------------------------------------------------------------ tasks

    pub fn task_running(&self) -> bool {
        self.task.as_ref().is_some_and(|t| t.term.running())
    }

    pub fn start_task(&mut self, kind: TaskKind, title: &str, argv: Vec<String>, cwd: PathBuf) {
        self.start_pending(PendingTask { kind, title: title.into(), argv, cwd, port: None });
    }

    fn start_pending(&mut self, next: PendingTask) {
        let kind = next.kind;
        // When the previous task is still running, its result is the one to be seen.
        let shown = self.task.as_ref().filter(|t| t.term.running() && t.kind != TaskKind::Monitor).map_or(kind, |t| t.kind);
        self.open_tab(if shown == TaskKind::Configure { Tab::Cmake } else { Tab::Build });
        if self.project.is_some() {
            self.show_bottom = true;
        } else {
            self.show_start_console = self.settings.show_start_console;
        }
        if let Some(t) = &mut self.task
            && t.term.running()
        {
            // The monitor occupies the port, so it makes way for the next task.
            if t.kind == TaskKind::Monitor {
                t.term.kill();
                self.next_task = Some(next);
            } else {
                self.toast(tr!("task.still_running"), true);
            }
            return;
        }
        self.spawn_task(next);
    }

    /// The task whose result is shown by the “CMake” tab (`cmake`) or “Console”.
    pub fn shown_task(&mut self, cmake: bool) -> Option<&mut Task> {
        [&mut self.task, &mut self.other_task].into_iter().flatten().find(|t| (t.kind == TaskKind::Configure) == cmake)
    }

    /// Runs a finished task again.
    pub fn retry_task(&mut self) {
        if self.task_running() {
            return;
        }
        if let Some(t) = self.shown_task(false).map(|t| t.again.clone()) {
            // We do not collapse a console expanded by an error while the pointer is over it.
            let shown = self.show_start_console;
            self.start_pending(t);
            self.show_start_console = shown;
        }
    }

    fn spawn_task(&mut self, t: PendingTask) {
        // EIM creates its own environment: Python and `IDF_PATH` of the project's version would get mixed up with the one being installed.
        let mut env = self.env.as_ref().filter(|_| t.kind != TaskKind::Eim).map(|e| e.vars.clone()).unwrap_or_default();
        env.extend(t.port.iter().map(|p| ("ESPTOOL_PORT".to_owned(), p.clone())));
        self.build_problems.clear();
        // In English, like everything that `idf.py` prints later.
        let intro = if t.kind == TaskKind::Configure { "Reloading CMake, please wait..." } else { "" };
        let resumed = self.resumed_log.take();
        let log = (t.kind == TaskKind::Monitor).then(|| resumed.unwrap_or_else(|| (Log::new(self.monitor.clone()), Terminal::SIZE)));
        match Terminal::spawn_with(&t.title, &t.argv, &t.cwd, &env, intro, log, self.repainter()) {
            Ok(term) => {
                self.focus_terminal = matches!(t.kind, TaskKind::Menuconfig | TaskKind::Monitor);
                self.menuconfig_open = t.kind == TaskKind::Menuconfig;
                // A task from the same tab is replaced, and the one from the other tab stays available.
                let cmake = |k| k == TaskKind::Configure;
                if let Some(old) = self.task.take().filter(|old| cmake(old.kind) != cmake(t.kind)) {
                    self.other_task = Some(old).filter(|old| old.kind != TaskKind::Menuconfig);
                }
                self.task = Some(Task { kind: t.kind, term, handled: false, stopped: false, offline: false, measured: false, again: t });
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub fn stop_task(&mut self) {
        self.next_task = None;
        self.debug_next = None;
        if let Some(t) = &mut self.task {
            t.stopped |= t.term.running();
            t.term.kill();
        }
    }

    /// Closes the MenuConfig window. A running menuconfig first asks whether to save the changes, and the window disappears when it ends.
    pub fn close_menuconfig(&mut self) {
        match &self.task {
            Some(t) if t.term.running() && t.term.full_screen() => {
                t.term.quit_menuconfig(self.family());
                self.focus_terminal = true;
            }
            // The menu has not appeared yet, so there is nothing to save.
            _ => {
                self.stop_task();
                self.menuconfig_open = false;
            }
        }
    }

    /// The port from the project settings, and when none was selected, the only or the first available one.
    pub fn port(&mut self) -> Option<String> {
        self.refresh_ports();
        let p = self.project.as_ref()?.port.clone();
        if p.is_empty() { self.ports.first().cloned() } else { Some(p) }
    }

    /// The SDK environment for a task. Without it the user sees the reason.
    fn task_env(&mut self) -> Option<Env> {
        let Some(env) = self.env.clone() else {
            let e = self.env_error.clone().unwrap_or(tr!("idf.env_still_loading").into());
            self.toast(e, true);
            return None;
        };
        if !env.has_python() {
            self.dialog = Some(Dialog::BrokenPython);
            return None;
        }
        Some(env)
    }

    /// The port for a task that connects to the board. Without it the user sees the reason.
    fn task_port(&mut self) -> Option<String> {
        if self.debug.is_some() {
            self.toast(tr!("debug.busy"), true);
            return None;
        }
        let port = self.port();
        if port.is_none() {
            self.toast(tr!("task.no_port"), true);
        }
        port
    }

    /// Runs `idf.py` with the given commands.
    pub fn idf(&mut self, kind: TaskKind, title: &str, commands: &[&str]) {
        if let Some(t) = self.idf_task(kind, title, commands) {
            self.start_pending(t);
        }
    }

    /// Writes a ready `.bin` file to the board and then, with `monitor`, opens the port monitor. Returns whether it has started.
    pub fn flash_file(&mut self, file: &Path, at: u32, monitor: bool) -> bool {
        // The monitor makes way for the next task.
        if self.task.as_ref().is_some_and(|t| t.term.running() && t.kind != TaskKind::Monitor) {
            self.toast(tr!("task.still_running"), true);
            return false;
        }
        let Some(project) = self.project.clone() else { return false };
        let Some(env) = self.task_env() else { return false };
        let Some(port) = self.task_port() else { return false };
        let argv = match crate::flash_file::command(&env, &project.target, &port, project.flash_baud, file, at) {
            Ok(a) => a,
            Err(e) => {
                self.toast(e, true);
                return false;
            }
        };
        let task = if monitor {
            let Some(next) = self.idf_task(TaskKind::Monitor, tr!("flash_file.task_monitor"), &["monitor"]) else { return false };
            PendingTask { argv: crate::flash_file::in_turn(argv, next.argv.clone()), ..next }
        } else {
            PendingTask { kind: TaskKind::Flash, title: tr!("flash_file.title").into(), argv, cwd: project.dir().to_owned(), port: None }
        };
        self.start_pending(task);
        true
    }

    /// Writes a ready program to an AVR chip, without building the project. Returns whether it has started.
    pub fn flash_avr_file(&mut self, file: &Path, monitor: bool) -> bool {
        if self.task.as_ref().is_some_and(|t| t.term.running() && t.kind != TaskKind::Monitor) {
            self.toast(tr!("task.still_running"), true);
            return false;
        }
        let (kind, title, commands) = if monitor {
            (TaskKind::Monitor, tr!("flash_file.task_monitor"), &["flash", "monitor"][..])
        } else {
            (TaskKind::Flash, tr!("flash_file.title"), &["flash"][..])
        };
        let Some(mut task) = self.idf_task(kind, title, commands) else { return false };
        // After the program and the script.
        task.argv.splice(2..2, ["--file".to_owned(), file.to_string_lossy().into_owned()]);
        self.start_pending(task);
        true
    }

    /// Prepares `idf.py` with the given commands. Without the result the user sees the reason.
    fn idf_task(&mut self, kind: TaskKind, title: &str, commands: &[&str]) -> Option<PendingTask> {
        let project = self.project.clone()?;
        let family = project.family();
        // The menu shows only the commands the SDK has.
        let Some(names) = commands.iter().map(|c| if *c == project.target { Some(*c) } else { family.command(c) }).collect::<Option<Vec<_>>>() else {
            let command = commands.join(" ");
            let text = if family == Family::Avr { tr!("avr.no_command", command) } else { tr!("esp8266.no_command", command) };
            self.toast(text, true);
            return None;
        };
        let env = self.task_env()?;
        if !env.has_toolchain(&project.target) && kind != TaskKind::Monitor {
            self.dialog = Some(Dialog::MissingToolchain);
            return None;
        }
        if !self.save_all() {
            return None;
        }
        if let Some(release) = project::release_in_args(&project.idf_args)
            && let Err(e) = project::apply_release(project.dir(), release)
        {
            self.toast(e.to_string(), true);
            return None;
        }
        let monitor_baud = if commands.contains(&"monitor") { project.monitor_baud } else { 0 };
        if family == Family::Esp8266
            && monitor_baud > 0
            && let Err(e) = esp8266::set_monitor_baud(project.dir(), monitor_baud)
        {
            self.toast(e.to_string(), true);
            return None;
        }
        let mut argv = match env.idf_py() {
            Ok(a) => a,
            Err(e) => {
                self.toast(e, true);
                return None;
            }
        };
        let mut port = None;
        let options = (family == Family::Avr).then(|| project.avr());
        let wants_port = |c: &&str| options.as_ref().map_or_else(|| needs_port(c), |o| avr::needs_port(c, o.programmer()));
        if commands.iter().any(wants_port) {
            let p = self.task_port()?;
            argv.extend(["-p".into(), p.clone()]);
            port = (family == Family::Esp8266).then_some(p);
            if project.flash_baud > 0 && options.as_ref().is_none_or(|o| o.programmer().port) {
                argv.extend(["-b".into(), project.flash_baud.to_string()]);
            }
        }
        if let Some(o) = &options {
            argv.extend(o.args(&project.target));
            if monitor_baud > 0 {
                argv.extend(["--monitor-baud".into(), monitor_baud.to_string()]);
            }
        }
        let args = match family {
            Family::Esp32 => project.idf_args.clone(),
            Family::Esp8266 => esp8266::idf_args(&project.idf_args),
            // These are options of `idf.py`.
            Family::Avr => String::new(),
        };
        argv.extend(args.split_whitespace().map(str::to_owned));
        for c in names {
            argv.push(c.into());
            if c == "monitor" && family == Family::Esp32 && monitor_baud > 0 {
                argv.extend(["--monitor-baud".into(), monitor_baud.to_string()]);
            }
        }
        Some(PendingTask { kind, title: title.into(), argv, cwd: project.dir().to_owned(), port })
    }

    pub fn build(&mut self) {
        self.idf(TaskKind::Build, tr!("task.build"), &["build"]);
    }

    pub fn run_all(&mut self) {
        // The chip may have no connection with the computer besides the programmer.
        if let Some(p) = self.project.as_ref().filter(|p| p.family() == Family::Avr) {
            let (options, target) = (p.avr(), p.target.clone());
            let port = self.port().is_some();
            if !options.monitor_after_flash(&target, port) {
                return self.flash();
            }
        }
        self.idf(TaskKind::Monitor, tr!("task.run_all"), &["flash", "monitor"]);
    }

    pub fn configured(&self) -> bool {
        self.dir().join("build/compile_commands.json").is_file()
    }

    /// Generates the project configuration; changing the chip requires `set-target`.
    pub fn configure(&mut self) {
        let Some(p) = &self.project else { return };
        let (dir, target) = (p.dir().to_owned(), p.target.clone());
        // An interrupted configuration leaves a directory that `idf.py` refuses to clean up.
        let build = dir.join("build");
        if build.is_dir() && !build.join("CMakeCache.txt").exists() && build.join("CMakeFiles").is_dir() {
            let _ = std::fs::remove_dir_all(&build);
        }
        // ESP8266_RTOS_SDK knows only one chip, so it has no `set-target`, and for AVR the chip is given with every command.
        if Family::of_target(&target) != Family::Esp32 || project::target_from_sdkconfig(&dir).as_deref() == Some(target.as_str()) {
            self.idf(TaskKind::Configure, tr!("task.configure"), &["reconfigure"]);
        } else {
            self.idf(TaskKind::Configure, tr!("task.configure"), &["set-target", &target]);
        }
    }

    pub fn set_target(&mut self, target: &str) {
        let Some(p) = &mut self.project else { return };
        let other_sdk = p.family() != Family::of_target(target);
        let (before, options) = (avr::Options::for_target(&p.target), p.avr());
        let mut changed = None;
        let old_target = std::mem::replace(&mut p.target, target.into());
        let main = avr::is_target(&old_target).then(|| project::main_source(p.dir()).map(|f| p.dir().join(f))).flatten();
        if let Some(chip) = avr::find_chip(target) {
            let mut new = options.clone();
            let factory = avr::Options::for_target(target);
            if !options.programmer().suits(chip) {
                // A chip without this bootloader is not on the same board, so it also has another clock.
                new = factory;
            } else if options.clock == before.clock {
                new.clock = factory.clock;
            }
            changed = (new != options).then(|| tr!("avr.adjusted", programmer = new.programmer().name, clock = avr::clock_label(new.clock)));
            p.avr = Some(new);
        }
        if other_sdk {
            p.idf_path = None;
            p.debug.clear();
        }
        self.settings.recent.iter_mut().filter(|r| r.path == p.file).for_each(|r| r.target = target.into());
        self.store_project();
        self.save_settings();
        if let Some(text) = changed {
            self.toast(text, false);
        }
        // Chips have other registers, so the code of a new project is made again, unless it has been changed.
        if let Some(file) = main {
            let open = self.docs.iter().find(|d| d.path == file).map(|d| d.text.clone());
            let text = open.or_else(|| std::fs::read_to_string(&file).ok());
            let new = avr::start_code(target);
            if text.is_some_and(|t| t == avr::start_code(&old_target) && t != new) {
                for e in self.write_changes(vec![(file, new)]) {
                    self.toast(e, true);
                }
            }
        }
        if !other_sdk {
            return self.configure();
        }
        // The monitor runs in the environment of the previous SDK.
        self.stop_task();
        if let Err(e) = project::forget_configuration(&self.dir()) {
            return self.toast(e.to_string(), true);
        }
        self.size = None;
        self.configure_on_env = true;
        self.load_env();
    }

    /// Loads the terminal font after a change, also the one being chosen in the settings.
    pub(crate) fn update_fonts(&mut self) {
        let chosen = &self.settings.terminal.font;
        let preview = if let Some(Dialog::Settings(w)) = &self.dialog { &w.options.terminal.font } else { chosen };
        if (chosen, preview) != (&self.installed_fonts.0, &self.installed_fonts.1) {
            crate::fonts::install(&self.ctx, chosen, preview);
            self.installed_fonts = (chosen.clone(), preview.clone());
            self.ctx.request_repaint();
        }
    }

    pub fn open_shell(&mut self) {
        let argv = if cfg!(windows) {
            vec!["powershell".to_owned(), "-NoLogo".into()]
        } else {
            vec![std::env::var("SHELL").unwrap_or("/bin/sh".into())]
        };
        let env = self.env.as_ref().map(|e| e.vars.clone()).unwrap_or_default();
        match Terminal::spawn(tr!("task.terminal"), &argv, &self.dir(), &env, self.repainter()) {
            Ok(t) => {
                self.shell = Some(t);
                self.focus_terminal = true;
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub fn eim_install(&mut self, version: &str, targets: &[String], root: &Path) {
        let Some(eim) = self.eim.clone() else {
            return self.get_eim(EimJob::Install { version: version.into(), targets: targets.into(), root: root.into() });
        };
        let argv = idf::eim_install(&eim, version, targets, root, self.settings.eim_do_not_track);
        self.start_task(TaskKind::Eim, &tr!("task.install_idf", version), argv, root_cwd());
        // These two are always searched.
        let main = idf::default_root();
        if root != main && root != main.join("esp32") && !self.settings.idf_roots.iter().any(|r| r == root) {
            self.settings.idf_roots.push(root.to_owned());
            self.save_settings();
        }
    }

    /// Installs ESP8266_RTOS_SDK or the AVR SDK in the folder `root`, or repairs the installation from this folder.
    pub fn sdk_install(&mut self, family: Family, root: &Path) {
        let (command, title, default) = if family == Family::Avr {
            (avr::installer(root), tr!("avr.task_install"), avr::default_root())
        } else {
            (esp8266::installer(root), tr!("esp8266.task_install"), esp8266::default_root())
        };
        let argv = match command {
            Ok(a) => a,
            Err(e) => return self.toast(e, true),
        };
        self.start_task(TaskKind::Eim, title, argv, root_cwd());
        if root != default && !self.settings.idf_roots.iter().any(|r| r == root) {
            self.settings.idf_roots.push(root.to_owned());
            self.save_settings();
        }
    }

    pub fn eim_fix(&mut self, idf_path: &Path) {
        let Some(eim) = self.eim.clone() else { return self.get_eim(EimJob::Fix(idf_path.into())) };
        let argv = idf::eim_fix(&eim, idf_path, self.settings.eim_do_not_track);
        self.start_task(TaskKind::Eim, tr!("task.repair_idf"), argv, root_cwd());
    }

    /// Downloads EIM and then does `next`.
    fn get_eim(&mut self, next: EimJob) {
        self.toast(tr!("versions.eim_downloading"), false);
        if self.eim_next.replace(next).is_none() {
            self.job(|| Msg::Eim(idf::download_eim(&idf::eim_dir())));
        }
    }

    pub fn eim_downloaded(&mut self, r: Result<PathBuf, String>) {
        let next = self.eim_next.take();
        match r {
            Ok(p) => self.eim = Some(p),
            Err(e) => return self.toast(e, true),
        }
        // The window waited for the download. Settings stay open, because they may have unsaved changes.
        if matches!(&self.dialog, Some(Dialog::Idf(m)) if m.family == Family::Esp32) {
            self.dialog = None;
        }
        match next {
            Some(EimJob::Install { version, targets, root }) => self.eim_install(&version, &targets, &root),
            Some(EimJob::Fix(idf)) => self.eim_fix(&idf),
            None => {}
        }
    }

    /// Measures the program when the task may have built it: after the task ends or right after the monitor starts.
    fn task_built(&mut self) {
        let Some(t) = &mut self.task else { return };
        if !t.measured
            && matches!(t.kind, TaskKind::Build | TaskKind::Flash | TaskKind::Debug | TaskKind::Monitor | TaskKind::Other)
            && (t.term.exit_code().is_some() || t.term.monitor_started())
        {
            t.measured = true;
            self.measure_size();
        }
    }

    fn measure_size(&self) {
        if self.project.is_none() {
            return;
        }
        let (Some(env), dir) = (self.env.clone(), self.dir()) else { return };
        self.job(move || {
            let r = crate::size::measure(&dir, &env);
            Msg::Size(dir, r)
        });
    }

    fn task_finished(&mut self) {
        let Some(t) = &mut self.task else { return };
        let Some(code) = t.term.exit_code().filter(|_| !t.handled) else { return };
        t.handled = true;
        let kind = t.kind;
        let title = t.term.title.clone();
        // After an error the window stays, so that its cause can be seen.
        self.menuconfig_open &= code != 0 && !t.stopped;
        self.build_problems = t.term.problems();
        self.tree_cache.clear();
        if kind == TaskKind::Eim {
            t.offline = code != 0 && idf::download_failed(&t.term.text());
            self.rescan();
            self.eim = idf::find_eim(&idf::eim_dir(), &self.settings.dir);
            // The cause of the error is in the console, so we expand it if it was collapsed.
            if code != 0 {
                self.tab = Tab::Build;
                *self.console_shown() = true;
            }
        } else if code != 0 && idf::python_broken(&t.term.text()) {
            self.menuconfig_open = false;
            self.dialog = Some(Dialog::BrokenPython);
        }
        if let Some(p) = &mut self.project
            && matches!(kind, TaskKind::Configure | TaskKind::Menuconfig | TaskKind::Other)
            && let Some(t) = project::target_from_sdkconfig(p.dir())
        {
            p.target = t;
            self.project_dirty = true;
        }
        // Optimization changed in menuconfig takes precedence over the mode selected earlier.
        if let Some(p) = &mut self.project
            && kind == TaskKind::Menuconfig
            && let Some(mode) = project::release_in_args(&p.idf_args)
            && let Some(now) = project::release_in_sdkconfig(p.dir()).filter(|now| *now != mode)
        {
            project::set_release_in_args(&mut p.idf_args, now);
            self.project_dirty = true;
        }
        if let Some(next) = self.next_task.take() {
            self.spawn_task(next);
        } else if kind != TaskKind::Monitor {
            if code == 0 {
                if kind == TaskKind::Debug {
                    self.debug_next = Some(true);
                }
                self.toast(tr!("task.done", title), false);
            } else {
                self.toast(tr!("task.failed", title, code), true);
                if self.build_problems.iter().any(|p| p.severity == Severity::Error) {
                    self.open_tab(Tab::Problems);
                }
            }
        }
    }

    // ------------------------------------------------------------ clangd

    fn stop_lsp(&mut self) {
        self.lsp = None;
        self.abandon_queries();
        self.diagnostics.clear();
        self.headers.clear();
        self.nested.clear();
        self.reach = None;
        self.index_status = None;
        self.completion = None;
        self.parameters = None;
        self.occurrences_asked = None;
        self.hover = None;
        for d in &mut self.docs {
            d.synced = None;
            d.diagnostics.clear();
            d.fixes.clear();
            d.set_quick(vec![]);
            d.set_inactive(vec![]);
        }
    }

    /// Queries that clangd will not answer any more must not keep the windows waiting.
    fn abandon_queries(&mut self) {
        let lost: Vec<_> = self.pending.drain().map(|(_, p)| p).collect();
        if lost.iter().any(|p| matches!(p, Pending::Rename(_)))
            && let Some(r) = self.rename.as_mut().filter(|r| r.busy)
        {
            r.busy = false;
            r.error = Some(tr!("rename.start_failed").into());
        }
        let Some((id, name)) = self.lookup.as_ref().filter(|l| !l.done && self.project.is_some()).map(|l| (l.id, l.name.clone())) else { return };
        if lost.iter().any(|p| matches!(p, Pending::Definition(l) | Pending::Declaration(l) if *l == id)) {
            self.textual_lookup(id, name.clone());
        }
        if lost.iter().any(|p| matches!(p, Pending::AllReferences(l) if *l == id)) {
            self.split_references(id, name, vec![]);
        }
    }

    fn check_db(&mut self) {
        if self.db_busy || self.task_running() {
            return;
        }
        let (Some(env), dir) = (self.env.clone(), self.dir()) else { return };
        let changed = |file: &str| std::fs::metadata(dir.join(file)).and_then(|m| m.modified()).ok();
        // New options enable and disable pieces of code, and clangd itself does not watch this file.
        let config = changed("build/config/sdkconfig.h");
        if config.is_some() && config != self.config_mtime {
            self.config_mtime = config;
            self.analyze_again();
        }
        let mtime = changed("build/compile_commands.json");
        if mtime.is_none() || mtime == self.db_mtime {
            return;
        }
        self.db_mtime = mtime;
        self.db_busy = true;
        self.job(move || {
            let r = lsp::prepare_db(&dir, &env);
            Msg::Db(dir, r)
        });
    }

    pub fn start_lsp(&mut self) {
        self.stop_lsp();
        let (Some(env), dir) = (&self.env, self.dir()) else { return };
        let Some(clangd) = env.find("clangd") else {
            self.toast(tr!("analysis.clangd_missing"), true);
            return;
        };
        let config = match lsp::write_config(&dir, &self.settings.warnings) {
            Ok(c) => c,
            Err(e) => return self.toast(e, true),
        };
        self.own_names = lsp::own_tidy(&dir).is_some_and(|t| t.contains(crate::naming::RULE));
        match Client::start(&clangd, &lsp::db_dir(&dir), &dir, env, self.settings.background_index, &config, self.repainter()) {
            Ok(c) => self.lsp = Some(c),
            Err(e) => self.toast(e, true),
        }
    }

    /// Sends document changes to clangd. Without `force` it waits for a pause in typing.
    pub fn sync_docs(&mut self, force: bool) {
        let Some(l) = &self.lsp else { return };
        for d in self.docs.iter_mut().filter(|d| symbols::is_code(&d.path)) {
            let uri = lsp::to_uri(&d.path);
            match d.synced {
                None => {
                    let lang = if d.path.extension().is_some_and(|e| e == "c") { "c" } else { "cpp" };
                    l.notify("textDocument/didOpen", json!({"textDocument": {
                        "uri": uri, "languageId": lang, "version": d.rev, "text": d.text }}));
                    d.synced = Some(d.rev);
                }
                Some(v) if v != d.rev => {
                    let wait = Duration::from_millis(250);
                    if !force && d.edited.elapsed() < wait {
                        self.ctx.request_repaint_after(wait);
                        continue;
                    }
                    l.notify("textDocument/didChange", json!({
                        "textDocument": {"uri": uri, "version": d.rev},
                        "contentChanges": [{"text": d.text}] }));
                    d.synced = Some(d.rev);
                }
                _ => {}
            }
        }
    }

    /// A query about a place in the active document.
    fn ask(&mut self, method: &str, byte: usize, extra: Value, pending: Pending) -> Option<u64> {
        self.sync_docs(true);
        let d = self.docs.get(self.active).filter(|d| symbols::is_code(&d.path))?;
        let mut params = json!({
            "textDocument": {"uri": lsp::to_uri(&d.path)},
            "position": lsp::position(&d.text, byte),
        });
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        let id = self.lsp.as_mut()?.request(method, params);
        self.pending.insert(id, pending);
        Some(id)
    }

    /// Suggestions for `#include` without a quote. clangd then knows the headers only in text with a quote, so it gets such text for the
    /// time of the query, and right after that the real one again.
    fn ask_quoted(&mut self, byte: usize, quote_at: usize, pending: Pending) -> Option<u64> {
        self.sync_docs(true);
        let d = self.docs.get(self.active).filter(|d| symbols::is_code(&d.path))?;
        let mut text = d.text.clone();
        text.insert(quote_at, '"');
        let position = lsp::position(&text, byte + 1);
        let uri = lsp::to_uri(&d.path);
        let change = |text: &str| json!({
            "textDocument": {"uri": uri, "version": d.rev}, "contentChanges": [{"text": text}] });
        let l = self.lsp.as_mut()?;
        l.notify("textDocument/didChange", change(&text));
        let id = l.request("textDocument/completion", json!({"textDocument": {"uri": uri}, "position": position}));
        l.notify("textDocument/didChange", change(&d.text));
        self.pending.insert(id, pending);
        Some(id)
    }

    pub fn action(&mut self, a: Action) {
        match a {
            // On an `#include` line both lead to the header.
            Action::Definition(b) | Action::Declaration(b) if self.open_header(b) => {}
            Action::Definition(b) => self.lookup_symbol(b, Want::Definition),
            // At the word `override` clangd gives the overridden function.
            Action::Base(b, at) => self.lookup_at(b, at, Want::Definition),
            Action::Declaration(b) => self.lookup_symbol(b, Want::Declaration),
            Action::References(b) => {
                let Some(name) = self.name(b) else { return };
                let r = self.ask(
                    "textDocument/references", b,
                    json!({"context": {"includeDeclaration": true}}),
                    Pending::References(name.clone()),
                );
                if r.is_none() {
                    // Without clangd: a plain whole-word search.
                    self.search.query = name;
                    (self.search.word, self.search.case, self.search.in_file) = (true, true, false);
                    self.run_search();
                }
            }
            Action::FindAll(b) => self.lookup_symbol(b, Want::All),
            Action::Rename(b) => self.start_rename(b),
            Action::RenameTo(b, new) => {
                self.start_rename(b);
                if let Some(r) = &mut self.rename {
                    r.new = new;
                }
            }
            Action::Format => self.format(false),
            Action::Names(b) => self.completion = self.variable_names(b),
            Action::Complete(b) => {
                let Some(d) = self.docs.get(self.active) else { return };
                if b > d.text.len() || !d.text.is_char_boundary(b) {
                    return;
                }
                let include = include_at(&d.text, b);
                let names = self.variable_names(b);
                if names.as_ref().is_some_and(|n| n.start == b) || self.lsp.is_none() && names.is_some() {
                    // The answer to an earlier query must not replace this list.
                    self.complete_id = 0;
                    self.completion = names;
                    return;
                }
                let word = || d.text[..b].bytes().rposition(|c| !crate::highlight::is_ident(c)).map_or(0, |i| i + 1);
                let start = include.map_or_else(word, |i| i.start);
                if include.is_some() {
                    let path = d.path.clone();
                    self.load_nested(path);
                } else {
                    self.load_reach();
                }
                let Some(d) = self.docs.get(self.active) else { return };
                let pending = Pending::Complete { doc: d.id, rev: d.rev, start, include };
                let id = match include.and_then(|i| i.quote_at) {
                    Some(q) => self.ask_quoted(b, q, pending),
                    None => self.ask("textDocument/completion", b, json!({}), pending),
                };
                match id {
                    Some(id) => self.complete_id = id,
                    // Templates also work without clangd.
                    None if include.is_none() => self.completion = self.template_list(b),
                    None => {}
                }
            }
            Action::Templates(b) => {
                // A late answer from clangd must not replace this list.
                self.complete_id = 0;
                self.completion = self.template_list(b);
                if self.completion.is_none() {
                    self.toast(tr!("snippets.none"), false);
                }
            }
            Action::Parameters(b) => self.ask_parameters(b),
            Action::Hover(b, pos) => {
                if self.hover.as_ref().is_some_and(|h| h.byte == b) {
                    return;
                }
                let diag = self.doc().and_then(|d| {
                    d.diagnostics
                        .iter()
                        .find(|x| x.range.contains(&b) || x.range.start == b)
                        .map(|x| x.message.clone())
                });
                let ask = diag.is_none() && self.word(b).is_some();
                self.hover = Some(Hover { byte: b, pos, text: diag });
                if ask {
                    self.ask("textDocument/hover", b, json!({}), Pending::Hover(b));
                }
            }
            Action::HoverEnd => self.hover = None,
            Action::ToggleBreak(line) => {
                if let Some(path) = self.doc().map(|d| d.path.clone()) {
                    self.toggle_break(&path, line);
                }
            }
        }
    }

    /// Asks for the structure of the active file unless an answer is already on its way; `false` when code analysis is not running.
    pub fn ask_structure(&mut self) -> bool {
        if self.pending.values().any(|p| matches!(p, Pending::Structure(..))) {
            return true;
        }
        let Some((id, rev)) = self.doc().map(|d| (d.id, d.rev)) else { return false };
        self.ask("textDocument/documentSymbol", 0, json!({}), Pending::Structure(id, rev)).is_some()
    }

    fn ask_parameters(&mut self, byte: usize) {
        let Some((id, key, call)) = self.doc().and_then(|d| {
            Some((d.id, (d.id, d.rev, d.cursor), code::call_at(&d.text, d.lang, byte)?))
        }) else {
            self.parameters = None;
            return;
        };
        // Within the same call the old content stays until the answer arrives, so that the popup does not flicker.
        let (signatures, active) = match self.parameters.take() {
            Some(p) if p.call.open == call.open && self.parameters_at.is_some_and(|a| a.0 == id) => (p.signatures, p.active),
            _ => (vec![], 0),
        };
        if self.ask("textDocument/signatureHelp", byte, json!({}), Pending::Parameters(id, call)).is_some() {
            self.parameters = Some(Parameters { call, signatures, active, param: call.arg });
            self.parameters_at = Some(key);
        }
    }

    /// After every cursor movement: closes the parameter popup or asks about another parameter.
    pub fn update_parameters(&mut self) {
        let Some(call) = self.parameters.as_ref().map(|p| p.call) else { return };
        let Some(d) = self.doc().filter(|d| self.parameters_at.is_none_or(|a| a.0 == d.id)) else {
            self.parameters = None;
            return;
        };
        let (key, cursor) = ((d.id, d.rev, d.cursor), d.cursor);
        if self.parameters_at == Some(key) {
            return;
        }
        let now = code::call_at(&d.text, d.lang, cursor);
        self.parameters_at = Some(key);
        match now {
            None => self.parameters = None,
            Some(c) if c != call => self.ask_parameters(cursor),
            Some(_) => {}
        }
    }

    /// Occurrences of the word under the cursor according to clangd: it tells apart e.g. variables with the same name. Until the answer
    /// arrives, the occurrences found in the text are shown.
    pub fn update_occurrences(&mut self) {
        let Some(d) = self.doc().filter(|d| self.lsp.is_some() && !d.occurrences.is_empty()) else { return };
        let Some((word, since)) = d.occurrences_of.clone() else { return };
        let key = (d.id, word);
        if self.occurrences_asked.as_ref() == Some(&key) {
            return;
        }
        let wait = Duration::from_millis(250);
        if since.elapsed() < wait {
            self.ctx.request_repaint_after(wait - since.elapsed());
            return;
        }
        let at = key.1.1.start;
        self.occurrences_asked = Some(key.clone());
        self.ask("textDocument/documentHighlight", at, json!({}), Pending::Occurrences(key.0, key.1));
    }

    /// Formats the active file; `save` saves it after the answer is received.
    pub fn format(&mut self, save: bool) {
        self.sync_docs(true);
        let dir = self.dir();
        let Some(d) = self.docs.get(self.active).filter(|d| symbols::is_code(&d.path) && !d.readonly) else { return };
        let Some(l) = &mut self.lsp else {
            if !save {
                self.toast(tr!("analysis.format_needs_clangd"), true);
            }
            return;
        };
        let pending = Pending::Format { doc: d.id, rev: d.rev, save };
        let own = d.path.parent().and_then(crate::style::project_file).is_some();
        // clangd takes the style from the `.clang-format` file next to the code. To avoid writing it into the project, we format a copy of
        // the text under a name in the helper directory; the file itself is not created there.
        let uri = if own {
            lsp::to_uri(&d.path)
        } else {
            let copy = lsp::db_dir(&dir).join("format");
            let written = std::fs::create_dir_all(&copy)
                .and_then(|()| std::fs::write(copy.join(".clang-format"), self.settings.style.clang_format()));
            if let Err(e) = written {
                return self.toast(tr!("analysis.format_failed", error = e), true);
            }
            let uri = lsp::to_uri(&copy.join(d.name()));
            let lang = if d.path.extension().is_some_and(|e| e == "c") { "c" } else { "cpp" };
            l.notify("textDocument/didOpen", json!({"textDocument": {
                "uri": uri, "languageId": lang, "version": d.rev, "text": d.text }}));
            uri
        };
        let id = l.request("textDocument/formatting", json!({
            "textDocument": {"uri": uri},
            "options": {"tabSize": self.settings.style.indent, "insertSpaces": !self.settings.style.tabs}}));
        if !own {
            l.notify("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
        }
        self.pending.insert(id, pending);
    }

    /// Ctrl+S: saves everything and then, if so configured, formats and saves the active file.
    pub fn save_command(&mut self) {
        if self.save_all() {
            self.toast(tr!("app.saved"), false);
            if self.settings.style.format_on_save {
                self.format(true);
            }
        }
    }

    pub fn flash(&mut self) {
        self.idf(TaskKind::Flash, tr!("task.flash"), &["flash"]);
    }

    pub fn monitor(&mut self) {
        self.idf(TaskKind::Monitor, tr!("task.monitor"), &["monitor"]);
    }

    /// Starts an ended monitor again, without building or flashing. The text in the console stays.
    pub fn resume_monitor(&mut self) {
        if self.task_running() {
            return;
        }
        if let Some(t) = self.idf_task(TaskKind::Monitor, tr!("task.monitor"), &["monitor"]) {
            self.resumed_log = self.monitor_terminal().and_then(Terminal::resumed_log);
            self.start_pending(t);
        }
    }

    /// The serial monitor terminal, also a finished one if it is still in the “Console”.
    fn monitor_terminal(&self) -> Option<&Terminal> {
        [&self.task, &self.other_task].into_iter().flatten().find(|t| t.kind == TaskKind::Monitor).map(|t| &t.term)
    }

    pub fn monitor_log(&self) -> Option<std::sync::MutexGuard<'_, crate::monitor::Log>> {
        self.monitor_terminal()?.log()
    }

    /// Writes the monitor log to a file: what is already there and everything until it ends.
    pub fn save_log(&mut self, path: PathBuf) {
        let Some(writer) = self.monitor_log().map(|mut l| l.save(path)) else { return };
        let history = self.project.as_ref().filter(|p| writer.path.starts_with(p.dir())).map(|_| self.local_history());
        self.job(move || {
            let path = writer.path.clone();
            if let Some(h) = history {
                h.record_disk(&path, Kind::Before);
            }
            Msg::LogSaved(path, writer.run().map_err(|e| e.to_string()))
        });
    }

    /// Compiler errors and the results of the code analysis, the most important first.
    pub(crate) fn problem_list(&self) -> Vec<ListedProblem<'_>> {
        let built = self.build_problems.iter().map(|p| ListedProblem {
            severity: p.severity,
            path: &p.file,
            line: p.line - 1,
            col: Some(p.col - 1),
            message: &p.message,
        });
        let analysis = self.diagnostics.iter().flat_map(|(path, list)| {
            list.iter().map(|d| ListedProblem { severity: d.severity, path, line: d.line, col: None, message: &d.message })
        });
        let mut list: Vec<_> = built.chain(analysis).collect();
        list.sort();
        list
    }

    /// Writes the list from the “Problems” tab in the format of compiler messages.
    pub fn save_problems(&mut self, path: PathBuf) {
        let text: String = self.problem_list().iter().map(ListedProblem::text).collect();
        let history = self.project.as_ref().filter(|p| path.starts_with(p.dir())).map(|_| self.local_history());
        self.job(move || {
            if let Some(h) = history {
                h.record_disk(&path, Kind::Before);
            }
            let r = std::fs::write(&path, text).map_err(|e| e.to_string());
            Msg::LogSaved(path, r)
        });
    }

    /// A reset must not interrupt flashing or any other command that talks to the board.
    pub fn can_reset(&self) -> bool {
        // The Digispark bootloader has no connection with the computer while the program runs.
        let wired = |p: &Project| p.family() != Family::Avr || p.avr().programmer().id != "micronucleus";
        !self.resetting
            && self.project.as_ref().is_none_or(wired)
            && self.debug.is_none()
            && self.task.as_ref().filter(|t| t.term.running()).is_none_or(|t| match t.kind {
                TaskKind::Monitor => t.term.monitor_started(),
                TaskKind::Flash | TaskKind::Debug | TaskKind::Other => false,
                _ => true,
            })
    }

    /// Starts the program on the board from the beginning, without flashing.
    pub fn reset_board(&mut self) {
        if !self.can_reset() {
            if !self.resetting {
                self.toast(tr!("task.still_running"), true);
            }
            return;
        }
        let avr = self.project.as_ref().filter(|p| p.family() == Family::Avr).map(Project::avr);
        if avr.as_ref().is_some_and(|o| !o.programmer().bootloader) {
            // Without an Arduino board only the programmer is connected to the reset pin.
            let monitor = self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Monitor && t.term.running());
            return match monitor {
                true => self.idf(TaskKind::Monitor, tr!("toolbar.reset"), &["reset", "monitor"]),
                false => self.idf(TaskKind::Other, tr!("toolbar.reset"), &["reset"]),
            };
        }
        // The monitor occupies the port, so it resets the board itself and shows its start right away.
        if let Some(t) = self.task.as_ref().filter(|t| t.kind == TaskKind::Monitor && t.term.running()) {
            return t.term.write(crate::board::MONITOR_RESET);
        }
        let Some(port) = self.port() else {
            return self.toast(tr!("task.no_port"), true);
        };
        self.resetting = true;
        self.job(move || {
            let r = if avr.is_some() { crate::board::reset_arduino(&port) } else { crate::board::reset(&port) };
            Msg::Reset(port, r)
        });
    }

    /// List of variable names for the type typed before `byte`.
    fn variable_names(&self, byte: usize) -> Option<Completion> {
        let d = self.doc().filter(|d| symbols::is_code(&d.path))?;
        let (start, names) = symbols::variable_names(&d.text, byte)?;
        let item = |n: String| CompletionItem { label: n.clone(), detail: tr!("editor.variable_name").into(), filter: n.clone(), insert: n, snippet: None };
        let items: Vec<_> = names.into_iter().map(item).collect();
        (!items.is_empty()).then_some(Completion { items, start, scroll: true, ..Default::default() })
    }

    /// Code templates for `byte` and the beginning of the word being replaced.
    fn templates(&self, byte: usize) -> Option<(usize, Vec<CompletionItem>)> {
        let d = self.doc().filter(|d| !d.readonly)?;
        let (start, list) = snippets::available(&d.text, d.lang, byte, self.family())?;
        let item = |s: &'static snippets::Snippet| CompletionItem {
            label: s.key.into(),
            detail: tr!("snippets.detail", title = s.title()),
            filter: s.key.into(),
            insert: s.key.into(),
            snippet: Some(s),
        };
        Some((start, list.into_iter().map(item).collect()))
    }

    fn template_list(&self, byte: usize) -> Option<Completion> {
        let (start, items) = self.templates(byte)?;
        let list = Completion { items, start, scroll: true, ..Default::default() };
        (!list.shown(&self.doc()?.text, byte).is_empty()).then_some(list)
    }

    /// Like [`Self::word`], without words that have no definition.
    fn name(&self, byte: usize) -> Option<String> {
        let d = self.doc()?;
        symbols::name_at(&d.path, &d.text, byte).map(|r| d.text[r].to_owned())
    }

    fn word(&self, byte: usize) -> Option<String> {
        let d = self.doc()?;
        word_at(&d.text, byte).map(|r| d.text[r].to_owned())
    }

    fn lookup_symbol(&mut self, byte: usize, want: Want) {
        self.lookup_at(byte, byte, want);
    }

    /// Searches for the name at `byte`, asking clangd about `at`.
    fn lookup_at(&mut self, byte: usize, at: usize, want: Want) {
        let Some(name) = self.name(byte) else { return };
        let origin = self.doc().map(|d| (d.path.clone(), byte)).unwrap_or_default();
        self.lookup_id += 1;
        let id = self.lookup_id;
        self.lookup = Some(Lookup {
            id, name: name.clone(), want, origin, defs: None, decls: None, refs: None, extra: Default::default(),
            textual: false, base: at != byte, done: false, closed: [false; 3],
        });
        // Right away, to make it visible that the search is running and where the opened file came from.
        self.open_tab(Tab::Symbols);
        self.show_bottom = true;
        let sent = self.ask("textDocument/definition", at, json!({}), Pending::Definition(id)).is_some()
            && self.ask("textDocument/declaration", at, json!({}), Pending::Declaration(id)).is_some();
        if !sent {
            self.textual_lookup(id, name.clone());
        }
        if want == Want::All
            && self
                .ask("textDocument/references", at, json!({"context": {"includeDeclaration": true}}), Pending::AllReferences(id))
                .is_none()
        {
            self.split_references(id, name, vec![]);
        }
    }

    /// Separates definitions and declarations from references in the background. When clangd gave nothing, searches for the name in the
    /// project files.
    fn split_references(&mut self, id: u64, name: String, found: Vec<Location>) {
        let dir = self.dir();
        self.job(move || {
            let found = if found.is_empty() { symbols::find_occurrences(&dir, &name) } else { found };
            Msg::AllReferences(id, symbols::split_sites(&name, found))
        });
    }

    fn textual_lookup(&mut self, id: u64, name: String) {
        if let Some(l) = &mut self.lookup {
            l.textual = true;
            // No list means that the result has not arrived yet.
            l.defs = None;
        }
        let dir = self.dir();
        let idf = self.installation().map(|i| i.path.clone());
        self.job(move || {
            let compiled = lsp::db_files(&dir);
            let (defs, decls) = symbols::find_symbol(&dir, &compiled, idf.as_deref(), &name);
            Msg::Symbol(id, defs, decls)
        });
    }

    fn lookup_ready(&mut self) {
        let Some(l) = &mut self.lookup else { return };
        let (Some(defs), Some(decls)) = (&mut l.defs, &mut l.decls) else { return };
        if l.done {
            return;
        }
        // Until the index is ready, clangd gives the declaration instead of the definition. We then search for the proper definition in
        // the sources of the project and ESP-IDF, and also when it gave nothing. A base class function often has no definition, so its
        // declaration is enough.
        if !l.textual
            && !(l.base && !defs.is_empty())
            && defs.iter().all(|d| {
                std::fs::read_to_string(&d.path).is_ok_and(|t| {
                    let at = lsp::line_col(&t, d.line, d.col);
                    symbols::sites(&t, &l.name).contains(&(at, false))
                })
            })
        {
            for d in std::mem::take(defs) {
                if !decls.contains(&d) {
                    decls.push(d);
                }
            }
            let (id, name) = (l.id, l.name.clone());
            return self.textual_lookup(id, name);
        }
        if l.want == Want::All {
            let Some(refs) = &mut l.refs else { return };
            let (more_defs, more_decls) = std::mem::take(&mut l.extra);
            for (list, more) in [(&mut *defs, more_defs), (&mut *decls, more_decls)] {
                for x in more {
                    if !list.contains(&x) {
                        list.push(x);
                    }
                }
            }
            refs.retain(|r| !defs.contains(r) && !decls.contains(r));
        }
        // Without a separate declaration clangd gives the definition in its place.
        decls.retain(|d| !defs.contains(d));
        l.done = true;
        let missing = match l.want {
            Want::Definition if defs.is_empty() => Some(tr!("analysis.definition_not_found", name = l.name)),
            Want::Declaration if decls.is_empty() => Some(tr!("analysis.declaration_not_found", name = l.name)),
            Want::All if defs.is_empty() && decls.is_empty() && l.refs.as_ref().is_none_or(Vec::is_empty) => {
                Some(tr!("analysis.no_references").into())
            }
            _ => None,
        };
        let nothing = defs.is_empty() && decls.is_empty();
        // When we are already at the place searched for, we go to its counterpart.
        let here = self
            .docs
            .iter()
            .find(|d| d.path == l.origin.0)
            .map(|d| Location::at(&d.path, &d.text, word_at(&d.text, l.origin.1).map_or(l.origin.1, |w| w.start).min(d.text.len())));
        let away = |v: &Vec<Location>| {
            v.iter()
                .find(|x| here.as_ref().is_none_or(|h| (&h.path, h.line, h.col) != (&x.path, x.line, x.col)))
                .cloned()
        };
        let target = match l.want {
            Want::Definition => away(defs).or_else(|| away(decls)),
            Want::Declaration => away(decls).or_else(|| away(defs)),
            // Searching for everything only shows the lists.
            Want::References | Want::All => None,
        };
        let target = target.or_else(|| defs.first().or(decls.first()).filter(|_| l.want != Want::All).cloned());
        if let Some(msg) = missing {
            self.toast(msg, nothing);
        }
        if let Some(t) = target {
            self.goto(&t.path, t.line, t.col);
        }
    }

    fn locations(&self, v: &Value) -> Vec<Location> {
        let list = match v {
            Value::Array(a) => a.clone(),
            Value::Object(_) => vec![v.clone()],
            _ => vec![],
        };
        let mut cache: HashMap<PathBuf, String> = HashMap::new();
        let mut out: Vec<Location> = vec![];
        for l in list {
            let Some(path) = l["uri"].as_str().and_then(lsp::from_uri) else { continue };
            let text = match self.docs.iter().find(|d| d.path == path) {
                Some(d) => &d.text,
                None => cache
                    .entry(path.clone())
                    .or_insert_with(|| std::fs::read_to_string(&path).unwrap_or_default()),
            };
            let loc = Location::at(&path, text, lsp::offset(text, &l["range"]["start"]));
            if !out.contains(&loc) {
                out.push(loc);
            }
        }
        out
    }

    fn lsp_poll(&mut self) {
        while let Some(m) = self.lsp.as_ref().and_then(Client::poll) {
            match m {
                Incoming::Exited => {
                    self.stop_lsp();
                    self.toast(tr!("analysis.clangd_crashed"), true);
                }
                Incoming::Notification { method, params } => self.lsp_notification(&method, &params),
                Incoming::Response { id, result } => {
                    if let Some(p) = self.pending.remove(&id) {
                        self.lsp_response(id, p, result);
                    }
                }
            }
        }
    }

    fn lsp_notification(&mut self, method: &str, p: &Value) {
        if method == "$/progress" {
            let v = &p["value"];
            self.index_status = match v["kind"].as_str() {
                Some("end") | None => None,
                Some(_) => Some(match (v["message"].as_str(), v["percentage"].as_f64()) {
                    (Some(m), _) => tr!("analysis.indexing_files", progress = m),
                    (None, Some(x)) => tr!("analysis.indexing_percent", percent = format!("{x:.0}")),
                    _ => tr!("analysis.indexing").into(),
                }),
            };
            return;
        }
        if method == "textDocument/inactiveRegions" {
            let path = p["textDocument"]["uri"].as_str().and_then(lsp::from_uri);
            // The notification has no version number. Another one will come after newer text is sent.
            if let Some(d) = self.docs.iter_mut().find(|d| Some(&d.path) == path.as_ref() && d.synced == Some(d.rev)) {
                d.set_inactive(lsp::ranges(&d.text, &p["regions"]));
            }
            return;
        }
        if method != "textDocument/publishDiagnostics" {
            return;
        }
        let Some(path) = p["uri"].as_str().and_then(lsp::from_uri) else { return };
        // ESP-IDF headers are often not self-contained and give false errors when viewed on their own. The program's helper files are the
        // copy for formatting and the clangd configuration.
        if !path.starts_with(self.dir()) || path.starts_with(lsp::db_dir(&self.dir())) {
            return;
        }
        let warnings = &self.settings.warnings;
        let own_names = self.own_names;
        let doc = self.docs.iter().position(|d| d.path == path);
        let text = match doc.map(|i| &self.docs[i]) {
            Some(d) => {
                // Diagnostics of an older version would have shifted positions.
                if p["version"].as_i64().is_some_and(|v| v != d.rev) {
                    return;
                }
                Cow::Borrowed(d.text.as_str())
            }
            None => Cow::Owned(std::fs::read_to_string(&path).unwrap_or_default()),
        };
        let mut quick = vec![];
        let list: Vec<_> = p["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            // ESP-IDF headers depend on order (FreeRTOS.h before task.h), so this advice does harm.
            .filter(|d| d["code"] != "unused-includes")
            .filter(|d| warnings.enabled || d["severity"] == 1)
            .filter_map(|d| {
                let message = d["message"].as_str().unwrap_or("");
                let range = lsp::offset(&text, &d["range"]["start"])..lsp::offset(&text, &d["range"]["end"]);
                let message = if d["code"] == crate::naming::RULE && !own_names {
                    let (name, better) = warnings.check(message)?;
                    let text = tr!("analysis.bad_name", name, better);
                    // The fix from clangd would concern a rule that no name satisfies.
                    quick.push(QuickFix {
                        range: range.clone(),
                        title: tr!("fixes.rename", name, better),
                        detail: String::new(),
                        change: Change::Rename(range.start, better),
                    });
                    text
                } else {
                    if doc.is_some() {
                        quick.extend(fixes::from_diagnostic(&path, &text, d));
                    }
                    message.into()
                };
                Some(Diagnostic {
                    range,
                    line: d["range"]["start"]["line"].as_u64().unwrap_or(0) as usize,
                    severity: match d["severity"].as_u64() {
                        Some(1) => Severity::Error,
                        Some(2) => Severity::Warning,
                        _ => Severity::Info,
                    },
                    message,
                })
            })
            .collect();
        if let Some(d) = doc.map(|i| &mut self.docs[i]) {
            d.diagnostics.clone_from(&list);
            d.set_quick(quick);
        }
        self.diagnostics.insert(path.clone(), list);
        self.missing_headers(&path);
    }

    /// Reads headers from subdirectories in the background when they are missing or may have changed.
    fn load_nested(&mut self, path: PathBuf) {
        let fresh = self.nested.get(&path).is_some_and(|(_, when)| when.elapsed() < Duration::from_secs(60));
        if fresh || self.nested_busy || self.lsp.is_none() {
            return;
        }
        self.nested_busy = true;
        let dir = self.dir();
        self.job(move || {
            let found = symbols::nested_headers(&lsp::include_dirs(&dir, &path).0);
            Msg::Nested(path, found)
        });
    }

    /// Reads the headers of the active file in the background, to suggest only names that can be used in it.
    fn load_reach(&mut self) {
        let Some(d) = self.docs.get(self.active).filter(|d| symbols::is_code(&d.path)) else { return };
        let includes = symbols::includes(&d.text);
        // Saving a file counts too, because we read the headers from disk.
        let others = self.docs.iter().filter(|o| o.id != d.id).map(|o| 2 * o.rev + i64::from(o.dirty())).sum();
        let fresh = |r: &Reach| r.path == d.path && r.includes == includes && r.others == others && r.when.elapsed() < Duration::from_secs(60);
        if self.reach_busy || self.lsp.is_none() || self.reach.as_ref().is_some_and(fresh) {
            return;
        }
        let (path, text, dir) = (d.path.clone(), d.text.clone(), self.dir());
        self.reach_busy = true;
        self.job(move || {
            let (mut dirs, system) = lsp::include_dirs(&dir, &path);
            // Without the compiler directories the list would be incomplete and would hide available names.
            let names = if system.is_empty() {
                HashSet::new()
            } else {
                dirs.extend(lsp::compiler_dirs(&system));
                dirs.extend(system);
                symbols::included_names(&path, &text, &dirs)
            };
            Msg::Reach(Reach { path, includes, others, names, when: Instant::now() })
        });
    }

    /// Suggestions of headers from subdirectories, searched by the file name alone: `gpio` → `driver/gpio.h`.
    fn nested_items(&self, include: Include) -> Vec<CompletionItem> {
        let Some(d) = self.doc() else { return vec![] };
        let Some((found, _)) = self.nested.get(&d.path) else { return vec![] };
        let before = d.text.get(..include.start).unwrap_or("");
        let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
        // The beginning of the path: after the typed character or where the program will insert it.
        let open = line.rfind(['"', '<']).filter(|_| include.quote_at.is_none());
        let typed = include.quote_at.and_then(|q| before.get(q..)).or(open.map(|i| &line[i + 1..])).unwrap_or("");
        found
            .iter()
            .filter_map(|h| {
                let rest = h.strip_prefix(typed)?;
                let (_, file) = rest.rsplit_once('/')?;
                let (mark, close) = match open.map(|i| line.as_bytes()[i]) {
                    Some(b'<') => ('<', '>'),
                    Some(_) => ('"', '"'),
                    None => symbols::include_quotes(&d.path, h),
                };
                let insert = format!("{rest}{close}");
                let label = if open.is_some() { insert.clone() } else { format!("{mark}{h}{close}") };
                Some(CompletionItem { label, detail: String::new(), filter: format!("{file}{close}"), insert, snippet: None })
            })
            .collect()
    }

    /// Determines which headers are missing in the open file. Searches for names not yet known in the background.
    fn missing_headers(&mut self, path: &Path) {
        let Some(d) = self.docs.iter_mut().find(|d| d.path == path && !d.readonly) else { return };
        let mut wanted = vec![];
        d.fixes.clear();
        for x in &d.diagnostics {
            let Some(name) = symbols::undeclared(&x.message) else { continue };
            let known = self.headers.get(&(path.to_owned(), name.to_owned()));
            // The missing declaration may be added to an own header in the meantime.
            if known.is_none_or(|(h, when)| h.is_empty() && when.elapsed() > Duration::from_secs(10)) {
                let call = d.text.get(x.range.end..).is_some_and(|t| t.trim_start().starts_with('('));
                wanted.push((name.to_owned(), call));
            }
            let headers: Vec<_> = known.into_iter().flat_map(|k| &k.0).filter(|h| !symbols::has_include(&d.text, h)).cloned().collect();
            if !headers.is_empty() {
                d.fixes.push(IncludeFix { name: name.to_owned(), at: x.range.start, headers });
            }
        }
        wanted.sort();
        wanted.dedup_by(|a, b| a.0 == b.0);
        if wanted.is_empty() || self.headers_busy {
            return;
        }
        self.headers_busy = true;
        let (dir, path) = (self.dir(), path.to_owned());
        self.job(move || {
            let (dirs, system) = lsp::include_dirs(&dir, &path);
            let found = symbols::find_headers(&dirs, &system, &wanted);
            Msg::Headers(path, wanted.into_iter().map(|w| w.0).zip(found).collect())
        });
    }

    fn lsp_response(&mut self, id: u64, p: Pending, result: Result<Value, String>) {
        match p {
            Pending::Definition(l) | Pending::Declaration(l) => {
                let locs = result.map(|v| self.locations(&v)).unwrap_or_default();
                let def = matches!(p, Pending::Definition(_));
                if let Some(x) = self.lookup.as_mut().filter(|x| x.id == l) {
                    if def {
                        x.defs = Some(locs);
                    } else {
                        x.decls = Some(locs);
                    }
                }
                self.lookup_ready();
            }
            Pending::References(name) => {
                let refs = result.map(|v| self.locations(&v)).unwrap_or_default();
                self.lookup_id += 1;
                self.lookup = Some(Lookup {
                    id: self.lookup_id, name, want: Want::References, origin: Default::default(),
                    defs: None, decls: None, refs: Some(refs), extra: Default::default(), textual: false, base: false, done: true, closed: [false; 3],
                });
                self.open_tab(Tab::Symbols);
                self.show_bottom = true;
            }
            Pending::AllReferences(l) => {
                let refs = result.map(|v| self.locations(&v)).unwrap_or_default();
                if let Some(name) = self.lookup.as_ref().filter(|x| x.id == l).map(|x| x.name.clone()) {
                    self.split_references(l, name, refs);
                }
            }
            Pending::Hover(b) => {
                let text = result.ok().and_then(|v| match &v["contents"] {
                    Value::String(s) => Some(s.clone()),
                    c => c["value"].as_str().map(str::to_owned),
                });
                if let Some(h) = self.hover.as_mut().filter(|h| h.byte == b) {
                    h.text = text.filter(|t| !t.trim().is_empty());
                }
            }
            Pending::Parameters(doc, call) => {
                if self.doc().is_none_or(|d| d.id != doc) {
                    return;
                }
                if let Some(p) = self.parameters.as_mut().filter(|p| p.call == call) {
                    (p.signatures, p.active, p.param) = code::signatures(&result.unwrap_or_default());
                    if p.signatures.is_empty() {
                        self.parameters = None;
                    }
                }
            }
            Pending::Structure(doc, rev) => {
                // An answer for a different text is lost, and the window then asks again.
                let fresh = self.doc().is_some_and(|d| d.id == doc && d.rev == rev);
                if let Some(Dialog::Structure(w)) = self.dialog.as_mut().filter(|_| fresh) {
                    w.items = Some(crate::structure::items(&result.unwrap_or_default()));
                }
            }
            Pending::Occurrences(doc, word) => {
                let Ok(v) = result else { return };
                let Some(d) = self.docs.iter_mut().find(|d| d.id == doc && d.occurrences_of.as_ref().is_some_and(|o| o.0 == word)) else { return };
                let found: Vec<_> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|h| lsp::offset(&d.text, &h["range"]["start"])..lsp::offset(&d.text, &h["range"]["end"]))
                    .collect();
                // An empty answer means that clangd does not know this name.
                if !found.is_empty() {
                    d.occurrences = found;
                }
            }
            Pending::Complete { doc, rev, start, include } => {
                // After further changes of the text the answer is outdated, e.g. when a suggestion has already been chosen.
                if id != self.complete_id || self.doc().is_none_or(|d| d.id != doc || d.rev != rev) {
                    return;
                }
                // A header typed without a quote is shown in the list the way it will be inserted.
                let bare = include.and_then(|i| i.quote_at).zip(self.doc()).and_then(|(q, d)| Some((&d.path, d.text.get(q..start)?)));
                let v = result.unwrap_or_default();
                let mut incomplete = v["isIncomplete"].as_bool().unwrap_or(false);
                let (typed, own, cpp) = self.doc().map_or(("", HashSet::new(), true), |d| {
                    let words = d.text.split(|c: char| !c.is_ascii() || !crate::highlight::is_ident(c as u8)).collect();
                    (d.text.get(start..d.cursor).unwrap_or(""), words, d.path.extension().is_none_or(|e| e != "c"))
                });
                // After a change of `#include` we hide nothing until a new list of names arrives.
                let current = |r: &&Reach| self.doc().is_some_and(|d| d.path == r.path && symbols::includes(&d.text) == r.includes);
                let reach = self.reach.as_ref().filter(|r| !r.names.is_empty()).filter(current);
                let usable = |i: &Value| {
                    let name = i["filterText"].as_str().or(i["insertText"].as_str()).unwrap_or("");
                    if own.contains(name) || i["kind"] == 14 {
                        return true; // from this file or a keyword
                    }
                    // Options from sdkconfig and FreeRTOS (`configUSE_…`) would obscure other names, so they appear only after typing
                    // `CONFIG` or `config`.
                    let option = ["CONFIG", "config"].into_iter().find(|p| {
                        name.strip_prefix(p).is_some_and(|r| r.len() > 1 && r.bytes().take(2).all(|c| c.is_ascii_uppercase() || c == b'_'))
                            || *p == "CONFIG" && name.starts_with("CONFIG_")
                    });
                    let qualified = i["label"].as_str().is_some_and(|l| l.trim_start_matches(['•', ' ']).starts_with("std::"));
                    option.is_none_or(|p| typed.starts_with(p))
                        && (cpp || !qualified)
                        && reach.is_none_or(|r| r.names.contains(name))
                };
                let mut items: Vec<_> = v["items"]
                    .as_array()
                    .or(v.as_array())
                    .into_iter()
                    .flatten()
                    // Before clangd has analyzed the file, it gives plain words instead of headers.
                    .filter(|i| include.is_none() || matches!(i["kind"].as_u64(), Some(17 | 19)))
                    .filter(|i| include.is_some() || usable(i))
                    .filter_map(|i| {
                        let mut label = i["label"].as_str()?.trim_start_matches(['•', ' ']).to_owned();
                        let insert = i["textEdit"]["newText"].as_str().or(i["insertText"].as_str());
                        let insert = insert.unwrap_or(&label).to_owned();
                        if let Some((path, typed)) = bare {
                            let name = format!("{typed}{}", insert.trim_end_matches(['"', '>']));
                            let (open, close) = symbols::include_quotes(path, &name);
                            label = format!("{open}{name}{close}");
                        }
                        Some(CompletionItem {
                            detail: i["detail"].as_str().unwrap_or("").into(),
                            filter: i["filterText"].as_str().unwrap_or(&insert).into(),
                            insert,
                            label,
                            snippet: None,
                        })
                    })
                    .collect();
                if include.is_none() && items.len() > 200 {
                    items.truncate(200);
                    incomplete = true;
                }
                if let Some(names) = self.doc().and_then(|d| self.variable_names(d.cursor)).filter(|n| n.start == start) {
                    items.retain(|i| names.items.iter().all(|n| n.insert != i.insert));
                    items.splice(0..0, names.items);
                }
                if include.is_none() {
                    items.extend(self.templates(self.doc().map_or(0, |d| d.cursor)).filter(|t| t.0 == start).into_iter().flat_map(|t| t.1));
                }
                if let Some(inc) = include {
                    items.extend(self.nested_items(inc));
                }
                self.completion =
                    (!items.is_empty()).then_some(Completion { items, start, selected: 0, scroll: true, incomplete, include });
            }
            Pending::Format { doc, rev, save } => match result {
                Ok(v) => {
                    let edits = v.as_array().cloned().unwrap_or_default();
                    if let Some(d) = self.docs.iter_mut().find(|d| d.id == doc && d.rev == rev) {
                        d.set_text(lsp::apply_edits(&d.text, &edits));
                        if save {
                            self.save_all();
                        }
                    }
                }
                Err(e) => self.toast(tr!("analysis.format_failed", error = e), true),
            },
            Pending::Rename(new) => {
                let Some(r) = self.rename.as_ref().filter(|r| r.busy && r.new == new) else { return };
                let old = r.old.clone();
                let outcome = result.and_then(|v| self.semantic_edits(&v, &old));
                let dir = self.dir();
                // Searching the whole project would stop the window.
                self.job(move || {
                    let found = symbols::text_rename(&dir, &old).into_iter().map(|f| f.0).collect();
                    Msg::Renamed(new, outcome, found)
                });
            }
        }
    }

    // ------------------------------------------------------------ renaming

    fn start_rename(&mut self, byte: usize) {
        let Some(d) = self.doc() else { return };
        if d.readonly {
            self.toast(tr!("rename.not_in_project"), true);
            return;
        }
        let Some(name) = self.name(byte).filter(|n| crate::highlight::valid_ident(n)) else {
            self.toast(tr!("rename.place_cursor"), true);
            return;
        };
        self.completion = None;
        self.rename = Some(Rename {
            new: name.clone(),
            old: name,
            semantic: self.lsp.is_some() && symbols::is_code(&self.docs[self.active].path),
            busy: false,
            error: None,
            preview: None,
            focus: true,
            missed: vec![],
            path: self.docs[self.active].path.clone(),
            byte,
        });
    }

    /// Determines the list of changes for the preview.
    pub fn compute_rename(&mut self) {
        let Some(r) = &mut self.rename else { return };
        r.error = None;
        r.preview = None;
        r.missed.clear();
        if !crate::highlight::valid_ident(&r.new) {
            r.error = Some(tr!("rename.invalid_name").into());
            return;
        }
        if r.new == r.old {
            r.error = Some(tr!("rename.same_name").into());
            return;
        }
        r.busy = true;
        let (old, new, semantic, path, byte) =
            (r.old.clone(), r.new.clone(), r.semantic, r.path.clone(), r.byte);
        // The files on disk must match what is visible in the editor.
        let mut ok = self.save_all();
        if ok && semantic {
            ok = self.open_file(&path)
                && self.ask("textDocument/rename", byte, json!({"newName": new}), Pending::Rename(new)).is_some();
        } else if ok {
            let dir = self.dir();
            self.job(move || {
                let hits = symbols::text_rename(&dir, &old);
                Msg::TextRename(old, hits)
            });
        }
        if !ok && let Some(r) = &mut self.rename {
            r.busy = false;
            r.error = Some(tr!("rename.start_failed").into());
        }
    }

    fn current_text(&self, path: &Path) -> Result<String, String> {
        match self.docs.iter().find(|d| d.path == path) {
            Some(d) => Ok(d.text.clone()),
            None => std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display())),
        }
    }

    fn semantic_edits(&self, v: &Value, old: &str) -> Result<Vec<RenameEdit>, String> {
        let dir = self.dir();
        let mut out = vec![];
        for (path, edits) in lsp::workspace_edits(v) {
            if !path.starts_with(&dir) || path.starts_with(dir.join("managed_components")) {
                return Err(tr!("rename.outside_project", path = path.display(), old));
            }
            let text = self.current_text(&path)?;
            let mut ranges: Vec<_> = edits
                .iter()
                .map(|e| lsp::offset(&text, &e["range"]["start"])..lsp::offset(&text, &e["range"]["end"]))
                .collect();
            ranges.sort_by_key(|r| r.start);
            ranges.dedup();
            out.push(RenameEdit { path, ranges, enabled: true });
        }
        if out.is_empty() {
            return Err(tr!("rename.clangd_nothing").into());
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Performs the confirmed rename. First checks all files, then saves.
    pub fn apply_rename(&mut self) {
        let Some(r) = self.rename.take() else { return };
        let (Some(preview), old, new) = (&r.preview, &r.old, &r.new) else { return };
        let mut changes = vec![];
        let mut count = 0;
        for e in preview.iter().filter(|e| e.enabled) {
            let text = match self.current_text(&e.path) {
                Ok(t) => t,
                Err(m) => return self.toast(m, true),
            };
            if e.ranges.iter().any(|r| text.get(r.clone()) != Some(old.as_str())) {
                self.toast(tr!("rename.file_changed", file = e.path.display()), true);
                return;
            }
            let mut out = text;
            for r in e.ranges.iter().rev() {
                out.replace_range(r.clone(), new);
            }
            count += e.ranges.len();
            changes.push((e.path.clone(), out));
        }
        let files = changes.len();
        let errors = self.write_changes(changes);
        if errors.is_empty() {
            self.toast(tr!("rename.done", old, new, count, files), false);
        }
        for e in errors {
            self.toast(e, true);
        }
    }

    /// Saves the corrections after renaming a file: `#include` lines or paths in CMake (`cmake`).
    /// `changes` come from [`symbols::renamed_includes`] or [`symbols::renamed_sources`], with paths after the change.
    pub fn update_paths(&mut self, changes: Vec<(PathBuf, String, usize)>, cmake: bool) {
        if changes.is_empty() {
            return;
        }
        let (count, files) = (changes.iter().map(|c| c.2).sum::<usize>(), changes.len());
        let errors = self.write_changes(changes.into_iter().map(|c| (c.0, c.1)).collect());
        if errors.is_empty() {
            let msg = if cmake { tr!("file.cmake_updated", count, files) } else { tr!("file.includes_updated", count, files) };
            self.toast(msg, false);
        }
        for e in errors {
            self.toast(e, true);
        }
    }

    /// `CMakeLists.txt` of the component with the folder `dir` and its content, also unsaved.
    fn component_cmake(&mut self, dir: &Path) -> Option<(PathBuf, String)> {
        let file = crate::cmake::nearest(dir, &self.dir())?;
        let text = match self.docs.iter_mut().find(|d| d.path == file) {
            Some(d) => {
                d.check_disk();
                if d.conflict.is_some() {
                    return None;
                }
                d.text.clone()
            }
            None => std::fs::read_to_string(&file).ok()?,
        };
        Some((file, text))
    }

    /// Adds a new source file or folder to the list in the component's `CMakeLists.txt`.
    pub fn add_to_cmake(&mut self, path: &Path, list: crate::cmake::List) {
        use crate::cmake::{Added, List};
        let Some((file, text)) = path.parent().and_then(|d| self.component_cmake(d)) else { return };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match crate::cmake::add(&text, &file, &self.dir(), list, path) {
            Added::Changed(new, key) => {
                let errors = self.write_changes(vec![(file, new)]);
                if errors.is_empty() {
                    self.toast(tr!("file.cmake_added", name, list = key), false);
                }
                for e in errors {
                    self.toast(e, true);
                }
            }
            Added::Unclear if list == List::Sources && text.contains("SRCS") => self.toast(tr!("file.add_to_srcs", name), false),
            Added::Unclear | Added::Already => {}
        }
    }

    /// Removes a deleted file or folder from the lists in `CMakeLists.txt`, because ESP-IDF does not accept missing paths.
    pub fn remove_from_cmake(&mut self, path: &Path) {
        let Some((file, text)) = path.parent().and_then(|d| self.component_cmake(d)) else { return };
        let Some(new) = crate::cmake::remove(&text, &file, &self.dir(), path) else { return };
        let errors = self.write_changes(vec![(file, new)]);
        if errors.is_empty() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.toast(tr!("file.cmake_removed", name), false);
        }
        for e in errors {
            self.toast(e, true);
        }
    }

    /// Creates `main/CMakeLists.txt` anew from the files in `main` and its subfolders, and then opens it.
    pub fn rebuild_main_cmake(&mut self) {
        let root = self.dir();
        let file = root.join("main").join(crate::new_item::CMAKE);
        if let Some(d) = self.docs.iter_mut().find(|d| d.path == file) {
            d.check_disk();
            if d.conflict == Some(Conflict::Changed) {
                return self.toast(tr!("app.resolve_conflict_first"), true);
            }
        }
        let text = match crate::import::tree_cmake(&root, "main") {
            Ok(t) => self.family().cmake(t),
            Err(e) => return self.toast(e, true),
        };
        let errors = self.write_changes(vec![(file.clone(), text)]);
        self.tree_cache.clear();
        if errors.is_empty() {
            self.open_file(&file);
            self.toast(tr!("file.cmake_rebuilt"), false);
        }
        for e in errors {
            self.toast(e, true);
        }
    }

    /// Saves new file contents and notifies clangd. Returns the errors.
    pub(crate) fn write_changes(&mut self, changes: Vec<(PathBuf, String)>) -> Vec<String> {
        let history = self.local_history();
        let mut errors = vec![];
        let ch: Vec<_> = changes.iter().map(|c| json!({"uri": lsp::to_uri(&c.0), "type": 2})).collect();
        for (path, text) in changes {
            let res = match self.docs.iter_mut().find(|d| d.path == path) {
                Some(d) => {
                    // The editor keeps text with plain `\n`; `save` restores the line endings of the file.
                    d.set_text(text.replace("\r\n", "\n"));
                    d.save()
                }
                None => {
                    history.record_disk(&path, Kind::Outside);
                    crate::settings::write_atomic(&path, text.as_bytes())
                        .map(|()| history.record(&path, &text, Kind::Saved))
                        .map_err(|e| format!("{}: {e}", path.display()))
                }
            };
            errors.extend(res.err());
        }
        self.sync_docs(true);
        if let Some(l) = &self.lsp {
            l.notify("workspace/didChangeWatchedFiles", json!({"changes": ch}));
        }
        self.analyze_again();
        errors
    }

    /// After a file is saved clangd checks whether the headers of the open files have changed.
    fn analyze_again(&self) {
        let Some(l) = &self.lsp else { return };
        for d in self.docs.iter().filter(|d| d.synced.is_some()) {
            l.notify("textDocument/didSave", json!({"textDocument": {"uri": lsp::to_uri(&d.path)}}));
        }
    }

    // ------------------------------------------------------------ search

    pub fn run_search(&mut self) {
        self.open_tab(Tab::Search);
        self.show_bottom = true;
        self.search.id += 1;
        self.search.results.clear();
        self.search.running = !self.search.query.is_empty();
        self.search.shown = true;
        if !self.search.running {
            return;
        }
        let (id, q, c, w) = (self.search.id, self.search.query.clone(), self.search.case, self.search.word);
        if self.search.in_file {
            // Text from the editor, so also unsaved.
            match self.doc().map(|d| (d.path.clone(), d.text.clone())) {
                Some((path, text)) => self.job(move || Msg::Search(id, symbols::search_text(&path, &text, &q, c, w))),
                None => self.search.running = false,
            }
            return;
        }
        self.save_all();
        let dir = self.dir();
        self.job(move || Msg::Search(id, symbols::search_project(&dir, &q, c, w)));
    }

    /// Clears the list of results; a running search is abandoned, and the typed phrase stays.
    pub fn clear_search(&mut self) {
        self.search.id += 1;
        self.search.results.clear();
        (self.search.running, self.search.shown) = (false, false);
    }

    pub fn update_find(&mut self) {
        let Some(d) = self.docs.get(self.active) else { return };
        if !self.find.open {
            self.find.matches.clear();
            self.find.key = None;
            return;
        }
        let key = (d.id, d.rev, self.find.query.clone(), self.find.case);
        if self.find.key.as_ref() != Some(&key) {
            self.find.matches = symbols::find_text(&d.text, &self.find.query, self.find.case, false);
            self.find.key = Some(key);
        }
    }

    pub fn find_next(&mut self, back: bool) {
        self.update_find();
        let Some(d) = self.docs.get_mut(self.active) else { return };
        let m = &self.find.matches;
        let hit = if back {
            m.iter().rev().find(|r| r.start < d.cursor.saturating_sub(self.find.query.len())).or(m.last())
        } else {
            m.iter().find(|r| r.start >= d.cursor).or(m.first())
        };
        if let Some(r) = hit.cloned() {
            d.goto(r.clone());
            d.cursor = r.end;
        }
    }

    pub fn replace_all(&mut self) {
        self.update_find();
        let Some(d) = self.docs.get_mut(self.active).filter(|d| !d.readonly) else { return };
        let n = self.find.matches.len();
        let mut text = d.text.clone();
        for r in self.find.matches.iter().rev() {
            text.replace_range(r.clone(), &self.find.replace);
        }
        d.set_text(text);
        self.toast(tr!("find.replaced", count = n), false);
    }

    // ------------------------------------------------------------ loop

    /// Called before every drawing.
    pub fn tick(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.message(m);
        }
        self.lsp_poll();
        self.task_built();
        self.task_finished();
        self.debug_poll();
        self.git_poll();
        self.ai_tick();
        // The menuconfig text was in its window, so nothing stays in the console after it is closed.
        if !self.menuconfig_open && self.task.as_ref().is_some_and(|t| t.kind == TaskKind::Menuconfig && t.handled) {
            self.task = None;
        }
        self.sync_docs(false);
        self.autosave();
        self.git_base();
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        if self.project.is_some() && self.last_poll.elapsed() > Duration::from_secs(2) {
            self.last_poll = now;
            for d in &mut self.docs {
                d.check_disk();
            }
            self.tree_cache.clear();
            self.git_refresh();
            self.check_db();
            if self.project_dirty {
                self.store_project();
            }
        }
        if self.project.is_some() || !self.toasts.is_empty() {
            self.ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Git(r) => self.git_reply(r),
            Msg::Reset(port, r) => {
                self.resetting = false;
                match r {
                    Ok(()) => self.toast(tr!("board.reset_done", port), false),
                    Err(error) => self.toast(tr!("board.reset_failed", port, error), true),
                }
            }
            Msg::LogSaved(path, r) => match r {
                Ok(()) => self.toast(tr!("monitor.saved", path = path.display()), false),
                Err(error) => {
                    // Without this the button would show that recording is in progress until the next line from the board.
                    if let Some(mut l) = self.monitor_log().filter(|l| l.saving() == Some(&path)) {
                        l.stop_saving();
                    }
                    self.toast(tr!("monitor.save_failed", path = path.display(), error), true);
                }
            },
            Msg::Size(dir, r) => {
                if dir == self.dir() {
                    self.size = r;
                }
            }
            Msg::Files(dir, files) => {
                if dir == self.dir()
                    && let Some(Dialog::OpenFile(w)) = &mut self.dialog
                {
                    w.files = Some(files);
                }
            }
            Msg::Deleted(dir, found) => {
                if let Some(Dialog::History(w)) = &mut self.dialog
                    && let Window::Deleted { dir: shown, files } = &mut **w
                    && *shown == dir
                {
                    *files = Some(found);
                }
            }
            Msg::Counterpart(from, other) => {
                // In the meantime the user may have switched to another file.
                if self.doc().is_none_or(|d| d.path != from) {
                    return;
                }
                match other {
                    Some(p) => self.show_file(&p),
                    None => self.toast(tr!("navigate.no_pair", file = from.file_name().unwrap_or_default().to_string_lossy()), true),
                }
            }
            Msg::Header(from, spec, file) => {
                if self.doc().is_none_or(|d| d.path != from) {
                    return;
                }
                match file {
                    Some(p) => self.jump(&p, |_| {}),
                    None => self.toast(tr!("navigate.no_header", file = spec), true),
                }
            }
            Msg::Env(path, r) => {
                // The project could have been closed or changed in the meantime.
                if self.project.is_none() || self.installation().is_none_or(|i| i.path != path) {
                    return;
                }
                self.env_loading = false;
                match r {
                    Ok(env) => {
                        self.env = Some(env);
                        self.db_mtime = None;
                        self.check_db();
                        self.measure_size();
                        if std::mem::take(&mut self.configure_on_env) {
                            self.configure();
                        }
                    }
                    Err(e) => {
                        self.toast(e.clone(), true);
                        self.env_error = Some(e);
                    }
                }
            }
            Msg::Db(dir, r) => {
                self.db_busy = false;
                if dir != self.dir() {
                    return;
                }
                match r {
                    Ok(changed) if changed || self.lsp.is_none() => self.start_lsp(),
                    Ok(_) => {}
                    Err(e) => self.toast(e, true),
                }
            }
            Msg::Installs(i) => {
                self.installs = i;
                if self.project.is_some() && !self.task_running() {
                    self.load_env();
                }
            }
            Msg::Registers(target, r) if target == self.registers.target => {
                let v = &mut self.registers;
                (v.chip, v.error) = r.map_or_else(|e| (None, Some(e)), |chip| (chip, None));
                v.lookup = crate::registers::Lookup::Missing;
            }
            Msg::Registers(..) => {}
            Msg::Releases(r) => self.releases = Some(r),
            Msg::Eim(r) => self.eim_downloaded(r),
            Msg::Examples(idf, list) => {
                self.examples.insert(idf, list);
            }
            Msg::ImportPlan(from, r) => {
                if let Some(Dialog::Import(n)) = &mut self.dialog
                    && n.scanned.as_ref() == Some(&from)
                {
                    if let Ok(p) = &r {
                        n.name.clone_from(&p.name);
                        n.target.clone_from(&p.target);
                        n.choose_sdk = true;
                    }
                    n.plan = Some(r);
                }
            }
            Msg::Imported(r) => match (r, &mut self.dialog) {
                (Ok(p), Some(Dialog::Import(_))) => {
                    self.dialog = None;
                    self.set_project(p, true);
                }
                (Err(e), Some(Dialog::Import(n))) => {
                    n.busy = false;
                    n.error = Some(e);
                }
                // The window was closed while copying.
                (Ok(p), _) => self.toast(tr!("import.done", path = p.dir().display()), false),
                (Err(e), _) => self.toast(e, true),
            },
            Msg::ProjectMentions(file, found) => {
                if let Some(Dialog::RenameProject(w)) = &mut self.dialog
                    && w.file == file
                {
                    w.found = Some(found);
                }
            }
            Msg::ProjectRenamed(old, r) => self.project_renamed(&old, r),
            Msg::Fonts(fonts) => self.fonts = fonts,
            Msg::AiSession(since, session) => self.resume_ai(since, session),
            Msg::Launcher(Ok(c)) => {
                let file = c.file.display();
                self.toast(if c.new { tr!("launcher.created", file) } else { tr!("launcher.exists", file) }, false);
            }
            Msg::Launcher(Err(error)) => self.toast(tr!("launcher.failed", error), true),
            Msg::Associated(Ok(true)) => self.toast(tr!("app.associated"), false),
            Msg::SecondStart(project) => self.second_start(project),
            Msg::Associated(Ok(false)) | Msg::FolderOpened(Ok(())) => {}
            Msg::FolderOpened(Err(error)) => self.toast(tr!("start.open_folder_failed", error), true),
            Msg::Associated(Err(error)) => self.toast(tr!("app.associate_failed", error), true),
            Msg::Picked(what, path) => match (what, &mut self.dialog) {
                (Pick::OpenProject, _) => {
                    self.open_project(&path);
                }
                (Pick::EspressifRoot, _) => self.add_root(path),
                (Pick::Language, _) => self.import_language(&path),
                (Pick::NewPatch, _) => self.git_patch(true, path),
                (Pick::Patch, _) => self.git_patch(false, path),
                (Pick::Log, _) => self.save_log(path),
                (Pick::Problems, _) => self.save_problems(path),
                (Pick::ProjectParent, Some(Dialog::Git(w))) => w.picked(&path),
                (Pick::ProjectParent, Some(Dialog::NewProject(n))) => n.parent = path.display().to_string(),
                (Pick::ProjectParent, Some(Dialog::Import(n))) => n.parent = path.display().to_string(),
                (Pick::ProjectParent, Some(Dialog::Settings(w))) => w.options.projects_dir = path,
                (Pick::Firmware, Some(Dialog::FlashFile(w))) => w.path = path.display().to_string(),
                (Pick::ImportSource, Some(Dialog::Import(n))) => n.from = path.display().to_string(),
                (Pick::InstallRoot, Some(Dialog::Idf(m))) => m.root = path.display().to_string(),
                (Pick::InstallRoot, Some(Dialog::Settings(w))) => w.manager().root = path.display().to_string(),
                _ => {}
            },
            Msg::Search(id, r) => {
                if id == self.search.id {
                    self.search.running = false;
                    self.search.results = r;
                }
            }
            Msg::Headers(path, found) => {
                self.headers_busy = false;
                let own = path.file_name().map(|n| format!("\"{}\"", n.to_string_lossy()));
                for (name, mut headers) in found {
                    headers.retain(|h| Some(h) != own.as_ref());
                    self.headers.insert((path.clone(), name), (headers, Instant::now()));
                }
                let paths: Vec<_> = self.docs.iter().map(|d| d.path.clone()).collect();
                for p in paths {
                    self.missing_headers(&p);
                }
            }
            Msg::Nested(path, found) => {
                self.nested_busy = false;
                let first = self.nested.insert(path.clone(), (found, Instant::now())).is_none();
                // A list opened before the first read does not have these headers yet.
                let at = self.doc().filter(|d| first && d.path == path).map(|d| d.cursor);
                if let Some(at) = at.filter(|at| self.doc().is_some_and(|d| include_at(&d.text, *at).is_some_and(|i| i.start < *at))) {
                    self.action(Action::Complete(at));
                }
            }
            Msg::Reach(r) => {
                self.reach_busy = false;
                let first = self.reach.as_ref().is_none_or(|o| o.path != r.path || o.includes != r.includes || o.others != r.others);
                // The `#include` lines may have changed while reading.
                let old = self.doc().is_some_and(|d| d.path != r.path || symbols::includes(&d.text) != r.includes);
                self.reach = Some(r);
                // The open list was made without this data, so we ask again.
                let open = self.completion.as_ref().filter(|c| (first || old) && c.include.is_none()).map(|c| c.start);
                if let Some(at) = self.doc().map(|d| d.cursor).filter(|at| open.is_some_and(|s| s < *at)) {
                    self.action(Action::Complete(at));
                }
            }
            Msg::Symbol(id, defs, decls) => {
                if let Some(l) = self.lookup.as_mut().filter(|l| l.id == id) {
                    if !defs.is_empty() || l.defs.is_none() {
                        l.defs = Some(defs);
                    }
                    // Declarations indicated by clangd are more reliable than those found in text.
                    if l.decls.as_ref().is_none_or(Vec::is_empty) {
                        l.decls = Some(decls);
                    }
                    self.lookup_ready();
                }
            }
            Msg::AllReferences(id, (defs, decls, refs)) => {
                if let Some(l) = self.lookup.as_mut().filter(|l| l.id == id) {
                    l.extra = (defs, decls);
                    l.refs = Some(refs);
                    self.lookup_ready();
                }
            }
            Msg::Renamed(new, outcome, mut found) => {
                if let Some(r) = self.rename.as_mut().filter(|r| r.busy && r.new == new) {
                    r.busy = false;
                    match outcome {
                        Ok(edits) => {
                            found.retain(|p| !edits.iter().any(|e| e.path == *p));
                            r.preview = Some(edits);
                        }
                        Err(e) => r.error = Some(e),
                    }
                    r.missed = found;
                }
            }
            Msg::TextRename(old, hits) => {
                if let Some(r) = self.rename.as_mut().filter(|r| r.busy && r.old == old) {
                    r.busy = false;
                    if hits.is_empty() {
                        r.error = Some(tr!("analysis.no_references").into());
                    } else {
                        r.preview = Some(
                            hits.into_iter()
                                .map(|(path, ranges)| RenameEdit { path, ranges, enabled: true })
                                .collect(),
                        );
                    }
                }
            }
        }
    }

    pub fn has_unsaved(&self) -> bool {
        self.docs.iter().any(|d| d.dirty() && !d.readonly)
    }

    pub fn resolve_conflict(&mut self, i: usize, keep_mine: bool) {
        let Some(d) = self.docs.get_mut(i) else { return };
        let gone = d.conflict == Some(Conflict::Deleted);
        let r = if keep_mine {
            d.save()
        } else if gone {
            d.keep();
            self.forget_doc(i);
            Ok(())
        } else {
            d.reload()
        };
        if let Err(e) = r {
            self.toast(e, true);
        }
    }
}

/// EIM writes logs to the current directory when it cannot use its own.
fn root_cwd() -> PathBuf {
    dirs::home_dir().unwrap_or_else(std::env::temp_dir)
}
