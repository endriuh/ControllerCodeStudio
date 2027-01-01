//! Blocks in braces: folding, nesting levels and class functions marked at the line numbers.

use crate::changes;
use crate::code;
use crate::highlight::{self, Kind as Token, Lang};
use std::ops::Range;

/// A block that can be folded. Both lines with the braces stay visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// The lines with the opening and the closing brace.
    pub first: usize,
    pub last: usize,
    /// The place after the opening brace.
    pub inside: usize,
}

impl Block {
    fn hides(&self, line: usize) -> bool {
        self.first < line && line < self.last
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Plain,
    /// A derived class can override it.
    Virtual,
    /// Overrides a base class function; the place of the word `override` or `final`.
    Override(usize),
}

/// A class function: a declaration in the class or a `Class::function` definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub line: usize,
    /// The beginning of the name.
    pub at: usize,
    pub role: Role,
}

/// The structure of the text and the blocks folded in it.
#[derive(Default)]
pub struct Blocks {
    /// The text the other fields refer to.
    text: String,
    lang: Option<Lang>,
    /// Pairs of all brackets, as in [`code::bracket_pairs`].
    pub pairs: Vec<(usize, usize)>,
    /// At most one block per line, in line order.
    pub list: Vec<Block>,
    pub members: Vec<Member>,
    /// Lines of the folded blocks.
    folded: Vec<usize>,
}

impl Blocks {
    /// Adapts to the text. Folded blocks stick to their lines.
    pub fn update(&mut self, text: &str, lang: Lang, cpp: bool) {
        if self.lang == Some(lang) && self.text == text {
            return;
        }
        if !self.folded.is_empty() {
            changes::move_lines(&self.text, text, &mut self.folded, |l| l);
        }
        self.text.clear();
        self.text.push_str(text);
        self.lang = Some(lang);
        let tokens = highlight::tokenize(text, lang);
        self.pairs = code::pairs_in(text, &tokens);
        let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        let line = |at: usize| starts.partition_point(|s| *s <= at) - 1;
        self.list = if lang == Lang::Plain { vec![] } else { blocks(text, &self.pairs, line) };
        self.members = if cpp && lang == Lang::C { members(text, &tokens, line) } else { vec![] };
        let list = &self.list;
        self.folded.retain(|l| list.iter().any(|b| b.first == *l));
    }

    pub fn is_folded(&self, block: &Block) -> bool {
        self.folded.contains(&block.first)
    }

    fn folds(&self) -> impl Iterator<Item = &Block> {
        self.list.iter().filter(|b| self.is_folded(b))
    }

    /// Hidden lines, sorted and without repetitions.
    pub fn hidden(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        if self.folded.is_empty() {
            return out;
        }
        for b in self.folds() {
            match out.last_mut() {
                Some(r) if b.first < r.end => r.end = r.end.max(b.last),
                _ => out.push(b.first + 1..b.last),
            }
        }
        out
    }

    fn line(&self, at: usize) -> usize {
        self.text.as_bytes()[..at.min(self.text.len())].iter().filter(|b| **b == b'\n').count()
    }

    /// The outermost folded block that hides the given place.
    pub fn hiding(&self, at: usize) -> Option<Block> {
        if self.folded.is_empty() {
            return None;
        }
        let line = self.line(at);
        self.folds().find(|b| b.hides(line)).copied()
    }

    pub fn toggle(&mut self, block: &Block) {
        let count = self.folded.len();
        self.folded.retain(|l| *l != block.first);
        if self.folded.len() == count {
            self.folded.push(block.first);
        }
    }

    /// Unfolds the blocks that hide the given place.
    pub fn reveal(&mut self, at: usize) {
        while let Some(b) = self.hiding(at) {
            self.toggle(&b);
        }
    }

    /// Unfolds the blocks whose visible lines or inside are in the range.
    pub fn open(&mut self, range: &Range<usize>) {
        if self.folded.is_empty() {
            return;
        }
        let (from, to) = (self.line(range.start), self.line(range.end));
        let hit: Vec<usize> = self.folds().filter(|b| b.first <= to && from <= b.last).map(|b| b.first).collect();
        self.folded.retain(|l| !hit.contains(l));
    }
}

fn blocks(text: &str, pairs: &[(usize, usize)], line: impl Fn(usize) -> usize) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    for &(a, b) in pairs.iter().filter(|(a, b)| a < b && text.as_bytes()[*a] == b'{') {
        let (first, last) = (line(a), line(b));
        // When several blocks start in a line, we fold the outer one.
        if last > first + 1 && out.last().is_none_or(|o| o.first != first) {
            out.push(Block { first, last, inside: a + 1 });
        }
    }
    out
}

/// Braces that have a pair and their nesting level, in text order.
pub fn levels(text: &str, pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut depth = 0;
    let braces = pairs.iter().filter(|(a, _)| matches!(text.as_bytes()[*a], b'{' | b'}'));
    braces
        .map(|&(a, b)| {
            if a < b {
                depth += 1;
                (a, depth - 1)
            } else {
                depth -= 1;
                (a, depth)
            }
        })
        .collect()
}

/// A word or a single character of code.
#[derive(Clone, Copy)]
struct Part<'a> {
    at: usize,
    text: &'a str,
    word: bool,
}

/// Code without comments, strings and directives.
fn parts<'a>(text: &'a str, tokens: &[(Range<usize>, Token)]) -> Vec<Part<'a>> {
    let mut out = vec![];
    // The end of the directive, including lines continued with `\`.
    let mut skip = 0;
    for (r, kind) in tokens {
        if r.start < skip {
            continue;
        }
        match kind {
            Token::Comment | Token::Str => {}
            Token::Preproc => {
                skip = r.end;
                while let Some(i) = text[skip..].find('\n') {
                    skip += i + 1;
                    if !text[..skip - 1].ends_with('\\') {
                        break;
                    }
                }
                if !text[..skip].ends_with('\n') {
                    skip = text.len();
                }
            }
            _ => {
                let b = text.as_bytes();
                let mut i = r.start;
                while i < r.end {
                    let from = i;
                    let word = highlight::is_ident(b[i]);
                    i += 1;
                    while i < r.end && (word && highlight::is_ident(b[i]) || !text.is_char_boundary(i)) {
                        i += 1;
                    }
                    if !b[from].is_ascii_whitespace() {
                        out.push(Part { at: from, text: &text[from..i], word });
                    }
                }
            }
        }
    }
    out
}

/// What a brace opens.
#[derive(Clone, Copy, PartialEq)]
enum Scope<'a> {
    /// The file, `namespace` and `extern "C"`.
    File,
    Class(&'a str),
    Body,
    /// A value inside a statement that continues after the brace.
    Value,
}

const ACCESS: [&str; 3] = ["public", "private", "protected"];
/// Words before the name that are not a type.
const SPECIFIERS: [&str; 6] = ["virtual", "inline", "constexpr", "consteval", "explicit", "static"];

fn members(text: &str, tokens: &[(Range<usize>, Token)], line: impl Fn(usize) -> usize) -> Vec<Member> {
    let mut out: Vec<Member> = vec![];
    let mut scopes = vec![Scope::File];
    let mut statement: Vec<Part> = vec![];
    for p in parts(text, tokens) {
        let scope = *scopes.last().unwrap_or(&Scope::File);
        let outside = matches!(scope, Scope::File | Scope::Class(_));
        match p.text {
            "{" => {
                let next = if outside { opened(&statement, scope) } else { scope };
                if next == Scope::Body && outside {
                    add(&mut out, &statement, scope, true, &line);
                }
                scopes.push(next);
                if next != Scope::Value {
                    statement.clear();
                }
            }
            "}" => {
                if scopes.len() > 1 {
                    scopes.pop();
                }
                if scope != Scope::Value {
                    statement.clear();
                } else if scopes.last() != Some(&Scope::Value) {
                    // A brace after `x{1}` already opens the body, not another value.
                    statement.push(p);
                }
            }
            _ if !outside => {}
            ";" => {
                add(&mut out, &statement, scope, false, &line);
                statement.clear();
            }
            ":" if matches!(&statement[..], [a] if ACCESS.contains(&a.text)) => statement.clear(),
            _ => statement.push(p),
        }
    }
    out
}

/// What is opened by a brace after a statement in a file or a class.
fn opened<'a>(s: &[Part<'a>], scope: Scope<'a>) -> Scope<'a> {
    let count = |c: &str| s.iter().filter(|p| p.text == c).count();
    let Some(last) = s.last() else { return if scope == Scope::File { Scope::File } else { Scope::Body } };
    if count("(") > count(")") {
        return Scope::Value;
    }
    let call = last.text == ")" || count(")") > 0 && matches!(last.text, "const" | "noexcept" | "override" | "final" | "try");
    let top = top_level(s);
    let key = top.iter().position(|p| matches!(p.text, "class" | "struct" | "union"));
    if top.iter().any(|p| p.text == "enum") {
        return Scope::Body;
    }
    if let Some(key) = key.filter(|_| !call) {
        // The name stands before the list of base classes, and there may be attributes before it.
        let head = top[key + 1..].iter().take_while(|p| p.text != ":" && p.text != "<");
        let name = head.filter(|p| p.word && p.text != "final").last();
        return Scope::Class(name.map_or("", |p| p.text));
    }
    if scope == Scope::File && top.iter().any(|p| matches!(p.text, "namespace" | "extern")) && !call {
        return Scope::File;
    }
    // `Led() : pin{1}` is not the function body yet.
    let list = s.iter().enumerate().any(|(i, p)| p.text == ":" && i > 0 && matches!(s[i - 1].text, ")" | "noexcept"));
    if list && last.word && !call { Scope::Value } else { Scope::Body }
}

/// The statement without the contents of `<…>` and `(…)`; only the opening brackets remain.
fn top_level<'a>(s: &[Part<'a>]) -> Vec<Part<'a>> {
    let (mut angle, mut round) = (0usize, 0usize);
    let mut out = vec![];
    let mut operator = false;
    for (i, p) in s.iter().enumerate() {
        // Characters in the name `operator<` are not brackets.
        operator = p.text == "operator" || operator && !p.word && (p.text != "(" || s[i - 1].text == "operator");
        let top = angle == 0 && round == 0;
        match p.text {
            _ if operator => {}
            "(" => round += 1,
            ")" => {
                round = round.saturating_sub(1);
                continue;
            }
            "<" if round == 0 && i > 0 && s[i - 1].word => angle += 1,
            ">" if round == 0 && angle > 0 => {
                angle -= 1;
                continue;
            }
            _ => {}
        }
        if top {
            out.push(*p);
        }
    }
    out
}

fn add(out: &mut Vec<Member>, s: &[Part], scope: Scope, body: bool, line: impl Fn(usize) -> usize) {
    let top = top_level(s);
    let Some(name) = function(&top, scope, body) else { return };
    let at = top[name].at;
    let end = top.iter().skip(name).find(|p| matches!(p.text, "override" | "final"));
    let role = match end {
        Some(p) => Role::Override(p.at),
        None if top[..name].iter().any(|p| p.text == "virtual") => Role::Virtual,
        None => Role::Plain,
    };
    let line = line(at);
    if out.last().is_none_or(|m| m.line != line) {
        out.push(Member { line, at, role });
    }
}

/// The index of the class function name in the statement.
fn function(top: &[Part], scope: Scope, body: bool) -> Option<usize> {
    if matches!(top.first()?.text, "using" | "typedef" | "friend" | "static_assert") {
        return None;
    }
    let operator = top.iter().position(|p| p.text == "operator");
    let name = match operator {
        Some(i) => i,
        None => {
            let open = top.iter().enumerate().position(|(i, p)| {
                // An attribute with parameters stands before the name.
                p.text == "(" && !(i > 0 && matches!(top[i - 1].text, "__attribute__" | "alignas" | "explicit" | "decltype"))
            })?;
            open.checked_sub(1)?
        }
    };
    let n = top[name];
    if !n.word || n.text.as_bytes()[0].is_ascii_digit() || operator.is_none() && highlight::is_reserved(n.text) || top[..name].iter().any(|p| p.text == "=") {
        return None;
    }
    let before = &top[..name];
    match scope {
        Scope::Class(class) => {
            let typed = before.iter().any(|p| p.word && !SPECIFIERS.contains(&p.text));
            // Only a constructor and a destructor can have no type; the rest are macros.
            (typed || n.text == class || operator.is_some()).then_some(name)
        }
        Scope::File => {
            let tail = if before.last().is_some_and(|p| p.text == "~") { &before[..name - 1] } else { before };
            let qualified = tail.len() > 2 && tail[tail.len() - 1].text == ":" && tail[tail.len() - 2].text == ":";
            (body && qualified).then_some(name)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Blocks {
        let mut b = Blocks::default();
        b.update(text, Lang::C, true);
        b
    }

    fn hidden(b: &Blocks) -> Vec<String> {
        b.hidden().iter().map(|r| format!("{r:?}")).collect()
    }

    #[test]
    fn blocks_hide_lines_between_braces() {
        let t = "void f() {\n    if (a) {\n        b();\n    }\n}\nint x[] = { 1,\n 2 };\n// {\n//\n// }\n";
        let mut b = of(t);
        let lines: Vec<_> = b.list.iter().map(|b| (b.first, b.last)).collect();
        // A block without lines inside has nothing to hide.
        assert_eq!(lines, [(0, 4), (1, 3)]);
        let (outer, inner) = (b.list[0], b.list[1]);
        b.toggle(&inner);
        assert_eq!(hidden(&b), ["2..3"]);
        b.toggle(&outer);
        assert_eq!(hidden(&b), ["1..4"]);
        // A folded block sticks to its code after lines are added above it.
        let new = format!("// a\n\n{t}");
        b.update(&new, Lang::C, true);
        assert_eq!(hidden(&b), ["3..6"]);
        // A place inside unfolds all blocks that cover it.
        b.reveal(new.find("b()").unwrap());
        assert!(b.hidden().is_empty());
        let outer = b.list[0];
        b.toggle(&outer);
        b.open(&(0..1));
        assert_eq!(hidden(&b), ["3..6"]);
        let close = new.find("\n}").unwrap() + 1;
        b.open(&(close..close));
        assert!(b.hidden().is_empty());
    }

    #[test]
    fn braces_have_levels() {
        let t = "{ ( { } ) { { } } } } {";
        let levels = levels(t, &code::bracket_pairs(t, Lang::C));
        assert_eq!(levels, [(0, 0), (4, 1), (6, 1), (10, 1), (12, 2), (14, 2), (16, 1), (18, 0)]);
    }

    fn found(text: &str) -> Vec<(String, char)> {
        of(text)
            .members
            .iter()
            .map(|m| {
                let name = text[m.at..].split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap();
                let role = match m.role {
                    Role::Plain => 'm',
                    Role::Virtual => 'v',
                    Role::Override(at) => {
                        assert!(text[at..].starts_with("override") || text[at..].starts_with("final"));
                        'o'
                    }
                };
                (name.to_owned(), role)
            })
            .collect()
    }

    #[test]
    fn class_functions_are_found() {
        let t = r#"
#define MAKE(x) struct x { void hidden(); \
    void hidden2(); };
class Fwd;
template <typename T>
class alignas(4) Led final : public Base<int(int)>, Other {
public:
    Led() = default;
    explicit Led(int pin) : pin{pin}, level(0) { init(); }
    virtual ~Led();
    Q_MACRO(a);
    virtual void set(int on = f(1)) = 0;
    void show(Point p = {1, 2}) const override;
    int get() const noexcept { if (x) { call(); } return 1; }
    std::map<int, std::function<void(int)>> list(int a);
    bool operator<(const Led &o) const;
    bool operator()(int a) final { return a; }
    static constexpr int SIZE = max(1, 2);
    std::function<void(int)> callback;
    void (*pointer)(int);
    friend void other(int);
    using F = int(int);
    enum class Mode { On, Off };
    struct Inner { int x; void deep(); } inner;
private:
    int pin{1};
    int level;
};
struct point make(int a) { return p(a); }
"#;
        let want = [
            ("Led", 'm'), ("Led", 'm'), ("Led", 'v'), ("set", 'v'), ("show", 'o'), ("get", 'm'), ("list", 'm'),
            ("operator", 'm'), ("operator", 'o'), ("deep", 'm'),
        ];
        assert_eq!(found(t), want.map(|(n, r)| (n.to_owned(), r)));
    }

    #[test]
    fn definitions_outside_the_class_are_found() {
        let t = "namespace a {\nLed::Led(int p) : pin(p), x{1} {\n}\nLed::~Led() {}\nvoid Led::set(int a)\n{\n    Led::other(a);\n}\n\
                 std::vector<int> Box<T>::get() const { return {}; }\nbool Led::operator==(const Led &o) const { return true; }\n}\n\
                 int plain(int a) { return 1; }\nstd::string text() { return x; }\nint v = Led::count(1);\nextern \"C\" void app_main(void) { Led::run(); }\n";
        assert_eq!(found(t), ["Led", "Led", "set", "get", "operator"].map(|n| (n.to_owned(), 'm')));
        // There are no classes in a C file.
        let mut b = Blocks::default();
        b.update("struct a { int f(int); };", Lang::C, false);
        assert!(b.members.is_empty());
    }

    /// Unfinished code does not crash the program.
    #[test]
    fn unfinished_code_is_accepted() {
        let t = "class A : B<int> { void f(int a = {1}) override { } operator<(; ~A() } ) > ::x( { żółw(";
        for i in (0..=t.len()).filter(|i| t.is_char_boundary(*i)) {
            of(&t[..i]);
            of(&t[i..]);
        }
    }
}
