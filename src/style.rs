//! Code style: settings of formatting and of the code that the program inserts itself.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeStyle {
    /// The brace `{` on a new line after a function header.
    pub brace_function: bool,
    /// … after the name of a class, a structure and an enumeration.
    pub brace_class: bool,
    /// … after `if`, `for`, `while` and `switch`.
    pub brace_control: bool,
    /// `else` and `catch` on a new line and not after the brace `}`.
    pub else_new_line: bool,
    pub indent: usize,
    pub tabs: bool,
    /// The longest line; 0 means no limit.
    pub column_limit: usize,
    /// `int* p` instead of `int *p`.
    pub pointer_left: bool,
    /// `if (x)` instead of `if(x)`.
    pub space_before_paren: bool,
    pub indent_case: bool,
    /// Short functions on a single line.
    pub short_functions: bool,
    pub sort_includes: bool,
    pub format_on_save: bool,
    /// Closing brackets and quotes while typing.
    pub auto_close: bool,
    pub constructor: bool,
    pub destructor: bool,
    /// Completing a class also after typing `class Name {` and pressing Enter.
    pub complete_class: bool,
    /// `#ifndef` instead of `#pragma once`.
    pub ifndef_guard: bool,
}

impl Default for CodeStyle {
    /// Files created by the program have this style.
    fn default() -> Self {
        Self {
            brace_function: true,
            brace_class: false,
            brace_control: false,
            else_new_line: false,
            indent: 4,
            tabs: false,
            column_limit: 120,
            pointer_left: false,
            space_before_paren: true,
            indent_case: false,
            short_functions: true,
            sort_includes: true,
            format_on_save: false,
            auto_close: true,
            constructor: true,
            destructor: true,
            complete_class: false,
            ifndef_guard: false,
        }
    }
}

/// What is opened by a brace at the end of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Block {
    Function,
    Class,
    Control,
}

/// Recognizes the line before the brace `{`. Lambdas, arrays and initializations stay unchanged.
fn block(before: &str) -> Option<Block> {
    let line = before.trim();
    let first = line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next()?;
    if matches!(first, "if" | "for" | "while" | "switch") && line.ends_with(')') {
        return Some(Block::Control);
    }
    if matches!(first, "class" | "struct" | "enum" | "union") && !line.contains(['(', '=', ';']) {
        return Some(Block::Class);
    }
    let open = line.find('(')?;
    let mut end = line;
    while let Some(e) = ["const", "noexcept", "override", "final"].iter().find_map(|w| end.strip_suffix(w)) {
        end = e.trim_end();
    }
    let named = line[..open].trim_end().ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    let whole = line.matches('(').count() == line.matches(')').count();
    let keyword = matches!(first, "return" | "else" | "do" | "case" | "catch" | "try" | "namespace");
    (named && whole && end.ends_with(')') && !keyword && !line.contains(['=', '[', ';', '}'])).then_some(Block::Function)
}

impl CodeStyle {
    /// Loaded values out of range must not break the editor.
    pub fn normalize(&mut self) {
        self.indent = self.indent.clamp(1, 8);
        if self.column_limit != 0 {
            self.column_limit = self.column_limit.clamp(40, 300);
        }
    }

    /// One indentation.
    pub fn unit(&self) -> String {
        if self.tabs { "\t".into() } else { " ".repeat(self.indent) }
    }

    /// Whether the brace after the text `before` is to go to a new line.
    pub fn brace_below(&self, before: &str) -> bool {
        match block(before) {
            Some(Block::Function) => self.brace_function,
            Some(Block::Class) => self.brace_class,
            Some(Block::Control) => self.brace_control,
            None => false,
        }
    }

    /// The content of `.clang-format`.
    pub fn clang_format(&self) -> String {
        let pointer = if self.pointer_left { "Left" } else { "Right" };
        format!(
            "BasedOnStyle: LLVM\nBreakBeforeBraces: Custom\nBraceWrapping:\n  AfterFunction: {f}\n  AfterClass: {c}\n  AfterStruct: {c}\n  \
             AfterEnum: {c}\n  AfterUnion: {c}\n  AfterControlStatement: {control}\n  BeforeElse: {e}\n  BeforeCatch: {e}\n\
             IndentWidth: {w}\nTabWidth: {w}\nContinuationIndentWidth: {w}\nAccessModifierOffset: -{w}\nUseTab: {tabs}\nColumnLimit: {limit}\n\
             DerivePointerAlignment: false\nPointerAlignment: {pointer}\nReferenceAlignment: {pointer}\nSpaceBeforeParens: {parens}\n\
             IndentCaseLabels: {case}\nAllowShortFunctionsOnASingleLine: {short}\nSortIncludes: {sort}\n",
            f = self.brace_function,
            c = self.brace_class,
            control = if self.brace_control { "Always" } else { "Never" },
            e = self.else_new_line,
            w = self.indent,
            tabs = if self.tabs { "ForContinuationAndIndentation" } else { "Never" },
            limit = self.column_limit,
            parens = if self.space_before_paren { "ControlStatements" } else { "Never" },
            case = self.indent_case,
            short = if self.short_functions { "All" } else { "None" },
            sort = if self.sort_includes { "CaseSensitive" } else { "Never" },
        )
    }

    fn brace(&self, below: bool) -> &'static str {
        if below { "\n{" } else { " {" }
    }

    /// The inside of a new class. `inline`: definitions right in the class, without a `.cpp` file.
    fn class_body(&self, name: &str, inline: bool) -> String {
        let end = if inline { " = default;" } else { ";" };
        let u = self.unit();
        let mut s = String::from("public:\n");
        for (on, mark) in [(self.constructor, ""), (self.destructor, "~")] {
            if on {
                s += &format!("{u}{mark}{name}(){end}\n");
            }
        }
        s + "\nprivate:\n"
    }

    /// A header with a class.
    pub fn class_header(&self, file: &str, name: &str, inline: bool) -> String {
        let class = format!("class {name}{}\n{}}};\n", self.brace(self.brace_class), self.class_body(name, inline));
        self.header(file, &class)
    }

    /// The `.cpp` file of a class.
    pub fn class_source(&self, file: &str, name: &str) -> String {
        let mut s = format!("#include \"{file}\"\n");
        for (on, mark) in [(self.constructor, ""), (self.destructor, "~")] {
            if on {
                s += &format!("\n{name}::{mark}{name}(){}\n}}\n", self.brace(self.brace_function));
            }
        }
        s
    }

    /// A header protected against double inclusion.
    pub fn header(&self, file: &str, body: &str) -> String {
        if !self.ifndef_guard {
            return format!("#pragma once\n\n{body}");
        }
        let mut guard: String = file.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
        if guard.starts_with(|c: char| c.is_ascii_digit()) {
            guard.insert(0, '_');
        }
        format!("#ifndef {guard}\n#define {guard}\n\n{body}\n#endif\n")
    }

    /// The content inserted after Enter in `class Name {|}`: the text before the cursor and after it.
    pub fn typed_class(&self, before: &str, indent: &str) -> Option<(String, String)> {
        if !self.complete_class || !(self.constructor || self.destructor) || block(before) != Some(Block::Class) {
            return None;
        }
        let mut words = before.split(':').next()?.split_whitespace();
        let name = words.next().filter(|w| *w == "class").and_then(|_| words.next())?;
        if !crate::highlight::valid_ident(name) {
            return None;
        }
        let body = self.class_body(name, true);
        let body: String = body.lines().map(|l| if l.is_empty() { "\n".into() } else { format!("\n{indent}{l}") }).collect();
        Some((format!("{body}\n{indent}{}", self.unit()), format!("\n{indent}")))
    }

    /// The example on the settings pages.
    pub fn preview(&self) -> String {
        let u = self.unit();
        let paren = if self.space_before_paren { " (" } else { "(" };
        let control = |indent: &str| if self.brace_control { format!("\n{indent}{{") } else { " {".into() };
        let ptr = if self.pointer_left { "Led* led" } else { "Led *led" };
        let els = if self.else_new_line { format!("}}\n{u}else") } else { "} else".into() };
        let case = if self.indent_case { u.as_str() } else { "" };
        let get = if self.short_functions {
            format!("{u}int get() const {{ return level; }}\n")
        } else {
            let brace = if self.brace_function { format!("\n{u}{{") } else { " {".into() };
            format!("{u}int get() const{brace}\n{u}{u}return level;\n{u}}}\n")
        };
        let methods: String = [(self.constructor, "Led();"), (self.destructor, "~Led();")]
            .iter()
            .filter(|m| m.0)
            .map(|m| format!("{u}{}\n", m.1))
            .collect();
        format!(
            "#include <stdio.h>\n\nclass Led{class}\npublic:\n{methods}{get}\nprivate:\n{u}int level = 0;\n}};\n\n\
             // {comment}\nvoid blink({ptr}, bool isEnabled){function}\n\
             {u}if{paren}isEnabled){c}\n{u}{u}printf(\"%d\\n\", led->get());\n{u}{els}{c}\n{u}{u}gpio_set_level(GPIO_NUM_2, 0);\n{u}}}\n\
             {u}switch{paren}led->get()){c}\n{u}{case}case 0:\n{u}{case}{u}break;\n{u}}}\n}}\n",
            class = self.brace(self.brace_class),
            function = self.brace(self.brace_function),
            comment = tr!("style.preview_comment"),
            c = control(&u),
        )
    }
}

/// The project's `.clang-format` file; it takes precedence over the program settings.
pub fn project_file(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().flat_map(|d| [d.join(".clang-format"), d.join("_clang-format")]).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_recognized() {
        for (t, b) in [
            ("void f(void)", Block::Function), ("    int Led::get() const", Block::Function), ("Led::Led()", Block::Function),
            ("class Led", Block::Class), ("struct A : public B", Block::Class), ("typedef_t f(int (*g)(int))", Block::Function),
            ("    if (a == 1)", Block::Control), ("for (;;)", Block::Control), ("while (x)", Block::Control),
        ] {
            assert_eq!(block(t), Some(b), "{t}");
        }
        for t in ["int a[] =", "auto f = [](int a)", "run([](int a)", "do", "namespace app", "else", "} else if (a)", "return A(1)", "", "x", "extern \"C\"", "struct A a ="] {
            assert_eq!(block(t), None, "{t}");
        }
    }

    #[test]
    fn generated_class_follows_settings() {
        let s = CodeStyle::default();
        assert_eq!(s.class_header("Led.h", "Led", false), "#pragma once\n\nclass Led {\npublic:\n    Led();\n    ~Led();\n\nprivate:\n};\n");
        assert_eq!(s.class_source("Led.h", "Led"), "#include \"Led.h\"\n\nLed::Led()\n{\n}\n\nLed::~Led()\n{\n}\n");
        let s = CodeStyle { destructor: false, brace_class: true, brace_function: false, tabs: true, ifndef_guard: true, ..s };
        assert_eq!(s.class_header("led-1.h", "Led", true), "#ifndef LED_1_H\n#define LED_1_H\n\nclass Led\n{\npublic:\n\tLed() = default;\n\nprivate:\n};\n\n#endif\n");
        assert_eq!(s.class_source("Led.h", "Led"), "#include \"Led.h\"\n\nLed::Led() {\n}\n");
    }
}
