//! File structure: the list of functions, types and variables of the open file according to clangd.

use crate::app::App;
use crate::dialogs;
use crate::highlight::Kind;
use crate::icons::{GAP, Icon};
use crate::text_menu::text_field;
use egui::{AtomExt, Button, EventFilter, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui, vec2};
use serde_json::Value;

/// The indentation width of one level.
const INDENT: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    Function,
    Type,
    Enum,
    /// An enumeration value.
    Constant,
    Variable,
    Namespace,
    /// The use of a macro that creates names.
    Macro,
}

impl Symbol {
    fn new(kind: Option<u64>, parent: Option<Symbol>) -> Option<Self> {
        Some(match kind {
            // An included file.
            Some(1) => return None,
            Some(6 | 9 | 12 | 25) => Self::Function,
            Some(5 | 11 | 23 | 26) => Self::Type,
            // clangd marks an enumeration and its values the same way.
            Some(10 | 22) if parent == Some(Self::Enum) => Self::Constant,
            Some(10) => Self::Enum,
            Some(2..=4) => Self::Namespace,
            None | Some(0 | 15) => Self::Macro,
            Some(_) => Self::Variable,
        })
    }

    fn icon(self) -> (Icon, Kind) {
        match self {
            Self::Function => (Icon::FUNCTION, Kind::Function),
            Self::Type => (Icon::TYPE, Kind::Type),
            Self::Enum => (Icon::ENUM, Kind::Type),
            Self::Constant => (Icon::VARIABLE, Kind::Constant),
            Self::Variable => (Icon::VARIABLE, Kind::Str),
            Self::Namespace => (Icon::NAMESPACE, Kind::Keyword),
            Self::Macro => (Icon::NAMESPACE, Kind::Preproc),
        }
    }
}

/// Line and column in bytes, from 0.
type Position = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    /// The type or the parameters.
    pub detail: String,
    pub symbol: Symbol,
    pub depth: usize,
    /// The place of the name.
    pub at: Position,
    start: Position,
    end: Position,
}

fn position(v: &Value) -> Position {
    let n = |k| v[k].as_u64().unwrap_or(0) as usize;
    (n("line"), n("character"))
}

/// Reads the `textDocument/documentSymbol` answer as a list in which the items come after their owner.
pub fn items(v: &Value) -> Vec<Item> {
    let mut out = vec![];
    add(v, 0, None, &mut out);
    out
}

fn add(list: &Value, depth: usize, parent: Option<Symbol>, out: &mut Vec<Item>) {
    let mut list: Vec<_> = list.as_array().into_iter().flatten().collect();
    // clangd gives ordinary names first, and included files and macro uses separately.
    list.sort_by_key(|v| position(&v["range"]["start"]));
    let unnamed = |v: &Value| v["name"].as_str().is_some_and(|n| n.starts_with("(anonymous"));
    let inside = |v: &Value, of: &Value| {
        let (a, b) = (&v["range"], &of["range"]);
        position(&b["start"]) <= position(&a["start"]) && position(&a["end"]) <= position(&b["end"])
    };
    // Separately, because a file with chip registers has thousands of names.
    let bodies: Vec<_> = list.iter().filter(|v| unnamed(v)).collect();
    for v in &list {
        // `typedef struct { … } name;` is two entries for clangd: we show one, under the name.
        if unnamed(v) && list.iter().any(|o| !unnamed(o) && inside(v, o)) {
            continue;
        }
        let body = bodies.iter().find(|o| !unnamed(v) && inside(o, v));
        let Some(mut symbol) = Symbol::new(v["kind"].as_u64(), parent) else { continue };
        let text = |v: &Value| v["detail"].as_str().filter(|d| *d != "(unnamed)").unwrap_or("").to_owned();
        let mut detail = text(v);
        if let Some(b) = body.filter(|_| symbol == Symbol::Type) {
            detail = text(b);
            symbol = Symbol::new(b["kind"].as_u64(), None).unwrap_or(symbol);
        }
        let name = if unnamed(v) {
            let kind = v["name"].as_str().and_then(|n| n.strip_prefix("(anonymous ")).unwrap_or("").trim_end_matches(')');
            detail.clear();
            format!("{kind} {{…}}")
        } else {
            v["name"].as_str().unwrap_or("").to_owned()
        };
        out.push(Item {
            name,
            detail,
            symbol,
            depth,
            at: position(&v["selectionRange"]["start"]),
            start: position(&v["range"]["start"]),
            end: position(&v["range"]["end"]),
        });
        // The fields of the variable `struct { … } name;` also belong to a structure without a name.
        let owner = body.map_or(Some(symbol), |b| Symbol::new(b["kind"].as_u64(), None));
        add(&v["children"], depth + 1, Some(symbol), out);
        if let Some(b) = body {
            add(&b["children"], depth + 1, owner, out);
        }
    }
}

/// The deepest item containing the given place, and outside them the last one before it.
fn current(items: &[Item], at: Position) -> usize {
    items
        .iter()
        .rposition(|i| i.start <= at && at <= i.end)
        .or_else(|| items.iter().rposition(|i| i.start <= at))
        .unwrap_or(0)
}

/// Indexes of the items to show: those matching the phrase and their owners. The second result is the best matching row.
fn matching(items: &[Item], query: &str) -> (Vec<usize>, usize) {
    let query = query.to_lowercase();
    let rank = |i: &Item| {
        let name = i.name.to_lowercase();
        // `Led::set` matches `set` as well as the name alone.
        let last = name.rsplit("::").next().unwrap_or("");
        if last == query || name == query {
            Some(0)
        } else if last.starts_with(&query) || name.starts_with(&query) {
            Some(1)
        } else {
            name.contains(&query).then_some(2)
        }
    };
    let (mut rows, mut best) = (vec![], None);
    // From the end, because the owner stands before its items.
    let mut needed = 0;
    for (n, i) in items.iter().enumerate().rev() {
        let rank = rank(i);
        if let Some(r) = rank {
            best = best.min(Some((r, n))).or(Some((r, n)));
        }
        if rank.is_some() || i.depth < needed {
            rows.push(n);
            needed = i.depth;
        }
    }
    rows.reverse();
    let row = best.and_then(|(_, n)| rows.iter().position(|r| *r == n)).unwrap_or(0);
    (rows, row)
}

/// The window with the structure of the active file.
pub struct Structure {
    pub query: String,
    /// `None` until clangd answers.
    pub items: Option<Vec<Item>>,
    shown: Vec<usize>,
    shown_for: Option<String>,
    selected: usize,
    focus: bool,
}

impl App {
    pub fn structure_dialog(&mut self) {
        if self.doc().is_some_and(|d| crate::symbols::is_code(&d.path)) {
            self.dialog = Some(dialogs::Dialog::Structure(Box::new(Structure {
                query: String::new(),
                items: None,
                shown: vec![],
                shown_for: None,
                selected: 0,
                focus: true,
            })));
        }
    }
}

/// Shows the window; returns it if it is to stay open.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Structure>) -> Option<Box<Structure>> {
    ui.set_width(620.0);
    let d = app.doc()?;
    let (path, cursor) = (d.path.clone(), crate::lsp::position(&d.text, d.cursor));
    dialogs::title(ui, tr!("structure.title"));
    let key = |ui: &Ui, k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    // Before the text field, because it reacts to the arrow keys too.
    let (down, up, enter) = (key(ui, Key::ArrowDown), key(ui, Key::ArrowUp), key(ui, Key::Enter));
    let field = TextEdit::singleline(&mut w.query)
        .hint_text(tr!("structure.hint"))
        .desired_width(f32::INFINITY)
        // Without this an arrow key would move the focus to the list.
        .event_filter(EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() });
    let r = text_field(ui, field);
    if std::mem::take(&mut w.focus) {
        r.request_focus();
    }
    ui.add_space(6.0);
    let Some(items) = &w.items else {
        if app.ask_structure() {
            ui.spinner();
        } else {
            ui.weak(tr!("structure.no_analysis"));
        }
        return Some(w);
    };
    let mut moved = down || up;
    let query = w.query.trim();
    if w.shown_for.as_deref() != Some(query) {
        (w.shown, w.selected) = matching(items, query);
        if query.is_empty() {
            w.selected = current(items, position(&cursor));
        }
        w.shown_for = Some(query.to_owned());
        moved = true;
    }
    let count = w.shown.len();
    if count == 0 {
        ui.weak(if items.is_empty() { tr!("structure.empty") } else { tr!("structure.no_match") });
        return Some(w);
    }
    let step = usize::from(down) + if up { count - 1 } else { 0 };
    w.selected = (w.selected + step) % count;
    let mut chosen = enter.then_some(w.selected);
    ScrollArea::vertical().max_height(420.0).min_scrolled_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
        crate::ui::compact_rows(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (row, i) in w.shown.iter().map(|n| &items[*n]).enumerate() {
            let (icon, color) = i.symbol.icon();
            let color = app.settings.colors.get(color, app.settings.dark);
            let detail = RichText::new(&i.detail).weak().small().atom_shrink(true);
            let r = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(i.depth as f32 * INDENT);
                    let b = Button::selectable(row == w.selected, (icon.mark_atom(color), i.name.as_str(), detail)).gap(2.0 * GAP);
                    let size = vec2(ui.available_width(), 0.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| ui.add(b.min_size(size))).inner
                })
                .inner;
            if moved && row == w.selected {
                r.scroll_to_me(None);
            }
            if r.clicked() {
                chosen = Some(row);
            }
        }
    });
    let Some((line, column)) = chosen.map(|row| items[w.shown[row]].at) else { return Some(w) };
    app.goto(&path, line, column);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn symbol(name: &str, kind: u64, from: Position, to: Position, children: Value) -> Value {
        let p = |p: Position| json!({"line": p.0, "character": p.1});
        let range = json!({"start": p(from), "end": p(to)});
        json!({"name": name, "kind": kind, "detail": "detail", "range": range, "selectionRange": range, "children": children})
    }

    fn sample() -> Vec<Item> {
        items(&json!([
            symbol("Led", 5, (5, 0), (9, 1), json!([symbol("set", 6, (6, 4), (6, 20), json!([])), symbol("level", 8, (7, 4), (7, 9), json!([]))])),
            symbol("(anonymous struct)", 5, (1, 8), (1, 20), json!([symbol("x", 8, (1, 10), (1, 12), json!([]))])),
            symbol("point_t", 5, (1, 0), (1, 30), json!([])),
            symbol("(anonymous enum)", 10, (3, 0), (3, 12), json!([symbol("ON", 10, (3, 7), (3, 9), json!([]))])),
            symbol("Led::set_all", 6, (12, 0), (14, 1), json!([])),
            symbol("a.h", 1, (0, 0), (0, 9), json!([])),
        ]))
    }

    #[test]
    fn answer_becomes_a_list_in_file_order() {
        let list = sample();
        let rows: Vec<_> = list.iter().map(|i| (i.depth, i.name.as_str(), i.symbol)).collect();
        use Symbol as S;
        assert_eq!(rows, [
            (0, "point_t", S::Type), (1, "x", S::Variable), (0, "enum {…}", S::Enum), (1, "ON", S::Constant),
            (0, "Led", S::Type), (1, "set", S::Function), (1, "level", S::Variable), (0, "Led::set_all", S::Function),
        ]);
        assert!(items(&Value::Null).is_empty());
    }

    #[test]
    fn matches_keep_their_owner() {
        let list = sample();
        let find = |q: &str| {
            let (rows, best) = matching(&list, q);
            (rows.iter().map(|n| list[*n].name.as_str()).collect::<Vec<_>>(), best)
        };
        assert_eq!(find("SET"), (vec!["Led", "set", "Led::set_all"], 1));
        assert_eq!(find("set_"), (vec!["Led::set_all"], 0));
        assert_eq!(find("on"), (vec!["enum {…}", "ON"], 1));
        assert_eq!(find("zzz"), (vec![], 0));
        assert_eq!(find("").0.len(), list.len());
    }

    #[test]
    fn cursor_selects_the_innermost_item() {
        let list = sample();
        let name = |at| list[current(&list, at)].name.as_str();
        assert_eq!(name((7, 5)), "level");
        assert_eq!(name((8, 0)), "Led");
        assert_eq!(name((10, 0)), "level");
        assert_eq!(name((0, 0)), "point_t");
        assert_eq!(current(&[], (0, 0)), 0);
    }
}
