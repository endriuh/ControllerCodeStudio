//! A simple, fast lexer for syntax coloring and searching for identifiers.

use egui::Color32;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    C,
    CMake,
    /// Kconfig, sdkconfig, partition CSV: `#` comments.
    Config,
    Python,
    Json,
    Yaml,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    Ident,
    Keyword,
    Type,
    Function,
    Constant,
    Number,
    Str,
    Comment,
    Preproc,
}

impl Lang {
    pub fn from_path(path: &Path) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        match ext.as_str() {
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "ino" | "inc" | "ipp" => Self::C,
            "cmake" => Self::CMake,
            "py" => Self::Python,
            "json" | "ccsproj" | "clangd" => Self::Json,
            "yml" | "yaml" | "lock" => Self::Yaml,
            "csv" | "projbuild" => Self::Config,
            _ if name == "cmakelists.txt" => Self::CMake,
            _ if name.starts_with("sdkconfig") || name.starts_with("kconfig") => Self::Config,
            _ => Self::Plain,
        }
    }

    pub fn line_comment(self) -> &'static str {
        match self {
            Self::C => "//",
            Self::CMake | Self::Config | Self::Python | Self::Yaml => "#",
            Self::Json | Self::Plain => "",
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::C => C_KEYWORDS,
            Self::Python => &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
                "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
                "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
                "with", "yield",
            ],
            Self::CMake => &[
                "if", "elseif", "else", "endif", "foreach", "endforeach", "function", "endfunction",
                "macro", "endmacro", "while", "endwhile", "return", "include", "set", "project",
                "cmake_minimum_required", "idf_component_register", "avr_component_register",
            ],
            Self::Config => &[
                "config", "menu", "endmenu", "choice", "endchoice", "bool", "int", "string", "hex",
                "default", "depends", "on", "help", "if", "endif", "range", "select", "prompt",
                "menuconfig", "comment", "rsource", "orsource", "source", "mainmenu",
            ],
            _ => &[],
        }
    }
}

const C_KEYWORDS: &[&str] = &[
    "alignas", "alignof", "asm", "auto", "break", "case", "catch", "class", "co_await", "co_return",
    "co_yield", "concept", "const", "const_cast", "consteval", "constexpr", "constinit", "continue",
    "decltype", "default", "delete", "do", "dynamic_cast", "else", "enum", "explicit", "export",
    "extern", "final", "for", "friend", "goto", "if", "inline", "mutable", "namespace", "new",
    "noexcept", "operator", "override", "private", "protected", "public", "register",
    "reinterpret_cast", "requires", "restrict", "return", "sizeof", "static", "static_assert",
    "static_cast", "struct", "switch", "template", "this", "thread_local", "throw", "try", "typedef",
    "typeid", "typename", "typeof", "union", "using", "virtual", "volatile", "while", "_Static_assert",
    "_Atomic", "_Generic", "_Noreturn", "__attribute__", "__asm__",
];
const C_TYPES: &[&str] = &[
    "void", "bool", "_Bool", "char", "short", "int", "long", "float", "double", "signed", "unsigned",
    "wchar_t", "char8_t", "char16_t", "char32_t", "FILE", "TaskHandle_t", "QueueHandle_t",
    "TickType_t", "BaseType_t", "UBaseType_t",
];

/// A C/C++ keyword or built-in type; such a name must not be used when renaming.
pub fn is_reserved(word: &str) -> bool {
    C_KEYWORDS.contains(&word)
        || matches!(
            word,
            "void" | "bool" | "_Bool" | "char" | "short" | "int" | "long" | "float" | "double"
                | "signed" | "unsigned" | "wchar_t" | "char8_t" | "char16_t" | "char32_t" | "true"
                | "false" | "nullptr"
        )
}

pub fn valid_ident(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(is_ident)
        && !is_reserved(s)
}

pub fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Splits the text into adjacent fragments that cover all of it.
pub fn tokenize(text: &str, lang: Lang) -> Vec<(Range<usize>, Kind)> {
    let b = text.as_bytes();
    let mut out: Vec<(Range<usize>, Kind)> = vec![];
    let mut push = |start: usize, end: usize, kind: Kind| {
        if start == end {
            return;
        }
        match out.last_mut() {
            Some((r, k)) if *k == kind && kind != Kind::Ident && r.end == start => r.end = end,
            _ => out.push((start..end, kind)),
        }
    };
    if lang == Lang::Plain {
        push(0, b.len(), Kind::Text);
        return out;
    }
    let comment = lang.line_comment().as_bytes();
    let line_end = |mut i: usize| {
        while i < b.len() && b[i] != b'\n' {
            i += 1;
        }
        i
    };
    let mut i = 0;
    let mut line_start = true;
    while i < b.len() {
        let start = i;
        let c = b[i];
        if c == b'\n' {
            i += 1;
            push(start, i, Kind::Text);
            line_start = true;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            push(start, i, Kind::Text);
            continue;
        }
        let first = std::mem::replace(&mut line_start, false);
        if lang == Lang::C && first && c == b'#' {
            // `#directive`; for include also the file name in <>.
            i += 1;
            while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
            let word = i;
            while i < b.len() && is_ident(b[i]) {
                i += 1;
            }
            push(start, i, Kind::Preproc);
            if text[word..i].starts_with("include") {
                let ws = i;
                while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
                    i += 1;
                }
                push(ws, i, Kind::Text);
                if b.get(i) == Some(&b'<') {
                    let s = i;
                    while i < b.len() && b[i] != b'>' && b[i] != b'\n' {
                        i += 1;
                    }
                    if b.get(i) == Some(&b'>') {
                        i += 1;
                    }
                    push(s, i, Kind::Str);
                }
            }
        } else if !comment.is_empty() && b[i..].starts_with(comment) {
            i = line_end(i);
            // The `\` character at the end of a line extends a C++ comment to the next one.
            while lang == Lang::C && i < b.len() && b[i - 1] == b'\\' {
                i = line_end(i + 1);
            }
            push(start, i, Kind::Comment);
        } else if lang == Lang::C && b[i..].starts_with(b"/*") {
            i = text[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            push(start, i, Kind::Comment);
        } else if lang == Lang::Python && (b[i..].starts_with(b"\"\"\"") || b[i..].starts_with(b"'''")) {
            i = text[i + 3..].find(&text[i..i + 3]).map_or(b.len(), |e| i + 3 + e + 3);
            push(start, i, Kind::Str);
        } else if c == b'"' || (c == b'\'' && lang != Lang::CMake && lang != Lang::Config) {
            i += 1;
            while i < b.len() && b[i] != c && (b[i] != b'\n' || lang == Lang::CMake) {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + usize::from(b.get(i) == Some(&c))).min(b.len());
            while !text.is_char_boundary(i) {
                i += 1;
            }
            push(start, i, Kind::Str);
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            while i < b.len()
                && (is_ident(b[i])
                    || b[i] == b'.'
                    || (b[i] == b'\'' && b.get(i + 1).is_some_and(|c| is_ident(*c)))
                    || (matches!(b[i], b'+' | b'-')
                        && matches!(b[i - 1], b'e' | b'E')
                        && !b[start..i].starts_with(b"0x")))
            {
                i += 1;
            }
            push(start, i, Kind::Number);
        } else if is_ident(c) {
            while i < b.len() && is_ident(b[i]) {
                i += 1;
            }
            let word = &text[start..i];
            if lang == Lang::C
                && b.get(i) == Some(&b'"')
                && matches!(word, "R" | "LR" | "uR" | "UR" | "u8R")
                && let Some(p) = text[i + 1..].find('(').filter(|p| *p <= 16)
            {
                let close = format!("){}\"", &text[i + 1..i + 1 + p]);
                let body = i + 1 + p + 1;
                i = text[body..].find(&close).map_or(b.len(), |e| body + e + close.len());
                push(start, i, Kind::Str);
                continue;
            }
            push(start, i, classify(word, lang, b, i));
        } else {
            i += 1;
            while !text.is_char_boundary(i) {
                i += 1;
            }
            push(start, i, Kind::Text);
        }
    }
    out
}

fn classify(word: &str, lang: Lang, b: &[u8], end: usize) -> Kind {
    if lang.keywords().contains(&word) {
        return Kind::Keyword;
    }
    let constant = match lang {
        Lang::C => matches!(word, "true" | "false" | "NULL" | "nullptr"),
        Lang::Python => matches!(word, "True" | "False" | "None" | "self"),
        Lang::Json | Lang::Yaml => matches!(word, "true" | "false" | "null"),
        Lang::Config => matches!(word, "y" | "n") || word.starts_with("CONFIG_"),
        _ => false,
    };
    if constant {
        return Kind::Constant;
    }
    if !matches!(lang, Lang::C | Lang::Python | Lang::CMake) {
        return Kind::Ident;
    }
    if lang == Lang::C && (C_TYPES.contains(&word) || (word.ends_with("_t") && word.len() > 2)) {
        return Kind::Type;
    }
    if word.len() > 1
        && word.bytes().any(|c| c.is_ascii_uppercase())
        && !word.bytes().any(|c| c.is_ascii_lowercase())
    {
        return Kind::Constant;
    }
    let mut j = end;
    while j < b.len() && b[j] == b' ' {
        j += 1;
    }
    if b.get(j) == Some(&b'(') { Kind::Function } else { Kind::Ident }
}

/// Occurrences of an identifier, skipping comments and strings.
pub fn occurrences(text: &str, lang: Lang, name: &str) -> Vec<Range<usize>> {
    if !text.contains(name) {
        return vec![];
    }
    tokenize(text, lang)
        .into_iter()
        .filter(|(_, k)| !matches!(k, Kind::Comment | Kind::Str | Kind::Number | Kind::Preproc))
        .flat_map(|(r, _)| {
            // Neighboring tokens of the same kind are sometimes joined, so we check word boundaries.
            text[r.clone()]
                .match_indices(name)
                .map(|(i, _)| r.start + i..r.start + i + name.len())
                .filter(|m| {
                    let b = text.as_bytes();
                    (m.start == 0 || !is_ident(b[m.start - 1]))
                        && !b.get(m.end).is_some_and(|c| is_ident(*c))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn default_color(kind: Kind, dark: bool) -> [u8; 3] {
    let (d, l) = match kind {
        Kind::Text | Kind::Ident => (0xD4D7DD, 0x24292F),
        Kind::Keyword => (0xC792EA, 0x8250DF),
        Kind::Type => (0x5CCFE6, 0x0B6E88),
        Kind::Function => (0x82AAFF, 0x0550AE),
        Kind::Constant => (0xF7A66A, 0xA04100),
        Kind::Number => (0xF78C6C, 0xA04100),
        Kind::Str => (0xA8D67E, 0x116329),
        Kind::Comment => (0x7C8798, 0x5F6B7A),
        Kind::Preproc => (0xE5C07B, 0x7D5600),
    };
    let v: u32 = if dark { d } else { l };
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// Syntax colors changed by the user, separately for each theme. The rest are the defaults.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Colors {
    /// Braces of every nesting level have a different color.
    pub braces: bool,
    dark: BTreeMap<String, [u8; 3]>,
    light: BTreeMap<String, [u8; 3]>,
}

impl Default for Colors {
    fn default() -> Self {
        Self { braces: true, dark: BTreeMap::new(), light: BTreeMap::new() }
    }
}

/// The number of brace colors. The next level has the first one again.
pub const BRACES: usize = 5;

/// A place in the code that has its own color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Kind(Kind),
    /// A brace at the given nesting level.
    Brace(usize),
    /// Code disabled by `#if`.
    Inactive,
}

impl From<Kind> for Paint {
    fn from(kind: Kind) -> Self {
        Self::Kind(kind)
    }
}

/// The first brace is white, and almost black on a white background.
fn default_brace(level: usize, dark: bool) -> [u8; 3] {
    const DARK: [u32; BRACES] = [0xFFFFFF, 0xFFD700, 0xE070D8, 0x3FA9FF, 0x4FD08A];
    const LIGHT: [u32; BRACES] = [0x24292F, 0xB07800, 0xB0209E, 0x0969DA, 0x1A7F37];
    let [_, r, g, b] = if dark { DARK } else { LIGHT }[level % BRACES].to_be_bytes();
    [r, g, b]
}

impl Colors {
    /// Colors in the settings list; braces have a separate row.
    pub const LIST: [Paint; 11] = [
        Paint::Kind(Kind::Text), Paint::Kind(Kind::Ident), Paint::Kind(Kind::Keyword), Paint::Kind(Kind::Type), Paint::Kind(Kind::Function),
        Paint::Kind(Kind::Constant), Paint::Kind(Kind::Number), Paint::Kind(Kind::Str), Paint::Kind(Kind::Comment), Paint::Kind(Kind::Preproc),
        Paint::Inactive,
    ];

    fn key(paint: Paint) -> &'static str {
        match paint {
            Paint::Kind(Kind::Text) => "text",
            Paint::Kind(Kind::Ident) => "variable",
            Paint::Kind(Kind::Keyword) => "keyword",
            Paint::Kind(Kind::Type) => "type",
            Paint::Kind(Kind::Function) => "function",
            Paint::Kind(Kind::Constant) => "constant",
            Paint::Kind(Kind::Number) => "number",
            Paint::Kind(Kind::Str) => "string",
            Paint::Kind(Kind::Comment) => "comment",
            Paint::Kind(Kind::Preproc) => "preprocessor",
            Paint::Brace(level) => ["brace1", "brace2", "brace3", "brace4", "brace5"][level % BRACES],
            Paint::Inactive => "inactive",
        }
    }

    /// The color chosen by the user.
    pub fn changed(&self, paint: impl Into<Paint>, dark: bool) -> Option<[u8; 3]> {
        if dark { &self.dark } else { &self.light }.get(Self::key(paint.into())).copied()
    }

    fn default_rgb(&self, paint: Paint, dark: bool) -> [u8; 3] {
        match paint {
            // Names and disabled code follow the color of plain text until they have their own.
            Paint::Kind(Kind::Ident) => self.rgb(Kind::Text, dark),
            Paint::Kind(kind) => default_color(kind, dark),
            Paint::Brace(level) => default_brace(level, dark),
            Paint::Inactive => {
                let [r, g, b, _] = dimmed(self.get(Kind::Text, dark), dark).to_array();
                [r, g, b]
            }
        }
    }

    pub fn rgb(&self, paint: impl Into<Paint>, dark: bool) -> [u8; 3] {
        let paint = paint.into();
        self.changed(paint, dark).unwrap_or_else(|| self.default_rgb(paint, dark))
    }

    pub fn get(&self, paint: impl Into<Paint>, dark: bool) -> Color32 {
        let [r, g, b] = self.rgb(paint, dark);
        Color32::from_rgb(r, g, b)
    }

    pub fn is_default(&self, paint: impl Into<Paint>, dark: bool) -> bool {
        self.changed(paint, dark).is_none()
    }

    /// Sets the color; `None` restores the default one.
    pub fn set(&mut self, paint: impl Into<Paint>, dark: bool, rgb: Option<[u8; 3]>) {
        let paint = paint.into();
        let rgb = rgb.filter(|c| *c != self.default_rgb(paint, dark));
        let map = if dark { &mut self.dark } else { &mut self.light };
        match rgb {
            Some(c) => map.insert(Self::key(paint).into(), c),
            None => map.remove(Self::key(paint)),
        };
    }
}

/// A dimmed color, closer to the editor background.
pub fn dimmed(color: Color32, dark: bool) -> Color32 {
    color.lerp_to_gamma(crate::editor::background(dark), 0.55)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_of(text: &str, lang: Lang, word: &str) -> Kind {
        let at = text.find(word).unwrap();
        tokenize(text, lang).into_iter().find(|(r, _)| r.contains(&at)).unwrap().1
    }

    #[test]
    fn covers_whole_text() {
        let samples = [
            "#include <a.h>\nint żółć = 'x'; /* ą */ // ł\\\n next\nR\"x(a\"b)x\" 0x1e+5 1'000 \"not\\",
            "\"\\ż", "'", "/*", "R\"(", "#", "# include", "\"\\",
        ];
        for s in samples {
            for lang in [Lang::C, Lang::CMake, Lang::Config, Lang::Python, Lang::Json, Lang::Yaml, Lang::Plain] {
                let mut pos = 0;
                for (r, _) in tokenize(s, lang) {
                    assert_eq!(r.start, pos, "{s:?} {lang:?}");
                    let _ = &s[r.clone()];
                    pos = r.end;
                }
                assert_eq!(pos, s.len());
            }
        }
    }

    #[test]
    fn c_kinds() {
        let s = "#include <stdio.h>\nstatic uint8_t led = GPIO_NUM; // led\nvoid app_main(void) { f(\"led\"); }";
        assert_eq!(kind_of(s, Lang::C, "<stdio"), Kind::Str);
        assert_eq!(kind_of(s, Lang::C, "static"), Kind::Keyword);
        assert_eq!(kind_of(s, Lang::C, "uint8_t"), Kind::Type);
        assert_eq!(kind_of(s, Lang::C, "GPIO"), Kind::Constant);
        assert_eq!(kind_of(s, Lang::C, "app_main"), Kind::Function);
        assert_eq!(occurrences(s, Lang::C, "led").len(), 1);
    }

    #[test]
    fn identifiers() {
        assert!(valid_ident("led_2"));
        for bad in ["", "2a", "int", "a b", "ł", "while"] {
            assert!(!valid_ident(bad), "{bad}");
        }
    }

    #[test]
    fn names_follow_the_text_color_until_changed() {
        let mut c = Colors::default();
        c.set(Kind::Text, true, Some([1, 2, 3]));
        assert_eq!(c.rgb(Kind::Ident, true), [1, 2, 3]);
        assert!(c.is_default(Kind::Ident, true) && c.is_default(Paint::Inactive, true));
        c.set(Kind::Ident, true, Some([4, 5, 6]));
        assert_eq!((c.rgb(Kind::Ident, true), c.rgb(Kind::Text, true)), ([4, 5, 6], [1, 2, 3]));
        // The sixth level has the color of the first one.
        c.set(Paint::Brace(0), false, Some([7, 8, 9]));
        assert_eq!(c.rgb(Paint::Brace(5), false), [7, 8, 9]);
        assert!(c.is_default(Paint::Brace(0), true) && c.is_default(Paint::Brace(1), false));
        c.set(Paint::Brace(5), false, None);
        assert!(c.is_default(Paint::Brace(0), false));
    }
}
