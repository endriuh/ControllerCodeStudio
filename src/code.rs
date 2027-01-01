//! Operations on code text independent of the widget: whole lines, bracket pairs, indentation and function calls.

use crate::highlight::{self, Kind, Lang};
use std::ops::Range;

/// A command concerning the whole lines with the cursor or selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    Duplicate,
    Delete,
    Join,
    Up,
    Down,
}

/// A change in the text: the replaced fragment, the new content and the selection after the change.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The full lines of the selection, without the last newline. A line at whose beginning the selection ends does not belong to it.
pub fn lines_of(text: &str, sel: &Range<usize>) -> Range<usize> {
    let last = if !sel.is_empty() && text[..sel.end].ends_with('\n') { sel.end - 1 } else { sel.end };
    line_start(text, sel.start)..line_end(text, last)
}

/// Performs the command for the selection `sel`; `None` when there is nothing to do, e.g. for the first line moved up.
pub fn edit_lines(text: &str, sel: Range<usize>, op: LineOp) -> Option<Edit> {
    let lines = lines_of(text, &sel);
    let block = &text[lines.clone()];
    match op {
        LineOp::Duplicate => {
            let by = block.len() + 1;
            Some(Edit { range: lines.end..lines.end, text: format!("\n{block}"), selection: sel.start + by..(sel.end + by).min(lines.end + by) })
        }
        LineOp::Delete => {
            if text.is_empty() {
                return None;
            }
            // The last line disappears together with the end of the previous one.
            let range = if lines.end < text.len() { lines.start..lines.end + 1 } else { lines.start.saturating_sub(1)..lines.end };
            let column = text[lines.start..sel.start].chars().count();
            let row = if lines.end < text.len() { lines.end + 1 } else { line_start(text, range.start) };
            let next = &text[row..line_end(text, row)];
            let at = row + next.char_indices().nth(column).map_or(next.len(), |(i, _)| i);
            let at = if row > lines.start { at - range.len() } else { at.min(range.start) };
            Some(Edit { range, text: String::new(), selection: at..at })
        }
        LineOp::Join => {
            let end = if block.contains('\n') { lines.end } else if lines.end < text.len() { line_end(text, lines.end + 1) } else { return None };
            let mut parts = text[lines.start..end].split('\n');
            let mut out = parts.next()?.trim_end().to_owned();
            let mut at = out.len();
            for p in parts.map(str::trim) {
                at = out.len();
                let tight = p.is_empty() || out.trim().is_empty() || out.ends_with(['(', '[']) || p.starts_with([')', ']', ',', ';']);
                if !tight {
                    out.push(' ');
                }
                out.push_str(p);
            }
            let at = lines.start + at;
            Some(Edit { range: lines.start..end, text: out, selection: at..at })
        }
        LineOp::Up => {
            // The empty end of the file is not a line to move.
            if lines.start == 0 || lines.is_empty() && lines.end == text.len() {
                return None;
            }
            let start = line_start(text, lines.start - 1);
            let other = &text[start..lines.start - 1];
            let by = other.len() + 1;
            Some(Edit { range: start..lines.end, text: format!("{block}\n{other}"), selection: sel.start - by..sel.end - by })
        }
        LineOp::Down => {
            let next = lines.end + 1;
            if next >= text.len() {
                return None;
            }
            let end = line_end(text, next);
            let other = &text[next..end];
            let by = other.len() + 1;
            Some(Edit { range: lines.start..end, text: format!("{other}\n{block}"), selection: sel.start + by..(sel.end + by).min(text.len()) })
        }
    }
}

/// Moves ranges from the text `old` to `new`, which differs from it in one fragment.
pub fn shift(old: &str, new: &str, ranges: &mut Vec<Range<usize>>) {
    let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
    let start = old.floor_char_boundary(same(&mut old.bytes().zip(new.bytes())));
    let tail = same(&mut old[start..].bytes().rev().zip(new[start..].bytes().rev()));
    let end = old.ceil_char_boundary(old.len() - tail);
    let new_end = new.len() - (old.len() - end);
    // Text added at the edge of a range belongs to it.
    for r in ranges.iter_mut() {
        if r.start > start {
            r.start = if r.start >= end { r.start - end + new_end } else { new_end };
        }
        if r.end >= end {
            r.end = r.end - end + new_end;
        } else if r.end > start {
            r.end = start;
        }
    }
    ranges.retain(|r| r.start < r.end);
}

/// Splits text fragments at the boundaries of sorted ranges; `true` means a part lying in one of them.
pub fn split_by(text: &str, parts: Vec<(Range<usize>, Kind)>, ranges: &[Range<usize>]) -> Vec<(Range<usize>, Kind, bool)> {
    let mut out = Vec::with_capacity(parts.len());
    let mut ranges = ranges.iter().map(|r| text.floor_char_boundary(r.start)..text.floor_char_boundary(r.end)).peekable();
    for (part, kind) in parts {
        let mut at = part.start;
        while at < part.end {
            while ranges.next_if(|r| r.end <= at).is_some() {}
            let (end, inside) = match ranges.peek() {
                Some(r) if r.start <= at => (r.end, true),
                Some(r) => (r.start, false),
                None => (part.end, false),
            };
            let end = end.min(part.end);
            out.push((at..end, kind, inside));
            at = end;
        }
    }
    out
}

fn open_of(close: u8) -> Option<u8> {
    Some(match close {
        b')' => b'(',
        b']' => b'[',
        b'}' => b'{',
        _ => return None,
    })
}

/// Characters of code outside comments and strings.
fn code_bytes(text: &str, tokens: &[(Range<usize>, Kind)]) -> impl Iterator<Item = (usize, u8)> {
    tokens
        .iter()
        .filter(|(_, k)| !matches!(k, Kind::Str | Kind::Comment))
        .flat_map(|(r, _)| r.clone().map(|i| (i, text.as_bytes()[i])))
}

/// Pairs of brackets in the whole text, sorted by place; every pair is stored from both sides.
pub fn bracket_pairs(text: &str, lang: Lang) -> Vec<(usize, usize)> {
    pairs_in(text, &highlight::tokenize(text, lang))
}

/// Like [`bracket_pairs`], for text already split into fragments.
pub fn pairs_in(text: &str, tokens: &[(Range<usize>, Kind)]) -> Vec<(usize, usize)> {
    let (mut open, mut pairs): (Vec<(usize, u8)>, _) = (vec![], vec![]);
    for (i, c) in code_bytes(text, tokens) {
        if matches!(c, b'(' | b'[' | b'{') {
            open.push((i, c));
        } else if let Some(want) = open_of(c)
            // An unclosed bracket inside does not spoil the other pairs.
            && let Some(n) = open.iter().rposition(|(_, o)| *o == want)
        {
            pairs.extend([(open[n].0, i), (i, open[n].0)]);
            open.truncate(n);
        }
    }
    pairs.sort_unstable();
    pairs
}

/// The bracket pair at the cursor. The bracket whose outer side the cursor is at takes precedence.
pub fn pair_at(text: &str, pairs: &[(usize, usize)], at: usize) -> Option<(usize, usize)> {
    let find = |i: usize| pairs.binary_search_by_key(&i, |p| p.0).ok().map(|n| pairs[n]);
    let before = at.checked_sub(1).and_then(|i| Some((find(i)?, open_of(*text.as_bytes().get(i)?).is_some())));
    let after = find(at);
    match before {
        Some((p, true)) => Some(p),
        Some((p, false)) => after.filter(|a| a.1 > a.0).or(Some(p)),
        None => after,
    }
}

/// Where in the file a statement is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Outside functions, also in `namespace` and `extern "C"`.
    File,
    Function,
}

/// Recognizes the place `at`; `None` in a comment, a string, brackets, a type and a list of values.
pub fn scope(text: &str, lang: Lang, at: usize) -> Option<Scope> {
    // The kind of a letter added at this place tells whether it is in a comment or a string.
    let text = format!("{}x", text.get(..at)?);
    let mut open: Vec<Option<Scope>> = vec![];
    // The current statement without comments and strings.
    let mut statement = String::new();
    let mut last = None;
    for (i, c) in code_bytes(&text, &highlight::tokenize(&text, lang)) {
        last = Some(i);
        match c {
            b'{' => {
                let s = statement.trim_end();
                let word = &s[s.bytes().rposition(|b| !highlight::is_ident(b)).map_or(0, |n| n + 1)..];
                let block = matches!(word, "const" | "noexcept" | "override" | "final" | "else" | "do" | "try");
                open.push(if s.ends_with([')', ']']) || block {
                    Some(Scope::Function)
                } else if s.trim().is_empty() || s.ends_with(':') || word == "extern" || s.split_whitespace().any(|w| w == "namespace") {
                    open.last().copied().unwrap_or(Some(Scope::File))
                } else {
                    None
                });
            }
            b'(' | b'[' => open.push(None),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
        if matches!(c, b'{' | b'}' | b';') {
            statement.clear();
        } else {
            // Only ASCII characters matter to us.
            statement.push(if c.is_ascii() { c as char } else { '?' });
        }
    }
    if last != Some(text.len() - 1) {
        return None;
    }
    open.last().copied().unwrap_or(Some(Scope::File))
}

/// Tab width in the editor, in characters.
const TAB: usize = 4;

/// Line indentation in characters and the spacing of the guide lines; `None` for an empty line.
fn indent(line: &str, step: usize) -> Option<(usize, usize)> {
    let ws = &line[..line.len() - line.trim_start().len()];
    let tabs = ws.matches('\t').count();
    (ws.len() < line.len()).then(|| (ws.len() - tabs + tabs * TAB, if tabs > 0 { TAB } else { step }))
}

/// Columns of the vertical indentation lines for the text lines from byte `start` to `end`. An empty line belongs to the deeper
/// neighboring block.
pub fn indent_guides(text: &str, start: usize, end: usize, step: usize) -> Vec<Vec<usize>> {
    let start = line_start(text, start);
    let deepest = |a: Option<(usize, usize)>, b: Option<(usize, usize)>| a.max(b);
    let mut above = text[..start].lines().rev().find_map(|l| indent(l, step));
    let mut out = vec![];
    let mut at = start;
    while at <= end {
        let stop = line_end(text, at);
        let own = indent(&text[at..stop], step);
        let shown = own.or_else(|| deepest(above, text[stop..].lines().find_map(|l| indent(l, step))));
        out.push(shown.map_or(vec![], |(width, step)| (0..width).step_by(step.max(1)).collect()));
        above = own.or(above);
        if stop >= text.len() {
            break;
        }
        at = stop + 1;
    }
    out
}

/// The function call whose parentheses contain the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// The place of the opening parenthesis.
    pub open: usize,
    /// The parameter index from 0.
    pub arg: usize,
}

/// The nearest call around the place `at`.
pub fn call_at(text: &str, lang: Lang, at: usize) -> Option<Call> {
    let text = text.get(..at)?;
    // The bracket, its place, the number of commas and whether it stands after a function name.
    let mut open: Vec<(u8, Call, bool)> = vec![];
    for (i, c) in code_bytes(text, &highlight::tokenize(text, lang)) {
        match c {
            b'(' | b'[' | b'{' => {
                let before = text[..i].trim_end();
                let name = &before[before.bytes().rposition(|b| !highlight::is_ident(b)).map_or(0, |n| n + 1)..];
                let call = c == b'(' && !name.is_empty() && !highlight::is_reserved(name);
                open.push((c, Call { open: i, arg: 0 }, call));
            }
            b',' => {
                if let Some(o) = open.last_mut() {
                    o.1.arg += 1;
                }
            }
            // A semicolon ends the statement, also with a missing parenthesis.
            b';' => open.truncate(open.iter().rposition(|o| o.0 == b'{').map_or(0, |n| n + 1)),
            _ => {
                if let Some(n) = open_of(c).and_then(|want| open.iter().rposition(|o| o.0 == want)) {
                    open.truncate(n);
                }
            }
        }
    }
    // A cursor in a string or a comment also belongs to the call, but not in a code block.
    open.into_iter().rev().take_while(|o| o.0 != b'{').find(|o| o.2).map(|o| o.1)
}

/// One form of a function: its notation and the places of the parameters in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    pub params: Vec<Range<usize>>,
}

/// The popup with the parameters of the called function.
#[derive(Clone, Debug, PartialEq)]
pub struct Parameters {
    pub call: Call,
    /// Empty until clangd answers.
    pub signatures: Vec<Signature>,
    /// The form matching the number of parameters and the index of the highlighted parameter.
    pub active: usize,
    pub param: usize,
}

/// Reads the `textDocument/signatureHelp` answer: the function forms, the matching form and the parameter index.
pub fn signatures(v: &serde_json::Value) -> (Vec<Signature>, usize, usize) {
    let number = |v: &serde_json::Value| v.as_u64().map(|n| n as usize);
    let list: Vec<_> = v["signatures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let label = s["label"].as_str()?.to_owned();
            let mut from = 0;
            let params = s["parameters"].as_array().into_iter().flatten().filter_map(|p| {
                let l = &p["label"];
                // Older versions give the parameter text instead of its place.
                let r = match l.as_str() {
                    Some(t) => label[from..].find(t).map(|i| from + i..from + i + t.len())?,
                    None => number(&l[0])?..number(&l[1])?,
                };
                label.get(r.clone())?;
                from = r.end;
                Some(r)
            });
            let params = params.collect();
            Some(Signature { params, label })
        })
        .collect();
    let active = number(&v["activeSignature"]).unwrap_or(0).min(list.len().saturating_sub(1));
    let param = number(&v["signatures"][active]["activeParameter"]).or(number(&v["activeParameter"])).unwrap_or(0);
    (list, active, param)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` means the cursor, and `[` and `]` the selection.
    fn apply(marked: &str, op: LineOp) -> Option<String> {
        let (text, sel) = match marked.find('|') {
            Some(i) => (marked.replacen('|', "", 1), i..i),
            None => {
                let (a, b) = (marked.find('[').unwrap(), marked.find(']').unwrap() - 1);
                (marked.replacen(['['], "", 1).replacen([']'], "", 1), a..b)
            }
        };
        let e = edit_lines(&text, sel, op)?;
        let mut t = text;
        t.replace_range(e.range, &e.text);
        if e.selection.is_empty() {
            t.insert(e.selection.start, '|');
        } else {
            t.insert(e.selection.end, ']');
            t.insert(e.selection.start, '[');
        }
        Some(t)
    }

    #[test]
    fn scope_of_a_statement() {
        let at = |t: &str| scope(t, Lang::C, t.len());
        for t in ["", "int a;\n", "void f(void) {}\n", "namespace app {\n", "extern \"C\" {\n", "using namespace std;\n"] {
            assert_eq!(at(t), Some(Scope::File), "{t}");
        }
        for t in [
            "void f(void)\n{\n", "void f(void) // note\n{\n if (a) {\n", "extern \"C\" void f() {", "class A {\n int get() const {",
            "void f() { do {", "void f() { if (a) {} else {", "void f() { int a[] = {1};\n", "void f() {\n#if A\n", "void f() { {",
            "void f() { switch (a) { case 1: {",
        ] {
            assert_eq!(at(t), Some(Scope::Function), "{t}");
        }
        for t in ["// a", "/* a\n", "f(\"a", "void f(", "int a[] = {\n", "enum a {\n", "class A : B {\n", "void f() { g(\n"] {
            assert_eq!(at(t), None, "{t}");
        }
    }

    #[test]
    fn whole_lines_are_edited() {
        let go = |t: &str, op, want: &str| assert_eq!(apply(t, op).as_deref(), Some(want), "{t:?} {op:?}");
        go("a\nżb|c\nd", LineOp::Duplicate, "a\nżbc\nżb|c\nd");
        go("a\n[b\nc]", LineOp::Duplicate, "a\nb\nc\n[b\nc]");
        go("[a\n]b\n", LineOp::Duplicate, "a\n[a]\nb\n");
        go("ab\ncd|e\nżółw\n", LineOp::Delete, "ab\nżó|łw\n");
        go("ab\ncde|", LineOp::Delete, "ab|");
        go("abc|\n", LineOp::Delete, "|");
        go("a[b\ncd\n]ef", LineOp::Delete, "e|f");
        go("a|", LineOp::Delete, "|");
        go("a\nb|\nc", LineOp::Up, "b|\na\nc");
        go("a\n[b\nc\n]d", LineOp::Up, "[b\nc\n]a\nd");
        go("a|\nbcd\n", LineOp::Down, "bcd\na|\n");
        go("[a\n]b", LineOp::Down, "b\n[a]");
        go("f(|\n    a,\n    b);", LineOp::Join, "f(|a,\n    b);");
        go("[f(\n    a,\n    b\n)];", LineOp::Join, "f(a, b|);");
        go("a  |\n\nb", LineOp::Join, "a|\nb");
        for (t, op) in [("a|\nb", LineOp::Up), ("a\nb|", LineOp::Down), ("a\nb|\n", LineOp::Down), ("a\n|", LineOp::Up), ("a|", LineOp::Join), ("|", LineOp::Delete)] {
            assert_eq!(apply(t, op), None, "{t:?} {op:?}");
        }
    }

    #[test]
    fn ranges_follow_edits() {
        let old = "a\n#if 0\nżx;\n#endif\n";
        let (from, to) = (old.find('ż').unwrap(), old.find("\n#endif").unwrap());
        let go = |new: &str| {
            let mut r = std::iter::once(from..to).collect();
            shift(old, new, &mut r);
            r.first().map(|r| new[r.clone()].to_owned())
        };
        let is = |new: &str, want: &str| assert_eq!(go(new).as_deref(), Some(want), "{new:?}");
        is(old, "żx;");
        is("ab\nc\n#if 0\nżx;\n#endif\n", "żx;");
        is("a\n#if 0\nżx;\n#endif\nb", "żx;");
        is("a\n#if 0\nżx; y;\n#endif\n", "żx; y;");
        is("a\n#if 0\n  żx;\n#endif\n", "  żx;");
        // `ż` and `ź` share the first byte.
        is("a\n#if 0\nźx;\n#endif\n", "źx;");
        assert_eq!(go("a\n#if 0\n#endif\n"), None);
        assert_eq!(go(""), None);
    }

    #[test]
    fn parts_are_split_at_range_edges() {
        let split = |ranges: &[Range<usize>]| split_by("abcdef", vec![(0..4, Kind::Ident), (4..6, Kind::Text)], ranges);
        use Kind::{Ident as I, Text as T};
        assert_eq!(split(&[]), [(0..4, I, false), (4..6, T, false)]);
        assert_eq!(split(&[1..2, 3..5]), [(0..1, I, false), (1..2, I, true), (2..3, I, false), (3..4, I, true), (4..5, T, true), (5..6, T, false)]);
        // A range from before the text was shortened.
        assert_eq!(split(&[0..0, 5..90]), [(0..4, I, false), (4..5, T, false), (5..6, T, true)]);
    }

    #[test]
    fn brackets_match_outside_strings_and_comments() {
        let t = "f(a[0], \")\", ')'); // (\n{ ( }";
        let p = bracket_pairs(t, Lang::C);
        let at = |i| pair_at(t, &p, i);
        assert_eq!(at(1), Some((1, 16)));
        assert_eq!(at(2), Some((1, 16)));
        assert_eq!(at(17), Some((16, 1)));
        assert_eq!(at(4), Some((3, 5)));
        assert_eq!(at(9), None);
        let brace = t.find('{').unwrap();
        // An unclosed parenthesis has no pair, but the braces around it do.
        assert_eq!(at(brace), Some((brace, t.len() - 1)));
        assert_eq!(at(brace + 3), None);
        // Between `)` and `(` the one closed before the cursor wins.
        let t = "(a)(b)";
        assert_eq!(pair_at(t, &bracket_pairs(t, Lang::C), 3), Some((2, 0)));
    }

    #[test]
    fn guides_follow_indentation() {
        let t = "void f()\n{\n    if (a) {\n        b();\n\n    }\n\tc();\n}\n\nint x;";
        let g = indent_guides(t, 0, t.len(), 4);
        let none: Vec<usize> = vec![];
        assert_eq!(g, [none.clone(), none.clone(), vec![0], vec![0, 4], vec![0, 4], vec![0], vec![0], none.clone(), none.clone(), none]);
        // The same result from the middle of the text.
        let from = t.find("\n\n    }").unwrap() + 1;
        assert_eq!(indent_guides(t, from, from, 4), [vec![0, 4]]);
    }

    #[test]
    fn enclosing_call() {
        let call = |t: &str| {
            let at = t.find('|').unwrap();
            call_at(&t.replacen('|', "", 1), Lang::C, at).map(|c| (c.open, c.arg))
        };
        assert_eq!(call("f(|)"), Some((1, 0)));
        assert_eq!(call("f(a, b[1, 2], |"), Some((1, 2)));
        assert_eq!(call("f(a, g(b, c), \"x,(|"), Some((1, 2)));
        assert_eq!(call("f(a, g(b, |c), d)"), Some((6, 1)));
        assert_eq!(call("f(a, (b + |c))"), Some((1, 1)));
        assert_eq!(call("f(1, sizeof(|x))"), Some((1, 1)));
        for t in ["if (a|)", "f(a)|", "|f(a)", "f([]{ a|; })", "f(a; b|", "x = (a, |b);"] {
            assert_eq!(call(t), None, "{t}");
        }
    }

    #[test]
    fn signature_answer_is_read() {
        let v = serde_json::json!({"activeSignature": 0, "activeParameter": 1, "signatures": [
            {"label": "f(int a, int ab) -> void", "parameters": [{"label": [2, 7]}, {"label": [9, 15]}]},
            {"label": "f(int, int)", "parameters": [{"label": "int"}, {"label": "int"}]},
        ]});
        let (s, active, param) = signatures(&v);
        assert_eq!((active, param), (0, 1));
        assert_eq!(&s[0].label[s[0].params[1].clone()], "int ab");
        assert_eq!(s[1].params, [2..5, 7..10]);
        assert!(signatures(&serde_json::Value::Null).0.is_empty());
    }
}
