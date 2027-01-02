//! Git support in the interface: the menu, windows and the “Git” tab in the bottom panel. The names of Git commands (Pull, Commit, Push,
//! Merge…) are deliberately the same in every language.

use crate::app::{App, Msg, Pick, Tab};
use crate::commit_ui::{self, CommitForm, PushForm, Sizes};
use crate::dialogs::{self, Dialog};
use crate::diff_view::Diff;
use crate::git::{self, Change, Commit, Host, Info, Page};
use crate::icons::{GAP, Icon};
use crate::log_view::{self, Log};
use crate::shortcuts::Command;
use crate::terminal::Terminal;
use crate::text_menu::text_field;
use crate::ui::{ACCENT, DANGER};
use egui::containers::menu::SubMenuButton;
use egui::{Align, Atom, Button, Color32, ComboBox, Grid, Layout, RichText, Role, ScrollArea, TextEdit, Ui, WidgetInfo, vec2};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) const GREEN: Color32 = Color32::from_rgb(0x4B, 0xA8, 0x58);
pub(crate) const BLUE: Color32 = Color32::from_rgb(0x36, 0x94, 0xD8);

/// Changes made by other programs in files that are not open are noticed after this time.
const MARKS_EVERY: Duration = Duration::from_secs(10);

/// Files of the project that differ from the last commit, for the file tree.
#[derive(Default)]
pub struct Marks {
    /// The project directory the marks belong to.
    dir: PathBuf,
    /// The letters from `Change::letter`.
    files: HashMap<PathBuf, char>,
    /// Folders with changed files.
    folders: HashMap<PathBuf, char>,
    /// The state of the repository for which the files were last requested, and when.
    seen: Option<(QuickState, Instant)>,
    /// `git` is running.
    waiting: bool,
}

type QuickState = (Option<git::Stamp>, Vec<Option<(std::time::SystemTime, u64)>>);

impl Marks {
    /// The state of a file; for a folder with `inside` also of the files in it.
    pub fn of(&self, path: &Path, inside: bool) -> Option<char> {
        self.files.get(path).or_else(|| self.folders.get(path).filter(|_| inside)).copied()
    }

    fn set(&mut self, root: &Path, changes: &[Change]) {
        self.files.clear();
        self.folders.clear();
        for c in changes {
            let (path, letter) = (root.join(&c.path), c.letter());
            for dir in path.ancestors().skip(1).take_while(|d| *d != root) {
                let mark = self.folders.entry(dir.to_owned()).or_insert('M');
                if letter == '!' {
                    *mark = letter;
                }
            }
            self.files.insert(path, letter);
        }
    }
}

/// Commands from the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Init,
    Commit,
    Push,
    Update,
    Pull,
    Fetch,
    Merge,
    Rebase,
    Branches,
    NewBranch,
    NewTag,
    Reset,
    Log,
    CreatePatch,
    ApplyPatch,
    Stash,
    Unstash,
    Diff,
    Rollback,
    Add,
    Ignore,
    Blame,
    CompareRevision,
    CompareBranch,
    History,
    Revision,
    Web(Host, Page),
    Remotes,
    Clone,
    Operations,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Self::Init => tr!("git.init"),
            Self::Commit => "Commit…",
            Self::Push => "Push…",
            Self::Update => tr!("git.update"),
            Self::Pull => "Pull…",
            Self::Fetch => "Fetch",
            Self::Merge => "Merge…",
            Self::Rebase => "Rebase…",
            Self::Branches => tr!("git.branches"),
            Self::NewBranch => tr!("git.new_branch"),
            Self::NewTag => tr!("git.new_tag"),
            Self::Reset => "Reset HEAD…",
            Self::Log => tr!("git.log"),
            Self::CreatePatch => tr!("git.create_patch"),
            Self::ApplyPatch => tr!("git.apply_patch"),
            Self::Stash => tr!("git.stash"),
            Self::Unstash => tr!("git.unstash"),
            Self::Diff => tr!("git.diff"),
            Self::Rollback => tr!("git.rollback"),
            Self::Add => tr!("git.add"),
            Self::Ignore => tr!("git.ignore"),
            Self::Blame => tr!("git.blame"),
            Self::CompareRevision => tr!("git.compare_revision"),
            Self::CompareBranch => tr!("git.compare_branch"),
            Self::History => tr!("git.history"),
            Self::Revision => tr!("git.revision"),
            Self::Web(Host::GitHub, Page::Home) => tr!("git.github_open"),
            Self::Web(Host::GitLab, Page::Home) => tr!("git.gitlab_open"),
            Self::Web(Host::Bitbucket, Page::Home) => tr!("git.bitbucket_open"),
            Self::Web(Host::Codeberg, Page::Home) => tr!("git.codeberg_open"),
            Self::Web(Host::GitLab, Page::Requests) => "Merge Requests",
            Self::Web(Host::GitLab, Page::NewRequest) => tr!("git.new_mr"),
            Self::Web(_, Page::Requests) => "Pull Requests",
            Self::Web(_, Page::NewRequest) => tr!("git.new_pr"),
            Self::Web(_, Page::Issues) => "Issues",
            Self::Remotes => tr!("git.remotes"),
            Self::Clone => "Clone…",
            Self::Operations => tr!("git.operations"),
        }
    }

    /// The name without the ellipsis: the window title and notifications.
    fn title(self) -> &'static str {
        self.label().trim_end_matches('…')
    }

    /// The mark before the name; `Some(color)` when it does not have the color of the text.
    fn icon(self) -> Option<(Icon, Option<Color32>)> {
        Some(match self {
            Self::Commit => (Icon::CHECK, Some(GREEN)),
            Self::Push => (Icon::PUSH, Some(GREEN)),
            Self::Update => (Icon::PULL, Some(BLUE)),
            Self::Merge => (Icon::MERGE, None),
            Self::Branches => (Icon::BRANCH, None),
            Self::Reset | Self::Rollback => (Icon::UNDO, None),
            Self::Log => (Icon::LOG, None),
            Self::Add => (Icon::PLUS, None),
            Self::Ignore => (Icon::IGNORE, None),
            // White leaves the colors of the file.
            Self::Diff => (Icon::DIFF, Some(Color32::WHITE)),
            Self::History => (Icon::HISTORY, None),
            _ => return None,
        })
    }

    fn command(self) -> Option<Command> {
        Some(match self {
            Self::Commit => Command::GitCommit,
            Self::Push => Command::GitPush,
            Self::Update => Command::GitUpdate,
            Self::Branches => Command::GitBranches,
            Self::Add => Command::GitAdd,
            Self::Rollback => Command::GitRollback,
            Self::Operations => Command::GitOperations,
            _ => return None,
        })
    }
}

/// Results of the threads.
pub enum Reply {
    Info(PathBuf, Result<Box<Info>, String>),
    Done { root: PathBuf, title: String, result: Result<(), String>, then: Then },
    View(Result<View, String>),
    /// The differences of a file for the “Commit” window.
    Preview { root: PathBuf, file: String, diff: Result<Box<Diff>, String> },
    /// Files of the commits in the “Push” window.
    Files { root: PathBuf, files: Result<HashMap<String, Vec<Change>>, String> },
    /// Files of the commit chosen in the Git history, and the differences of one of them.
    LogFiles { root: PathBuf, hash: String, files: Result<Vec<Change>, String> },
    LogDiff { root: PathBuf, hash: String, file: String, diff: Result<Box<Diff>, String> },
    Page(Result<String, String>),
    /// The changed files of the project directory `dir`, for the file tree.
    Marks { root: PathBuf, dir: PathBuf, changes: Result<Vec<Change>, String> },
    /// The file text from the last commit for which the repository state was given.
    Base { path: PathBuf, stamp: git::Stamp, text: Option<String> },
}

/// What to do with the open window after a successful command.
pub enum Then {
    Close,
    /// Refreshes the lists in the window.
    Keep,
    /// After a commit; `true` goes on to the “Push” window.
    Committed(PathBuf, bool),
    /// After deleting these files.
    Removed(Vec<PathBuf>),
}

/// The content of the “Git” tab.
pub enum View {
    /// The result of a command from the terminal, or nothing.
    Output,
    Text { title: String, lines: Vec<String>, diff: bool },
    Log(Box<Log>),
}

fn text_view(title: String, text: &str, diff: bool) -> View {
    let lines = text.lines().map(|l| l.trim_end_matches('\r').to_owned()).collect();
    View::Text { title, lines, diff }
}

pub struct State {
    /// The repository of the open project.
    pub root: Option<PathBuf>,
    /// The current branch of this repository.
    pub branch: Option<String>,
    pub marks: Marks,
    pub busy: bool,
    pub term: Option<Terminal>,
    handled: bool,
    /// The directory of the repository being cloned.
    cloned: Option<PathBuf>,
    pub view: View,
    /// The history to return to from the commit preview.
    back: Option<View>,
    /// The description of a commit not made yet; it survives closing the window.
    pub(crate) draft: String,
    /// The sizes of the parts of the “Commit” and “Push” windows.
    pub sizes: Sizes,
    /// The repository the patch file is being chosen for.
    patch: PathBuf,
}

impl Default for State {
    fn default() -> Self {
        Self {
            root: None,
            branch: None,
            marks: Marks::default(),
            busy: false,
            term: None,
            handled: true,
            cloned: None,
            view: View::Output,
            back: None,
            draft: String::new(),
            sizes: Sizes::default(),
            patch: PathBuf::new(),
        }
    }
}

impl State {
    pub(crate) fn running(&self) -> bool {
        self.term.as_ref().is_some_and(Terminal::running)
    }

    /// The Git history, when it is shown.
    pub(crate) fn log(&mut self) -> Option<&mut Log> {
        if let View::Log(log) = &mut self.view { Some(log) } else { None }
    }

    /// The Git history, also when a commit opened from it covers it.
    pub(crate) fn any_log(&mut self) -> Option<&mut Log> {
        match (&mut self.view, &mut self.back) {
            (View::Log(log), _) | (_, Some(View::Log(log))) => Some(log),
            _ => None,
        }
    }

    pub(crate) fn can_clear(&self) -> bool {
        !matches!(self.view, View::Output) || self.term.as_ref().is_some_and(Terminal::can_clear)
    }

    /// Empties the “Git” tab. The output of a command that is still running stays when something else covers it.
    pub(crate) fn clear(&mut self) {
        let covered = !matches!(self.view, View::Output);
        self.view = View::Output;
        self.back = None;
        match &mut self.term {
            Some(t) if t.running() => {
                if !covered {
                    // The row with the cursor may be a password question.
                    t.clear(true);
                }
            }
            // The result of the command has not been reported yet.
            Some(t) if !self.handled => t.clear(false),
            _ => self.term = None,
        }
    }
}

pub struct Window {
    pub(crate) root: PathBuf,
    /// The file or folder the window was opened for.
    pub(crate) path: PathBuf,
    pub(crate) kind: Kind,
    info: Option<Box<Info>>,
    filled: bool,
    pub(crate) focus: bool,
    pub(crate) error: Option<String>,
}

pub enum Kind {
    Commit(Box<CommitForm>),
    Push(Box<PushForm>),
    Update { rebase: bool },
    Pull { remote: String, branch: String, rebase: bool },
    Merge { branch: String, no_ff: bool },
    Rebase { onto: String },
    Branches { selected: String, force: bool },
    NewBranch { name: String, from: String, checkout: bool },
    NewTag { name: String, message: String, on: String },
    Reset { mode: &'static str, to: String },
    Stash { message: String, untracked: bool },
    Unstash { selected: usize },
    /// `new`: whether to delete the new files too.
    Rollback { new: bool },
    /// Comparison of a file with a commit or a branch.
    Compare { with: String, branch: bool },
    Remotes { name: String, url: String },
    Clone { url: String, parent: String, name: Option<String>, submodules: bool },
    Cloned,
    Operations,
}

impl Kind {
    fn title(&self) -> &'static str {
        match self {
            Self::Commit(_) => Act::Commit,
            Self::Push(_) => Act::Push,
            Self::Update { .. } => Act::Update,
            Self::Pull { .. } => Act::Pull,
            Self::Merge { .. } => Act::Merge,
            Self::Rebase { .. } => Act::Rebase,
            Self::Branches { .. } => Act::Branches,
            Self::NewBranch { .. } => Act::NewBranch,
            Self::NewTag { .. } => Act::NewTag,
            Self::Reset { .. } => Act::Reset,
            Self::Stash { .. } => Act::Stash,
            Self::Unstash { .. } => Act::Unstash,
            Self::Rollback { .. } => Act::Rollback,
            Self::Compare { branch: true, .. } => Act::CompareBranch,
            Self::Compare { .. } => Act::CompareRevision,
            Self::Remotes { .. } => Act::Remotes,
            Self::Clone { .. } | Self::Cloned => Act::Clone,
            Self::Operations => Act::Operations,
        }
        .title()
    }

    fn needs_info(&self) -> bool {
        !matches!(self, Self::Clone { .. } | Self::Cloned | Self::Operations)
    }

    pub fn clone(parent: &Path) -> Self {
        Self::Clone { url: String::new(), parent: parent.display().to_string(), name: None, submodules: true }
    }
}

impl Window {
    pub fn new(root: PathBuf, path: PathBuf, kind: Kind) -> Self {
        Self { root, path, kind, info: None, filled: false, focus: true, error: None }
    }

    /// The folder chosen in the system window.
    pub fn picked(&mut self, dir: &Path) {
        if let Kind::Clone { parent, .. } = &mut self.kind {
            *parent = dir.display().to_string();
        }
    }

    /// Accepts the repository state, and the first time enters the default values.
    fn accept(&mut self, info: Box<Info>) {
        let first = !std::mem::replace(&mut self.filled, true);
        let i = &*info;
        let default_remote = || {
            let first = i.remotes.iter().find(|(n, _)| n == "origin").or(i.remotes.first());
            i.upstream.clone().unwrap_or_else(|| (first.map(|(n, _)| n.clone()).unwrap_or_default(), i.branch.clone()))
        };
        match &mut self.kind {
            Kind::Commit(form) => {
                let CommitForm { message, selected, name, email, preview, .. } = &mut **form;
                if first {
                    // New files must be selected by the user, unless the window concerns that very file.
                    let wanted = |c: &&Change| {
                        let file = self.root.join(&c.path);
                        file == self.path || !c.untracked() && !c.conflict() && (i.state.is_some() || file.starts_with(&self.path))
                    };
                    *selected = i.changes.iter().filter(wanted).map(|c| c.path.clone()).collect();
                    name.clone_from(&i.user);
                    email.clone_from(&i.email);
                    if message.is_empty() {
                        message.clone_from(&i.merge_message);
                    }
                }
                selected.retain(|s| i.changes.iter().any(|c| c.path == *s));
                preview.take_if(|p| !i.changes.iter().any(|c| c.path == p.file));
                if let Some(p) = preview {
                    // The file may have changed too.
                    p.asked = false;
                }
            }
            Kind::Push(form) => {
                if first {
                    (form.remote, form.target) = default_remote();
                }
                form.asked = false;
            }
            Kind::Pull { remote, branch, .. } if first => (*remote, *branch) = default_remote(),
            Kind::Branches { selected, force } if !i.branches.contains(selected) && !i.remote_branches.contains(selected) => {
                selected.clone_from(&i.branch);
                *force = false;
            }
            Kind::Unstash { selected } => *selected = (*selected).min(i.stashes.len().saturating_sub(1)),
            _ => {}
        }
        self.info = Some(info);
    }
}

impl App {
    /// Performs a menu command for the file or folder `path`.
    pub fn git(&mut self, act: Act, path: &Path) {
        if self.git.busy || self.git.running() && !matches!(act, Act::Log | Act::History | Act::Diff | Act::Blame | Act::Revision) {
            return self.toast(tr!("git.busy"), true);
        }
        // Git sees only what is on disk.
        if !self.save_all() {
            return;
        }
        let path = path.to_owned();
        match act {
            Act::Clone => {
                let parent = self.settings.projects_dir.clone();
                return self.git_window(Window::new(PathBuf::new(), path, Kind::clone(&parent)));
            }
            Act::Init => return self.git_run(&path.clone(), act.title(), Then::Close, move || git::init(&path)),
            _ => {}
        }
        let Some(root) = git::root_of(&path) else { return self.toast(tr!("git.no_repo"), true) };
        let head = || "HEAD".to_owned();
        let kind = match act {
            Act::Commit => Kind::Commit(Box::new(CommitForm { message: self.git.draft.clone(), ..Default::default() })),
            Act::Push => Kind::Push(Box::default()),
            Act::Update => Kind::Update { rebase: false },
            Act::Pull => Kind::Pull { remote: String::new(), branch: String::new(), rebase: false },
            Act::Merge => Kind::Merge { branch: String::new(), no_ff: false },
            Act::Rebase => Kind::Rebase { onto: String::new() },
            Act::Branches => Kind::Branches { selected: String::new(), force: false },
            Act::NewBranch => Kind::NewBranch { name: String::new(), from: head(), checkout: true },
            Act::NewTag => Kind::NewTag { name: String::new(), message: String::new(), on: head() },
            Act::Reset => Kind::Reset { mode: "mixed", to: head() },
            Act::Stash => Kind::Stash { message: String::new(), untracked: false },
            Act::Unstash => Kind::Unstash { selected: 0 },
            Act::Rollback => Kind::Rollback { new: true },
            Act::CompareRevision => Kind::Compare { with: head(), branch: false },
            Act::CompareBranch => Kind::Compare { with: String::new(), branch: true },
            Act::Remotes => Kind::Remotes { name: "origin".into(), url: String::new() },
            Act::Operations => Kind::Operations,
            _ => return self.git_direct(act, root, path),
        };
        self.git_window(Window::new(root, path, kind));
    }

    /// Commands without their own window.
    fn git_direct(&mut self, act: Act, root: PathBuf, path: PathBuf) {
        let title = match git::relative(&root, &path) {
            rel if rel.is_empty() => act.title().to_owned(),
            rel => format!("{}: {rel}", act.title()),
        };
        match act {
            Act::Web(host, page) => self.job(move || Msg::Git(Reply::Page(git::web_page(&root, host, page)))),
            Act::Fetch => self.git_terminal(act.title(), &root, &["fetch", "--all"], None),
            Act::Add => self.git_run(&root.clone(), &title, Then::Close, move || git::add(&root, &path)),
            Act::Ignore => self.git_run(&root.clone(), &title, Then::Close, move || git::ignore(&root, &path)),
            Act::Log | Act::History => {
                let path = if act == Act::Log { root.clone() } else { path };
                self.git_log(root, path, title);
            }
            Act::Diff => self.git_view(move || Log::changes(root, path, title).map(|log| View::Log(Box::new(log)))),
            Act::Blame => self.git_view(move || git::blame(&root, &path).map(|t| text_view(title, &t, false))),
            Act::Revision => self.git_view(move || git::revision(&root, &path).map(|t| text_view(title, &t, false))),
            Act::CreatePatch | Act::ApplyPatch => {
                let start = self.dir();
                self.git.patch = root;
                self.pick(if act == Act::CreatePatch { Pick::NewPatch } else { Pick::Patch }, &start);
            }
            _ => {}
        }
    }

    /// The patch file chosen in the system window.
    pub fn git_patch(&mut self, create: bool, file: PathBuf) {
        let root = self.git.patch.clone();
        let act = if create { Act::CreatePatch } else { Act::ApplyPatch };
        if !self.save_all() {
            return;
        }
        self.git_run(&root.clone(), act.title(), Then::Close, move || {
            if create { git::create_patch(&root, &file) } else { git::apply_patch(&root, &file) }
        });
    }

    fn git_window(&mut self, w: Window) {
        if w.kind.needs_info() {
            self.git_info(&w.root);
        }
        self.dialog = Some(Dialog::Git(Box::new(w)));
    }

    pub(crate) fn git_info(&self, root: &Path) {
        let root = root.to_owned();
        self.job(move || {
            let info = git::info(&root).map(Box::new);
            Msg::Git(Reply::Info(root, info))
        });
    }

    fn git_log(&self, root: PathBuf, path: PathBuf, title: String) {
        self.git_view(move || Log::read(root, path, title).map(|log| View::Log(Box::new(log))));
    }

    fn git_view(&self, f: impl FnOnce() -> Result<View, String> + Send + 'static) {
        self.job(move || Msg::Git(Reply::View(f())));
    }

    /// A command that changes the repository; only one runs at a time.
    pub(crate) fn git_run(&mut self, root: &Path, title: &str, then: Then, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        if self.git.busy || self.git.running() {
            return self.toast(tr!("git.busy"), true);
        }
        self.git.busy = true;
        let (root, title) = (root.to_owned(), title.to_owned());
        self.job(move || Msg::Git(Reply::Done { root, title, result: f(), then }));
    }

    /// A network command in the “Git” tab: a password question can be answered there.
    pub(crate) fn git_terminal(&mut self, title: &str, dir: &Path, args: &[&str], cloned: Option<PathBuf>) {
        if self.git.busy || self.git.running() {
            return self.toast(tr!("git.busy"), true);
        }
        let argv: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();
        // Without an editor: the merge description after `pull` is the default one.
        let env = [("GIT_EDITOR", "true"), ("GIT_PAGER", "cat")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        let ctx = self.ctx.clone();
        match Terminal::spawn_with(title, &argv, dir, &env, &argv.join(" "), None, move || ctx.request_repaint()) {
            Ok(t) => {
                self.git.term = Some(t);
                self.git.handled = false;
                self.git.cloned = cloned;
                self.git_show(View::Output);
                self.focus_terminal = true;
            }
            Err(e) => self.toast(e, true),
        }
    }

    fn git_show(&mut self, view: View) {
        self.git.view = view;
        self.git.back = None;
        self.open_tab(Tab::Git);
        self.show_bottom = true;
    }

    /// The files on disk may have changed.
    fn git_changed(&mut self) {
        self.git.marks.seen = None;
        self.git_refresh();
        self.tree_cache.clear();
        for d in &mut self.docs {
            d.check_disk();
        }
    }

    /// Checks whether the project lies in a repository and on which branch.
    pub fn git_refresh(&mut self) {
        self.git.root = self.project.as_ref().and_then(|p| git::root_of(p.dir()));
        self.git.branch = self.git.root.as_deref().and_then(git::head);
        for d in &mut self.docs {
            d.git.checked = false;
        }
        self.git_marks();
    }

    /// Reads the changed files for the tree again, but only when something has changed or after a longer time.
    fn git_marks(&mut self) {
        let marks = &mut self.git.marks;
        let (Some(root), Some(p)) = (&self.git.root, &self.project) else {
            (marks.files, marks.folders, marks.seen) = Default::default();
            return;
        };
        if marks.dir != p.dir() {
            (marks.files, marks.folders, marks.seen) = Default::default();
            marks.dir = p.dir().to_owned();
        }
        if marks.waiting {
            return;
        }
        let now = git::quick_state(root, self.docs.iter().map(|d| d.path.as_path()));
        if marks.seen.as_ref().is_some_and(|(state, time)| *state == now && time.elapsed() < MARKS_EVERY) {
            return;
        }
        marks.seen = Some((now, Instant::now()));
        marks.waiting = true;
        let (root, dir) = (root.clone(), marks.dir.clone());
        self.job(move || {
            let changes = git::changes_in(&root, &dir);
            Msg::Git(Reply::Marks { root, dir, changes })
        });
    }

    /// After a commit or a branch change reads again the version of the open file that the editor compares it with.
    pub fn git_base(&mut self) {
        let Some(d) = self.docs.get_mut(self.active).filter(|d| !d.git.checked && !d.readonly) else { return };
        d.git.checked = true;
        let root = git::root_of(&d.path);
        d.git.rebasing = root.as_deref().is_some_and(git::rebasing);
        let stamp = root.as_deref().and_then(git::stamp);
        if d.git.stamp == stamp {
            return;
        }
        d.git.stamp.clone_from(&stamp);
        let (Some(root), Some(stamp)) = (root, stamp) else { return d.git.set_base(None) };
        let path = d.path.clone();
        self.job(move || {
            let text = git::base(&root, &path);
            Msg::Git(Reply::Base { path, stamp, text })
        });
    }

    /// Reacts to the end of a command in the terminal.
    pub fn git_poll(&mut self) {
        let Some(t) = self.git.term.as_ref().filter(|_| !self.git.handled) else { return };
        let Some(code) = t.exit_code() else { return };
        let title = t.title.clone();
        self.git.handled = true;
        self.git_changed();
        let cloned = self.git.cloned.take();
        if code != 0 {
            return self.toast(tr!("task.failed", title, code), true);
        }
        self.toast(tr!("task.done", title), false);
        if let Some(dir) = cloned.filter(|_| self.dialog.is_none()) {
            self.git_window(Window::new(PathBuf::new(), dir, Kind::Cloned));
        }
    }

    pub fn git_reply(&mut self, r: Reply) {
        match r {
            Reply::Info(root, info) => {
                if let Some(Dialog::Git(w)) = &mut self.dialog
                    && w.root == root
                {
                    match info {
                        Ok(i) => w.accept(i),
                        Err(e) => w.error = Some(e),
                    }
                }
            }
            Reply::Preview { root, file, diff } => {
                if let Some(Dialog::Git(w)) = &mut self.dialog
                    && w.root == root
                    && let Kind::Commit(form) = &mut w.kind
                    && let Some(p) = form.preview.as_mut().filter(|p| p.file == file)
                {
                    p.accept(diff);
                }
            }
            Reply::Files { root, files } => {
                if let Some(Dialog::Git(w)) = &mut self.dialog
                    && w.root == root
                    && let Kind::Push(form) = &mut w.kind
                {
                    match files {
                        Ok(files) => form.accept(files, w.info.as_ref().map_or(&[], |i| &i.outgoing)),
                        Err(e) => w.error = Some(e),
                    }
                }
            }
            Reply::View(_) if self.project.is_none() => {}
            Reply::View(Ok(View::Text { title, lines, .. })) if lines.is_empty() => self.toast(tr!("git.empty", title), false),
            // Differences that are already shown become empty when they are read again.
            Reply::View(Ok(View::Log(log))) if log.unchanged() && !self.git.log().is_some_and(|old| old.working()) => {
                self.toast(tr!("git.empty", title = log.title), false);
            }
            Reply::View(Ok(View::Log(mut log))) => {
                if let Some(old) = self.git.any_log() {
                    log.keep(old);
                }
                let chosen = log.chosen();
                self.git_show(View::Log(log));
                self.log_choose(chosen);
            }
            Reply::LogFiles { root, hash, files } => {
                if let Some(log) = self.git.any_log()
                    && log.accept_files(&root, &hash, files)
                {
                    self.log_diff();
                }
            }
            Reply::LogDiff { root, hash, file, diff } => {
                if let Some(log) = self.git.any_log() {
                    log.accept_diff(&root, &hash, &file, diff);
                }
            }
            Reply::View(Ok(view)) => {
                // From the commit preview one can return to the history.
                let commit = matches!(&view, View::Text { .. }) && matches!(self.git.view, View::Log(_)) && self.tab == Tab::Git;
                let old = std::mem::replace(&mut self.git.view, View::Output);
                self.git_show(view);
                self.git.back = commit.then_some(old);
            }
            Reply::Base { path, stamp, text } => {
                if let Some(d) = self.docs.iter_mut().find(|d| d.path == path && d.git.stamp.as_ref() == Some(&stamp)) {
                    d.git.set_base(text);
                }
            }
            Reply::Marks { root, dir, changes } => {
                self.git.marks.waiting = false;
                // Another project may have been opened in the meantime.
                if self.git.root.as_ref() == Some(&root) && self.git.marks.dir == dir {
                    self.git.marks.set(&root, &changes.unwrap_or_default());
                }
            }
            Reply::Page(Ok(url)) => self.ctx.open_url(egui::OpenUrl::new_tab(url)),
            Reply::View(Err(e)) | Reply::Page(Err(e)) => self.toast(e, true),
            Reply::Done { root, title, result, then } => {
                self.git.busy = false;
                self.git_changed();
                let open = matches!(&self.dialog, Some(Dialog::Git(w)) if w.root == root);
                match result {
                    Ok(()) => {
                        self.toast(tr!("task.done", title), false);
                        match then {
                            Then::Keep if open => {
                                if let Some(Dialog::Git(w)) = &mut self.dialog {
                                    w.error = None;
                                }
                                self.git_info(&root);
                            }
                            Then::Committed(path, push) => {
                                self.git.draft.clear();
                                if open {
                                    self.dialog = None;
                                    if push {
                                        self.git(Act::Push, &path);
                                    }
                                }
                            }
                            Then::Close if open => self.dialog = None,
                            Then::Removed(files) => {
                                if open {
                                    self.dialog = None;
                                }
                                for f in files.iter().filter(|f| !f.exists()) {
                                    while let Some(i) = self.docs.iter().position(|d| d.path == *f) {
                                        self.forget_doc(i);
                                    }
                                    self.remove_from_cmake(f);
                                }
                            }
                            _ => {}
                        }
                    }
                    // The reason stays in the window, together with what the user typed in it.
                    Err(e) if open => {
                        if let Some(Dialog::Git(w)) = &mut self.dialog {
                            w.error = Some(e);
                        }
                        self.git_info(&root);
                    }
                    Err(e) => self.toast(e, true),
                }
            }
        }
    }

    // ------------------------------------------------------------ menu

    fn git_item(&mut self, ui: &mut Ui, act: Act, path: &Path, on: bool) {
        self.git_named_item(ui, act, act.label(), path, on);
    }

    fn git_named_item(&mut self, ui: &mut Ui, act: Act, label: &str, path: &Path, on: bool) {
        let keys = act.command().map(|c| self.settings.shortcuts.label(c)).unwrap_or_default();
        let b = match act.icon() {
            Some((icon, Some(color))) => Button::new((icon.mark_atom(color), label)),
            Some((icon, None)) => Button::new((icon.follows_text(), label)).image_tint_follows_text_color(true),
            None => Button::new((no_icon(), label)),
        };
        if ui.add_enabled(on, b.gap(2.0 * GAP).shortcut_text(keys)).clicked() {
            ui.close();
            self.git(act, path);
        }
    }

    fn git_items(&mut self, ui: &mut Ui, acts: &[Act], path: &Path, on: bool) {
        for &act in acts {
            self.git_item(ui, act, path, on);
        }
    }

    fn git_submenu(&mut self, ui: &mut Ui, label: &str, on: bool, add: impl FnOnce(&mut Self, &mut Ui)) {
        ui.add_enabled_ui(on, |ui| {
            let arrow = SubMenuButton::arrow_atom(None);
            SubMenuButton::from_button(Button::new((no_icon(), label.to_owned())).gap(2.0 * GAP).right_text(arrow))
                .ui(ui, |ui| add(self, ui));
        });
    }

    /// The “Git” menu on the top bar.
    pub fn git_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(260.0);
        let dir = self.dir();
        let on = self.git.root.is_some();
        if !on {
            self.git_item(ui, Act::Init, &dir, true);
            ui.separator();
        }
        self.git_items(ui, &[Act::Commit, Act::Push, Act::Update, Act::Pull, Act::Fetch], &dir, on);
        ui.separator();
        self.git_items(ui, &[Act::Merge, Act::Rebase], &dir, on);
        ui.separator();
        self.git_items(ui, &[Act::Branches, Act::NewBranch, Act::NewTag, Act::Reset], &dir, on);
        ui.separator();
        self.git_item(ui, Act::Log, &dir, on);
        self.git_submenu(ui, tr!("git.patch"), on, |app, ui| app.git_items(ui, &[Act::CreatePatch, Act::ApplyPatch], &dir, true));
        self.git_submenu(ui, tr!("git.uncommitted"), on, |app, ui| {
            app.git_items(ui, &[Act::Stash, Act::Unstash], &dir, true);
            ui.separator();
            app.git_items(ui, &[Act::Diff, Act::Rollback], &dir, true);
        });
        let file = self.git_file();
        self.git_submenu(ui, tr!("git.current_file"), file.is_some(), |app, ui| {
            if let Some(file) = &file {
                app.git_path_items(ui, file);
            }
        });
        ui.separator();
        for host in Host::ALL {
            self.git_submenu(ui, host.name(), on, |app, ui| {
                for page in Page::ALL.into_iter().filter(|p| host.path(*p).is_some()) {
                    app.git_item(ui, Act::Web(host, page), &dir, true);
                }
            });
        }
        self.git_item(ui, Act::Remotes, &dir, on);
        self.git_item(ui, Act::Clone, &dir, true);
        ui.separator();
        self.git_item(ui, Act::Operations, &dir, on);
    }

    /// The open file if it lies in the repository. ESP-IDF files are read-only.
    fn git_file(&self) -> Option<PathBuf> {
        self.doc().filter(|d| !d.readonly && git::root_of(&d.path).is_some()).map(|d| d.path.clone())
    }

    /// Commands concerning a single file or folder.
    fn git_path_items(&mut self, ui: &mut Ui, path: &Path) {
        let is_dir = path.is_dir();
        let commit = if is_dir { tr!("git.commit_dir") } else { tr!("git.commit_file") };
        self.git_named_item(ui, Act::Commit, commit, path, true);
        self.git_item(ui, Act::Add, path, true);
        // The repository itself cannot be ignored in it.
        self.git_item(ui, Act::Ignore, path, !path.join(".git").exists());
        ui.separator();
        self.git_item(ui, Act::Blame, path, !is_dir);
        self.git_items(ui, &[Act::Diff, Act::CompareRevision, Act::CompareBranch, Act::History], path, true);
        self.git_item(ui, Act::Revision, path, !is_dir);
        self.git_item(ui, Act::Rollback, path, true);
    }

    /// The “Git” submenu in the right-click menu of the file tree.
    pub fn git_tree_menu(&mut self, ui: &mut Ui, path: &Path) {
        ui.menu_button("Git", |ui| {
            ui.set_min_width(260.0);
            if git::root_of(path).is_none() {
                let dir = self.dir();
                return self.git_items(ui, &[Act::Init, Act::Clone], &dir, true);
            }
            self.git_path_items(ui, path);
            for group in [
                &[Act::Push, Act::Pull, Act::Fetch][..],
                &[Act::Merge, Act::Rebase],
                &[Act::Branches, Act::NewBranch, Act::NewTag, Act::Reset],
                &[Act::Stash, Act::Unstash],
                &[Act::Remotes, Act::Clone],
            ] {
                ui.separator();
                self.git_items(ui, group, path, true);
            }
        });
        ui.separator();
    }

    /// Buttons on the toolbar; returns their area. The names are the same in every language.
    pub fn git_toolbar(&mut self, ui: &mut Ui) -> egui::Rect {
        let on = self.git.root.is_some();
        let dir = self.dir();
        let mut area = egui::Rect::NOTHING;
        for (act, name, icon, color) in
            [(Act::Pull, "Pull", Icon::PULL, BLUE), (Act::Commit, "Commit", Icon::CHECK, GREEN), (Act::Push, "Push", Icon::PUSH, GREEN)]
        {
            let keys = act.command().map(|c| self.settings.shortcuts.label(c)).filter(|k| !k.is_empty());
            let hint = format!("git {}{}", name.to_lowercase(), keys.map(|k| format!(" ({k})")).unwrap_or_default());
            let r = ui
                .add_enabled(on, Button::new((icon.mark_atom(color), name)).gap(GAP))
                .on_hover_text(hint)
                .on_disabled_hover_text(tr!("git.no_repo"));
            if r.clicked() {
                self.git(act, &dir);
            }
            area |= r.rect;
        }
        area
    }

    pub fn git_shortcut(&mut self, c: Command) {
        let dir = self.dir();
        let act = match c {
            Command::GitCommit => Act::Commit,
            Command::GitPush => Act::Push,
            Command::GitUpdate => Act::Update,
            Command::GitBranches => Act::Branches,
            Command::GitOperations => Act::Operations,
            Command::GitAdd | Command::GitRollback => {
                if let Some(file) = self.git_file() {
                    self.git(if c == Command::GitAdd { Act::Add } else { Act::Rollback }, &file);
                }
                return;
            }
            _ => return,
        };
        self.git(act, &dir);
    }

    // ------------------------------------------------------------ the “Git” tab

    pub fn git_panel(&mut self, ui: &mut Ui) {
        let running = self.git.running();
        let dir = self.dir();
        ui.horizontal(|ui| {
            if self.git.back.is_some() && ui.add(Icon::LEFT.button(tr!("menu.back"))).clicked() {
                self.git.view = self.git.back.take().unwrap_or(View::Output);
            }
            let output = matches!(self.git.view, View::Output);
            if ui.add_enabled(self.git.root.is_some(), Button::new(tr!("git.log"))).clicked() {
                self.git(Act::Log, &dir);
            }
            if !output && self.git.term.is_some() && ui.button(tr!("git.output")).clicked() {
                self.git_show(View::Output);
            }
            if running && ui.button(tr!("console.abort")).clicked()
                && let Some(t) = &mut self.git.term
            {
                t.kill();
            }
            let mut again = None;
            match &self.git.view {
                View::Text { title, .. } => _ = ui.add(egui::Label::new(title).truncate()),
                View::Log(log) => {
                    if ui.add(Icon::RESET.only()).on_hover_text(tr!("git.refresh")).clicked() {
                        again = Some((log.root.clone(), log.path().to_owned(), log.title.clone(), log.working()));
                    }
                    ui.add(egui::Label::new(&log.title).truncate());
                }
                View::Output => {}
            }
            match again {
                Some((_, path, _, true)) => self.git(Act::Diff, &path),
                Some((root, path, title, false)) => self.git_log(root, path, title),
                None => {}
            }
        });
        let dark = self.settings.dark;
        let mut click = None;
        match &mut self.git.view {
            View::Output => {
                let focus = std::mem::take(&mut self.focus_terminal);
                match &mut self.git.term {
                    Some(t) => {
                        let r = t.show(ui, &crate::terminal::Look::console(&self.settings));
                        crate::ui::note_terminal(ui, &r, focus);
                    }
                    None => {
                        ui.weak(tr!("git.panel_empty"));
                    }
                }
            }
            View::Text { lines, diff, .. } => text_lines(ui, "git-text", lines, *diff, dark, f32::INFINITY),
            View::Log(log) => click = log_view::show(ui, log, &mut self.git.sizes, &self.settings),
        }
        if let Some(click) = click {
            self.log_click(click);
        }
    }

    /// The description and all changes of a commit as text.
    pub(crate) fn git_whole_commit(&mut self, c: Commit) {
        let Some(root) = self.git.log().map(|l| l.root.clone()) else { return };
        self.git_view(move || {
            let title = format!("{} {}", c.short, c.subject);
            git::show_commit(&root, &c.hash).map(|t| text_view(title, &t, true))
        });
    }

    /// A command window for a commit from the history.
    pub(crate) fn git_at_commit(&mut self, act: Act, c: Commit) {
        let Some(root) = self.git.log().map(|l| l.root.clone()) else { return };
        self.git(act, &root);
        if let Some(Dialog::Git(w)) = &mut self.dialog
            && let Kind::NewBranch { from: at, .. } | Kind::NewTag { on: at, .. } | Kind::Reset { to: at, .. } = &mut w.kind
        {
            *at = c.short;
        }
    }
}

/// The space of an icon, so that the names in the menu are aligned.
fn no_icon() -> Atom<'static> {
    Atom { size: Some(vec2(12.0, 12.0)), ..Atom::default() }
}

/// Text row by row; only the visible ones are drawn.
pub(crate) fn text_lines(ui: &mut Ui, id: &str, lines: &[String], diff: bool, dark: bool, height: f32) {
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    let (green, gray, blue) = if dark {
        (Color32::from_rgb(0x8F, 0xCB, 0x7A), Color32::from_rgb(0x8B, 0x90, 0x9A), Color32::from_rgb(0x6C, 0xB6, 0xF0))
    } else {
        (Color32::from_rgb(0x11, 0x63, 0x29), Color32::from_rgb(0x63, 0x68, 0x72), Color32::from_rgb(0x0B, 0x5C, 0x9E))
    };
    ScrollArea::both().id_salt(id).auto_shrink([false, height.is_finite()]).max_height(height).show_rows(ui, row, lines.len(), |ui, rows| {
        for l in &lines[rows] {
            let mut text = RichText::new(l).monospace();
            if diff {
                text = match l.as_bytes().first() {
                    _ if ["diff ", "+++ ", "--- ", "commit "].iter().any(|p| l.starts_with(p)) => text.strong(),
                    Some(b'+') => text.color(green),
                    Some(b'-') => text.color(gray),
                    Some(b'@') => text.color(blue),
                    _ => text,
                };
            }
            ui.add(egui::Label::new(text).extend());
        }
    });
}

// ------------------------------------------------------------ windows

/// A text field with a list of suggestions.
fn pick_or_type<'a>(ui: &mut Ui, label: &str, text: &mut String, options: impl Iterator<Item = (&'a str, String)>) {
    let l = ui.label(label);
    ui.horizontal(|ui| {
        text_field(ui, TextEdit::singleline(text).desired_width(250.0)).labelled_by(l.id);
        ComboBox::from_id_salt(label).selected_text("").width(0.0).show_ui(ui, |ui| {
            for (value, name) in options {
                if ui.selectable_label(text == value, name).clicked() {
                    *text = value.to_owned();
                }
            }
        });
    });
    ui.end_row();
}

fn field(ui: &mut Ui, label: &str, text: &mut String, focus: bool) {
    let l = ui.label(label);
    let r = text_field(ui, TextEdit::singleline(text).desired_width(330.0)).labelled_by(l.id);
    if focus {
        r.request_focus();
    }
    ui.end_row();
}

fn form(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Grid::new("git-fields").num_columns(2).spacing([12.0, 8.0]).show(ui, add);
}

fn all_branches(i: &Info) -> impl Iterator<Item = &String> {
    i.branches.iter().filter(|b| **b != i.branch).chain(&i.remote_branches)
}

fn plain<'a>(list: impl Iterator<Item = &'a String>) -> impl Iterator<Item = (&'a str, String)> {
    list.map(|b| (b.as_str(), b.clone()))
}

/// Branches and recent commits to choose from as a point in history.
fn points(i: &Info) -> impl Iterator<Item = (&str, String)> {
    std::iter::once(("HEAD", "HEAD".to_owned()))
        .chain(plain(all_branches(i)))
        .chain(i.recent.iter().map(|c| (c.short.as_str(), format!("{}  {}", c.short, c.subject.chars().take(60).collect::<String>()))))
}

fn remote_combo(ui: &mut Ui, remote: &mut String, i: &Info) {
    let l = ui.label(tr!("git.remote"));
    ComboBox::from_id_salt("git-remotes")
        .selected_text(remote.as_str())
        .show_ui(ui, |ui| {
            for (n, url) in &i.remotes {
                ui.selectable_value(remote, n.clone(), n).on_hover_text(url);
            }
        })
        .response
        .labelled_by(l.id);
    ui.end_row();
}

fn merge_or_rebase(ui: &mut Ui, rebase: &mut bool) {
    ui.add_space(6.0);
    ui.radio_value(rebase, false, tr!("git.pull_merge"));
    ui.radio_value(rebase, true, tr!("git.pull_rebase"));
}

/// The color of the name of a changed file, by `Change::letter`. A chosen file has a colored background, on which the color must be lighter.
pub(crate) fn change_color(ui: &Ui, letter: char, active: bool) -> Color32 {
    let [light, dark, chosen] = match letter {
        // A conflict is red, a new file unknown to Git orange, an added one green, a deleted one purple and a modified one blue.
        '!' => [0xB3_20_1A, 0xFF_6B_6B, 0xFF_A0_A0],
        '?' => [0x9C_4A_00, 0xF0_9A_3E, 0xFF_BC_62],
        'A' => [0x17_66_28, 0x5F_C0_6D, 0x7C_EE_90],
        'D' => [0x7B_2F_A8, 0xC5_86_F0, 0xDD_A6_FF],
        _ => [0x0B_5C_9E, 0x4D_AA_EC, 0x5C_D6_FF],
    };
    let rgb: u32 = match ui.visuals().dark_mode {
        false => light,
        true if active => chosen,
        true => dark,
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// What the color of a changed file means, by `Change::letter`.
pub(crate) fn change_hint(letter: char) -> &'static str {
    match letter {
        '!' => tr!("git.file_conflict"),
        '?' => tr!("git.file_new"),
        'A' => tr!("git.file_added"),
        'D' => tr!("git.file_deleted"),
        _ => tr!("git.file_modified"),
    }
}

/// Draws the window; `None` closes it.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    let size = commit_ui::window_size(ui, &w.kind, w.info.as_deref());
    match size {
        Some(size) => {
            ui.set_min_size(size);
            ui.set_max_size(size);
        }
        None => ui.set_width(500.0),
    }
    dialogs::title(ui, w.kind.title());
    let busy = app.git.busy;
    let focus = std::mem::take(&mut w.focus);
    let keep = if w.kind.needs_info() {
        let Some(info) = w.info.take() else {
            if w.error.is_some() {
                dialogs::error(ui, w.error.as_ref());
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!("git.loading"));
                });
                // The field has not been drawn yet.
                w.focus = focus;
            }
            return Some(w);
        };
        let name = w.root.file_name().unwrap_or_default().to_string_lossy();
        let branch = if info.branch.is_empty() { tr!("git.detached") } else { &info.branch };
        if size.is_none() {
            ui.weak(tr!("git.where", name, branch)).on_hover_text(w.root.display().to_string());
            ui.add_space(6.0);
        }
        if let Some(op) = info.state {
            unfinished(app, ui, &w.root, op, busy);
        }
        let keep = body(app, ui, &mut w, &info, busy, focus);
        w.info = Some(info);
        keep
    } else {
        simple_body(app, ui, &mut w, focus)
    };
    if busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!("git.working"));
        });
    } else if let Some(e) = &w.error {
        ui.add_space(6.0);
        ScrollArea::vertical().id_salt("git-error").max_height(130.0).show(ui, |ui| dialogs::error(ui, Some(e)));
    }
    keep.then_some(w)
}

/// An interrupted merge or rebase: finishing or aborting it.
fn unfinished(app: &mut App, ui: &mut Ui, root: &Path, op: &'static str, busy: bool) {
    ui.colored_label(ui.visuals().warn_fg_color, tr!("git.unfinished", operation = op));
    ui.horizontal(|ui| {
        let dir = root.to_owned();
        if ui.add_enabled(!busy, Button::new(tr!("git.continue"))).clicked() && app.save_all() {
            app.git_run(root, op, Then::Keep, move || git::resume(&dir, op));
        } else if ui.add_enabled(!busy, Button::new(RichText::new(tr!("git.abort")).color(Color32::WHITE)).fill(DANGER)).clicked() {
            app.git_run(root, op, Then::Keep, move || git::run(&dir, &[op, "--abort"]).map(drop));
        }
    });
    ui.add_space(8.0);
}

/// Windows that do not need the repository state.
fn simple_body(app: &mut App, ui: &mut Ui, w: &mut Window, focus: bool) -> bool {
    match &mut w.kind {
        Kind::Clone { url, parent, name, submodules } => {
            let mut folder = name.clone().unwrap_or_else(|| git::clone_name(url));
            form(ui, |ui| {
                field(ui, tr!("git.url"), url, focus);
                let l = ui.label(tr!("common.folder"));
                ui.horizontal(|ui| {
                    text_field(ui, TextEdit::singleline(parent).desired_width(240.0)).labelled_by(l.id);
                    if ui.button(tr!("common.choose")).clicked() {
                        app.pick(Pick::ProjectParent, Path::new(parent.as_str()));
                    }
                });
                ui.end_row();
                let before = folder.clone();
                field(ui, tr!("common.name"), &mut folder, false);
                if folder != before {
                    *name = Some(folder.clone());
                }
            });
            ui.checkbox(submodules, tr!("git.submodules"));
            let (address, folder) = (url.trim(), folder.trim());
            let valid = !address.is_empty() && !address.starts_with('-') && !folder.is_empty() && !folder.contains(['/', '\\']) && folder != "." && folder != "..";
            match dialogs::buttons(ui, "Clone", valid && Path::new(parent.as_str()).is_absolute()) {
                Some(true) => {
                    let dir = PathBuf::from(&*parent);
                    if let Err(e) = std::fs::create_dir_all(&dir) {
                        w.error = Some(format!("{}: {e}", dir.display()));
                        return true;
                    }
                    let mut args = vec!["clone"];
                    if *submodules {
                        args.push("--recurse-submodules");
                    }
                    args.extend(["--", address, folder]);
                    app.git_terminal("Clone", &dir, &args, Some(dir.join(folder)));
                    false
                }
                pressed => pressed.is_none(),
            }
        }
        Kind::Cloned => {
            ui.label(tr!("git.cloned", path = w.path.display()));
            match dialogs::buttons(ui, tr!("git.open_cloned"), true) {
                Some(true) => {
                    app.open_project(&w.path);
                    false
                }
                pressed => pressed.is_none(),
            }
        }
        _ => {
            let mut chosen = None;
            let columns = [
                [Act::Commit, Act::Push, Act::Update, Act::Pull, Act::Fetch, Act::Log],
                [Act::Branches, Act::NewBranch, Act::Merge, Act::Rebase, Act::NewTag, Act::Reset],
                [Act::Diff, Act::Rollback, Act::Stash, Act::Unstash, Act::CreatePatch, Act::ApplyPatch],
            ];
            ui.columns(columns.len(), |ui| {
                for (ui, acts) in ui.iter_mut().zip(columns) {
                    for act in acts {
                        if ui.add_sized([ui.available_width(), 26.0], Button::new(act.title()).truncate()).clicked() {
                            chosen = Some(act);
                        }
                    }
                }
            });
            if let Some(act) = chosen {
                app.git(act, &w.path);
            }
            chosen.is_none()
        }
    }
}

fn body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool, focus: bool) -> bool {
    let root = w.root.clone();
    let act = w.kind.title();
    let dir = root.clone();
    // `Some(true)` in these windows runs the command, and the window stays until it ends.
    let pressed = match &mut w.kind {
        Kind::Commit(_) => return commit_ui::commit_body(app, ui, w, i, busy, focus),
        Kind::Push(_) => return commit_ui::push_body(app, ui, w, i, busy),
        Kind::Branches { .. } => return branches_body(app, ui, w, i, busy),
        Kind::Remotes { .. } => return remotes_body(app, ui, w, i, busy),
        Kind::Update { rebase } => {
            let Some((remote, branch)) = &i.upstream else {
                if i.remotes.is_empty() || i.branch.is_empty() {
                    return missing(app, ui, i, &w.path);
                }
                ui.label(tr!("git.no_upstream", branch = i.branch));
                return dialogs::buttons(ui, "Pull", false).is_none();
            };
            ui.label(tr!("git.update_text", branch = format!("{remote}/{branch}")));
            merge_or_rebase(ui, rebase);
            let pressed = dialogs::buttons(ui, tr!("git.update_button"), !busy);
            if pressed == Some(true) {
                app.git_terminal(act, &root, &["pull", if *rebase { "--rebase" } else { "--no-rebase" }], None);
                return false;
            }
            pressed
        }
        Kind::Pull { remote, branch, rebase } => {
            if i.remotes.is_empty() || i.branch.is_empty() {
                return missing(app, ui, i, &w.path);
            }
            form(ui, |ui| {
                remote_combo(ui, remote, i);
                let start = format!("{remote}/");
                let names = i.remote_branches.iter().filter_map(|b| b.strip_prefix(&start)).map(|b| (b, b.to_owned()));
                pick_or_type(ui, tr!("git.branch"), branch, names);
            });
            merge_or_rebase(ui, rebase);
            let name = branch.trim();
            let pressed = dialogs::buttons(ui, "Pull", !busy && !name.is_empty());
            if pressed == Some(true) {
                let refs = format!("refs/heads/{name}");
                app.git_terminal("Pull", &root, &["pull", if *rebase { "--rebase" } else { "--no-rebase" }, "--", remote, &refs], None);
                return false;
            }
            pressed
        }
        Kind::Merge { branch, no_ff } => {
            form(ui, |ui| pick_or_type(ui, tr!("git.merge_from"), branch, plain(all_branches(i))));
            ui.checkbox(no_ff, tr!("git.no_ff"));
            let pressed = dialogs::buttons(ui, "Merge", !busy && i.state.is_none() && !branch.trim().is_empty());
            if pressed == Some(true) {
                let (branch, no_ff) = (branch.clone(), *no_ff);
                app.git_run(&root, act, Then::Close, move || git::merge(&dir, &branch, no_ff));
            }
            pressed
        }
        Kind::Rebase { onto } => {
            form(ui, |ui| pick_or_type(ui, tr!("git.rebase_onto"), onto, plain(all_branches(i))));
            ui.weak(tr!("git.rebase_hint"));
            let pressed = dialogs::buttons(ui, "Rebase", !busy && i.state.is_none() && !onto.trim().is_empty());
            if pressed == Some(true) {
                let onto = onto.clone();
                app.git_run(&root, act, Then::Close, move || git::rebase(&dir, &onto));
            }
            pressed
        }
        Kind::NewBranch { name, from, checkout } => {
            form(ui, |ui| {
                field(ui, tr!("common.name"), name, focus);
                pick_or_type(ui, tr!("git.from"), from, points(i));
            });
            ui.checkbox(checkout, tr!("git.checkout_new"));
            let pressed = dialogs::buttons(ui, tr!("git.create"), !busy && !name.trim().is_empty() && !from.trim().is_empty());
            if pressed == Some(true) {
                let (name, from, checkout) = (name.clone(), from.clone(), *checkout);
                app.git_run(&root, act, Then::Close, move || git::new_branch(&dir, &name, &from, checkout));
            }
            pressed
        }
        Kind::NewTag { name, message, on } => {
            form(ui, |ui| {
                field(ui, tr!("common.name"), name, focus);
                field(ui, tr!("git.tag_message"), message, false);
                pick_or_type(ui, tr!("git.commit"), on, points(i));
            });
            let pressed = dialogs::buttons(ui, tr!("git.create"), !busy && !name.trim().is_empty() && !on.trim().is_empty());
            if pressed == Some(true) {
                let (name, message, on) = (name.clone(), message.clone(), on.clone());
                app.git_run(&root, act, Then::Close, move || git::new_tag(&dir, &name, &message, &on));
            }
            pressed
        }
        Kind::Reset { mode, to } => {
            form(ui, |ui| pick_or_type(ui, tr!("git.commit"), to, points(i)));
            ui.add_space(6.0);
            for (m, text) in [("soft", tr!("git.reset_soft")), ("mixed", tr!("git.reset_mixed")), ("hard", tr!("git.reset_hard"))] {
                ui.radio_value(mode, m, format!("{m} – {text}"));
            }
            let color = if *mode == "hard" { DANGER } else { ACCENT };
            let pressed = dialogs::colored_buttons(ui, "Reset", !busy && !to.trim().is_empty(), color);
            if pressed == Some(true) {
                let (mode, to) = (*mode, to.clone());
                app.git_run(&root, act, Then::Close, move || git::reset(&dir, mode, &to));
            }
            pressed
        }
        Kind::Stash { message, untracked } => {
            form(ui, |ui| field(ui, tr!("git.message"), message, focus));
            ui.checkbox(untracked, tr!("git.stash_untracked"));
            let pressed = dialogs::buttons(ui, "Stash", !busy && i.has_head);
            if pressed == Some(true) {
                let (message, untracked) = (message.clone(), *untracked);
                app.git_run(&root, act, Then::Close, move || git::stash(&dir, &message, untracked));
            }
            pressed
        }
        Kind::Unstash { selected } => {
            if i.stashes.is_empty() {
                ui.label(tr!("git.no_stashes"));
                return true;
            }
            ScrollArea::vertical().max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                for (n, name) in i.stashes.iter().enumerate() {
                    ui.selectable_value(selected, n, name);
                }
            });
            ui.add_space(10.0);
            let n = *selected;
            ui.horizontal(|ui| {
                for (operation, name, hint, color) in [
                    ("pop", "Pop", tr!("git.pop_hint"), Some(ACCENT)),
                    ("apply", "Apply", tr!("git.apply_hint"), None),
                    ("drop", "Drop", tr!("git.drop_hint"), Some(DANGER)),
                ] {
                    let b = match color {
                        Some(c) => Button::new(RichText::new(name).color(Color32::WHITE)).fill(c),
                        None => Button::new(name),
                    };
                    if ui.add_enabled(!busy, b).on_hover_text(hint).clicked() {
                        let dir = root.clone();
                        app.git_run(&root, &format!("Stash {operation}"), Then::Keep, move || git::unstash(&dir, operation, n));
                    }
                }
            });
            None
        }
        Kind::Rollback { new } => {
            let list: Vec<_> = i.changes.iter().filter(|c| git::covers(&root, &w.path, c)).collect();
            // Before the first commit, or in a project that is not in it yet, deleting the new files would delete the whole project.
            let main = app.dir().join("CMakeLists.txt");
            let uncommitted = !i.has_head || i.changes.iter().any(|c| c.is_new() && root.join(&c.path) == main);
            let can_delete = !uncommitted && list.iter().any(|c| c.removable());
            let delete = can_delete && *new;
            let files: Vec<_> = list.into_iter().filter(|c| !c.untracked() || delete && c.removable()).collect();
            if files.is_empty() && !can_delete {
                ui.label(tr!("git.no_changes"));
                return true;
            }
            ui.label(tr!("git.rollback_text"));
            if can_delete {
                ui.checkbox(new, tr!("git.rollback_new"));
                ui.label(if delete { tr!("git.rollback_deletes") } else { tr!("git.rollback_keeps") });
            }
            ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                for c in &files {
                    let hint = change_hint(c.letter());
                    let r = ui.colored_label(change_color(ui, c.letter(), false), &c.path).on_hover_text(hint);
                    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {hint}", c.path)));
                }
            });
            let pressed = dialogs::colored_buttons(ui, tr!("git.rollback_button"), !busy && !files.is_empty(), DANGER);
            if pressed == Some(true) {
                // Only the files shown here, even if others have appeared since.
                let names: BTreeSet<_> = files.iter().filter(|c| delete && c.removable()).map(|c| c.path.clone()).collect();
                let removed = names.iter().map(|n| root.join(n)).collect();
                let (path, history) = (w.path.clone(), app.local_history());
                app.git_run(&root, act, Then::Removed(removed), move || git::rollback(&dir, &path, &names, |f| history.record_tree(f)));
            }
            pressed
        }
        Kind::Compare { with, branch } => {
            let rel = git::relative(&root, &w.path);
            if !rel.is_empty() {
                ui.label(&rel);
            }
            form(ui, |ui| {
                if *branch {
                    pick_or_type(ui, tr!("git.branch"), with, plain(all_branches(i)));
                } else {
                    pick_or_type(ui, tr!("git.commit"), with, points(i));
                }
            });
            let pressed = dialogs::buttons(ui, tr!("git.compare"), !with.trim().is_empty());
            if pressed == Some(true) {
                let (with, path) = (with.clone(), w.path.clone());
                let title = format!("{with}: {rel}");
                app.git_view(move || git::diff(&dir, &with, &path).map(|t| text_view(title, &t, true)));
                return false;
            }
            pressed
        }
        Kind::Clone { .. } | Kind::Cloned | Kind::Operations => None,
    };
    if pressed == Some(true) {
        w.error = None;
    }
    pressed != Some(false)
}

/// The reason why changes cannot be pushed or pulled.
pub(crate) fn missing(app: &mut App, ui: &mut Ui, i: &Info, path: &Path) -> bool {
    if !i.remotes.is_empty() {
        ui.label(if i.branch.is_empty() { tr!("git.need_branch") } else { tr!("git.need_commit") });
        return true;
    }
    ui.label(tr!("git.need_remote"));
    ui.add_space(8.0);
    let go = ui.button(Act::Remotes.label()).clicked();
    if go {
        app.git(Act::Remotes, path);
    }
    !go
}

fn branches_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool) -> bool {
    let Kind::Branches { selected, force } = &mut w.kind else { return false };
    ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
        crate::ui::compact_rows(ui);
        for (head, list) in [(tr!("git.local"), &i.branches), (tr!("git.remote_branches"), &i.remote_branches)] {
            if list.is_empty() {
                continue;
            }
            ui.label(RichText::new(head).strong());
            for b in list {
                let current = head == tr!("git.local") && *b == i.branch;
                let on = selected == b;
                let row = if current {
                    Button::selectable(on, (Icon::CHECK.follows_text(), b.as_str())).image_tint_follows_text_color(true).gap(GAP)
                } else {
                    Button::selectable(on, b.as_str())
                };
                if ui.add(row).clicked() {
                    selected.clone_from(b);
                    *force = false;
                }
            }
        }
    });
    ui.add_space(10.0);
    let root = w.root.clone();
    let other = !busy && !selected.is_empty() && *selected != i.branch;
    let local = i.branches.contains(selected);
    let branch = selected.clone();
    let mut next = None;
    let mut run = None::<(&str, Box<dyn FnOnce() -> Result<(), String> + Send>)>;
    ui.horizontal_wrapped(|ui| {
        let b = Button::new(RichText::new("Checkout").color(Color32::WHITE)).fill(ACCENT);
        if ui.add_enabled(other, b).on_hover_text(tr!("git.checkout_hint")).clicked() {
            let (root, branch, info) = (root.clone(), branch.clone(), i.clone());
            run = Some(("Checkout", Box::new(move || git::checkout(&root, &branch, &info))));
        }
        for act in [Act::Merge, Act::Rebase] {
            if ui.add_enabled(other && i.state.is_none(), Button::new(act.label())).clicked() {
                next = Some(act);
            }
        }
        if ui.add_enabled(!busy, Button::new(Act::NewBranch.label())).clicked() {
            next = Some(Act::NewBranch);
        }
    });
    ui.horizontal(|ui| {
        let b = Button::new(RichText::new(tr!("git.delete_branch")).color(Color32::WHITE)).fill(DANGER);
        if ui.add_enabled(other && local, b).clicked() {
            let (root, force) = (root.clone(), *force);
            run = Some((tr!("git.delete_branch"), Box::new(move || git::delete_branch(&root, &branch, force))));
        }
        ui.add_enabled(other && local, egui::Checkbox::new(force, tr!("git.delete_force")));
    });
    let selected = selected.clone();
    if let Some((title, f)) = run {
        w.error = None;
        // Changes not saved in the editor must not end up on another branch.
        if app.save_all() {
            app.git_run(&root, title, Then::Keep, f);
        }
    }
    let Some(act) = next else { return true };
    app.git(act, &w.path);
    if let Some(Dialog::Git(n)) = &mut app.dialog
        && let Kind::Merge { branch: at, .. } | Kind::Rebase { onto: at } | Kind::NewBranch { from: at, .. } = &mut n.kind
        && !selected.is_empty()
        && i.has_head
    {
        *at = selected;
    }
    false
}

fn remotes_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool) -> bool {
    let Kind::Remotes { name, url } = &mut w.kind else { return false };
    let root = w.root.clone();
    if i.remotes.is_empty() {
        ui.label(tr!("git.no_remotes"));
    }
    let mut run = None::<Box<dyn FnOnce() -> Result<(), String> + Send>>;
    // After an entry is removed, a new one is often added, and after it is saved there is nothing more to do.
    let mut then = Then::Keep;
    for (n, address) in &i.remotes {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!busy, Button::new(tr!("git.remove"))).clicked() {
                    let (root, n) = (root.clone(), n.clone());
                    run = Some(Box::new(move || git::remove_remote(&root, &n)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    // A click copies the entry to the fields, so that the address can be changed.
                    if ui.add(Button::selectable(name == n, format!("{n}   {address}")).truncate()).clicked() {
                        (*name, *url) = (n.clone(), address.clone());
                    }
                });
            });
        });
    }
    ui.add_space(8.0);
    form(ui, |ui| {
        field(ui, tr!("common.name"), name, false);
        field(ui, tr!("git.url"), url, false);
    });
    let known = i.remotes.iter().any(|(n, _)| n == name.trim());
    let label = if known { tr!("git.change_url") } else { tr!("git.add_remote") };
    match dialogs::buttons(ui, label, !busy && !name.trim().is_empty() && !url.trim().is_empty()) {
        Some(true) => {
            let (root, name, url) = (root.clone(), name.clone(), url.clone());
            then = Then::Close;
            run = Some(Box::new(move || if known { git::set_remote_url(&root, &name, &url) } else { git::add_remote(&root, &name, &url) }));
        }
        Some(false) => return false,
        None => {}
    }
    if let Some(f) = run {
        w.error = None;
        app.git_run(&root, Act::Remotes.title(), then, f);
    }
    true
}
