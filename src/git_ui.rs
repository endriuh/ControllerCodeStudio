//! Git support in the interface: the menu, windows and the “Git” tab in the bottom panel. The names of Git commands (Pull, Commit, Push,
//! Merge…) are deliberately the same in every language.

use crate::app::{App, Msg, Pick, Tab};
use crate::dialogs::{self, Dialog};
use crate::git::{self, Change, Commit, Host, Info, Page};
use crate::icons::{GAP, Icon};
use crate::shortcuts::Command;
use crate::terminal::Terminal;
use crate::text_menu::text_field;
use crate::ui::{ACCENT, DANGER, row_button, row_list};
use egui::containers::menu::SubMenuButton;
use egui::{Align, Atom, Button, Color32, ComboBox, Grid, Layout, RichText, ScrollArea, TextEdit, Ui, WidgetInfo, vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const GREEN: Color32 = Color32::from_rgb(0x4B, 0xA8, 0x58);
const BLUE: Color32 = Color32::from_rgb(0x36, 0x94, 0xD8);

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
            Self::Diff => (Icon::DIFF, None),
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
    Preview { root: PathBuf, file: String, text: Result<String, String> },
    Page(Result<String, String>),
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
}

/// The content of the “Git” tab.
pub enum View {
    /// The result of a command from the terminal, or nothing.
    Output,
    Text { title: String, lines: Vec<String>, diff: bool },
    Log { title: String, root: PathBuf, commits: Vec<Commit> },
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
    pub busy: bool,
    pub term: Option<Terminal>,
    handled: bool,
    /// The directory of the repository being cloned.
    cloned: Option<PathBuf>,
    pub view: View,
    /// The history to return to from the commit preview.
    back: Option<View>,
    /// The description of a commit not made yet; it survives closing the window.
    draft: String,
    /// The repository the patch file is being chosen for.
    patch: PathBuf,
}

impl Default for State {
    fn default() -> Self {
        Self {
            root: None,
            branch: None,
            busy: false,
            term: None,
            handled: true,
            cloned: None,
            view: View::Output,
            back: None,
            draft: String::new(),
            patch: PathBuf::new(),
        }
    }
}

impl State {
    pub(crate) fn running(&self) -> bool {
        self.term.as_ref().is_some_and(Terminal::running)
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
    root: PathBuf,
    /// The file or folder the window was opened for.
    path: PathBuf,
    kind: Kind,
    info: Option<Box<Info>>,
    filled: bool,
    focus: bool,
    error: Option<String>,
}

pub enum Kind {
    Commit { message: String, selected: BTreeSet<String>, amend: bool, name: String, email: String, preview: Option<(String, Vec<String>)> },
    Push { remote: String, target: String, force: bool, tags: bool },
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
    Rollback,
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
            Self::Commit { .. } => Act::Commit,
            Self::Push { .. } => Act::Push,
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
            Self::Rollback => Act::Rollback,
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
            Kind::Commit { message, selected, name, email, preview, .. } => {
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
                if preview.as_ref().is_some_and(|(f, _)| !i.changes.iter().any(|c| c.path == *f)) {
                    *preview = None;
                }
            }
            Kind::Push { remote, target, .. } if first => (*remote, *target) = default_remote(),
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
            Act::Commit => Kind::Commit {
                message: self.git.draft.clone(),
                selected: BTreeSet::new(),
                amend: false,
                name: String::new(),
                email: String::new(),
                preview: None,
            },
            Act::Push => Kind::Push { remote: String::new(), target: String::new(), force: false, tags: false },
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
            Act::Rollback => Kind::Rollback,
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
                self.git_view(move || git::log(&root, &path).map(|commits| View::Log { title, root, commits }));
            }
            Act::Diff => self.git_view(move || git::diff(&root, "", &path).map(|t| text_view(title, &t, true))),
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

    fn git_info(&self, root: &Path) {
        let root = root.to_owned();
        self.job(move || {
            let info = git::info(&root).map(Box::new);
            Msg::Git(Reply::Info(root, info))
        });
    }

    fn git_view(&self, f: impl FnOnce() -> Result<View, String> + Send + 'static) {
        self.job(move || Msg::Git(Reply::View(f())));
    }

    /// A command that changes the repository; only one runs at a time.
    fn git_run(&mut self, root: &Path, title: &str, then: Then, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        if self.git.busy || self.git.running() {
            return self.toast(tr!("git.busy"), true);
        }
        self.git.busy = true;
        let (root, title) = (root.to_owned(), title.to_owned());
        self.job(move || Msg::Git(Reply::Done { root, title, result: f(), then }));
    }

    /// A network command in the “Git” tab: a password question can be answered there.
    fn git_terminal(&mut self, title: &str, dir: &Path, args: &[&str], cloned: Option<PathBuf>) {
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
            Reply::Preview { root, file, text } => {
                if let Some(Dialog::Git(w)) = &mut self.dialog
                    && w.root == root
                    && let Kind::Commit { preview: Some((shown, lines)), .. } = &mut w.kind
                    && *shown == file
                {
                    *lines = text.unwrap_or_else(|e| e).lines().map(str::to_owned).collect();
                }
            }
            Reply::View(_) if self.project.is_none() => {}
            Reply::View(Ok(View::Text { title, lines, .. })) if lines.is_empty() => self.toast(tr!("git.empty", title), false),
            Reply::View(Ok(view)) => {
                // From the commit preview one can return to the history.
                let commit = matches!(&view, View::Text { .. }) && matches!(self.git.view, View::Log { .. }) && self.tab == Tab::Git;
                let old = std::mem::replace(&mut self.git.view, View::Output);
                self.git_show(view);
                self.git.back = commit.then_some(old);
            }
            Reply::Base { path, stamp, text } => {
                if let Some(d) = self.docs.iter_mut().find(|d| d.path == path && d.git.stamp.as_ref() == Some(&stamp)) {
                    d.git.set_base(text);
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
            match &self.git.view {
                View::Text { title, .. } | View::Log { title, .. } => {
                    ui.add(egui::Label::new(title).truncate());
                }
                View::Output => {}
            }
        });
        let dark = self.settings.dark;
        let mut open = None;
        match &self.git.view {
            View::Output => {
                let focus = std::mem::take(&mut self.focus_terminal);
                match &mut self.git.term {
                    Some(t) => {
                        let r = t.show(ui, self.settings.console_font_size, dark);
                        crate::ui::note_terminal(ui, &r, focus);
                    }
                    None => {
                        ui.weak(tr!("git.panel_empty"));
                    }
                }
            }
            View::Text { lines, diff, .. } => text_lines(ui, "git-text", lines, *diff, dark, f32::INFINITY),
            View::Log { root, commits, .. } => row_list(ui, |ui| {
                for c in commits {
                    let r = row_button(ui, |ui| {
                        let author: String = c.author.chars().take(18).collect();
                        ui.label(RichText::new(format!("{:<10}{:<18}{author:<20}", c.short, c.date)).monospace().size(12.5));
                        if !c.refs.is_empty() {
                            ui.colored_label(if dark { BLUE } else { Color32::from_rgb(0x0B, 0x5C, 0x9E) }, &c.refs);
                            ui.add_space(8.0);
                        }
                        ui.label(&c.subject);
                    });
                    if r.clicked() {
                        open = Some((root.clone(), c.clone(), None));
                    }
                    r.context_menu(|ui| {
                        if ui.button(tr!("git.copy_hash")).clicked() {
                            ui.copy_text(c.hash.clone());
                            ui.close();
                        }
                        for act in [Act::NewBranch, Act::NewTag, Act::Reset] {
                            if ui.button(act.label()).clicked() {
                                open = Some((root.clone(), c.clone(), Some(act)));
                                ui.close();
                            }
                        }
                    });
                }
            }),
        }
        let Some((root, c, act)) = open else { return };
        let Some(act) = act else {
            return self.git_view(move || {
                let title = format!("{} {}", c.short, c.subject);
                git::show_commit(&root, &c.hash).map(|t| text_view(title, &t, true))
            });
        };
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
    let (green, red, blue) = if dark {
        (Color32::from_rgb(0x8F, 0xCB, 0x7A), Color32::from_rgb(0xF0, 0x8A, 0x80), Color32::from_rgb(0x6C, 0xB6, 0xF0))
    } else {
        (Color32::from_rgb(0x11, 0x63, 0x29), Color32::from_rgb(0xA4, 0x1E, 0x18), Color32::from_rgb(0x0B, 0x5C, 0x9E))
    };
    ScrollArea::both().id_salt(id).auto_shrink([false, height.is_finite()]).max_height(height).show_rows(ui, row, lines.len(), |ui, rows| {
        for l in &lines[rows] {
            let mut text = RichText::new(l).monospace();
            if diff {
                text = match l.as_bytes().first() {
                    _ if ["diff ", "+++ ", "--- ", "commit "].iter().any(|p| l.starts_with(p)) => text.strong(),
                    Some(b'+') => text.color(green),
                    Some(b'-') => text.color(red),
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

/// The list of commits in the window.
fn commit_list(ui: &mut Ui, commits: &[Commit]) {
    ScrollArea::vertical().id_salt("git-commits").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
        for c in commits {
            ui.add(egui::Label::new(format!("{}  {}", c.short, c.subject)).truncate()).on_hover_text(format!("{}\n{}", c.author, c.date));
        }
    });
}

fn change_color(ui: &Ui, c: &Change) -> Color32 {
    let v = ui.visuals();
    match c.letter() {
        '!' => v.error_fg_color,
        '?' => v.weak_text_color(),
        'A' => GREEN,
        'M' => BLUE,
        _ => v.warn_fg_color,
    }
}

/// Draws the window; `None` closes it.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    ui.set_width(if matches!(w.kind, Kind::Commit { .. }) { 720.0 } else { 500.0 });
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
        ui.weak(tr!("git.where", name, branch)).on_hover_text(w.root.display().to_string());
        ui.add_space(6.0);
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
        Kind::Commit { .. } => return commit_body(app, ui, w, i, busy, focus),
        Kind::Branches { .. } => return branches_body(app, ui, w, i, busy),
        Kind::Remotes { .. } => return remotes_body(app, ui, w, i, busy),
        Kind::Push { remote, target, force, tags } => {
            if i.remotes.is_empty() || i.branch.is_empty() || !i.has_head {
                return missing(app, ui, i, &w.path);
            }
            form(ui, |ui| {
                remote_combo(ui, remote, i);
                field(ui, tr!("git.branch"), target, false);
            });
            ui.add_space(6.0);
            ui.label(if i.outgoing.is_empty() { tr!("git.nothing_to_push").into() } else { tr!("git.to_push", count = i.outgoing.len()) });
            commit_list(ui, &i.outgoing);
            ui.add_space(6.0);
            ui.checkbox(tags, tr!("git.push_tags"));
            ui.checkbox(force, "Force push (--force-with-lease)").on_hover_text(tr!("git.force_hint"));
            let name = target.trim();
            let pressed = dialogs::colored_buttons(ui, "Push", !busy && !name.is_empty(), if *force { DANGER } else { ACCENT });
            if pressed == Some(true) {
                let refs = format!("refs/heads/{}:refs/heads/{name}", i.branch);
                let mut args = vec!["push"];
                if i.upstream.is_none() {
                    args.push("--set-upstream");
                }
                if *force {
                    args.push("--force-with-lease");
                }
                if *tags {
                    args.push("--tags");
                }
                args.extend(["--", remote.as_str(), &refs]);
                app.git_terminal("Push", &root, &args, None);
                return false;
            }
            pressed
        }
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
        Kind::Rollback => {
            let files: Vec<_> = i.changes.iter().filter(|c| git::reverts(&root, &w.path, c)).collect();
            if files.is_empty() {
                ui.label(tr!("git.no_changes"));
                return true;
            }
            ui.label(tr!("git.rollback_text"));
            ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                for c in files {
                    ui.colored_label(change_color(ui, c), format!("{}  {}", c.letter(), c.path));
                }
            });
            let pressed = dialogs::colored_buttons(ui, tr!("git.rollback_button"), !busy, DANGER);
            if pressed == Some(true) {
                let path = w.path.clone();
                app.git_run(&root, act, Then::Close, move || git::rollback(&dir, &path));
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
fn missing(app: &mut App, ui: &mut Ui, i: &Info, path: &Path) -> bool {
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

fn commit_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool, focus: bool) -> bool {
    let Kind::Commit { message, selected, amend, name, email, preview } = &mut w.kind else { return false };
    let screen = ui.ctx().content_rect().height();
    if i.changes.is_empty() {
        ui.label(tr!("git.no_changes"));
    } else {
        let mut all = selected.len() == i.changes.len();
        if ui.checkbox(&mut all, tr!("git.all_files", count = selected.len(), total = i.changes.len())).clicked() {
            *selected = if all { i.changes.iter().map(|c| c.path.clone()).collect() } else { BTreeSet::new() };
        }
        let row = ui.spacing().interact_size.y;
        let height = screen * if preview.is_some() { 0.18 } else { 0.32 };
        ScrollArea::vertical().id_salt("git-files").max_height(height).auto_shrink([false, true]).show_rows(ui, row, i.changes.len(), |ui, rows| {
            for c in &i.changes[rows] {
                ui.horizontal(|ui| {
                    let mut on = selected.contains(&c.path);
                    let r = ui.checkbox(&mut on, "");
                    r.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, on, &c.path));
                    if r.clicked() {
                        if on {
                            selected.insert(c.path.clone());
                        } else {
                            selected.remove(&c.path);
                        }
                    }
                    let shown = preview.as_ref().is_some_and(|(f, _)| *f == c.path);
                    let text = RichText::new(format!("{}  {}", c.letter(), c.path)).color(change_color(ui, c));
                    if ui.add(Button::selectable(shown, text).truncate()).on_hover_text(tr!("git.preview_hint")).clicked() {
                        *preview = (!shown).then(|| (c.path.clone(), vec![]));
                        if !shown {
                            let (root, file) = (w.root.clone(), c.path.clone());
                            app.job(move || {
                                let text = git::diff(&root, "", &root.join(&file));
                                Msg::Git(Reply::Preview { root, file, text })
                            });
                        }
                    }
                });
            }
        });
        if let Some((_, lines)) = preview {
            ui.separator();
            text_lines(ui, "git-preview", lines, true, app.settings.dark, screen * 0.24);
            ui.separator();
        }
    }
    ui.add_space(6.0);
    let l = ui.label(tr!("git.message"));
    let r = text_field(ui, TextEdit::multiline(message).desired_rows(3).desired_width(f32::INFINITY)).labelled_by(l.id);
    if focus {
        r.request_focus();
    }
    if ui.add_enabled(i.has_head && i.state.is_none(), egui::Checkbox::new(amend, tr!("git.amend"))).clicked() {
        if *amend && message.trim().is_empty() {
            message.clone_from(&i.last_message);
        } else if !*amend && *message == i.last_message {
            message.clear();
        }
    }
    if !*amend {
        app.git.draft.clone_from(message);
    }
    let unknown = i.user.is_empty() || i.email.is_empty();
    if unknown {
        ui.add_space(4.0);
        ui.weak(tr!("git.who"));
        form(ui, |ui| {
            field(ui, tr!("git.user_name"), name, false);
            field(ui, "E-mail", email, false);
        });
    }
    let ready = !message.trim().is_empty()
        && !name.trim().is_empty()
        && !email.trim().is_empty()
        && (!selected.is_empty() || *amend || i.state.is_some());
    ui.add_space(10.0);
    let mut push = None;
    let mut keep = true;
    ui.horizontal(|ui| {
        let b = Button::new(RichText::new("Commit").color(Color32::WHITE)).fill(ACCENT);
        if ui.add_enabled(ready && !busy, b).clicked() {
            push = Some(false);
        }
        if ui.add_enabled(ready && !busy, Button::new("Commit + Push…")).clicked() {
            push = Some(true);
        }
        keep = !ui.button(tr!("common.cancel")).clicked();
    });
    if let Some(push) = push {
        let root = w.root.clone();
        let (message, selected, amend) = (message.trim().to_owned(), selected.clone(), *amend);
        let user = unknown.then(|| (name.clone(), email.clone()));
        w.error = None;
        app.git_run(&w.root, "Commit", Then::Committed(w.path.clone(), push), move || {
            if let Some((name, email)) = user {
                git::set_user(&root, &name, &email)?;
            }
            git::commit(&root, &message, &selected, amend)
        });
    }
    keep
}

fn branches_body(app: &mut App, ui: &mut Ui, w: &mut Window, i: &Info, busy: bool) -> bool {
    let Kind::Branches { selected, force } = &mut w.kind else { return false };
    ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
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
            run = Some(Box::new(move || if known { git::set_remote_url(&root, &name, &url) } else { git::add_remote(&root, &name, &url) }));
        }
        Some(false) => return false,
        None => {}
    }
    if let Some(f) = run {
        w.error = None;
        app.git_run(&root, Act::Remotes.title(), Then::Keep, f);
    }
    true
}
