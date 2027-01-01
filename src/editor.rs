//! The document and the code editor widget.

use crate::blocks::{self, Block, Blocks, Role};
use crate::changes::{self, Mark, Merge, Side};
use crate::code::{self, LineOp, Parameters};
use crate::fixes::{self, Change, QuickFix};
use crate::highlight::{self, Colors, Lang, Paint};
use crate::history::{self, Store};
use crate::shortcuts::{Command, Shortcuts};
use crate::idf::Family;
use crate::snippets::{self, Session, Snippet};
use crate::style::CodeStyle;
use crate::symbols::{header_at, name_at, word_at};
use crate::terminal::Severity;
use egui::text::{CCursor, CCursorRange, CharIndex, LayoutJob, LayoutSection, TextFormat};
use egui::{
    Align, Color32, EventFilter, FontId, Galley, Id, Key, Modifiers, Pos2, Rect, ScrollArea, Sense, Shape,
    Stroke, TextEdit, Ui, pos2, vec2,
};
use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const MAX_OPEN: u64 = 8 << 20;
/// Larger files are shown without colors.
const MAX_HIGHLIGHT: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub range: Range<usize>,
    pub line: usize,
    pub severity: Severity,
    pub message: String,
}

/// An unknown name and the headers it is declared in.
#[derive(Clone, Debug, PartialEq)]
pub struct IncludeFix {
    pub name: String,
    pub at: usize,
    pub headers: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    Changed,
    Deleted,
}

/// The open list of quick fixes for the line with the cursor.
#[derive(Clone, Copy, Debug, Default)]
struct FixList {
    /// The text and the cursor position at opening; the list closes when they change.
    at: Option<(i64, usize)>,
    selected: usize,
    /// Show the selected row.
    scroll: bool,
}

/// Comparison of the document with the last commit and the Git conflicts in its text.
#[derive(Default)]
pub struct GitLines {
    /// Whether the repository state has been checked since the last refresh.
    pub checked: bool,
    /// The repository state `base` refers to.
    pub stamp: Option<crate::git::Stamp>,
    /// A rebase is in progress, so own changes are at the bottom of a conflict.
    pub rebasing: bool,
    /// The text from the last commit; `None` when the file is not there.
    base: Option<String>,
    /// The text version the lists below were computed for.
    rev: Option<i64>,
    marks: Vec<Mark>,
    merges: Vec<Merge>,
}

impl GitLines {
    pub fn set_base(&mut self, base: Option<String>) {
        self.base = base;
        self.rev = None;
    }

    fn update(&mut self, text: &str, rev: i64) {
        if self.rev != Some(rev) {
            self.rev = Some(rev);
            self.marks = self.base.as_deref().map(|b| changes::marks(b, text)).unwrap_or_default();
            self.merges = changes::merges(text);
        }
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    pub fn merges(&self) -> &[Merge] {
        &self.merges
    }
}

/// A breakpoint shown in place of the line number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakMark {
    pub id: u64,
    pub line: usize,
    /// A breakpoint that did not fit in the chip has only an outline.
    pub active: bool,
}

pub struct Doc {
    pub path: PathBuf,
    pub text: String,
    /// The file content on disk as we last saw it (with `\n`).
    disk: String,
    crlf: bool,
    pub readonly: bool,
    /// The chip family of the project; code templates depend on it.
    pub family: Family,
    pub lang: Lang,
    pub id: Id,
    /// The text version number, increased with every change.
    pub rev: i64,
    /// The version sent to clangd; `None`: the document is not open there.
    pub synced: Option<i64>,
    pub edited: Instant,
    pub conflict: Option<Conflict>,
    pub diagnostics: Vec<Diagnostic>,
    pub fixes: Vec<IncludeFix>,
    /// The other fixes and the text version they refer to.
    quick: (i64, Vec<QuickFix>),
    fix_list: Option<FixList>,
    /// The code template being filled in.
    session: Option<Session>,
    /// Code disabled by `#if`, in file order.
    inactive: Vec<Range<usize>>,
    pub cursor: usize,
    goto: Option<Range<usize>>,
    /// The line (a byte in it) highlighted after a jump and the time of the jump, known from the first drawing.
    flash: Option<(usize, Option<f64>)>,
    /// The selection clicked with the right button, protected until it is released.
    kept: Option<CCursorRange>,
    /// The place where the context menu was opened.
    menu_at: Option<usize>,
    /// The selection or cursor from that moment: a click in the menu takes the focus away from the editor and egui clears it.
    menu_range: Option<CCursorRange>,
    /// The last selection or cursor (bytes), also after losing focus.
    selection: Range<usize>,
    /// A command from the menu, performed at the next drawing, and giving the focus back to the editor.
    line_op: Option<LineOp>,
    refocus: bool,
    /// Scroll to the cursor after a change not made by the text field itself.
    reveal: bool,
    /// Occurrences of the word under the cursor.
    pub occurrences: Vec<Range<usize>>,
    /// The word and the text version the occurrences refer to, and since when.
    pub occurrences_of: Option<(Word, Instant)>,
    pub blocks: Blocks,
    collapsed: Option<Collapsed>,
    pub git: GitLines,
    pub breaks: Vec<BreakMark>,
    /// The line where the debugged program is stopped; `false` means a function lower on the call stack.
    pub stopped: Option<(usize, bool)>,
    /// The place for previous versions; read-only files do not have it.
    pub history: Option<Store>,
    dirty: bool,
    cache: Option<(u64, LayoutJob)>,
    width: f32,
    pub save_failed: bool,
}

/// The text version and the place of the word in it.
pub type Word = (i64, Range<usize>);

fn read(path: &Path) -> Result<(String, bool), String> {
    let show = path.display();
    let meta = std::fs::metadata(path).map_err(|e| format!("{show}: {e}"))?;
    if !meta.is_file() {
        return Err(tr!("file.not_regular", file = show));
    }
    if meta.len() > MAX_OPEN {
        return Err(tr!("file.too_large", file = show));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{show}: {e}"))?;
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
        .ok_or_else(|| tr!("file.not_utf8", file = show))?;
    let crlf = text.contains("\r\n");
    Ok((if crlf { text.replace("\r\n", "\n") } else { text }, crlf))
}

impl Doc {
    pub fn open(path: &Path, readonly: bool) -> Result<Self, String> {
        let (text, crlf) = read(path)?;
        Ok(Self {
            disk: text.clone(),
            text,
            crlf,
            readonly,
            lang: Lang::from_path(path),
            id: Id::unique(("editor", path)),
            path: path.to_owned(),
            rev: 1,
            synced: None,
            edited: Instant::now(),
            conflict: None,
            diagnostics: vec![],
            fixes: vec![],
            quick: (0, vec![]),
            fix_list: None,
            session: None,
            family: Family::default(),
            inactive: vec![],
            cursor: 0,
            goto: None,
            flash: None,
            kept: None,
            menu_at: None,
            menu_range: None,
            selection: 0..0,
            line_op: None,
            refocus: false,
            reveal: false,
            occurrences: vec![],
            occurrences_of: None,
            blocks: Blocks::default(),
            collapsed: None,
            git: GitLines::default(),
            breaks: vec![],
            stopped: None,
            history: None,
            dirty: false,
            cache: None,
            width: 0.0,
            save_failed: false,
        })
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn touch(&mut self) {
        self.rev += 1;
        self.edited = Instant::now();
        self.dirty = self.text != self.disk;
        self.save_failed = false;
    }

    pub fn set_text(&mut self, text: String) {
        if text != self.text {
            self.text = text;
            self.touch();
        }
    }

    /// The text with the same line endings as in the file.
    fn file_text(&self) -> Cow<'_, str> {
        if self.crlf { self.text.replace('\n', "\r\n").into() } else { self.text.as_str().into() }
    }

    /// Stores the current text in the local history before another one replaces it.
    pub fn keep(&self) {
        if let Some(h) = &self.history {
            h.record(&self.path, &self.file_text(), history::Kind::Before);
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        // The disk may have content the history does not know, e.g. from before the first save or from another program.
        if let Some(h) = &self.history {
            h.record_disk(&self.path, history::Kind::Outside);
        }
        let result = crate::settings::write_atomic(&self.path, self.file_text().as_bytes());
        self.save_failed = result.is_err();
        result.map_err(|e| tr!("file.save_failed", file = self.path.display(), error = e))?;
        if let Some(h) = &self.history {
            h.record(&self.path, &self.file_text(), history::Kind::Saved);
        }
        self.disk.clone_from(&self.text);
        self.dirty = false;
        self.conflict = None;
        Ok(())
    }

    /// Checks whether the file has changed on disk; one not changed in the editor is loaded again.
    pub fn check_disk(&mut self) {
        match read(&self.path) {
            Ok((text, crlf)) => {
                if text == self.disk {
                    if self.conflict == Some(Conflict::Deleted) {
                        self.conflict = None;
                    }
                } else if self.dirty && text != self.text {
                    self.conflict = Some(Conflict::Changed);
                } else {
                    self.reload_with(text, crlf);
                }
            }
            Err(_) if !self.path.exists() => self.conflict = Some(Conflict::Deleted),
            Err(_) => {}
        }
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let (text, crlf) = read(&self.path)?;
        self.reload_with(text, crlf);
        Ok(())
    }

    fn reload_with(&mut self, text: String, crlf: bool) {
        if text != self.text {
            self.keep();
        }
        self.disk.clone_from(&text);
        self.crlf = crlf;
        self.conflict = None;
        self.set_text(text);
        self.dirty = false;
    }

    /// Moves the cursor and scrolls the view at the next drawing.
    pub fn goto(&mut self, range: Range<usize>) {
        self.cursor = range.start;
        self.selection = range.clone();
        self.goto = Some(range);
    }

    /// Gives the keyboard back to the editor, e.g. after choosing from a menu, without scrolling the text.
    pub fn refocus(&mut self) {
        self.refocus = true;
    }

    /// Performs the command on the selected lines at the next drawing.
    pub fn edit_lines(&mut self, op: LineOp) {
        self.line_op = Some(op);
        self.refocus = true;
    }

    /// Fixes from clangd for the current text.
    pub fn set_quick(&mut self, list: Vec<QuickFix>) {
        self.quick = (self.rev, list);
    }

    /// Opens the list of quick fixes at the next drawing.
    pub fn show_fixes(&mut self) {
        self.fix_list = Some(FixList { scroll: true, ..Default::default() });
        self.refocus = true;
    }

    /// Fixes for the line with the cursor. After a text change those from clangd return only with a new analysis.
    pub fn line_fixes(&self) -> Vec<QuickFix> {
        if self.readonly {
            return vec![];
        }
        let quick = if self.quick.0 == self.rev { &self.quick.1[..] } else { &[] };
        fixes::at_line(quick, &self.fixes, &line_range(&self.text, self.cursor), self.cursor)
    }

    /// Copies the change to the repetitions of the place in the template or ends filling it in.
    fn sync_session(&mut self, ui: &Ui) {
        let Some(mut s) = self.session.take() else { return };
        let len = self.text.len();
        let changed = !s.is_current(&self.text);
        let Some(moved) = s.sync(&mut self.text, &self.selection) else { return };
        self.session = Some(s);
        if changed && (moved != 0 || self.text.len() != len) {
            let sel = self.selection.start.saturating_add_signed(moved)..self.selection.end.saturating_add_signed(moved);
            self.select(ui, sel);
            self.touch();
            ui.ctx().request_repaint();
        }
    }

    /// Selects a fragment and shows it when it is outside the view.
    fn select(&mut self, ui: &Ui, range: Range<usize>) {
        self.cursor = range.end;
        self.selection = range.clone();
        self.reveal = true;
        set_selection(ui, self.id, &self.text, range);
    }

    /// The next place in the template; the last one ends filling it in.
    fn next_place(&mut self, ui: &Ui) {
        if let Some((range, last)) = self.session.as_mut().and_then(Session::advance) {
            self.select(ui, range);
            if last {
                self.session = None;
            }
        }
    }

    /// Code disabled by `#if`, given for the current text.
    pub fn set_inactive(&mut self, ranges: Vec<Range<usize>>) {
        self.inactive = ranges;
        // The ranges move by the changes relative to the cached text, so the one from before the answer must not stay there.
        if self.cache.as_ref().is_some_and(|c| c.1.text != self.text) {
            self.cache = None;
        }
    }

    pub fn inactive(&self) -> &[Range<usize>] {
        &self.inactive
    }

    /// Searches for occurrences of the word under the cursor when the word or the text has changed.
    fn find_occurrences(&mut self, lang: Lang) {
        let word = word_at(&self.text, self.cursor)
            .filter(|w| (self.selection.is_empty() || self.selection == *w) && !highlight::is_reserved(&self.text[w.clone()]))
            .map(|w| (self.rev, w));
        if self.occurrences_of.as_ref().map(|o| &o.0) == word.as_ref() {
            return;
        }
        self.occurrences.clear();
        if let Some((_, w)) = &word {
            let found = highlight::occurrences(&self.text, lang, &self.text[w.clone()]);
            // A word in a comment or a string is not a name from the code.
            if found.contains(w) {
                self.occurrences = found;
            }
        }
        self.occurrences_of = word.map(|w| (w, Instant::now()));
    }

    /// The bracket pair at the cursor.
    fn bracket_pair(&mut self, lang: Lang) -> Option<(usize, usize)> {
        self.blocks.update(&self.text, lang, self.is_cpp());
        code::pair_at(&self.text, &self.blocks.pairs, self.cursor)
    }

    /// An `.h` header can have classes too.
    fn is_cpp(&self) -> bool {
        self.lang == Lang::C && self.path.extension().is_none_or(|e| e != "c")
    }

    /// Folds or unfolds a block and gives the keyboard back to the editor.
    fn toggle_block(&mut self, block: &Block) {
        self.blocks.toggle(block);
        // Neither the cursor nor the selection may stay in hidden text.
        if [self.selection.start, self.selection.end, self.cursor].iter().any(|at| self.blocks.hiding(*at).is_some()) {
            let end = line_range(&self.text, block.inside).end;
            (self.cursor, self.selection) = (end, end..end);
        }
        self.refocus = true;
    }

    /// A cursor that got into hidden text jumps over it when it was moved by the arrow keys, and otherwise unfolds the block.
    fn leave_hidden(&mut self, ui: &Ui, before: usize, moved: bool, range: CCursorRange) {
        let Some(b) = self.blocks.hiding(self.cursor) else { return };
        if moved {
            let down = self.cursor > before;
            let line = if down {
                self.text.match_indices('\n').nth(b.last - 1).map_or(self.text.len(), |(i, _)| i + 1)
            } else {
                b.inside
            };
            let line = line_range(&self.text, line);
            let vertical = ui.input(|i| [Key::ArrowUp, Key::ArrowDown].iter().any(|k| i.key_pressed(*k)));
            self.cursor = if vertical {
                let old = line_range(&self.text, before);
                let column = self.text[old.start..self.text.floor_char_boundary(before)].chars().count();
                line.start + to_byte(&self.text[line.clone()], column)
            } else if down {
                line.start
            } else {
                line.end
            };
            let primary = cursor(&self.text, self.cursor);
            let fixed = if range.is_empty() || !ui.input(|i| i.modifiers.shift) { primary } else { range.secondary };
            let other = to_byte(&self.text, fixed.index.0);
            self.selection = self.cursor.min(other)..self.cursor.max(other);
            let mut st = egui::text_edit::TextEditState::load(ui.ctx(), self.id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange { primary, secondary: fixed, h_pos: range.h_pos }));
            st.store(ui.ctx(), self.id);
        } else {
            self.blocks.reveal(self.cursor);
        }
        self.reveal = true;
        ui.ctx().request_repaint();
    }

    /// Turns off the line highlight after a jump.
    pub fn end_flash(&mut self) {
        self.flash = None;
    }

    pub fn goto_line(&mut self, line: usize, col: usize) {
        let at = crate::lsp::line_col(&self.text, line, col);
        self.goto(word_at(&self.text, at).filter(|w| w.start == at).unwrap_or(at..at));
        self.flash = Some((at, None));
    }

    /// Like [`Self::goto_line`], but selects the fragment indicated by a diagnostic of that line.
    pub fn goto_problem(&mut self, line: usize, message: &str) {
        let start = crate::lsp::line_col(&self.text, line, 0);
        let row = line_range(&self.text, start);
        let found = self.diagnostics.iter().find(|d| d.line == line && d.message == message).map(|d| d.range.clone());
        // The text may have changed, and a fragment of several lines is selected only in the first one.
        let range = found.map(|r| r.start..r.end.min(row.end)).filter(|r| row.contains(&r.start) && self.text.get(r.clone()).is_some());
        let first = start + self.text[row].chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
        self.goto(range.unwrap_or(first..first));
        self.flash = Some((start, None));
    }
}

fn to_byte(text: &str, ch: usize) -> usize {
    if text.is_ascii() {
        return ch.min(text.len());
    }
    text.char_indices().nth(ch).map_or(text.len(), |(i, _)| i)
}

fn to_char(text: &str, byte: usize) -> usize {
    // Diagnostics from before the last change may point to the middle of a character.
    text[..text.floor_char_boundary(byte)].chars().count()
}

fn cursor(text: &str, byte: usize) -> CCursor {
    CCursor::new(CharIndex(to_char(text, byte)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompletionItem {
    pub label: String,
    pub detail: String,
    pub insert: String,
    pub filter: String,
    /// The template inserted instead of the text `insert`.
    pub snippet: Option<&'static Snippet>,
}

/// The open suggestion list.
#[derive(Clone, Debug, Default)]
pub struct Completion {
    pub items: Vec<CompletionItem>,
    pub start: usize,
    pub selected: usize,
    /// Show the selected row. Only after a change, because otherwise the list could not be scrolled with the mouse.
    pub scroll: bool,
    /// clangd gave only some of the results, so it must be asked again after every character.
    pub incomplete: bool,
    /// The list of headers for `#include`.
    pub include: Option<Include>,
}

/// The path being typed in `#include`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Include {
    /// The beginning of the last segment, after `/` or the quote.
    pub start: usize,
    /// Where to insert the missing opening quote.
    pub quote_at: Option<usize>,
}

/// Recognizes `#include` with the cursor `at` in an unclosed path.
pub fn include_at(text: &str, at: usize) -> Option<Include> {
    let before = text.get(..at)?;
    let line = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
    let rest = line.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?;
    let rest = rest.strip_prefix("_next").unwrap_or(rest);
    let path = rest.trim_start();
    let quoted = path.starts_with(['"', '<']);
    if !quoted && path.len() == rest.len() {
        return None;
    }
    let name = if quoted { &path[1..] } else { path };
    if name.contains(['"', '<', '>']) || !quoted && name.contains(char::is_whitespace) {
        return None;
    }
    let last = name.rfind('/').map_or(name, |i| &name[i + 1..]);
    Some(Include { start: at - last.len(), quote_at: (!quoted).then_some(at - name.len()) })
}

impl Completion {
    /// The text typed since the beginning of the suggestion; `None` when the cursor has left the name.
    fn prefix<'a>(&self, text: &'a str, at: usize) -> Option<&'a str> {
        let p = text.get(self.start..at)?;
        let ok = if self.include.is_some() {
            include_at(text, at).is_some_and(|i| i.start == self.start)
        } else {
            p.bytes().all(highlight::is_ident)
        };
        ok.then_some(p)
    }

    /// Suggestions visible in the list with the cursor `at`.
    pub fn shown(&self, text: &str, at: usize) -> Vec<&CompletionItem> {
        self.prefix(text, at).map(|p| self.visible(p)).unwrap_or_default()
    }

    fn visible<'a>(&'a self, prefix: &str) -> Vec<&'a CompletionItem> {
        let p = prefix.to_lowercase();
        // Headers from subdirectories only after a part of the name is typed: otherwise they would obscure the directory contents.
        let nested = |i: &CompletionItem| self.include.is_some() && i.insert.trim_end_matches('/').contains('/');
        let mut v: Vec<_> = self
            .items
            .iter()
            .filter(|i| i.filter.to_lowercase().contains(&p) && !(p.is_empty() && nested(i)))
            .collect();
        // Among headers the shortest is the closest to the typed text: `esp_l` → `esp_log.h`, and matching letter case takes precedence:
        // `FreeRT` → `FreeRTOS.h` before `freertos/`.
        let by_len = self.include.is_some() && !p.is_empty();
        v.sort_by_cached_key(|i| {
            let order = if by_len { (!i.filter.starts_with(prefix), i.filter.len()) } else { (false, 0) };
            // A template does not obscure names from the code unless its whole shortcut was typed.
            let snippet = i.snippet.is_some() && i.filter != prefix;
            let exact = !by_len && i.filter == prefix;
            (!i.filter.to_lowercase().starts_with(&p), !exact, snippet, order)
        });
        v.truncate(100);
        v
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Definition(usize),
    /// The base class function overridden by the function whose name is at the first place; the second one is the word `override`.
    Base(usize, usize),
    Declaration(usize),
    References(usize),
    /// Definitions, declarations and references.
    FindAll(usize),
    Rename(usize),
    /// Renaming to an already chosen name.
    RenameTo(usize, String),
    Format,
    Complete(usize),
    /// The list of code templates.
    Templates(usize),
    /// Parameters of the function whose parentheses contain the given place.
    Parameters(usize),
    /// Variable name suggestions after typing a type.
    Names(usize),
    Hover(usize, Pos2),
    HoverEnd,
    /// Adds or removes a breakpoint in a line.
    ToggleBreak(usize),
}

pub struct Options<'a> {
    pub font_size: f32,
    pub dark: bool,
    pub matches: &'a [Range<usize>],
    pub colors: &'a Colors,
    pub style: &'a CodeStyle,
    pub shortcuts: &'a Shortcuts,
}

pub fn background(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x1B, 0x1E, 0x24) } else { Color32::WHITE }
}

/// Text with hidden lines: the original, the ranges of those lines and the result.
type Collapsed = (Arc<Galley>, Vec<Range<usize>>, Arc<Galley>);

/// Hides lines. The text does not change, so the cursor and selection places stay the same, and the rows lose their height.
fn collapse(galley: &Galley, hidden: &[Range<usize>]) -> Galley {
    let mut out = galley.clone();
    let mut up = 0.0;
    let mut ranges = hidden.iter().peekable();
    for (i, row) in out.rows.iter_mut().enumerate() {
        while ranges.next_if(|r| r.end <= i).is_some() {}
        row.pos.y -= up;
        if ranges.peek().is_some_and(|r| r.contains(&i)) {
            up += galley.rows.get(i + 1).map_or(row.row.size.y, |next| next.pos.y - galley.rows[i].pos.y);
            // The mesh vertices stay, because egui colors them when selecting. Without triangles nothing is drawn.
            let row = Arc::make_mut(&mut row.row);
            row.size = egui::Vec2::ZERO;
            row.visuals.mesh.indices.clear();
            row.visuals.glyph_index_start = 0;
            row.visuals.mesh_bounds = Rect::NOTHING;
        }
    }
    out.rect.max.y -= up;
    out
}

/// Text with syntax colors. The `inactive` ranges are dimmed, and `pairs` are bracket pairs whose braces get level colors.
#[expect(clippy::too_many_arguments)]
pub fn code_job(
    text: &str, lang: Lang, font: &FontId, line_h: f32, colors: &Colors, dark: bool, inactive: &[Range<usize>], pairs: &[(usize, usize)],
) -> LayoutJob {
    // Without a chosen color disabled code keeps the shades of the syntax.
    let disabled = colors.changed(Paint::Inactive, dark).map(|[r, g, b]| Color32::from_rgb(r, g, b));
    let format = |color: Color32, off| {
        let color = if off { disabled.unwrap_or_else(|| highlight::dimmed(color, dark)) } else { color };
        let mut f = TextFormat::simple(font.clone(), color);
        f.line_height = Some(line_h);
        f.valign = Align::Center;
        f
    };
    let tokens = highlight::tokenize(text, lang);
    let mut braces = if colors.braces { blocks::levels(text, pairs) } else { vec![] }.into_iter().peekable();
    let mut sections = vec![];
    let mut push = |r: Range<usize>, color, off| {
        if !r.is_empty() {
            sections.push(LayoutSection::new(r.start.into()..r.end.into(), format(color, off)));
        }
    };
    for (r, kind, off) in code::split_by(text, tokens, inactive) {
        let (mut at, color) = (r.start, colors.get(kind, dark));
        while let Some((i, level)) = braces.next_if(|(i, _)| *i < r.end) {
            push(at..i, color, off);
            push(i..i + 1, colors.get(Paint::Brace(level), dark), off);
            at = i + 1;
        }
        push(at..r.end, color, off);
    }
    let mut job = LayoutJob { text: text.to_owned(), sections, ..Default::default() };
    if job.sections.is_empty() {
        job.sections.push(LayoutSection::new(0.into()..0.into(), format(colors.get(highlight::Kind::Text, dark), false)));
    }
    job.wrap.max_width = f32::INFINITY;
    job.keep_trailing_whitespace = true;
    job
}

pub fn show(
    ui: &mut Ui,
    doc: &mut Doc,
    completion: &mut Option<Completion>,
    parameters: &mut Option<Parameters>,
    opts: &Options<'_>,
) -> Vec<Action> {
    let mut actions = vec![];
    let id = doc.id;
    let font = FontId::monospace(opts.font_size);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let line_h = (ui.fonts_mut(|f| f.row_height(&font)) * 1.15).round();
    let refocus = std::mem::take(&mut doc.refocus);
    if refocus {
        // The text may have changed while the editor had no focus.
        let end = doc.text.floor_char_boundary(doc.selection.end);
        doc.selection = doc.text.floor_char_boundary(doc.selection.start).min(end)..end;
        set_selection(ui, id, &doc.text, doc.selection.clone());
    }
    if let Some(op) = doc.line_op.take().filter(|_| !doc.readonly) {
        edit_lines(ui, doc, doc.selection.clone(), op);
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused && !doc.readonly {
        handle_keys(ui, doc, completion, parameters, opts, &mut actions);
    }

    let lang = if doc.text.len() > MAX_HIGHLIGHT { Lang::Plain } else { doc.lang };
    let cpp = doc.is_cpp();
    doc.blocks.update(&doc.text, lang, cpp);
    // The place searched for must be visible before the text layout is made.
    if let Some(r) = &doc.goto {
        let r = r.clone();
        doc.blocks.reveal(r.start);
        doc.blocks.reveal(r.end);
    } else if doc.reveal {
        doc.blocks.reveal(doc.cursor);
    }
    let before = doc.cursor;

    let full = ui.available_rect_before_wrap();
    let digits = doc.text.matches('\n').count().max(99).to_string().len();
    // After the numbers there are signs of class functions and folding. Plain text has no room for them.
    let fold_w = if matches!(lang, Lang::C | Lang::Json) || !doc.blocks.list.is_empty() { 14.0 } else { 0.0 };
    let member_w = if doc.blocks.members.is_empty() { 0.0 } else { 16.0 };
    let gutter_w = digits as f32 * char_w + 26.0 + fold_w + member_w;
    let body = Rect::from_min_max(pos2(full.left() + gutter_w, full.top()), full.max);
    let bg = background(opts.dark);
    ui.painter().rect_filled(full, 0.0, bg);

    let blocks = &mut doc.blocks;
    let collapsed = &mut doc.collapsed;
    let cache = &mut doc.cache;
    let inactive = &mut doc.inactive;
    let breaks = &mut doc.breaks;
    let dark = opts.dark;
    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, _: f32| {
        let text = buf.as_str();
        // Until clangd answers, the dimming sticks to its code.
        if let Some((_, old)) = cache.as_ref().filter(|c| !inactive.is_empty() && c.1.text != text) {
            code::shift(&old.text, text, inactive);
        }
        if let Some((_, old)) = cache.as_ref().filter(|c| !breaks.is_empty() && c.1.text != text) {
            changes::move_lines(&old.text, text, breaks, |b| &mut b.line);
        }
        blocks.update(text, lang, cpp);
        let key = egui::util::hash((text, font.size.to_bits(), dark, line_h.to_bits(), opts.colors, &*inactive));
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let job = code_job(text, lang, &font, line_h, opts.colors, dark, inactive, &blocks.pairs);
            *cache = Some((key, job));
        }
        let job = cache.as_ref().map(|c| c.1.clone()).unwrap_or_default();
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let hidden = blocks.hidden();
        if hidden.is_empty() {
            *collapsed = None;
            return galley;
        }
        match collapsed {
            Some((from, lines, done)) if Arc::ptr_eq(from, &galley) && *lines == hidden => done.clone(),
            _ => {
                let done = Arc::new(collapse(&galley, &hidden));
                *collapsed = Some((galley, hidden, done.clone()));
                done
            }
        }
    };

    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(id));
    child.set_clip_rect(body.intersect(ui.clip_rect()));
    let goto = doc.goto.take();
    let reveal = std::mem::take(&mut doc.reveal).then_some(doc.cursor);
    let selected = selection(ui, id);
    let kept = &mut doc.kept;
    let text = &mut doc.text;
    let readonly = doc.readonly;
    let min = vec2(body.width().max(doc.width), body.height());
    let (output, under) = ScrollArea::both()
        .id_salt(id)
        .auto_shrink(false)
        .show(&mut child, |ui| {
            let under = ui.painter().add(Shape::Noop);
            let mut frozen: &str;
            let buffer: &mut dyn egui::TextBuffer = if readonly {
                frozen = text.as_str();
                &mut frozen
            } else {
                text
            };
            let edit = TextEdit::multiline(buffer)
                .id(id)
                .font(font.clone())
                .frame(egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 24, top: 4, bottom: 4 }))
                .min_size(min)
                .event_filter(EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    // Without this Escape with a closed list takes the focus away from the editor and e.g. Ctrl+Space does not work.
                    escape: true,
                })
                .layouter(&mut layouter);
            let mut out = edit.show(ui);
            if refocus {
                // Only now, because a click in a menu or a closing window would take the focus away before the field is drawn.
                out.response.request_focus();
                ui.ctx().request_repaint();
            }
            // egui clears the selection when any mouse button is pressed, and the menu is to work on the selected text.
            let secondary = egui::PointerButton::Secondary;
            if ui.input(|i| i.pointer.button_pressed(secondary)) {
                let pos = ui.input(|i| i.pointer.interact_pos()).filter(|_| out.response.contains_pointer());
                let at = pos.map(|p| out.galley.cursor_from_pos(p - out.galley_pos).index);
                *kept = selected.filter(|r| {
                    let r = r.as_sorted_char_range();
                    at.is_some_and(|at| (r.start..=r.end).contains(&at))
                });
            } else if !ui.input(|i| i.pointer.button_down(secondary) || i.pointer.button_released(secondary)) {
                *kept = None;
            }
            if let Some(r) = *kept {
                out.state.cursor.set_char_range(Some(r));
                out.state.clone().store(ui.ctx(), id);
                out.cursor_range = Some(r);
            }
            if let Some(r) = &goto {
                let range = CCursorRange::two(
                    cursor(out.galley.text(), r.start),
                    cursor(out.galley.text(), r.end),
                );
                out.state.cursor.set_char_range(Some(range));
                out.state.clone().store(ui.ctx(), id);
                out.cursor_range = Some(range);
                out.response.request_focus();
                let rect = out.galley.pos_from_cursor(range.primary).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect_animation(rect, Some(Align::Center), egui::style::ScrollAnimation::none());
                ui.ctx().request_repaint();
            } else if let Some(at) = reveal {
                let rect = out.galley.pos_from_cursor(cursor(out.galley.text(), at)).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
            }
            (out, under)
        })
        .inner;

    let galley = output.galley.clone();
    let gpos = output.galley_pos;
    doc.width = galley.size().x + 40.0;
    if output.response.changed() {
        doc.touch();
    }
    if let Some(r) = output.cursor_range {
        doc.cursor = to_byte(&doc.text, r.primary.index.0);
        let r = r.as_sorted_char_range();
        doc.selection = to_byte(&doc.text, r.start.0)..to_byte(&doc.text, r.end.0);
    }
    if let Some(r) = output.cursor_range {
        const ARROWS: [Key; 4] = [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight];
        let moved = goto.is_none() && !output.response.changed() && ui.input(|i| ARROWS.iter().any(|k| i.key_pressed(*k)));
        doc.leave_hidden(ui, before, moved, r);
    }
    doc.sync_session(ui);
    doc.find_occurrences(lang);
    if !doc.readonly {
        doc.git.update(&doc.text, doc.rev);
    }
    let pair = doc.bracket_pair(lang).filter(|_| output.response.has_focus());
    let to_rect = |byte: usize| {
        galley.pos_from_cursor(cursor(&doc.text, byte)).translate(gpos.to_vec2())
    };

    // A row in a folded block has no height.
    let shown = |byte: usize| to_rect(byte).height() > 0.0;

    // --- background: current line, search results, diagnostics
    let mut shapes = vec![];
    let cur_line = to_rect(doc.cursor);
    if output.response.has_focus() {
        let r = Rect::from_x_y_ranges(body.x_range(), cur_line.y_range());
        shapes.push(Shape::rect_filled(r, 0.0, ui.visuals().text_color().gamma_multiply(0.05)));
    }
    let line_y = |line: usize| {
        let row = galley.rows.get(line).map(|r| r.pos.y);
        gpos.y + row.unwrap_or_else(|| galley.rows.last().map_or(0.0, |r| r.pos.y + line_h))
    };
    let stopped = doc.stopped.filter(|(line, _)| galley.rows.get(*line).is_none_or(|r| r.size.y > 0.0)).map(|(line, top)| (line_y(line)..=line_y(line) + line_h, stop_color(top, opts.dark)));
    if let Some((y, color)) = &stopped {
        shapes.push(Shape::rect_filled(Rect::from_x_y_ranges(body.x_range(), y.clone()), 0.0, *color));
    }
    if output.response.changed() {
        doc.flash = None;
    }
    if let Some((at, since)) = &mut doc.flash {
        const FULL: f64 = 1.0;
        const FADE: f64 = 1.0;
        let now = ui.input(|i| i.time);
        let left = FULL + FADE - (now - *since.get_or_insert(now));
        let r = Rect::from_x_y_ranges(body.x_range(), to_rect((*at).min(doc.text.len())).y_range());
        let color = ui.visuals().selection.bg_fill.gamma_multiply(0.45 * (left / FADE).clamp(0.0, 1.0) as f32);
        shapes.push(Shape::rect_filled(r, 0.0, color));
        if left > 0.0 {
            ui.ctx().request_repaint_after_secs((left - FADE).max(0.03) as f32);
        } else {
            doc.flash = None;
        }
    }
    let visible_y = body.y_range();
    // We compute shapes only for the visible part of the text, because converting a byte to a place goes through the whole text.
    let byte_at = |y: f32| to_byte(&doc.text, galley.cursor_from_pos(vec2(0.0, y - gpos.y)).index.0);
    let visible = byte_at(visible_y.min)..line_range(&doc.text, byte_at(visible_y.max)).end;
    let seen = |r: &Range<usize>| r.start <= visible.end && r.end >= visible.start && r.end <= doc.text.len();
    let text_color = ui.visuals().text_color();
    let first = doc.text[..visible.start].matches('\n').count();
    for m in doc.git.merges.iter().filter(|m| seen(&m.range)) {
        // From the marker to the end of its part; the common ancestor stays without color.
        let top = to_rect(m.range.start).top()..=to_rect(m.top.end).top();
        let bottom = to_rect(m.bottom.start).top()..=to_rect(m.bottom.end).bottom();
        for (y, mine) in [(top, !doc.git.rebasing), (bottom, doc.git.rebasing)] {
            let color = change_color(if mine { changes::Kind::Added } else { changes::Kind::Changed }, opts.dark);
            shapes.push(Shape::rect_filled(Rect::from_x_y_ranges(body.x_range(), y), 0.0, color.gamma_multiply(0.14)));
        }
    }
    let guides = code::indent_guides(&doc.text, visible.start, visible.end, opts.style.indent);
    for (row, columns) in galley.rows.iter().skip(first).zip(guides).filter(|(row, _)| row.size.y > 0.0) {
        let y = gpos.y + row.pos.y;
        for c in columns {
            let x = gpos.x + c as f32 * char_w + 0.5;
            shapes.push(Shape::vline(x, y..=y + line_h, Stroke::new(1.0, text_color.gamma_multiply(0.13))));
        }
    }
    for (r, current) in doc.session.iter().flat_map(Session::places).filter(|p| seen(p.0)) {
        let (a, b) = (to_rect(r.start), to_rect(r.end));
        let rect = Rect::from_min_max(a.min, pos2(b.left().max(a.left() + 2.0), a.bottom()));
        let color = ui.visuals().hyperlink_color.gamma_multiply(if current { 0.8 } else { 0.4 });
        shapes.push(Shape::rect_stroke(rect, 2.0, Stroke::new(1.0, color), egui::StrokeKind::Inside));
    }
    // A single occurrence says nothing, and search results are more important.
    if doc.occurrences.len() > 1 && opts.matches.is_empty() {
        for m in doc.occurrences.iter().filter(|m| seen(m) && shown(m.start)) {
            let (a, b) = (to_rect(m.start), to_rect(m.end));
            shapes.push(Shape::rect_filled(Rect::from_min_max(a.min, pos2(b.left(), a.bottom())), 2.0, text_color.gamma_multiply(0.16)));
        }
    }
    if let Some((a, b)) = pair {
        for at in [a, b].into_iter().filter(|i| seen(&(*i..*i + 1)) && shown(*i)) {
            let (l, r) = (to_rect(at), to_rect(at + 1));
            let rect = Rect::from_min_max(l.min, pos2(r.left(), l.bottom()));
            shapes.push(Shape::rect_filled(rect, 2.0, text_color.gamma_multiply(0.2)));
            shapes.push(Shape::rect_stroke(rect, 2.0, Stroke::new(1.0, text_color.gamma_multiply(0.6)), egui::StrokeKind::Inside));
        }
    }
    for m in opts.matches.iter().take(3000).filter(|m| m.end <= doc.text.len()) {
        let a = to_rect(m.start);
        if a.bottom() < visible_y.min || a.top() > visible_y.max || a.height() == 0.0 {
            continue;
        }
        let r = Rect::from_min_max(a.min, pos2(to_rect(m.end).left(), a.bottom()));
        shapes.push(Shape::rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(0xE5, 0xA0, 0x30, 80)));
    }
    child.painter().set(under, Shape::Vec(shapes));
    for d in doc.diagnostics.iter().take(300) {
        let (a, b) = (to_rect(d.range.start.min(doc.text.len())), to_rect(d.range.end.min(doc.text.len())));
        if a.bottom() < visible_y.min || a.top() > visible_y.max || a.height() == 0.0 {
            continue;
        }
        let end = if b.top() > a.top() { a.left() + 60.0 } else { b.left().max(a.left() + char_w) };
        let pts: Vec<_> = (0..)
            .map(|i| (a.left() + i as f32 * 2.5, i))
            .take_while(|(x, _)| *x <= end)
            .map(|(x, i)| pos2(x, a.bottom() - if i % 2 == 0 { 0.5 } else { 2.5 }))
            .collect();
        child.painter().add(Shape::line(pts, Stroke::new(1.2, severity_color(d.severity, opts.dark))));
    }

    // --- missing headers
    let mut add = None;
    if !doc.readonly && completion.is_none() {
        let (mut names, mut last_line) = (vec![], None);
        for fix in &doc.fixes {
            let line = line_range(&doc.text, fix.at);
            // The button is at the first use of the name and in the line with the cursor, at most one per line.
            let first = !names.contains(&&fix.name);
            names.push(&fix.name);
            if last_line == Some(line.start) || !first && !(line.start..=line.end).contains(&doc.cursor) {
                continue;
            }
            last_line = Some(line.start);
            let end = to_rect(line.end);
            if end.bottom() < visible_y.min || end.top() > visible_y.max || end.height() == 0.0 {
                continue;
            }
            let label = |h: &str| egui::RichText::new(format!("+ #include {h}")).size(12.0);
            let width = ui.painter().layout_no_wrap(format!("+ #include {}", fix.headers[0]), FontId::proportional(12.0), bg).size().x + 14.0;
            let more = fix.headers.len() > 1;
            let total = width + if more { 26.0 } else { 0.0 };
            let left = (end.right() + 20.0).min(body.right() - total - 12.0).max(body.left());
            let rect = Rect::from_min_size(pos2(left, end.top()), vec2(total, end.height()));
            if child.rect_contains_pointer(rect) {
                // Under the button there is a text field that sets the text cursor shape.
                child.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            child.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(("header", line.start)), |ui| {
                ui.spacing_mut().button_padding = vec2(6.0, 0.0);
                ui.spacing_mut().interact_size.y = end.height();
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.horizontal(|ui| {
                    let mut hint = tr!("editor.add_include", name = fix.name);
                    let keys = opts.shortcuts.label(Command::QuickFix);
                    if !keys.is_empty() {
                        hint += &format!(" ({keys})");
                    }
                    if ui.add(egui::Button::new(label(&fix.headers[0])).min_size(vec2(width, 0.0))).on_hover_text(hint).clicked() {
                        add = Some(fix.headers[0].clone());
                    }
                    if more {
                        egui::containers::menu::MenuButton::from_button(crate::icons::Icon::DOWN.only()).ui(ui, |ui| {
                            for h in &fix.headers {
                                if ui.button(format!("#include {h}")).clicked() {
                                    add = Some(h.clone());
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            });
        }
    }

    // --- Git conflicts: buttons in the line with the `<<<<<<<` marker
    let mut resolved = None;
    for m in doc.git.merges.iter().filter(|m| !doc.readonly && seen(&(m.range.start..m.range.start)) && shown(m.range.start)) {
        let (mine, other) = if doc.git.rebasing { (Side::Bottom, Side::Top) } else { (Side::Top, Side::Bottom) };
        let hint = |s: Side| if s == Side::Top { m.top_name.clone() } else { m.bottom_name.clone() };
        let choices = [
            (tr!("merge.mine"), mine, hint(mine)),
            (tr!("merge.other"), other, hint(other)),
            (tr!("merge.both"), Side::Both, format!("{} + {}", m.top_name, m.bottom_name)),
        ];
        const GAP: f32 = 4.0;
        let widths = choices
            .each_ref()
            .map(|c| ui.painter().layout_no_wrap(c.0.to_owned(), FontId::proportional(12.0), bg).size().x + 14.0);
        let total = widths.iter().sum::<f32>() + 2.0 * GAP;
        let end = to_rect(line_range(&doc.text, m.range.start).end);
        let left = (end.right() + 20.0).min(body.right() - total - 12.0).max(body.left());
        let rect = Rect::from_min_size(pos2(left, end.top()), vec2(total, end.height()));
        if child.rect_contains_pointer(rect) {
            child.ctx().set_cursor_icon(egui::CursorIcon::Default);
        }
        child.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(("conflict", m.range.start)), |ui| {
            ui.spacing_mut().button_padding = vec2(6.0, 0.0);
            ui.spacing_mut().interact_size.y = end.height();
            ui.spacing_mut().item_spacing.x = GAP;
            ui.horizontal(|ui| {
                for ((label, side, hint), width) in choices.into_iter().zip(widths) {
                    let button = egui::Button::new(egui::RichText::new(label).size(12.0)).min_size(vec2(width, 0.0));
                    if ui.add(button).on_hover_text(hint).clicked() {
                        resolved = Some((m.range.clone(), m.resolved(&doc.text, side)));
                    }
                }
            });
        });
    }

    // --- line numbers
    let gutter = Rect::from_min_max(full.min, pos2(body.left(), full.bottom()));
    let gp = ui.painter_at(gutter);
    gp.rect_filled(gutter, 0.0, bg);
    if let Some((y, color)) = &stopped {
        gp.rect_filled(Rect::from_x_y_ranges(gutter.x_range(), y.clone()), 0.0, *color);
    }
    // Line numbers accept clicks only in code; on the left there is room for the light bulb, and on the right for change marks.
    let edge = gutter.right() - fold_w - member_w;
    let numbers = Rect::from_x_y_ranges(gutter.left() + 14.0..=edge - 9.0, gutter.y_range());
    let clicks = crate::symbols::is_code(&doc.path).then(|| {
        let r = ui.interact(numbers, id.with("breakpoints"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, tr!("debug.breaks")));
        r
    });
    let pointed = clicks.as_ref().and_then(egui::Response::hover_pos).map(|p| p.y);
    let break_line = clicks.filter(egui::Response::clicked).and_then(|r| r.interact_pointer_pos()).map(|p| p.y);
    let line_fixes = doc.line_fixes();
    let mut number = 1;
    let mut new_line = true;
    let mut bulb = None;
    let mut signs = vec![];
    let (mut list, mut members) = (doc.blocks.list.iter().peekable(), doc.blocks.members.iter().peekable());
    for row in &galley.rows {
        let y = gpos.y + row.pos.y;
        if y > full.bottom() {
            break;
        }
        if new_line && y + line_h >= full.top() && row.size.y > 0.0 {
            while list.next_if(|b| b.first + 1 < number).is_some() {}
            while members.next_if(|m| m.line + 1 < number).is_some() {}
            let block = list.next_if(|b| b.first + 1 == number).map(|b| (*b, doc.blocks.is_folded(b)));
            let member = members.next_if(|m| m.line + 1 == number).copied();
            if block.is_some() || member.is_some() {
                signs.push((y, gpos.x + row.size.x, block, member));
            }
            let current = (y - cur_line.top()).abs() < 1.0;
            let color = ui.visuals().text_color().gamma_multiply(if current { 0.95 } else { 0.5 });
            let here = |at: Option<f32>| at.is_some_and(|at| (y..y + line_h).contains(&at));
            if here(break_line) {
                actions.push(Action::ToggleBreak(number - 1));
            }
            let mark = doc.breaks.iter().find(|b| b.line + 1 == number);
            if mark.is_some() || here(pointed) {
                // The breakpoint replaces the line number, so it needs no place of its own.
                let red = severity_color(Severity::Error, opts.dark);
                let (center, radius) = (pos2(edge - 18.0, y + line_h / 2.0), (line_h * 0.32).min(7.0));
                match mark {
                    Some(b) if b.active => gp.circle_filled(center, radius, red),
                    Some(_) => gp.circle_stroke(center, radius, Stroke::new(1.5, red)),
                    None => gp.circle_filled(center, radius, red.gamma_multiply(0.35)),
                };
            } else {
                gp.text(
                    pos2(edge - 12.0, y + line_h / 2.0),
                    egui::Align2::RIGHT_CENTER,
                    number,
                    font.clone(),
                    color,
                );
            }
            // A folded block also reports errors from the hidden lines.
            let lines = number - 1..block.filter(|b| b.1).map_or(number, |b| b.0.last);
            let worst = doc.diagnostics.iter().filter(|d| lines.contains(&d.line)).map(|d| d.severity).min();
            if current && !line_fixes.is_empty() {
                bulb = Some(y);
            } else if let Some(s) = worst {
                gp.circle_filled(pos2(gutter.left() + 7.0, y + line_h / 2.0), 3.5, severity_color(s, opts.dark));
            }
        }
        new_line = row.ends_with_newline;
        number += usize::from(new_line);
    }

    // --- block folding and class functions
    let mut toggled = None;
    let mut side = ui.new_child(egui::UiBuilder::new().max_rect(gutter).id_salt((id, "signs")));
    side.set_clip_rect(gutter.intersect(ui.clip_rect()));
    let sign = |ui: &Ui, rect: Rect, id: Id, icon: crate::icons::Icon, color: Color32, name: &str| {
        let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, name));
        let color = if r.hovered() { ui.visuals().strong_text_color() } else { color };
        let size = rect.width().min(13.0);
        icon.mark(size, color).paint_at(ui, Rect::from_center_size(rect.center(), vec2(size, size)));
        r
    };
    for (y, end, block, member) in signs {
        let cell = |right: f32, width: f32| Rect::from_min_size(pos2(right - width, y), vec2(width, line_h));
        if let Some((b, folded)) = block {
            use crate::icons::Icon;
            let (icon, name) = if folded { (Icon::UNFOLD, tr!("editor.unfold")) } else { (Icon::FOLD, tr!("editor.fold")) };
            let color = text_color.gamma_multiply(if folded { 0.95 } else { 0.5 });
            if sign(&side, cell(gutter.right() - 9.0, fold_w), id.with(("block", b.first)), icon, color, name).clicked() {
                toggled = Some(b);
            }
            if folded {
                // The ellipsis after the brace shows that something is hidden, and also unfolds the block.
                let chip = Rect::from_min_size(pos2(end + 5.0, y + 2.0), vec2(2.0 * char_w, line_h - 4.0));
                let r = child.interact(chip, id.with(("hidden", b.first)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                let fill = text_color.gamma_multiply(if r.hovered() { 0.3 } else { 0.15 });
                child.painter().rect_filled(chip, 3.0, fill);
                child.painter().text(chip.center(), egui::Align2::CENTER_CENTER, "…", font.clone(), text_color);
                if r.on_hover_text(tr!("editor.unfold")).clicked() {
                    toggled = Some(b);
                }
            }
        }
        if let Some(m) = member {
            use crate::highlight::Kind;
            use crate::icons::Icon;
            let (icon, kind, name, action) = match m.role {
                Role::Plain => (Icon::MEMBER, Kind::Function, tr!("editor.member"), Action::Definition(m.at)),
                Role::Virtual => (Icon::VIRTUAL, Kind::Type, tr!("editor.virtual"), Action::Definition(m.at)),
                Role::Override(at) => (Icon::OVERRIDE, Kind::Str, tr!("editor.override"), Action::Base(m.at, at)),
            };
            let color = opts.colors.get(kind, opts.dark);
            let r = sign(&side, cell(gutter.right() - 9.0 - fold_w, member_w), id.with(("member", m.line)), icon, color, name);
            if r.on_hover_text(name).clicked() {
                actions.push(action);
            }
        }
    }

    // --- changes since the last commit
    for m in &doc.git.marks {
        let (top, bottom) = (line_y(m.lines.start), line_y(m.lines.end));
        if bottom + line_h < full.top() || top - line_h > full.bottom() {
            continue;
        }
        let x = gutter.right() - 8.0;
        let color = change_color(m.kind, opts.dark);
        if m.kind == changes::Kind::Deleted {
            // A triangle at the boundary of the lines between which something is missing.
            let points = vec![pos2(x, top - 4.0), pos2(x + 5.0, top), pos2(x, top + 4.0)];
            gp.add(Shape::convex_polygon(points, color, Stroke::NONE));
        } else {
            gp.rect_filled(Rect::from_x_y_ranges(x..=x + 3.0, top..=bottom), 0.0, color);
        }
    }

    let mut fix_menu = false;
    let bulb = bulb.map(|y| Rect::from_center_size(pos2(gutter.left() + 7.0, y + line_h / 2.0), vec2(13.0, 13.0)));
    if let Some(rect) = bulb.filter(|r| gutter.contains_rect(*r)) {
        let mut hint = tr!("menu.quick_fixes").to_owned();
        let keys = opts.shortcuts.label(Command::QuickFix);
        if !keys.is_empty() {
            hint += &format!(" ({keys})");
        }
        let r = ui.interact(rect, id.with("bulb"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, tr!("menu.quick_fixes")));
        crate::icons::Icon::BULB.mark(rect.width(), severity_color(Severity::Warning, opts.dark)).paint_at(ui, rect);
        if r.on_hover_text(hint).clicked() {
            fix_menu = true;
        }
    }

    // --- mouse: Ctrl+click, tooltip, context menu
    let response = &output.response;
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| response.hovered() && body.contains(*p));
    let under_pointer = pointer.and_then(|p| {
        let c = galley.cursor_from_pos(p - gpos);
        // Past the end of a line the cursor jumps to the nearest character, and there is no symbol there.
        let r = galley.pos_from_cursor(c).translate(gpos.to_vec2());
        (r.y_range().contains(p.y) && (r.left() - p.x).abs() < char_w * 1.5)
            .then(|| to_byte(&doc.text, c.index.0))
    });
    let ctrl = ui.input(|i| i.modifiers.command);
    if let Some(w) = under_pointer.filter(|_| ctrl).and_then(|b| {
        header_at(&doc.path, &doc.text, b).filter(|r| r.contains(&b)).or_else(|| name_at(&doc.path, &doc.text, b))
    }) {
        let (a, b) = (to_rect(w.start), to_rect(w.end));
        child.painter().hline(
            a.left()..=b.left(),
            a.bottom() - 1.0,
            Stroke::new(1.0, ui.visuals().hyperlink_color),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if response.clicked() {
            actions.push(Action::Definition(w.start));
        }
    }
    let still = ui.input(|i| i.pointer.time_since_last_movement());
    // The tooltip would cover an open suggestion list or menu.
    let list = completion.is_some() || doc.fix_list.is_some() || parameters.as_ref().is_some_and(|p| !p.signatures.is_empty()) || egui::Popup::is_any_open(ui.ctx());
    match (under_pointer, pointer) {
        _ if list => actions.push(Action::HoverEnd),
        (Some(b), Some(p)) if !ctrl && still > 0.45 && !response.context_menu_opened() => {
            actions.push(Action::Hover(b, p));
        }
        _ if still < 0.05 || pointer.is_none() => actions.push(Action::HoverEnd),
        _ => {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    if response.secondary_clicked() {
        doc.menu_at = under_pointer;
        if let Some(b) = under_pointer
            && output.cursor_range.is_none_or(|r| r.is_empty())
        {
            doc.cursor = b;
            set_cursor(ui, id, &doc.text, b);
        }
        doc.menu_range = egui::text_edit::TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());
    }
    let mut clipboard = None;
    response.context_menu(|ui| {
        // The cursor is at the end of the selection, and the commands concern the clicked name.
        let name = doc.menu_at.filter(|at| doc.text.is_char_boundary(*at)).filter(|at| name_at(&doc.path, &doc.text, *at).is_some());
        let at = name.unwrap_or(doc.cursor);
        let some = doc.menu_range.is_some_and(|r| !r.is_empty());
        for (on, label, key, what) in [
            (some, tr!("menu.copy"), "Ctrl+C", Clipboard::Copy),
            (!readonly, tr!("menu.paste"), "Ctrl+V", Clipboard::Paste),
            (some && !readonly, tr!("menu.cut"), "Ctrl+X", Clipboard::Cut),
        ] {
            if ui.add_enabled(on, egui::Button::new(label).shortcut_text(key)).clicked() {
                clipboard = Some(what);
                ui.close();
            }
        }
        ui.separator();
        let mut item = |ui: &mut Ui, on: bool, label: &str, key: Command, a: Action| {
            if ui.add_enabled(on, egui::Button::new(label).shortcut_text(opts.shortcuts.label(key))).clicked() {
                actions.push(a);
                ui.close();
            }
        };
        let header = doc.menu_at.filter(|at| header_at(&doc.path, &doc.text, *at).is_some());
        if let Some(at) = header {
            item(ui, true, tr!("menu.goto_file"), Command::Definition, Action::Definition(at));
        } else {
            item(ui, name.is_some(), tr!("menu.definition"), Command::Definition, Action::Definition(at));
            item(ui, name.is_some(), tr!("menu.declaration"), Command::Declaration, Action::Declaration(at));
            item(ui, name.is_some(), tr!("menu.references"), Command::References, Action::References(at));
            item(ui, name.is_some(), tr!("menu.find_all"), Command::FindAll, Action::FindAll(at));
        }
        ui.separator();
        if !readonly {
            if crate::symbols::is_code(&doc.path)
                && ui.add(egui::Button::new(tr!("menu.quick_fixes")).shortcut_text(opts.shortcuts.label(Command::QuickFix))).clicked()
            {
                fix_menu = true;
                ui.close();
            }
            if header.is_none() {
                item(ui, name.is_some(), tr!("menu.rename_symbol"), Command::Rename, Action::Rename(at));
            }
            item(ui, true, tr!("menu.format"), Command::Format, Action::Format);
        }
    });

    // --- function parameters, above the line with its name, so as not to cover the suggestion list
    if !response.has_focus() {
        *parameters = None;
    }
    if let Some(p) = parameters.as_ref().filter(|p| !p.signatures.is_empty() && seen(&(p.call.open..p.call.open))) {
        egui::Popup::new(id.with("parameters"), ui.ctx().clone(), to_rect(p.call.open), ui.layer_id())
            .kind(egui::PopupKind::Tooltip)
            .align(egui::RectAlign::TOP_START)
            .align_alternatives(&[egui::RectAlign::BOTTOM_START])
            .gap(4.0)
            .show(|ui| parameters_text(ui, p));
    }

    // --- list of quick fixes
    let mut fix = None;
    if let Some(l) = doc.fix_list.as_mut().filter(|_| !doc.refocus) {
        let popup = id.with("fixes");
        keep_focus(ui, response, popup);
        let scroll = std::mem::take(&mut l.scroll);
        let now = (doc.rev, doc.cursor);
        if !response.has_focus() || readonly || *l.at.get_or_insert(now) != now {
            doc.fix_list = None;
        } else {
            let selected = l.selected.min(line_fixes.len().saturating_sub(1));
            // The first character of the line: the list does not cover the code being fixed.
            let line = line_range(&doc.text, doc.cursor);
            let indent = doc.text[line.clone()].len() - doc.text[line.clone()].trim_start().len();
            egui::Popup::new(popup, ui.ctx().clone(), to_rect(line.start + indent), ui.layer_id())
                .kind(egui::PopupKind::Popup)
                .gap(2.0)
                .show(|ui| {
                    if line_fixes.is_empty() {
                        let waiting = doc.synced.is_some() && doc.quick.0 != doc.rev;
                        ui.label(if waiting { tr!("fixes.waiting") } else { tr!("fixes.none") });
                        return;
                    }
                    ui.set_width(520.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for (i, f) in line_fixes.iter().enumerate() {
                            let r = list_row(ui, line_h, i == selected, scroll, &f.title, &f.detail, opts.font_size);
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, &f.title));
                            if r.clicked() {
                                fix = Some(f.clone());
                            }
                        }
                    });
                });
        }
    }

    // --- suggestion list
    if let Some(c) = completion.as_mut() {
        let popup = id.with("suggestions");
        keep_focus(ui, response, popup);
        let scroll = std::mem::take(&mut c.scroll) || response.changed();
        let items = c.shown(&doc.text, doc.cursor);
        if !response.has_focus() || items.is_empty() {
            *completion = None;
        } else {
            let sel = c.selected.min(items.len() - 1);
            let at = to_rect(c.start);
            let mut chosen = None;
            egui::Popup::new(popup, ui.ctx().clone(), at, ui.layer_id())
                .kind(egui::PopupKind::Popup)
                .gap(2.0)
                .show(|ui| {
                    ui.set_width(520.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for (i, it) in items.iter().enumerate() {
                            if list_row(ui, line_h, i == sel, scroll, &it.label, &it.detail, opts.font_size).clicked() {
                                chosen = Some((*it).clone());
                            }
                        }
                    });
                });
            if let Some(it) = chosen {
                accept(ui, doc, c, &it, opts.style, &mut actions);
                *completion = None;
            }
        }
    }
    if let Some(b) = toggled {
        doc.toggle_block(&b);
        ui.ctx().request_repaint();
    }
    if fix_menu {
        doc.show_fixes();
        ui.ctx().request_repaint();
    }
    if let Some(f) = fix {
        apply_fix(ui, doc, f, &mut actions);
    }
    if let Some(edit) = resolved {
        apply_edits(ui, doc, &[edit]);
    }
    if let Some(h) = add {
        add_include(ui, doc, &h);
    }
    if let Some(what) = clipboard {
        use_clipboard(ui, doc, what);
    }
    ui.advance_cursor_after_rect(full);
    actions
}

/// Pressing the mouse on the list takes the focus away from the editor, and without it the list would disappear before the end of the
/// click.
fn keep_focus(ui: &Ui, response: &egui::Response, popup: Id) {
    let on_list = |p| ui.memory(|m| m.area_rect(popup)).is_some_and(|r| r.contains(p));
    if response.lost_focus() && ui.input(|i| i.pointer.interact_pos()).is_some_and(on_list) {
        response.request_focus();
    }
}

/// A list row at the cursor: the name, and on the right a smaller description.
fn list_row(ui: &mut Ui, line_h: f32, selected: bool, scroll: bool, label: &str, detail: &str, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), line_h + 2.0), Sense::click());
    if selected {
        ui.painter().rect_filled(r, 3.0, ui.visuals().selection.bg_fill);
        if scroll {
            ui.scroll_to_rect(r, None);
        }
    }
    // A lighter font than in the code, the same as in the console.
    let font = FontId::new(size, egui::FontFamily::Name(crate::terminal::FONT.into()));
    let p = ui.painter_at(r);
    let used = p.text(r.left_center() + vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, label, font, ui.visuals().strong_text_color());
    p.with_clip_rect(Rect::from_min_max(pos2(used.right() + 12.0, r.top()), r.max)).text(
        r.right_center() - vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, detail,
        FontId::proportional(12.0), ui.visuals().text_color(),
    );
    resp
}

/// Performs the fix chosen from the list.
fn apply_fix(ui: &Ui, doc: &mut Doc, fix: QuickFix, actions: &mut Vec<Action>) {
    doc.fix_list = None;
    match fix.change {
        Change::Include(h) => add_include(ui, doc, &h),
        Change::Rename(at, new) => actions.push(Action::RenameTo(at, new)),
        Change::Edits(edits) => apply_edits(ui, doc, &edits),
    }
}

/// Changes the text and leaves the cursor at the same code.
fn apply_edits(ui: &Ui, doc: &mut Doc, edits: &[(Range<usize>, String)]) {
    let Some(at) = fixes::apply(&mut doc.text, edits, doc.cursor) else { return };
    doc.cursor = at;
    set_cursor(ui, doc.id, &doc.text, at);
    doc.touch();
    ui.memory_mut(|m| m.request_focus(doc.id));
}

/// Function forms, the one matching the typed parameters first, with the current parameter highlighted.
fn parameters_text(ui: &mut Ui, p: &Parameters) {
    const MAX: usize = 5;
    ui.set_max_width(700.0);
    let others = (0..p.signatures.len()).filter(|i| *i != p.active);
    for (n, i) in std::iter::once(p.active).chain(others).take(MAX).enumerate() {
        let Some(s) = p.signatures.get(i) else { continue };
        let format = |color| TextFormat::simple(FontId::monospace(13.0), color);
        let normal = if n == 0 { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
        let mut job = LayoutJob::default();
        let current = s.params.get(p.param).cloned().unwrap_or(0..0);
        job.append(&s.label[..current.start], 0.0, format(normal));
        let mut strong = format(ui.visuals().strong_text_color());
        strong.underline = Stroke::new(1.0, ui.visuals().strong_text_color());
        strong.background = ui.visuals().selection.bg_fill.gamma_multiply(0.6);
        job.append(&s.label[current.clone()], 0.0, strong);
        job.append(&s.label[current.end..], 0.0, format(normal));
        job.wrap.max_width = ui.available_width();
        ui.label(job);
    }
    if p.signatures.len() > MAX {
        ui.weak("…");
    }
}

/// A command on the whole lines that contain the selection `sel`.
fn edit_lines(ui: &Ui, doc: &mut Doc, sel: Range<usize>, op: LineOp) {
    // The command works on whole lines, so it must not touch just the line with the brace of a folded block.
    doc.blocks.open(&sel);
    let Some(e) = code::edit_lines(&doc.text, sel, op) else { return };
    doc.text.replace_range(e.range, &e.text);
    doc.cursor = e.selection.end;
    set_selection(ui, doc.id, &doc.text, e.selection);
    doc.reveal = true;
    doc.touch();
}

pub fn severity_color(s: Severity, dark: bool) -> Color32 {
    match (s, dark) {
        (Severity::Error, true) => Color32::from_rgb(0xF0, 0x71, 0x78),
        (Severity::Error, false) => Color32::from_rgb(0xCF, 0x22, 0x2E),
        (Severity::Warning, true) => Color32::from_rgb(0xE5, 0xC0, 0x7B),
        (Severity::Warning, false) => Color32::from_rgb(0x9A, 0x67, 0x00),
        (Severity::Info, true) => Color32::from_rgb(0x82, 0xAA, 0xFF),
        (Severity::Info, false) => Color32::from_rgb(0x05, 0x50, 0xAE),
    }
}

/// The background of the line where the program is stopped, and a weaker one for a further function of the stack.
fn stop_color(top: bool, dark: bool) -> Color32 {
    let color = if dark { Color32::from_rgb(0xE5, 0xC0, 0x7B) } else { Color32::from_rgb(0xF2, 0xC0, 0x30) };
    color.gamma_multiply(if top { 0.35 } else { 0.18 })
}

fn change_color(kind: changes::Kind, dark: bool) -> Color32 {
    match (kind, dark) {
        (changes::Kind::Added, true) => Color32::from_rgb(0x5F, 0xB3, 0x6A),
        (changes::Kind::Added, false) => Color32::from_rgb(0x2D, 0xA0, 0x44),
        (changes::Kind::Changed, true) => Color32::from_rgb(0x4F, 0x94, 0xE0),
        (changes::Kind::Changed, false) => Color32::from_rgb(0x21, 0x7B, 0xD6),
        (changes::Kind::Deleted, _) => severity_color(Severity::Error, dark),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Clipboard {
    Copy,
    Paste,
    Cut,
}

/// A non-empty selection in the editor.
fn selection(ui: &Ui, id: Id) -> Option<CCursorRange> {
    egui::text_edit::TextEditState::load(ui.ctx(), id)?.cursor.char_range().filter(|r| !r.is_empty())
}

/// Clipboard commands from the context menu.
fn use_clipboard(ui: &Ui, doc: &mut Doc, what: Clipboard) {
    let Some(r) = doc.menu_range.map(|r| r.as_sorted_char_range()) else { return };
    let range = to_byte(&doc.text, r.start.0)..to_byte(&doc.text, r.end.0);
    // Pasted text goes where the focus is and replaces the selection.
    set_selection(ui, doc.id, &doc.text, range.clone());
    ui.memory_mut(|m| m.request_focus(doc.id));
    if what == Clipboard::Paste {
        // Only the system knows the clipboard contents; they will come as an event in the next frame.
        ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        return;
    }
    ui.copy_text(doc.text[range.clone()].to_owned());
    if what == Clipboard::Cut {
        doc.cursor = range.start;
        doc.text.replace_range(range, "");
        set_cursor(ui, doc.id, &doc.text, doc.cursor);
        doc.touch();
    }
}

fn set_selection(ui: &Ui, id: Id, text: &str, sel: Range<usize>) {
    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::two(cursor(text, sel.start), cursor(text, sel.end))));
    st.store(ui.ctx(), id);
}

fn set_cursor(ui: &Ui, id: Id, text: &str, byte: usize) {
    set_selection(ui, id, text, byte..byte);
}

/// The line with the given place, without the newline.
fn line_range(text: &str, at: usize) -> Range<usize> {
    let at = text.floor_char_boundary(at);
    text[..at].rfind('\n').map_or(0, |i| i + 1)..text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// Adds `#include` and leaves the cursor at the same text.
fn add_include(ui: &Ui, doc: &mut Doc, header: &str) {
    let (at, new) = crate::symbols::include_edit(&doc.text, header);
    doc.text.insert_str(at, &new);
    if doc.cursor >= at {
        doc.cursor += new.len();
    }
    set_cursor(ui, doc.id, &doc.text, doc.cursor);
    doc.touch();
    doc.fixes.clear();
    ui.memory_mut(|m| m.request_focus(doc.id));
}

fn insert_snippet(ui: &Ui, doc: &mut Doc, snippet: &Snippet, range: Range<usize>, style: &CodeStyle) {
    let (sel, session) = snippet.insert(&mut doc.text, range, style);
    doc.session = session;
    doc.select(ui, sel);
    doc.touch();
    ui.memory_mut(|m| m.request_focus(doc.id));
}

fn accept(ui: &Ui, doc: &mut Doc, c: &Completion, it: &CompletionItem, style: &CodeStyle, actions: &mut Vec<Action>) {
    if let Some(s) = it.snippet {
        insert_snippet(ui, doc, s, c.start..doc.cursor.max(c.start), style);
        return;
    }
    let mut start = c.start;
    let mut end = doc.cursor.max(start);
    let mut insert = it.insert.clone();
    if let Some(inc) = c.include {
        if let Some(q) = inc.quote_at {
            // Without a typed quote or bracket the program chooses the proper character itself.
            let name = insert.trim_end_matches(['"', '>']);
            let (open, close) = crate::symbols::include_quotes(&doc.path, &format!("{}{name}", &doc.text[q..start]));
            insert = name.to_owned();
            if !insert.ends_with('/') {
                insert.push(close);
            }
            doc.text.insert(q, open);
            start += 1;
            end += 1;
        }
        // A header name ends with a quote or a bracket, and that one may already be after the cursor.
        if insert.ends_with(['"', '>']) && insert.chars().next_back() == doc.text[end..].chars().next() {
            end += 1;
        }
    }
    doc.text.replace_range(start..end, &insert);
    doc.cursor = start + insert.len();
    if c.include.is_some() && insert.ends_with('/') {
        // After a directory we show its contents right away.
        actions.push(Action::Complete(doc.cursor));
    }
    set_cursor(ui, doc.id, &doc.text, doc.cursor);
    doc.touch();
    ui.memory_mut(|m| m.request_focus(doc.id));
}

/// What to do with the text after the cursor before the editor inserts the typed character.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pair {
    /// Add the closing character; the cursor will stay inside the pair.
    Close(char),
    /// Remove the same character: the typed one will replace it instead of doubling.
    Skip,
}

fn closing(open: char) -> Option<char> {
    Some(match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        _ => return None,
    })
}

/// Whether the line has as many opening brackets as closing ones.
fn balanced(text: &str, at: usize, open: char, close: char) -> bool {
    let line = &text[line_range(text, at)];
    line.matches(open).count() == line.matches(close).count()
}

/// Automatic closing of brackets and quotes for a character typed at `at`.
fn auto_pair(text: &str, lang: Lang, at: usize, typed: char) -> Option<Pair> {
    let next = text[at..].chars().next();
    if let Some(open) = ['(', '[', '{'].into_iter().find(|o| closing(*o) == Some(typed)) {
        return (next == Some(typed) && balanced(text, at, open, typed)).then_some(Pair::Skip);
    }
    let close = closing(typed)?;
    let before = &text[..at];
    let (string, comment) = if lang == Lang::Plain || text.len() > MAX_HIGHLIGHT {
        (before[line_range(text, at).start..].matches('"').count() % 2 == 1, false)
    } else {
        // The kind of a letter added at this place tells whether the cursor is in a string or a comment.
        let kind = highlight::tokenize(&format!("{before}x"), lang).last().map(|t| t.1);
        (kind == Some(highlight::Kind::Str), kind == Some(highlight::Kind::Comment))
    };
    if comment {
        return None;
    }
    if typed == '"' && string {
        let escaped = before.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1;
        return (next == Some('"') && !escaped).then_some(Pair::Skip);
    }
    // Before existing text the closing character would usually end up in the wrong place.
    let free = next.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';') || string && c == '"');
    free.then_some(Pair::Close(close))
}

fn handle_keys(ui: &Ui, doc: &mut Doc, completion: &mut Option<Completion>, parameters: &mut Option<Parameters>, opts: &Options<'_>, actions: &mut Vec<Action>) {
    let key = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
    let Some(range) = egui::text_edit::TextEditState::load(ui.ctx(), doc.id).and_then(|s| s.cursor.char_range())
    else {
        return;
    };
    let r = range.as_sorted_char_range();
    let sel = to_byte(&doc.text, r.start.0)..to_byte(&doc.text, r.end.0);

    // The text or the cursor may have changed outside the editor.
    doc.selection = sel.clone();
    doc.sync_session(ui);
    let sel = doc.selection.clone();

    let style = opts.style;
    let unit = style.unit();
    let hits = opts.shortcuts.take(ui, |c| matches!(c, Command::QuickFix | Command::Templates | Command::Comment | Command::Complete) || c.line_op().is_some());

    if let Some(op) = hits.iter().find_map(|c| c.line_op()) {
        *completion = None;
        edit_lines(ui, doc, sel, op);
        return;
    }

    if hits.contains(&Command::Templates) {
        actions.push(Action::Templates(sel.end));
        return;
    }

    if hits.contains(&Command::QuickFix) {
        *completion = None;
        *parameters = None;
        doc.cursor = sel.end;
        let list = doc.line_fixes();
        // When only a header is missing, we add the best one without asking.
        match list.first().map(|f| &f.change) {
            Some(Change::Include(h)) if list.iter().all(|f| matches!(f.change, Change::Include(_))) => add_include(ui, doc, h),
            _ => {
                doc.show_fixes();
                ui.ctx().request_repaint();
            }
        }
        return;
    }

    if let Some(l) = &mut doc.fix_list {
        if key(Modifiers::NONE, Key::Escape) {
            doc.fix_list = None;
            return;
        }
        let (down, up) = (key(Modifiers::NONE, Key::ArrowDown), key(Modifiers::NONE, Key::ArrowUp));
        let (mut l, list) = (*l, doc.line_fixes());
        if !list.is_empty() {
            let n = list.len();
            l.selected = l.selected.min(n - 1);
            if down || up {
                l.selected = (l.selected + if down { 1 } else { n - 1 }) % n;
                l.scroll = true;
            }
            doc.fix_list = Some(l);
            if key(Modifiers::NONE, Key::Enter) || key(Modifiers::NONE, Key::Tab) {
                doc.cursor = sel.end;
                apply_fix(ui, doc, list[l.selected].clone(), actions);
                return;
            }
        }
    }

    if completion.is_none() && parameters.is_some() && key(Modifiers::NONE, Key::Escape) {
        *parameters = None;
        return;
    }

    if let Some(range) = doc.session.as_mut().filter(|_| key(Modifiers::SHIFT, Key::Tab)).and_then(Session::previous) {
        *completion = None;
        doc.select(ui, range);
        return;
    }

    if let Some(c) = completion {
        let prefix = c.prefix(&doc.text, sel.end).map(str::to_owned);
        let n = prefix.as_ref().map_or(0, |p| c.visible(p).len());
        if key(Modifiers::NONE, Key::Escape) {
            *completion = None;
            return;
        }
        if let Some(prefix) = prefix.filter(|_| n > 0) {
            if key(Modifiers::NONE, Key::ArrowDown) {
                c.selected = (c.selected + 1) % n;
                c.scroll = true;
            }
            if key(Modifiers::NONE, Key::ArrowUp) {
                c.selected = (c.selected + n - 1) % n;
                c.scroll = true;
            }
            let tab = key(Modifiers::NONE, Key::Tab);
            if tab || key(Modifiers::NONE, Key::Enter) {
                let it = c.visible(&prefix)[c.selected.min(n - 1)].clone();
                doc.cursor = sel.end;
                // Tab after a whole shortcut expands the template, unless something else was chosen in the list.
                let snippet = snippets::typed(&doc.text, doc.lang, sel.end, doc.family).filter(|_| tab && c.selected == 0 && doc.session.is_none());
                if let Some((start, s)) = snippet {
                    insert_snippet(ui, doc, s, start..sel.end, style);
                } else if tab && it.insert == prefix && it.snippet.is_none() && doc.session.is_some() {
                    doc.next_place(ui);
                } else {
                    accept(ui, doc, c, &it, style, actions);
                }
                *completion = None;
                return;
            }
        }
    }

    if doc.session.is_some() {
        if key(Modifiers::NONE, Key::Escape) {
            doc.session = None;
            return;
        }
        if key(Modifiers::NONE, Key::Tab) {
            *completion = None;
            doc.next_place(ui);
            return;
        }
    } else if sel.is_empty()
        && ui.input(|i| i.key_pressed(Key::Tab) && i.modifiers.is_none())
        && let Some((start, s)) = snippets::typed(&doc.text, doc.lang, sel.end, doc.family)
    {
        key(Modifiers::NONE, Key::Tab);
        insert_snippet(ui, doc, s, start..sel.end, style);
        return;
    }

    let line_start = |t: &str, at: usize| t[..at].rfind('\n').map_or(0, |i| i + 1);
    if key(Modifiers::NONE, Key::Enter) {
        let ls = line_start(&doc.text, sel.start);
        let before = &doc.text[ls..sel.start];
        let spaces: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let opens = before.trim_end().ends_with(['{', '(', '[']);
        let after = &doc.text[sel.end..];
        let close = after.starts_with(['}', ')', ']']);
        let outer = format!("\n{spaces}");
        let (mut from, mut ins, mut end) = (sel.start, String::new(), String::new());
        let head = before.trim_end().strip_suffix('{').filter(|_| doc.lang == Lang::C);
        if let Some(h) = head.filter(|h| style.brace_below(h)) {
            from = ls + h.trim_end().len();
            ins = format!("{outer}{{");
        }
        let class = head.filter(|_| after.starts_with('}')).and_then(|h| style.typed_class(h, &spaces));
        let semicolon = class.is_some() && !after[1..].trim_start().starts_with(';');
        if let Some((body, tail)) = class {
            ins.push_str(&body);
            end = tail;
        } else {
            ins.push_str(&outer);
            if opens {
                ins.push_str(&unit);
            }
            if opens && close {
                end = outer;
            }
        }
        let cur = from + ins.len();
        if semicolon {
            doc.text.insert(sel.end + 1, ';');
        }
        doc.text.replace_range(from..sel.end, &(ins + &end));
        set_cursor(ui, doc.id, &doc.text, cur);
        doc.cursor = cur;
        doc.touch();
        *completion = None;
        return;
    }

    let untab = key(Modifiers::SHIFT, Key::Tab);
    let tab = !untab && key(Modifiers::NONE, Key::Tab);
    let comment = !doc.lang.line_comment().is_empty() && hits.contains(&Command::Comment);
    let multi = doc.text[sel.clone()].contains('\n');
    if tab && !multi {
        doc.text.replace_range(sel.clone(), &unit);
        doc.cursor = sel.start + unit.len();
        set_cursor(ui, doc.id, &doc.text, doc.cursor);
        doc.touch();
    } else if tab || untab || comment {
        // An operation on the whole lines of the selection.
        let Range { start, end } = code::lines_of(&doc.text, &sel);
        let mark = doc.lang.line_comment();
        let lines: Vec<&str> = doc.text[start..end].split('\n').collect();
        let commented = lines.iter().all(|l| l.trim().is_empty() || l.trim_start().starts_with(mark));
        let new: Vec<String> = lines
            .iter()
            .map(|l| {
                let ws = l.len() - l.trim_start().len();
                if l.trim().is_empty() && !untab {
                    (*l).to_owned()
                } else if tab {
                    format!("{unit}{l}")
                } else if untab {
                    let cut = l.bytes().take(style.indent).take_while(|b| *b == b' ').count();
                    l[if l.starts_with('\t') { 1 } else { cut }..].to_owned()
                } else if commented {
                    let rest = &l[ws + mark.len()..];
                    format!("{}{}", &l[..ws], rest.strip_prefix(' ').unwrap_or(rest))
                } else {
                    format!("{}{mark} {}", &l[..ws], &l[ws..])
                }
            })
            .collect();
        let new = new.join("\n");
        if new != doc.text[start..end] {
            let grow = new.len() as isize - (end - start) as isize;
            doc.text.replace_range(start..end, &new);
            let sel = if multi {
                start..start + new.len()
            } else {
                let c = sel.end.saturating_add_signed(grow).clamp(start, start + new.len());
                c..c
            };
            doc.cursor = sel.end;
            set_selection(ui, doc.id, &doc.text, sel);
            doc.touch();
        }
    }

    // Deleting the opening character also removes the closing one when there is nothing between them.
    if style.auto_close && sel.is_empty() && ui.input(|i| i.key_pressed(Key::Backspace) && i.modifiers.is_none()) {
        let open = doc.text[..sel.start].chars().next_back();
        if let Some((open, close)) = open.and_then(|o| Some((o, closing(o)?)))
            && doc.text[sel.start..].starts_with(close)
            && balanced(&doc.text, sel.start, open, close)
        {
            doc.text.remove(sel.start);
        }
    }

    // A closing brace typed in an empty line reduces the indentation.
    let typed = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Text(t) => Some(t.clone()),
            _ => None,
        })
    });
    let mut chars = typed.iter().flat_map(|t| t.chars());
    if let (Some(c), None, true) = (chars.next(), chars.next(), sel.is_empty() && style.auto_close) {
        match auto_pair(&doc.text, doc.lang, sel.start, c) {
            Some(Pair::Close(close)) => doc.text.insert(sel.start, close),
            Some(Pair::Skip) => {
                doc.text.remove(sel.start);
            }
            None => {}
        }
    }
    let mut start = sel.start;
    if typed.as_deref() == Some("}") && sel.is_empty() {
        let ls = line_start(&doc.text, sel.start);
        let blank = &doc.text[ls..sel.start];
        let cut = if blank.ends_with('\t') { 1 } else { style.indent };
        if blank.trim().is_empty() && (blank.ends_with('\t') || blank.ends_with(&" ".repeat(cut))) {
            let at = sel.start - cut;
            doc.text.replace_range(at..sel.start, "");
            set_cursor(ui, doc.id, &doc.text, at);
            // From here on the place after reducing the indentation counts, because the previous one may already be outside the text.
            (doc.cursor, start) = (at, at);
        }
    }
    if doc.lang == Lang::C && matches!(typed.as_deref(), Some("(" | ",")) {
        actions.push(Action::Parameters(start + 1));
    }
    if hits.contains(&Command::Complete) {
        actions.push(Action::Complete(sel.end));
    } else if let Some(t) = typed.filter(|_| doc.lang == Lang::C) {
        // The query is sent after the character is inserted, so we give the position after it.
        let before = &doc.text[..start];
        let member = t == "." && !before.ends_with(|c: char| c.is_ascii_digit())
            || t == ">" && before.ends_with('-')
            || t == ":" && before.ends_with(':');
        let ask = completion.as_ref().is_none_or(|c| c.incomplete);
        let word = t.len() == 1 && highlight::is_ident(t.as_bytes()[0]) && ask;
        let line = format!("{}{t}", &before[line_start(before, before.len())..]);
        let header = t.len() == 1
            && t != " "
            && include_at(&line, line.len()).is_some()
            && (ask || t == "/");
        if member || word || header {
            if member {
                *completion = None;
            }
            actions.push(Action::Complete(start + t.len()));
        } else if matches!(t.as_str(), " " | "*" | "&") {
            actions.push(Action::Names(start + 1));
        }
    } else if sel.is_empty()
        && completion.as_ref().is_some_and(|c| sel.end > c.start)
        && ui.input(|i| i.key_pressed(Key::Backspace) && i.modifiers.is_none())
    {
        // The list was made for a longer text, so some names are missing from it.
        let last = doc.text[..sel.end].chars().next_back().map_or(0, char::len_utf8);
        actions.push(Action::Complete(sel.end - last));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_and_quotes_are_paired() {
        // `|` means the cursor.
        let pair = |t: &str, c: char| {
            let at = t.find('|').unwrap();
            auto_pair(&t.replacen('|', "", 1), Lang::C, at, c)
        };
        let close = |c| Some(Pair::Close(c));
        assert_eq!(pair("f|;", '('), close(')'));
        assert_eq!(pair("if (a) |", '{'), close('}'));
        assert_eq!(pair("f(|)", '"'), close('"'));
        assert_eq!(pair("#include |\n", '"'), close('"'));
        assert_eq!(pair("f(\"a |\")", '('), close(')'));
        // Nothing is added before text and in a comment.
        assert_eq!(pair("|abc", '('), None);
        assert_eq!(pair("|\"abc\"", '"'), None);
        assert_eq!(pair("// a |", '"'), None);
        assert_eq!(pair("/* a | */", '('), None);
        // The closing character does not double, unless it is missing.
        assert_eq!(pair("f(|)", ')'), Some(Pair::Skip));
        assert_eq!(pair("f(g(|)", ')'), None);
        assert_eq!(pair("f(\"abc|\")", '"'), Some(Pair::Skip));
        assert_eq!(pair("f(\"abc\\|\")", '"'), None);
        assert_eq!(pair("char c = '|'", '"'), None);
        assert_eq!(pair("f(\"abc|", '"'), None);
        assert_eq!(auto_pair("a \"\"", Lang::Plain, 3, '"'), Some(Pair::Skip));
    }

    #[test]
    fn crlf_is_preserved_and_external_changes_detected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.c");
        std::fs::write(&p, "a\r\nb\r\n").unwrap();
        let mut doc = Doc::open(&p, false).unwrap();
        assert_eq!(doc.text, "a\nb\n");
        doc.set_text("x\nb\n".into());
        assert!(doc.dirty());
        doc.save().unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"x\r\nb\r\n");

        std::fs::write(&p, "z\n").unwrap();
        doc.check_disk();
        assert_eq!((doc.text.as_str(), doc.dirty()), ("z\n", false));

        doc.set_text("mine\n".into());
        std::fs::write(&p, "theirs\n").unwrap();
        doc.check_disk();
        assert_eq!(doc.conflict, Some(Conflict::Changed));
        assert_eq!(doc.text, "mine\n");
        std::fs::remove_file(&p).unwrap();
        doc.check_disk();
        assert_eq!(doc.conflict, Some(Conflict::Deleted));
    }

    #[test]
    fn include_path_under_cursor() {
        let at = |t: &str| include_at(t, t.len()).map(|i| (i.start, i.quote_at));
        assert_eq!(at("#include \"esp_l"), Some((10, None)));
        assert_eq!(at("int a;\n  # include <driver/gp"), Some((27, None)));
        assert_eq!(at("#include esp_l"), Some((9, Some(9))));
        assert_eq!(at("#include driver/gp"), Some((16, Some(9))));
        assert_eq!(at("#include\""), Some((9, None)));
        for t in ["#include", "#included", "#include \"a.h\"", "#include <a.h> x", "#include a b", "include \"a", "#include \"a\nb"] {
            assert_eq!(at(t), None, "{t}");
        }
    }

    #[test]
    fn rejects_binary() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        std::fs::write(&p, [0xFF, 0, 1]).unwrap();
        assert!(Doc::open(&p, false).is_err());
    }
}
