//! AI assistants working in a console (Claude Code, Codex from ChatGPT, Gemini CLI): the “AI” tab and its settings.
//!
//! None of these programs offers one sure way to change the permissions from outside, so after a change we start the program again and
//! it resumes the same conversation.

use crate::app::{App, Msg};
use crate::icons::Icon;
use crate::settings_pages::group_title;
use crate::terminal::Terminal;
use crate::text_menu::text_field;
use crate::ui::note_terminal;
use egui::{Button, CentralPanel, ComboBox, Frame, Grid, Margin, Panel, RichText, ScrollArea, TextEdit, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The width of the panel with buttons.
const SIDE: f32 = 160.0;
/// The font size in the button of the permission list.
const LIST_FONT: f32 = 11.0;
/// Codex keeps conversations in a directory for each day; we look for the current one in this many of the newest ones.
const CODEX_DAYS: usize = 31;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Agent {
    #[default]
    Claude,
    ChatGpt,
    Gemini,
}

/// What an assistant may do without asking.
#[derive(Debug, PartialEq)]
pub struct Permission {
    /// The name saved in the settings.
    pub id: &'static str,
    args: &'static [&'static str],
}

const fn permission(id: &'static str, args: &'static [&'static str]) -> Permission {
    Permission { id, args }
}

impl Permission {
    pub fn label(&self) -> &'static str {
        match self.id {
            "plan" => tr!("ai.plan"),
            "listed" => tr!("ai.listed"),
            "edits" => tr!("ai.edits"),
            "auto" => tr!("ai.auto"),
            "read" => tr!("ai.read"),
            "project" => tr!("ai.project"),
            "project_free" => tr!("ai.project_free"),
            "bypass" => tr!("ai.bypass"),
            _ => tr!("ai.ask"),
        }
    }
}

impl Agent {
    pub const ALL: [Self; 3] = [Self::Claude, Self::ChatGpt, Self::Gemini];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::ChatGpt => "ChatGPT",
            Self::Gemini => "Gemini",
        }
    }

    pub fn default_command(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::ChatGpt => "codex",
            Self::Gemini => "gemini",
        }
    }

    /// From the weakest to the strongest; the last one allows everything without asking.
    pub fn permissions(self) -> &'static [Permission] {
        const CLAUDE: &[Permission] = &[
            permission("plan", &["--permission-mode", "plan"]),
            permission("listed", &["--permission-mode", "dontAsk"]),
            permission("ask", &["--permission-mode", "manual"]),
            permission("edits", &["--permission-mode", "acceptEdits"]),
            permission("auto", &["--permission-mode", "auto"]),
            permission("bypass", &["--dangerously-skip-permissions"]),
        ];
        const CHATGPT: &[Permission] = &[
            permission("read", &["--sandbox", "read-only", "--ask-for-approval", "on-request"]),
            permission("project", &["--sandbox", "workspace-write", "--ask-for-approval", "on-request"]),
            permission("project_free", &["--sandbox", "workspace-write", "--ask-for-approval", "never"]),
            permission("auto", &["--approve-for-me"]),
            permission("bypass", &["--dangerously-bypass-approvals-and-sandbox"]),
        ];
        const GEMINI: &[Permission] = &[
            permission("plan", &["--approval-mode", "plan"]),
            permission("ask", &["--approval-mode", "default"]),
            permission("edits", &["--approval-mode", "auto_edit"]),
            permission("bypass", &["--approval-mode", "yolo"]),
        ];
        match self {
            Self::Claude => CLAUDE,
            Self::ChatGpt => CHATGPT,
            Self::Gemini => GEMINI,
        }
    }

    fn default_permission(self) -> &'static str {
        if self == Self::ChatGpt { "project" } else { "ask" }
    }
}

/// The settings of one assistant. Empty fields mean the default value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// The name or the path of the program.
    pub command: String,
    pub model: String,
    /// Additional arguments, separated as in a shell.
    pub args: String,
    /// [`Permission::id`].
    pub permission: String,
}

impl Options {
    pub fn permission(&self, agent: Agent) -> &'static Permission {
        let find = |id: &str| agent.permissions().iter().find(|p| p.id == id);
        find(&self.permission).or_else(|| find(agent.default_permission())).unwrap_or(&agent.permissions()[0])
    }

    fn command(&self, agent: Agent) -> &str {
        Some(self.command.trim()).filter(|c| !c.is_empty()).unwrap_or(agent.default_command())
    }

    /// The program with its arguments.
    fn argv(&self, agent: Agent, session: &Session) -> Result<Vec<String>, String> {
        let mut argv = vec![self.command(agent).to_owned()];
        let mut add = |args: &[&str]| argv.extend(args.iter().map(|a| (*a).to_owned()));
        match (agent, session) {
            (_, Session::Unknown) => {}
            (Agent::Claude, Session::New(id)) => add(&["--session-id", id]),
            (_, Session::New(_)) => {}
            (Agent::ChatGpt, Session::Resumed(id)) => add(&["resume", id]),
            (_, Session::Resumed(id)) => add(&["--resume", id]),
        }
        add(self.permission(agent).args);
        let model = self.model.trim();
        if !model.is_empty() {
            add(&["--model", model]);
        }
        argv.extend(shell_words::split(&self.args).map_err(|_| tr!("ai.bad_args").to_owned())?);
        Ok(argv)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    /// The assistant started in the “AI” tab.
    pub agent: Agent,
    claude: Options,
    chatgpt: Options,
    gemini: Options,
}

impl AiSettings {
    pub fn options(&self, agent: Agent) -> &Options {
        match agent {
            Agent::Claude => &self.claude,
            Agent::ChatGpt => &self.chatgpt,
            Agent::Gemini => &self.gemini,
        }
    }

    pub fn options_mut(&mut self, agent: Agent) -> &mut Options {
        match agent {
            Agent::Claude => &mut self.claude,
            Agent::ChatGpt => &mut self.chatgpt,
            Agent::Gemini => &mut self.gemini,
        }
    }
}

/// The identifier of a conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum Session {
    /// Codex and Gemini choose it themselves.
    Unknown,
    /// Chosen by us (Claude Code); nothing may have been written in it yet.
    New(String),
    Resumed(String),
}

/// A change of the permissions of a running assistant.
#[derive(Clone, Copy, PartialEq)]
enum Restart {
    No,
    /// The program is ending.
    Ending,
    /// A thread is looking for the saved conversation.
    Searching,
}

pub struct Chat {
    pub agent: Agent,
    pub term: Terminal,
    permission: &'static Permission,
    session: Session,
    since: SystemTime,
    restart: Restart,
}

impl Chat {
    /// Also between the end of the program and its new start with other permissions.
    pub fn active(&self) -> bool {
        self.restart != Restart::No || self.term.running()
    }
}

/// A random identifier (UUID, version 4).
fn new_id() -> String {
    // The keys of the standard hash map are random.
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let (a, b) = (random(), random());
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, 0x8000 | ((b >> 48) & 0x3fff), b & 0xffff_ffff_ffff)
}

fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

/// The path of a program. A program started from a desktop shortcut does not know the directories added in `.bashrc`, so we also check
/// the usual places.
fn find_program(command: &str, path: &std::ffi::OsStr, home: &Path) -> Option<PathBuf> {
    let file = command.strip_prefix("~/").map_or_else(|| PathBuf::from(command), |rest| home.join(rest));
    if file.components().count() > 1 {
        return is_program(&file).then_some(file);
    }
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    dirs.extend([".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin"].map(|d| home.join(d)));
    dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    dirs.extend(newest(&home.join(".nvm/versions/node")).map(|d| d.join("bin")));
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
    dirs.iter().flat_map(|d| ends.iter().map(|e| d.join(format!("{command}{e}")))).find(|p| is_program(p))
}

/// The contents of a directory in the reverse order of names; of a missing one, nothing.
fn newest(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort_unstable();
    all.into_iter().rev()
}

/// The directory of a program's data: from a variable or in the home directory.
fn data_dir(variable: &str, name: &str) -> PathBuf {
    std::env::var_os(variable).filter(|v| !v.is_empty()).map_or_else(|| dirs::home_dir().unwrap_or_default().join(name), PathBuf::from)
}

/// The first line of a conversation file, which describes it.
fn header(file: &Path) -> Option<serde_json::Value> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(file).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// The newest file changed since `since`.
fn latest(files: impl Iterator<Item = PathBuf>, since: SystemTime, ours: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let time = |p: &PathBuf| p.metadata().ok().filter(|m| m.is_file())?.modified().ok();
    let mut found: Vec<_> = files.filter_map(|p| Some((time(&p).filter(|t| *t >= since)?, p))).collect();
    found.sort_unstable();
    found.into_iter().rev().map(|(_, p)| p).find(|p| ours(p))
}

/// Whether Claude Code has saved the conversation: it does so only after the first message.
fn claude_saved(data: &Path, id: &str) -> bool {
    newest(&data.join("projects")).any(|d| d.join(format!("{id}.jsonl")).is_file())
}

fn codex_session(data: &Path, cwd: &Path, since: SystemTime) -> Option<String> {
    let days = newest(&data.join("sessions")).flat_map(|year| newest(&year)).flat_map(|month| newest(&month)).take(CODEX_DAYS);
    let ours = |p: &Path| header(p).is_some_and(|h| h["payload"]["cwd"].as_str().is_some_and(|d| Path::new(d) == cwd));
    let file = latest(days.flat_map(|d| newest(&d)), since, ours)?;
    Some(header(&file)?["payload"]["id"].as_str()?.to_owned())
}

fn gemini_session(data: &Path, cwd: &Path, since: SystemTime) -> Option<String> {
    let ours = |d: &PathBuf| std::fs::read_to_string(d.join(".project_root")).is_ok_and(|root| Path::new(root.trim()) == cwd);
    let chats = newest(&data.join("tmp")).filter(ours).flat_map(|d| newest(&d.join("chats")));
    let file = latest(chats, since, |p| header(p).is_some_and(|h| h["sessionId"].is_string()))?;
    Some(header(&file)?["sessionId"].as_str()?.to_owned())
}

/// The conversation to resume after the program has ended; without one a new conversation starts.
fn saved_session(agent: Agent, session: Session, cwd: &Path, since: SystemTime) -> Session {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
    let found = match (agent, session) {
        (Agent::Claude, Session::New(id) | Session::Resumed(id)) => {
            claude_saved(&data_dir("CLAUDE_CONFIG_DIR", ".claude"), &id).then_some(id)
        }
        (_, Session::Resumed(id)) => Some(id),
        (Agent::ChatGpt, _) => codex_session(&data_dir("CODEX_HOME", ".codex"), &cwd, since),
        (Agent::Gemini, _) => gemini_session(&data_dir("GEMINI_CLI_HOME", "").join(".gemini"), &cwd, since),
        (Agent::Claude, Session::Unknown) => None,
    };
    found.map_or_else(|| first_session(agent), Session::Resumed)
}

fn first_session(agent: Agent) -> Session {
    if agent == Agent::Claude { Session::New(new_id()) } else { Session::Unknown }
}

impl App {
    /// Starts the assistant chosen in the settings.
    pub fn start_ai(&mut self) {
        let agent = self.settings.ai.agent;
        self.run_ai(agent, first_session(agent));
    }

    fn run_ai(&mut self, agent: Agent, session: Session) {
        self.ai = None;
        let options = self.settings.ai.options(agent);
        let permission = options.permission(agent);
        let mut argv = match options.argv(agent, &session) {
            Ok(a) => a,
            Err(e) => return self.toast(e, true),
        };
        let path = self.env.as_ref().map_or_else(|| std::env::var_os("PATH").unwrap_or_default(), |e| e.path());
        let Some(program) = find_program(&argv[0], &path, &dirs::home_dir().unwrap_or_default()) else {
            return self.toast(tr!("ai.not_found", name = agent.name(), command = argv[0]), true);
        };
        argv[0] = program.display().to_string();
        let mut env = self.env.as_ref().map(|e| e.vars.clone()).unwrap_or_default();
        // A program installed by npm is a script that looks for `node`, which lies next to it.
        let dirs = std::env::split_paths(&path).chain(program.parent().map(Path::to_owned));
        if let Some(path) = std::env::join_paths(dirs).ok().and_then(|p| p.into_string().ok()) {
            env.retain(|(k, _)| !k.eq_ignore_ascii_case("PATH"));
            env.push(("PATH".into(), path));
        }
        let since = SystemTime::now();
        match Terminal::spawn(agent.name(), &argv, &self.dir(), &env, self.repainter()) {
            Ok(term) => {
                self.ai = Some(Chat { agent, term, permission, session, since, restart: Restart::No });
                self.focus_terminal = true;
            }
            Err(e) => self.toast(e, true),
        }
    }

    /// Hides the chat of an assistant that has ended and applies changed permissions to a running one.
    pub(crate) fn ai_tick(&mut self) {
        let Some(chat) = &mut self.ai else { return };
        let (agent, exit) = (chat.agent, chat.term.exit_code());
        match (chat.restart, exit) {
            (Restart::No, None) => {
                if self.settings.ai.options(agent).permission(agent) != chat.permission {
                    chat.restart = Restart::Ending;
                    chat.term.kill();
                }
            }
            // After an error the chat stays, because it says what happened.
            (Restart::No, Some(0)) => self.ai = None,
            (Restart::Ending, Some(_)) => {
                chat.restart = Restart::Searching;
                let (session, since, cwd) = (chat.session.clone(), chat.since, self.dir());
                self.job(move || Msg::AiSession(since, saved_session(agent, session, &cwd, since)));
            }
            _ => {}
        }
    }

    /// `since`: the start of the chat the answer concerns; the user may have stopped it in the meantime.
    pub(crate) fn resume_ai(&mut self, since: SystemTime, session: Session) {
        if let Some(chat) = self.ai.as_ref().filter(|c| c.restart == Restart::Searching && c.since == since) {
            self.run_ai(chat.agent, session);
        }
    }

    /// The “AI” tab: the buttons on the left, and the chat only while the assistant is running.
    pub(crate) fn ai_panel(&mut self, ui: &mut Ui) {
        let side = Frame::new().inner_margin(Margin::symmetric(8, 4));
        Panel::left("ai-buttons").resizable(false).exact_size(SIDE).frame(side).show(ui, |ui| {
            ScrollArea::vertical().id_salt("ai-buttons").auto_shrink(false).show(ui, |ui| self.ai_buttons(ui));
        });
        CentralPanel::default().frame(Frame::new()).show(ui, |ui| {
            let focus = std::mem::take(&mut self.focus_terminal);
            match &mut self.ai {
                Some(chat) => {
                    let r = chat.term.show(ui, self.settings.console_font_size, self.settings.dark);
                    note_terminal(ui, &r, focus);
                }
                None => {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.weak(tr!("ai.empty", name = self.settings.ai.agent.name()));
                    });
                }
            }
        });
    }

    fn ai_buttons(&mut self, ui: &mut Ui) {
        let active = self.ai.as_ref().is_some_and(Chat::active);
        // A running assistant stays until it is stopped, even when another one is chosen in the settings.
        let agent = self.ai.as_ref().filter(|_| active).map_or(self.settings.ai.agent, |c| c.agent);
        ui.label(RichText::new(agent.name()).strong());
        let size = vec2(ui.available_width(), 0.0);
        if active {
            if ui.add(Icon::STOP.button(tr!("ai.stop")).min_size(size)).on_hover_text(tr!("ai.stop_hint")).clicked() {
                // Dropping the terminal ends the program.
                self.ai = None;
            }
        } else {
            let start = Icon::PLAY.button(tr!("ai.start")).min_size(size);
            // The assistant should have the tools of ESP-IDF at hand.
            if ui.add_enabled(!self.env_loading, start).on_hover_text(tr!("ai.start_hint", name = agent.name())).clicked() {
                self.start_ai();
            }
        }
        ui.add_space(4.0);
        let label = ui.label(tr!("ai.permissions"));
        if permission_list(ui, agent, self.settings.ai.options_mut(agent), label.id, Some(LIST_FONT)) {
            self.save_settings();
            self.focus_terminal = active;
        }
    }
}

/// A list of permissions, with the font size of its button; returns whether another one was chosen.
fn permission_list(ui: &mut Ui, agent: Agent, options: &mut Options, label: egui::Id, font: Option<f32>) -> bool {
    let now = options.permission(agent);
    let all = agent.permissions();
    let warn = ui.visuals().warn_fg_color;
    let text = |p: &Permission| {
        let text = RichText::new(p.label());
        if all.last() == Some(p) { text.color(warn) } else { text }
    };
    let mut new = None;
    let combo = ComboBox::from_id_salt(("ai-permissions", agent.name())).width(ui.available_width().min(300.0)).truncate();
    combo
        .selected_text(font.map_or_else(|| text(now), |size| text(now).size(size)))
        .show_ui(ui, |ui| {
            // The button may cut the name, but the list shows whole ones, also when they are wider than the button.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for p in all {
                if ui.add(Button::selectable(p == now, text(p))).on_hover_text(p.args.join(" ")).clicked() && p != now {
                    new = Some(p.id);
                }
            }
        })
        .response
        .labelled_by(label)
        .on_hover_text(tr!("ai.permissions_hint"));
    if let Some(id) = new {
        options.permission = id.into();
    }
    new.is_some()
}

/// The “AI” page of the settings.
pub fn page(ui: &mut Ui, s: &mut AiSettings) {
    ui.weak(tr!("ai.settings_hint"));
    for agent in Agent::ALL {
        ui.add_space(8.0);
        ui.label(group_title(agent.name()));
        let o = s.options_mut(agent);
        Grid::new(agent.name()).num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
            for (name, value, hint) in [
                (tr!("ai.command"), &mut o.command, agent.default_command()),
                (tr!("ai.model"), &mut o.model, tr!("common.default")),
                (tr!("ai.args"), &mut o.args, ""),
            ] {
                let l = ui.label(name);
                text_field(ui, TextEdit::singleline(value).id_salt((agent.name(), name)).hint_text(hint).desired_width(340.0)).labelled_by(l.id);
                ui.end_row();
            }
            let l = ui.label(tr!("ai.permissions"));
            permission_list(ui, agent, o, l.id, None);
            ui.end_row();
        });
        match o.argv(agent, &Session::Unknown) {
            Ok(argv) => ui.weak(RichText::new(shell_words::join(argv)).monospace()),
            Err(e) => ui.colored_label(ui.visuals().error_fg_color, e),
        };
    }
    ui.add_space(10.0);
    ui.separator();
    ui.horizontal(|ui| {
        let l = ui.label(RichText::new(tr!("ai.used")).strong());
        ComboBox::from_id_salt("ai-agent")
            .selected_text(s.agent.name())
            .show_ui(ui, |ui| {
                for a in Agent::ALL {
                    ui.selectable_value(&mut s.agent, a, a.name());
                }
            })
            .response
            .labelled_by(l.id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(agent: Agent, o: &Options, s: &Session) -> String {
        o.argv(agent, s).unwrap().join(" ")
    }

    #[test]
    fn command_lines() {
        let mut o = Options::default();
        assert_eq!(line(Agent::Claude, &o, &Session::Unknown), "claude --permission-mode manual");
        assert_eq!(line(Agent::ChatGpt, &o, &Session::Unknown), "codex --sandbox workspace-write --ask-for-approval on-request");
        assert_eq!(line(Agent::Gemini, &o, &Session::Unknown), "gemini --approval-mode default");
        o.permission = "bypass".into();
        assert_eq!(line(Agent::Claude, &o, &Session::Unknown), "claude --dangerously-skip-permissions");
        assert_eq!(line(Agent::Claude, &o, &Session::New("x".into())), "claude --session-id x --dangerously-skip-permissions");
        assert_eq!(line(Agent::ChatGpt, &o, &Session::Resumed("x".into())), "codex resume x --dangerously-bypass-approvals-and-sandbox");
        assert_eq!(line(Agent::Gemini, &o, &Session::Resumed("x".into())), "gemini --resume x --approval-mode yolo");
        o.model = "opus".into();
        o.args = "--add-dir 'a b'".into();
        assert_eq!(o.argv(Agent::Claude, &Session::Unknown).unwrap()[2..], ["--model", "opus", "--add-dir", "a b"]);
        o.args = "'a".into();
        assert!(o.argv(Agent::Claude, &Session::Unknown).is_err());
    }

    #[test]
    fn permissions_have_a_default_and_end_with_full_access() {
        for a in Agent::ALL {
            let all = a.permissions();
            assert_eq!(all.last().unwrap().id, "bypass");
            assert!(all.iter().any(|p| p.id == a.default_permission()));
            // A name saved by another version of the program.
            assert_eq!(Options { permission: "other".into(), ..Default::default() }.permission(a).id, a.default_permission());
        }
    }

    #[test]
    fn identifiers_are_uuids() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(a.as_bytes()[14] == b'4' && matches!(a.as_bytes()[19], b'8' | b'9' | b'a' | b'b'), "{a}");
    }

    #[test]
    fn finds_the_conversation_of_this_project() {
        let t = tempfile::tempdir().unwrap();
        let write = |file: &str, text: &str| {
            let file = t.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let (start, later) = (SystemTime::UNIX_EPOCH, SystemTime::now() + std::time::Duration::from_secs(60));
        write("projects/-p/abc.jsonl", "{}\n");
        assert!(claude_saved(t.path(), "abc") && !claude_saved(t.path(), "abd"));

        write("sessions/2026/12/31/rollout-a.jsonl", "{\"payload\":{\"id\":\"one\",\"cwd\":\"/p\"}}\n{}\n");
        write("sessions/2027/01/01/rollout-b.jsonl", "{\"payload\":{\"id\":\"two\",\"cwd\":\"/other\"}}\n");
        assert_eq!(codex_session(t.path(), Path::new("/p"), start).as_deref(), Some("one"));
        assert_eq!(codex_session(t.path(), Path::new("/p"), later), None);

        write("tmp/p/.project_root", "/p");
        write("tmp/p/chats/session-1.jsonl", "{\"sessionId\":\"three\"}\n");
        write("tmp/other/.project_root", "/other");
        write("tmp/other/chats/session-2.jsonl", "{\"sessionId\":\"four\"}\n");
        assert_eq!(gemini_session(t.path(), Path::new("/p"), start).as_deref(), Some("three"));
        assert_eq!(gemini_session(t.path(), Path::new("/p"), later), None);
    }

    #[cfg(unix)]
    #[test]
    fn programs_outside_path_are_found() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join(".nvm/versions/node/v22/bin/some-agent");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        let find = |command: &str| find_program(command, "/nowhere".as_ref(), t.path());
        assert_eq!(find("some-agent"), None, "not executable");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find("some-agent"), Some(file.clone()));
        assert_eq!(find("~/.nvm/versions/node/v22/bin/some-agent"), Some(file));
        assert_eq!(find("/nowhere/some-agent"), None);
    }
}
