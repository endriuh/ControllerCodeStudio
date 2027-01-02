//! Adding new files and folders to `idf_component_register` (`avr_component_register` in AVR projects) in `CMakeLists.txt` and removing deleted ones.

use crate::symbols::{cmake_base, normalized};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Keywords of `idf_component_register`.
const KEYS: [&str; 14] = [
    "SRCS", "SRC_DIRS", "EXCLUDE_SRCS", "INCLUDE_DIRS", "PRIV_INCLUDE_DIRS", "LDFRAGMENTS", "REQUIRES", "PRIV_REQUIRES",
    "REQUIRED_IDF_TARGETS", "EMBED_FILES", "EMBED_TXTFILES", "KCONFIG", "KCONFIG_PROJBUILD", "WHOLE_ARCHIVE",
];

/// The list a new path belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum List {
    Sources,
    Includes,
}

#[derive(Debug, PartialEq)]
pub enum Added {
    /// The new content and the name of the changed list.
    Changed(String, &'static str),
    /// The path is already in the list or is covered by a `file(GLOB …)` pattern.
    Already,
    /// The file does not describe a component or does it in a way that cannot be changed safely.
    Unclear,
}

struct Arg<'a> {
    /// Including the quotes.
    range: Range<usize>,
    text: &'a str,
    quoted: bool,
}

impl Arg<'_> {
    fn is(&self, word: &str) -> bool {
        !self.quoted && self.text == word
    }

    /// `X` from `${X}`.
    fn variable(&self) -> Option<&str> {
        self.text.strip_prefix("${")?.strip_suffix('}').filter(|v| !v.contains(['$', '{', '}']))
    }
}

struct Call<'a> {
    name: String,
    args: Vec<Arg<'a>>,
    /// The end, already after the parenthesis.
    end: usize,
    /// Whether the command is outside `if`, a loop and a function.
    top: bool,
}

/// Commands of a CMake file, or `None` when the file is unfinished.
fn parse(text: &str) -> Option<Vec<Call<'_>>> {
    let b = text.as_bytes();
    let comment = |i: usize| {
        let end = if text[i..].starts_with("#[[") { "]]" } else { "\n" };
        text[i..].find(end).map_or(b.len(), |n| i + n + end.len())
    };
    let (mut out, mut i, mut depth): (Vec<Call>, _, _) = (vec![], 0, 0usize);
    while i < b.len() {
        if b[i] == b'#' {
            i = comment(i);
            continue;
        }
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        let name = text.get(start..i)?.to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if name.is_empty() || b.get(i) != Some(&b'(') {
            return None;
        }
        i += 1;
        let (mut args, mut open) = (vec![], 1);
        while open > 0 {
            match *b.get(i)? {
                b'#' => i = comment(i),
                b'(' => (open, i) = (open + 1, i + 1),
                b')' => (open, i) = (open - 1, i + 1),
                c if c.is_ascii_whitespace() => i += 1,
                c => {
                    let (start, quoted) = (i, c == b'"');
                    i += usize::from(quoted);
                    while !(if quoted { *b.get(i)? == b'"' } else { b.get(i).is_none_or(|c| c.is_ascii_whitespace() || b"()\"#".contains(c)) }) {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                    let inner = start + usize::from(quoted)..i;
                    i += usize::from(quoted);
                    args.push(Arg { range: start..i, text: text.get(inner)?, quoted });
                }
            }
        }
        const BLOCKS: [&str; 6] = ["if", "foreach", "while", "function", "macro", "block"];
        if name.strip_prefix("end").is_some_and(|n| BLOCKS.contains(&n)) {
            depth = depth.saturating_sub(1);
        }
        let opens = BLOCKS.contains(&&*name);
        out.push(Call { name, args, end: i, top: depth == 0 });
        depth += usize::from(opens);
    }
    Some(out)
}

struct File<'a> {
    text: &'a str,
    calls: Vec<Call<'a>>,
    /// The index of the only `idf_component_register` with arguments.
    register: usize,
    dir: &'a Path,
    root: &'a Path,
}

impl<'a> File<'a> {
    fn new(text: &'a str, dir: &'a Path, root: &'a Path) -> Option<Self> {
        let calls = parse(text)?;
        let all: Vec<_> = (0..calls.len()).filter(|i| matches!(&*calls[*i].name, "idf_component_register" | "avr_component_register")).collect();
        let used: Vec<_> = all.iter().copied().filter(|i| !calls[*i].args.is_empty()).collect();
        // An empty call may appear in an `if` for another chip.
        let register = match (&all[..], &used[..]) {
            (_, [one]) | ([one], []) => *one,
            _ => return None,
        };
        Some(Self { text, calls, register, dir, root })
    }

    fn args(&self) -> &[Arg<'a>] {
        &self.calls[self.register].args
    }

    /// A keyword and its values.
    fn values(&self, key: &str) -> Option<(&Arg<'a>, &[Arg<'a>])> {
        let args = self.args();
        let at = args.iter().position(|a| a.is(key))?;
        let len = args[at + 1..].iter().take_while(|a| a.quoted || !KEYS.contains(&a.text)).count();
        Some((&args[at], &args[at + 1..at + 1 + len]))
    }

    /// Commands that assign a value to the variable, with those values.
    fn assigned(&self, var: &str) -> impl Iterator<Item = (&Call<'a>, &[Arg<'a>])> {
        self.calls.iter().filter_map(move |c| {
            let skip = match &*c.name {
                "set" if c.args.first()?.is(var) => 1,
                "list" if c.args.first()?.is("APPEND") && c.args.get(1)?.is(var) => 2,
                _ => return None,
            };
            Some((c, &c.args[skip..]))
        })
    }

    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let (path, base) = cmake_base(path, self.dir, self.root);
        (!path.contains('$')).then(|| normalized(&base.join(path)))
    }

    fn covers(&self, values: &[Arg], target: &Path, depth: usize) -> bool {
        values.iter().any(|v| match v.variable() {
            Some(var) if depth < 5 => {
                self.assigned(var).any(|(_, values)| self.covers(values, target, depth + 1))
                    || self.calls.iter().any(|c| self.pattern_covers(c, var, target))
            }
            _ => v.text.split(';').any(|p| self.resolve(p).as_deref() == Some(target)),
        })
    }

    /// `file(GLOB var pattern…)` and `file(GLOB_RECURSE …)`.
    fn pattern_covers(&self, c: &Call, var: &str, target: &Path) -> bool {
        let [mode, name, patterns @ ..] = &c.args[..] else { return false };
        if c.name != "file" || !(mode.is("GLOB") || mode.is("GLOB_RECURSE")) || !name.is(var) {
            return false;
        }
        let (Some(parent), Some(file)) = (target.parent(), target.file_name().and_then(|f| f.to_str())) else { return false };
        patterns.iter().any(|p| {
            let (folder, pattern) = p.text.rsplit_once('/').unwrap_or((".", p.text));
            // A slash at the end, because variables with a directory are recognized together with it.
            let folder = self.resolve(&format!("{folder}/"));
            folder.is_some_and(|d| parent == d || mode.is("GLOB_RECURSE") && parent.starts_with(d)) && matches(pattern, file)
        })
    }

    /// The only `set(var …)` that always works and comes before the component registration.
    fn single_set(&self, values: &[Arg]) -> Option<&Call<'a>> {
        let [one] = values else { return None };
        let var = one.variable()?;
        let mut all = self.calls[..self.register].iter().filter(|c| c.name == "set" && c.args.first().is_some_and(|a| a.is(var)));
        let first = all.next()?;
        let plain = first.top && !first.args.iter().any(|a| a.is("CACHE") || a.is("PARENT_SCOPE"));
        (plain && all.next().is_none()).then_some(first)
    }

    /// The text with `value` after the last of `values`, laid out like it, and in an empty list after `head` and `gap`.
    fn insert(&self, head: &Arg, values: &[Arg], gap: &str, value: &str) -> String {
        let (at, gap) = match values.last() {
            Some(last) => {
                let before = &self.text[..last.range.start];
                (last.range.end, &before[before.trim_end().len()..])
            }
            None => (head.range.end, gap),
        };
        let gap = if gap.is_empty() { " " } else { gap };
        format!("{}{gap}{value}{}", &self.text[..at], &self.text[at..])
    }

    fn add(&self, key: &'static str, target: &Path) -> Added {
        let Ok(relative) = target.strip_prefix(self.dir) else { return Added::Unclear };
        let value = quoted(relative);
        let Some((head, values)) = self.values(key) else {
            let end = self.calls[self.register].end - 1;
            let (at, gap) = self.args().last().map_or((end, ""), |a| (a.range.end, "\n                    "));
            return Added::Changed(format!("{}{gap}{key} {value}{}", &self.text[..at], &self.text[at..]), key);
        };
        if self.covers(values, target, 0) {
            return Added::Already;
        }
        if let Some(set) = self.single_set(values) {
            return Added::Changed(self.insert(&set.args[0], &set.args[1..], "\n    ", &value), key);
        }
        // In a file with a separate list of sources, subdirectories get their own one too.
        if key == "INCLUDE_DIRS"
            && let ([first, .., last] | [first @ last], Some((_, sources))) = (values, self.values("SRCS"))
            && let Some(set) = self.single_set(sources)
            && values.iter().all(|v| v.variable().is_none())
            && self.assigned(key).next().is_none()
        {
            let all: String = values.iter().map(|v| &self.text[v.range.clone()]).chain([&*value]).map(|v| format!("    {v}\n")).collect();
            return Added::Changed(
                format!(
                    "{}\n\nset({key}\n{all}){}${{{key}}}{}",
                    &self.text[..set.end], &self.text[set.end..first.range.start], &self.text[last.range.end..],
                ),
                key,
            );
        }
        Added::Changed(self.insert(head, values, " ", &value), key)
    }
}

/// Matching a name against a pattern with `*`.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((start, rest)) => name
            .strip_prefix(start)
            .is_some_and(|n| n.char_indices().map(|(i, _)| i).chain([n.len()]).any(|i| matches(rest, &n[i..]))),
    }
}

/// A quoted path, written for CMake.
pub fn quoted(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/").replace('"', "\\\"").replace('$', "\\$");
    format!("\"{}\"", if s.is_empty() { "." } else { &s })
}

/// The nearest `CMakeLists.txt` for the folder `dir`, at most in the project directory.
pub fn nearest(dir: &Path, root: &Path) -> Option<PathBuf> {
    dir.ancestors().take_while(|d| d.starts_with(root)).map(|d| d.join(crate::new_item::CMAKE)).find(|f| f.is_file())
}

/// Adds `path` to a list in the file `file` with the content `text`.
pub fn add(text: &str, file: &Path, root: &Path, list: List, path: &Path) -> Added {
    let plain = text.replace("\r\n", "\n");
    let Some(f) = file.parent().and_then(|dir| File::new(&plain, dir, root)) else { return Added::Unclear };
    let added = match list {
        // Without `SRCS` ESP-IDF takes all sources from the `SRC_DIRS` directories.
        List::Sources if f.values("SRCS").is_none() && f.values("SRC_DIRS").is_some() => match path.parent() {
            Some(dir) => f.add("SRC_DIRS", dir),
            None => Added::Unclear,
        },
        List::Sources => f.add("SRCS", path),
        List::Includes if f.values("PRIV_INCLUDE_DIRS").is_some_and(|(_, v)| f.covers(v, path, 0)) => Added::Already,
        List::Includes => f.add("INCLUDE_DIRS", path),
    };
    match added {
        Added::Changed(new, key) if plain != text => Added::Changed(new.replace('\n', "\r\n"), key),
        added => added,
    }
}

/// The content without the sources and directories that are in `path`; `None` when they were not in the lists.
pub fn remove(text: &str, file: &Path, root: &Path, path: &Path) -> Option<String> {
    let f = File::new(text, file.parent()?, root)?;
    let mut gone: Vec<Range<usize>> = vec![];
    for key in ["SRCS", "SRC_DIRS", "INCLUDE_DIRS", "PRIV_INCLUDE_DIRS"] {
        let Some((_, values)) = f.values(key) else { continue };
        let lists = values.iter().filter_map(Arg::variable).flat_map(|var| f.assigned(var).map(|(_, v)| v));
        for v in lists.chain([values]).flatten().filter(|v| f.resolve(v.text).is_some_and(|p| p.starts_with(path))) {
            let before = text[..v.range.start].trim_end();
            // A newline must remain after a comment, otherwise the comment swallows the rest of the command.
            let comment = before.rsplit('\n').next().is_some_and(|l| l.contains('#'));
            gone.push(if comment { v.range.clone() } else { before.len()..v.range.end });
        }
    }
    gone.sort_by_key(|r| r.start);
    gone.dedup();
    let mut out = text.to_owned();
    for r in gone.iter().rev() {
        out.replace_range(r.clone(), "");
    }
    (!gone.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(text: &str, list: List, path: &str) -> Added {
        add(text, Path::new("/p/main/CMakeLists.txt"), Path::new("/p"), list, &Path::new("/p/main").join(path))
    }

    fn changed(text: &str, list: List, path: &str) -> String {
        match put(text, list, path) {
            Added::Changed(t, _) => t,
            other => panic!("{other:?}\n{text}"),
        }
    }

    #[test]
    fn generated_file_grows_and_shrinks() {
        let start = crate::import::component_cmake(&["main.c".into()]);
        let a = changed(&start, List::Sources, "led.cpp");
        assert_eq!(a, start.replace("\"main.c\"\n", "\"main.c\"\n    \"led.cpp\"\n"));
        let b = changed(&a, List::Includes, "drv");
        assert!(b.contains("\"led.cpp\"\n)\n\nset(INCLUDE_DIRS\n    \".\"\n    \"drv\"\n)\n\n#"), "{b}");
        assert!(b.contains("INCLUDE_DIRS ${INCLUDE_DIRS}\n"), "{b}");
        let c = changed(&b, List::Includes, "drv/x y");
        assert!(c.contains("    \"drv\"\n    \"drv/x y\"\n)"), "{c}");
        let d = changed(&c, List::Sources, "drv/a.c");
        for (list, path) in [(List::Sources, "main.c"), (List::Sources, "drv/a.c"), (List::Includes, "drv"), (List::Includes, "")] {
            assert_eq!(put(&d, list, path), Added::Already, "{path}");
        }
        // Deleting a folder takes away everything that was inside.
        let rm = |t: &str, p: &str| remove(t, Path::new("/p/main/CMakeLists.txt"), Path::new("/p"), &Path::new("/p/main").join(p));
        let e = rm(&d, "drv").unwrap();
        assert!(!e.contains("drv") && e.contains("\"led.cpp\"\n)") && e.contains("    \".\"\n)"), "{e}");
        assert_eq!(rm(&e, "drv"), None);
        assert_eq!(rm("idf_component_register(SRCS # c\n  \"a.c\")", "a.c").unwrap(), "idf_component_register(SRCS # c\n  )");
        assert_eq!(rm("idf_component_register(SRCS \"a.c\" \"b.c\"\n  INCLUDE_DIRS \".\")", "a.c").unwrap(), "idf_component_register(SRCS \"b.c\"\n  INCLUDE_DIRS \".\")");
        // An empty list.
        let empty = changed(&crate::import::component_cmake(&[]), List::Sources, "a.c");
        assert!(empty.starts_with("set(SRCS\n    \"a.c\"\n)\n"), "{empty}");
    }

    #[test]
    fn other_layouts() {
        use List::{Includes as I, Sources as S};
        for (text, list, path, want) in [
            ("idf_component_register(SRCS \"m.c\"\n    INCLUDE_DIRS \".\")", S, "a.c", "idf_component_register(SRCS \"m.c\" \"a.c\"\n    INCLUDE_DIRS \".\")"),
            ("idf_component_register(SRCS \"m.c\"\n    INCLUDE_DIRS \".\")", I, "d", "idf_component_register(SRCS \"m.c\"\n    INCLUDE_DIRS \".\" \"d\")"),
            ("idf_component_register(SRCS m.c\n    b.c # c)\n)", S, "a.c", "idf_component_register(SRCS m.c\n    b.c\n    \"a.c\" # c)\n)"),
            ("idf_component_register(SRCS \"m.c\")", I, "d", "idf_component_register(SRCS \"m.c\"\n                    INCLUDE_DIRS \"d\")"),
            ("idf_component_register()", S, "a.c", "idf_component_register(SRCS \"a.c\")"),
            // A variable that depends on a condition: the file goes next to it.
            ("if(X)\nset(s \"m.c\")\nendif()\nidf_component_register(SRCS ${s})", S, "a.c", "if(X)\nset(s \"m.c\")\nendif()\nidf_component_register(SRCS ${s} \"a.c\")"),
            ("idf_component_register(SRC_DIRS \".\")", S, "d/a.c", "idf_component_register(SRC_DIRS \".\" \"d\")"),
            ("if(L)\nidf_component_register()\nreturn()\nendif()\nset(s \"m.c\")\nidf_component_register(SRCS ${s})", S, "a.c", "if(L)\nidf_component_register()\nreturn()\nendif()\nset(s \"m.c\" \"a.c\")\nidf_component_register(SRCS ${s})"),
            ("set(s\r\n  m.c\r\n)\r\nidf_component_register(SRCS ${s})\r\n", S, "a.c", "set(s\r\n  m.c\r\n  \"a.c\"\r\n)\r\nidf_component_register(SRCS ${s})\r\n"),
        ] {
            assert_eq!(changed(text, list, path), want);
        }
        for (text, list, path) in [
            ("file(GLOB s \"*.c\")\nidf_component_register(SRCS ${s})", S, "a.c"),
            ("file(GLOB_RECURSE s ${CMAKE_SOURCE_DIR}/main/*.*)\nidf_component_register(SRCS ${s})", S, "d/a.c"),
            ("set(s m.c)\nlist(APPEND s \"${CMAKE_CURRENT_LIST_DIR}/a.c\")\nidf_component_register(SRCS ${s})", S, "a.c"),
            ("idf_component_register(SRCS \"m.c;./a.c\")", S, "a.c"),
            ("idf_component_register(SRC_DIRS \".\" \"d\")", S, "d/a.c"),
            ("idf_component_register(INCLUDE_DIRS \".\" PRIV_INCLUDE_DIRS \"d/\")", I, "d"),
        ] {
            assert_eq!(put(text, list, path), Added::Already, "{text}");
        }
        for (text, path) in [("file(GLOB s \"*.c\")\nidf_component_register(SRCS ${s})", "d/a.c"), ("file(GLOB s \"*.c\")\nidf_component_register(SRCS ${s})", "a.cpp")] {
            assert!(changed(text, S, path).ends_with(&format!("SRCS ${{s}} \"{path}\")")));
        }
        for text in ["project(x)", "", "idf_component_register(SRCS \"a", "żółw(", "idf_component_register(SRCS a.c)\nidf_component_register(SRCS b.c)"] {
            assert_eq!(put(text, S, "x.c"), Added::Unclear, "{text}");
        }
    }
}
