//! Quick fixes of errors (Alt+Enter): missing headers, fixes from clangd and names that break the rules.

use crate::editor::IncludeFix;
use crate::lsp;
use serde_json::Value;
use std::ops::Range;
use std::path::Path;

/// What the fix does.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Changes in the text, from the beginning of the file.
    Edits(Vec<(Range<usize>, String)>),
    /// The header to include.
    Include(String),
    /// Renaming from the given place in the whole project.
    Rename(usize, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuickFix {
    /// The reported fragment.
    pub range: Range<usize>,
    pub title: String,
    /// What it concerns, e.g. the error message.
    pub detail: String,
    pub change: Change,
}

impl QuickFix {
    /// Whether the fix concerns the line `line`. clangd reports a missing semicolon only at the next word, so the places of the changes
    /// count too.
    fn touches(&self, line: &Range<usize>) -> bool {
        let on = |r: &Range<usize>| r.start <= line.end && r.end >= line.start;
        on(&(self.range.start..self.range.start)) || matches!(&self.change, Change::Edits(e) if e.iter().any(|e| on(&e.0)))
    }

    fn adds_include(&self) -> bool {
        matches!(&self.change, Change::Edits(e) if e.iter().any(|e| e.1.trim_start().starts_with("#include")))
    }
}

/// Fixes attached by clangd to the report `diagnostic` (`codeActionsInline`) in the file `path` with the content `text`.
pub fn from_diagnostic(path: &Path, text: &str, diagnostic: &Value) -> Vec<QuickFix> {
    let at = |r: &Value| lsp::offset(text, &r["start"])..lsp::offset(text, &r["end"]);
    let message = diagnostic["message"].as_str().unwrap_or("").lines().next().unwrap_or("");
    let detail = message.split(" (fix available)").next().and_then(|m| m.split(" (fixes available)").next()).unwrap_or(message);
    let actions = diagnostic["codeActions"].as_array().into_iter().flatten();
    actions
        .filter_map(|a| {
            // Changes in other files are not visible in the editor, so we do not suggest such fixes.
            let [(file, list)] = &lsp::workspace_edits(&a["edit"])[..] else { return None };
            if file != path {
                return None;
            }
            let mut edits: Vec<_> =
                list.iter().filter_map(|e| Some((at(&e["range"]), e["newText"].as_str()?.to_owned()))).collect();
            edits.sort_by_key(|e| (e.0.start, e.0.end));
            let overlap = edits.windows(2).any(|w| w[1].0.start < w[0].0.end);
            (!edits.is_empty() && edits.len() == list.len() && !overlap).then(|| QuickFix {
                range: at(&diagnostic["range"]),
                title: title(a["title"].as_str().unwrap_or("")),
                detail: detail.to_owned(),
                change: Change::Edits(edits),
            })
        })
        .collect()
}

/// Typical clangd descriptions in the program's language. The others are in English, like the error messages.
fn title(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let quoted = |start: &str| line.strip_prefix(start)?.strip_suffix('\'');
    if let Some((old, new)) = quoted("change '").and_then(|r| r.split_once("' to '")) {
        return tr!("fixes.change", old, new);
    }
    if let Some(what) = quoted("insert '") {
        return tr!("fixes.insert", what);
    }
    if let Some(what) = quoted("remove '") {
        return tr!("fixes.remove", what);
    }
    line
}

/// Fixes for the line `line`: first those whose report covers `cursor`.
pub fn at_line(quick: &[QuickFix], includes: &[IncludeFix], line: &Range<usize>, cursor: usize) -> Vec<QuickFix> {
    let mut out: Vec<QuickFix> = vec![];
    for f in includes.iter().filter(|f| (line.start..=line.end).contains(&f.at)) {
        for h in &f.headers {
            let new = QuickFix {
                range: f.at..f.at + f.name.len(),
                title: format!("#include {h}"),
                detail: f.name.clone(),
                change: Change::Include(h.clone()),
            };
            if !out.iter().any(|o| o.change == new.change) {
                out.push(new);
            }
        }
    }
    // The program chooses the header: clangd also suggests internal ESP-IDF files.
    let ours = |q: &QuickFix| q.adds_include() && includes.iter().any(|f| q.range.start == f.at);
    for q in quick.iter().filter(|q| q.touches(line) && !ours(q)) {
        if !out.iter().any(|o| o.change == q.change) {
            out.push(q.clone());
        }
    }
    out.sort_by_key(|q| !(q.range.start..=q.range.end).contains(&cursor));
    out
}

/// Applies the changes to the text and returns the new cursor place; `None` when they do not match the text.
pub fn apply(text: &mut String, edits: &[(Range<usize>, String)], cursor: usize) -> Option<usize> {
    if edits.iter().any(|(r, _)| text.get(r.clone()).is_none()) {
        return None;
    }
    let mut at = cursor;
    for (r, new) in edits.iter().rev() {
        text.replace_range(r.clone(), new);
        // From the end of the file, so the earlier changes have not moved `cursor` yet.
        if r.end <= cursor {
            at = at + new.len() - r.len();
        } else if r.start < cursor {
            at = at - cursor + r.start + new.len();
        }
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn diagnostic(line: u32, col: u32, actions: Value) -> Value {
        let p = json!({"line": line, "character": col});
        json!({"range": {"start": p, "end": {"line": line, "character": col + 1}}, "message": "Expected ';' (fix available)", "codeActions": actions})
    }

    fn action(file: &str, title: &str, edits: &[(u32, u32, u32, &str)]) -> Value {
        let edits: Vec<_> = edits
            .iter()
            .map(|(l, a, b, new)| json!({"newText": new, "range": {"start": {"line": l, "character": a}, "end": {"line": l, "character": b}}}))
            .collect();
        json!({"title": title, "kind": "quickfix", "edit": {"changes": {file: edits}}})
    }

    #[test]
    fn clangd_fixes_are_read() {
        let (path, text) = (Path::new("/p/a.c"), "int ż = 1\nb = 2;\n");
        let read = |a| from_diagnostic(path, text, &diagnostic(1, 0, json!([a])));
        let f = read(action("file:///p/a.c", "insert ';'", &[(0, 10, 10, ";")]));
        assert_eq!(f[0].change, Change::Edits(vec![(10..10, ";".into())]));
        assert_eq!(f[0].detail, "Expected ';'");
        // The error is in the second line and the fix in the first: it is visible in both, but not in the third.
        assert!(f[0].touches(&(0..10)) && f[0].touches(&(11..17)) && !f[0].touches(&(18..18)));
        assert!(read(action("file:///p/b.h", "x", &[(0, 0, 0, "x")])).is_empty());
        assert!(read(action("file:///p/a.c", "x", &[])).is_empty());
        assert!(read(action("file:///p/a.c", "x", &[(0, 0, 3, "x"), (0, 2, 4, "y")])).is_empty(), "overlapping changes");
        assert!(from_diagnostic(path, text, &json!({"message": "x"})).is_empty());
    }

    #[test]
    fn edits_move_the_cursor() {
        let run = |cursor: usize| {
            let mut t = "if (a = 2) x".to_owned();
            let at = apply(&mut t, &[(4..4, "(".into()), (6..7, "==".into()), (9..9, ")".into())], cursor).unwrap();
            assert_eq!(t, "if ((a == 2)) x");
            t[at..].to_owned()
        };
        assert_eq!(run(0), "if ((a == 2)) x");
        assert_eq!(run(5), " == 2)) x");
        assert_eq!(run(8), "2)) x");
        assert_eq!(run(11), "x");
        // A cursor in the middle of the changed word goes after it.
        let mut t = "x conter;".to_owned();
        assert_eq!(apply(&mut t, &[(2..8, "counter".into())], 4), Some(9));
        assert_eq!(t, "x counter;");
        assert_eq!(apply(&mut t, &[(2..99, String::new())], 0), None);
    }

    #[test]
    fn own_headers_replace_those_from_clangd() {
        let edit = |range: Range<usize>, new: &str| QuickFix {
            range: range.clone(), title: new.into(), detail: String::new(), change: Change::Edits(vec![(range, new.into())]),
        };
        let mut header = edit(5..8, "");
        header.change = Change::Edits(vec![(0..0, "#include \"x_private.h\"\n".into())]);
        let quick = [header, edit(10..12, "b"), edit(10..12, "b")];
        let own = [IncludeFix { name: "abc".into(), at: 5, headers: vec!["\"x.h\"".into(), "\"y.h\"".into()] }];
        let titles = |i: &[IncludeFix], cursor| at_line(&quick, i, &(4..20), cursor).into_iter().map(|q| q.title).collect::<Vec<_>>();
        assert_eq!(titles(&own, 6), ["#include \"x.h\"", "#include \"y.h\"", "b"]);
        assert_eq!(titles(&own, 11), ["b", "#include \"x.h\"", "#include \"y.h\""]);
        assert_eq!(titles(&[], 11), ["b", ""]);
    }
}
