//! Keyboard shortcuts that can be changed in the settings.

use crate::code::LineOp;
use egui::{Event, Key, Modifiers, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Command {
    RunAll,
    Build,
    Flash,
    Monitor,
    Reset,
    Debug,
    DebugPause,
    DebugStop,
    StepOver,
    StepInto,
    StepOut,
    RunToCursor,
    ToggleBreak,
    Definition,
    Declaration,
    References,
    FindAll,
    Back,
    OpenFile,
    GotoLine,
    Structure,
    SwitchHeader,
    Rename,
    Complete,
    Parameters,
    QuickFix,
    Templates,
    Format,
    Comment,
    DuplicateLine,
    DeleteLine,
    LineUp,
    LineDown,
    JoinLines,
    Find,
    FindNext,
    FindPrevious,
    FindInProject,
    FindInFile,
    SaveAll,
    LocalHistory,
    CloseTab,
    Settings,
    GitCommit,
    GitPush,
    GitUpdate,
    GitBranches,
    GitOperations,
    GitAdd,
    GitRollback,
}

/// Groups in the settings window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Project,
    Debug,
    Navigation,
    Code,
    Search,
    Files,
    Git,
}

use Command as C;

impl Command {
    pub const ALL: [(Group, &'static [Command]); 7] = [
        (Group::Project, &[C::RunAll, C::Build, C::Flash, C::Monitor, C::Reset]),
        (Group::Debug, &[C::Debug, C::DebugPause, C::DebugStop, C::StepOver, C::StepInto, C::StepOut, C::RunToCursor, C::ToggleBreak]),
        (Group::Navigation, &[C::Definition, C::Declaration, C::References, C::FindAll, C::Back, C::OpenFile, C::GotoLine, C::Structure, C::SwitchHeader]),
        (Group::Code, &[
            C::Complete, C::Parameters, C::QuickFix, C::Templates, C::Rename, C::Format, C::Comment, C::DuplicateLine, C::DeleteLine, C::LineUp, C::LineDown,
            C::JoinLines,
        ]),
        (Group::Search, &[C::Find, C::FindNext, C::FindPrevious, C::FindInProject, C::FindInFile]),
        (Group::Files, &[C::SaveAll, C::LocalHistory, C::CloseTab, C::Settings]),
        (Group::Git, &[C::GitCommit, C::GitPush, C::GitUpdate, C::GitBranches, C::GitOperations, C::GitAdd, C::GitRollback]),
    ];

    fn all() -> impl Iterator<Item = Command> {
        Self::ALL.iter().flat_map(|(_, list)| list.iter().copied())
    }

    /// The name in the settings file and the default shortcut.
    fn info(self) -> (&'static str, &'static str) {
        match self {
            C::RunAll => ("run_all", "F5"),
            C::Build => ("build", "F7"),
            C::Flash => ("flash", "F8"),
            C::Monitor => ("monitor", "F9"),
            C::Reset => ("reset", "Shift+F9"),
            C::Debug => ("debug", "F6"),
            C::DebugPause => ("debug_pause", "Shift+F6"),
            C::DebugStop => ("debug_stop", "Ctrl+F6"),
            C::StepOver => ("step_over", "F10"),
            C::StepInto => ("step_into", "F11"),
            C::StepOut => ("step_out", "Shift+F11"),
            C::RunToCursor => ("run_to_cursor", "Ctrl+F10"),
            C::ToggleBreak => ("toggle_breakpoint", "Ctrl+F8"),
            C::Definition => ("definition", "F12"),
            C::Declaration => ("declaration", "Ctrl+F12"),
            C::References => ("references", "Shift+F12"),
            C::FindAll => ("find_all", "Ctrl+Shift+F12"),
            C::Back => ("back", "Alt+Left"),
            C::OpenFile => ("open_file", "Ctrl+P"),
            C::GotoLine => ("goto_line", "Ctrl+G"),
            C::Structure => ("structure", "Ctrl+Shift+O"),
            C::SwitchHeader => ("switch_header", "Alt+O"),
            C::Rename => ("rename", "F2"),
            C::Complete => ("complete", "Ctrl+Space"),
            C::Parameters => ("parameters", "Ctrl+Shift+Space"),
            // The name from the time when the shortcut only added a header: the user may have already changed it.
            C::QuickFix => ("add_include", "Alt+Enter"),
            C::Templates => ("templates", "Ctrl+J"),
            C::Format => ("format", "Ctrl+Shift+I"),
            C::Comment => ("comment", "Ctrl+Slash"),
            C::DuplicateLine => ("duplicate_line", "Ctrl+D"),
            C::DeleteLine => ("delete_line", "Ctrl+Shift+D"),
            C::LineUp => ("line_up", "Alt+Up"),
            C::LineDown => ("line_down", "Alt+Down"),
            C::JoinLines => ("join_lines", "Ctrl+Shift+J"),
            C::Find => ("find", "Ctrl+F"),
            C::FindNext => ("find_next", "F3"),
            C::FindPrevious => ("find_previous", "Shift+F3"),
            C::FindInProject => ("find_in_project", "Ctrl+Shift+F"),
            C::FindInFile => ("find_in_file", "Ctrl+Alt+F"),
            C::SaveAll => ("save_all", "Ctrl+S"),
            C::LocalHistory => ("local_history", "Ctrl+Shift+H"),
            C::CloseTab => ("close_tab", "Ctrl+W"),
            C::Settings => ("settings", ""),
            C::GitCommit => ("git_commit", "Ctrl+K"),
            C::GitPush => ("git_push", "Ctrl+Shift+K"),
            C::GitUpdate => ("git_update", "Ctrl+T"),
            C::GitBranches => ("git_branches", "Ctrl+Shift+Backtick"),
            C::GitOperations => ("git_operations", "Alt+Backtick"),
            C::GitAdd => ("git_add", "Ctrl+Alt+A"),
            C::GitRollback => ("git_rollback", "Ctrl+Alt+Z"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            C::RunAll => tr!("menu.run_all"),
            C::Build => tr!("menu.build"),
            C::Flash => tr!("task.flash"),
            C::Monitor => "Monitor",
            C::Reset => tr!("menu.reset"),
            C::Debug => tr!("debug.start"),
            C::DebugPause => tr!("debug.pause"),
            C::DebugStop => tr!("debug.stop"),
            C::StepOver => tr!("debug.over"),
            C::StepInto => tr!("debug.into"),
            C::StepOut => tr!("debug.out"),
            C::RunToCursor => tr!("debug.run_to_cursor"),
            C::ToggleBreak => tr!("debug.toggle_break"),
            C::Definition => tr!("menu.definition"),
            C::Declaration => tr!("menu.declaration"),
            C::References => tr!("menu.references"),
            C::FindAll => tr!("menu.find_all"),
            C::Back => tr!("menu.back"),
            C::OpenFile => tr!("menu.open_file"),
            C::GotoLine => tr!("menu.goto_line"),
            C::Structure => tr!("menu.structure"),
            C::SwitchHeader => tr!("menu.switch_header"),
            C::Rename => tr!("menu.rename_symbol"),
            C::Complete => tr!("shortcuts.complete"),
            C::Parameters => tr!("menu.parameters"),
            C::QuickFix => tr!("menu.quick_fixes"),
            C::Templates => tr!("menu.templates"),
            C::Format => tr!("menu.format"),
            C::Comment => tr!("shortcuts.comment"),
            C::DuplicateLine => tr!("menu.duplicate_line"),
            C::DeleteLine => tr!("menu.delete_line"),
            C::LineUp => tr!("menu.line_up"),
            C::LineDown => tr!("menu.line_down"),
            C::JoinLines => tr!("menu.join_lines"),
            C::Find => tr!("menu.find"),
            C::FindNext => tr!("shortcuts.find_next"),
            C::FindPrevious => tr!("shortcuts.find_previous"),
            C::FindInProject => tr!("menu.find_in_project"),
            C::FindInFile => tr!("menu.find_in_file"),
            C::SaveAll => tr!("menu.save_all"),
            C::LocalHistory => tr!("menu.local_history"),
            C::CloseTab => tr!("shortcuts.close_tab"),
            C::Settings => tr!("settings.title"),
            C::GitCommit => "Commit",
            C::GitPush => "Push",
            C::GitUpdate => tr!("git.update"),
            C::GitBranches => tr!("git.branches"),
            C::GitOperations => tr!("git.operations"),
            C::GitAdd => tr!("git.add"),
            C::GitRollback => tr!("git.rollback"),
        }
    }
}

impl Command {
    /// A line operation performed by the editor.
    pub fn line_op(self) -> Option<LineOp> {
        Some(match self {
            C::DuplicateLine => LineOp::Duplicate,
            C::DeleteLine => LineOp::Delete,
            C::LineUp => LineOp::Up,
            C::LineDown => LineOp::Down,
            C::JoinLines => LineOp::Join,
            _ => return None,
        })
    }
}

/// A key with Ctrl (on macOS also Cmd), Shift and Alt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    pub fn new(key: Key, m: Modifiers) -> Self {
        Self { key, ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<_> = text.split('+').collect();
        let mut c = Self { key: Key::from_name(parts.pop()?)?, ctrl: false, shift: false, alt: false };
        for p in parts {
            match p {
                "Ctrl" => c.ctrl = true,
                "Shift" => c.shift = true,
                "Alt" => c.alt = true,
                _ => return None,
            }
        }
        Some(c)
    }

    fn with_modifiers(self, key: &str) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                s.push_str(name);
            }
        }
        s + key
    }

    /// Text for the user.
    pub fn label(self) -> String {
        self.with_modifiers(match self.key {
            Key::ArrowLeft => "←",
            Key::ArrowRight => "→",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            Key::Space => tr!("shortcuts.space"),
            Key::Backtick => "`",
            Key::Slash => "/",
            Key::Backslash => "\\",
            Key::Comma => ",",
            Key::Period => ".",
            Key::Minus => "-",
            Key::Equals => "=",
            Key::Semicolon => ";",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            k => k.name(),
        })
    }

    fn is_function_key(self) -> bool {
        let n = self.key.name();
        n.len() > 1 && n.starts_with('F') && n[1..].bytes().all(|b| b.is_ascii_digit())
    }

    /// Whether the shortcut does not interfere with typing and does not belong to the text editor (copying, undoing, cursor movement).
    pub fn allowed(self) -> bool {
        if self.is_function_key() {
            return true;
        }
        let moves = matches!(
            self.key,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::Backspace | Key::Delete
        );
        if self.ctrl && !self.alt {
            let edit = matches!(self.key, Key::A | Key::C | Key::V | Key::X | Key::Y | Key::Z | Key::Insert);
            return !edit && !moves && !matches!(self.key, Key::Escape | Key::Tab | Key::Enter);
        }
        (self.ctrl || self.alt) && !matches!(self.key, Key::Escape | Key::Tab | Key::F4)
    }
}

/// Shortcuts changed by the user; an empty text disables the shortcut. The rest have default values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);

impl Shortcuts {
    pub fn get(&self, c: Command) -> Option<Chord> {
        let (name, default) = c.info();
        // A notation unknown to this version of the program must not leave the command without a shortcut.
        match self.0.get(name) {
            Some(t) if t.is_empty() => None,
            Some(t) => Chord::parse(t).or_else(|| Chord::parse(default)),
            // A shortcut chosen by the user takes precedence when a new version of the program assigns it by default.
            None => Chord::parse(default).filter(|d| !self.0.values().any(|t| Chord::parse(t) == Some(*d))),
        }
    }

    /// The text of the shortcut; empty when there is none.
    pub fn label(&self, c: Command) -> String {
        self.get(c).map(Chord::label).unwrap_or_default()
    }

    pub fn is_default(&self, c: Command) -> bool {
        self.get(c) == Chord::parse(c.info().1)
    }

    fn put(&mut self, c: Command, chord: Option<Chord>) {
        let (name, default) = c.info();
        if chord == Chord::parse(default) {
            self.0.remove(name);
        } else {
            self.0.insert(name.into(), chord.map(|c| c.with_modifiers(c.key.name())).unwrap_or_default());
        }
    }

    /// Assigns a shortcut and returns the command that lost it because of this.
    pub fn set(&mut self, c: Command, chord: Option<Chord>) -> Option<Command> {
        let other = chord.and_then(|k| Command::all().find(|o| *o != c && self.get(*o) == Some(k)));
        if let Some(o) = other {
            self.put(o, None);
        }
        self.put(c, chord);
        other
    }

    /// Restores the default shortcut.
    pub fn reset(&mut self, c: Command) -> Option<Command> {
        self.set(c, Chord::parse(c.info().1))
    }

    fn find(&self, key: Key, m: Modifiers) -> Option<Command> {
        let pressed = Chord::new(key, m);
        let by = |want: Chord| Command::all().find(|c| self.get(*c) == Some(want));
        by(pressed).or_else(|| {
            // On some keyboards a character such as `/` requires Shift.
            let sign = matches!(
                key,
                Key::Slash | Key::Backslash | Key::Comma | Key::Period | Key::Minus | Key::Equals | Key::Plus | Key::Semicolon
                    | Key::OpenBracket | Key::CloseBracket | Key::Backtick | Key::Colon | Key::Questionmark | Key::Quote
            );
            by(Chord { shift: false, ..pressed }).filter(|_| sign && pressed.shift)
        })
    }

    /// Takes the pressed shortcuts of the commands accepted by `wanted`.
    pub fn take(&self, ui: &Ui, wanted: impl Fn(Command) -> bool) -> Vec<Command> {
        let mut hits = vec![];
        ui.input_mut(|i| {
            let mut alt = false;
            i.events.retain(|e| {
                let Event::Key { key, pressed: true, modifiers, .. } = e else { return true };
                let Some(c) = self.find(*key, *modifiers).filter(|c| wanted(*c)) else { return true };
                hits.push(c);
                alt |= modifiers.alt;
                false
            });
            // Alt with a letter would also type that letter into the editor.
            if alt {
                i.events.retain(|e| !matches!(e, Event::Text(_)));
            }
        });
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_unique() {
        let s = Shortcuts::default();
        let mut seen = vec![];
        for c in Command::all() {
            let default = c.info().1;
            let chord = s.get(c);
            assert_eq!(chord.is_none(), default.is_empty(), "{c:?}");
            if let Some(k) = chord {
                assert!(k.allowed() && !seen.contains(&k), "{c:?}");
                seen.push(k);
                assert_eq!(Chord::parse(&k.with_modifiers(k.key.name())), Some(k));
            }
        }
    }

    #[test]
    fn taken_shortcut_moves_to_the_new_command() {
        let mut s = Shortcuts::default();
        let f7 = s.get(C::Build);
        assert_eq!(s.set(C::Flash, f7), Some(C::Build));
        assert!(s.get(C::Build).is_none() && s.get(C::Flash) == f7);
        let s: Shortcuts = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(s.get(C::Build).is_none() && s.get(C::Flash) == f7);
        let mut s = s;
        assert_eq!(s.reset(C::Build), Some(C::Flash));
        assert_eq!(s.reset(C::Flash), None);
        assert_eq!(s, Shortcuts::default());
        // A shortcut chosen before it became the default of another command stays with its own.
        let s: Shortcuts = serde_json::from_str(r#"{"close_tab": "F9"}"#).unwrap();
        assert!(s.get(C::Monitor).is_none() && s.find(Key::F9, Modifiers::NONE) == Some(C::CloseTab));
        // A broken entry does not take the shortcut away.
        let s: Shortcuts = serde_json::from_str(r#"{"build": "Hyper+Q", "fresh": "F9"}"#).unwrap();
        assert_eq!(s.get(C::Build), f7);
    }

    #[test]
    fn modifiers_are_exact() {
        let s = Shortcuts::default();
        let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
        assert_eq!(s.find(Key::F12, Modifiers::NONE), Some(C::Definition));
        assert_eq!(s.find(Key::F12, ctrl), Some(C::Declaration));
        assert_eq!(s.find(Key::F12, ctrl | Modifiers::SHIFT), Some(C::FindAll));
        assert_eq!(s.find(Key::F12, Modifiers::ALT), None);
        assert_eq!(s.find(Key::Slash, ctrl | Modifiers::SHIFT), Some(C::Comment));
        let ok = |k, m| Chord::new(k, m).allowed();
        for (k, m) in [(Key::A, Modifiers::NONE), (Key::A, Modifiers::SHIFT), (Key::C, ctrl), (Key::Z, ctrl | Modifiers::SHIFT), (Key::ArrowLeft, ctrl), (Key::Escape, ctrl), (Key::Enter, Modifiers::NONE)] {
            assert!(!ok(k, m), "{k:?} {m:?}");
        }
        assert!(ok(Key::F9, Modifiers::NONE) && ok(Key::K, ctrl) && ok(Key::ArrowUp, Modifiers::ALT));
    }
}
