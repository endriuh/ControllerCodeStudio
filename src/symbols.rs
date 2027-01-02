//! Text search: fallback search for definitions/declarations (when clangd is not running), search in the project and renaming in text.

use crate::highlight::{Kind, Lang, is_ident, occurrences, tokenize};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    /// Line and column (bytes) from 0.
    pub line: usize,
    pub col: usize,
    /// The line content to show in the list.
    pub preview: String,
}

impl Location {
    pub fn at(path: &Path, text: &str, byte: usize) -> Self {
        let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
        let line = text[start..].lines().next().unwrap_or("");
        Self {
            path: path.to_owned(),
            line: text[..start].matches('\n').count(),
            col: byte - start,
            preview: line.trim().chars().take(200).collect(),
        }
    }
}

/// Text files in a directory, without build results and hidden directories.
pub fn walk(dir: &Path, skip: &[&str], visit: &mut dyn FnMut(&Path)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let Ok(t) = e.file_type() else { continue };
        if name.starts_with('.') || skip.contains(&&*name) {
            continue;
        }
        if t.is_dir() {
            walk(&e.path(), skip, visit);
        } else if t.is_file() && e.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
            visit(&e.path());
        }
    }
}

/// Project directories that we neither change nor search.
pub const PROJECT_SKIP: &[&str] = &["build", "managed_components", "node_modules"];

pub fn is_code(path: &Path) -> bool {
    Lang::from_path(path) == Lang::C
}

/// Places of the definitions (`true`) and declarations (`false`) of a symbol, recognized by syntax.
pub fn sites(text: &str, name: &str) -> Vec<(usize, bool)> {
    if !text.contains(name) {
        return vec![];
    }
    let mut out = vec![];
    let mut directive_end = 0;
    let toks: Vec<_> = tokenize(text, Lang::C)
        .into_iter()
        .filter(|(r, k)| *k != Kind::Comment && !text[r.clone()].trim().is_empty())
        // Preprocessor lines do not belong to the C syntax; only the macro name matters in them.
        .filter(|(r, k)| {
            if *k == Kind::Preproc {
                directive_end = r.end;
                loop {
                    let len = text[directive_end..].find('\n');
                    directive_end = len.map_or(text.len(), |l| directive_end + l);
                    if len.is_none() || !text[..directive_end].trim_end_matches('\r').ends_with('\\') {
                        break;
                    }
                    directive_end += 1;
                }
                let line = &text[r.end..directive_end];
                let at = r.end + line.len() - line.trim_start().len();
                if text[r.clone()].ends_with("define")
                    && text[at..].starts_with(name)
                    && !text[at + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                {
                    out.push((at, true));
                }
            }
            r.start >= directive_end
        })
        // We separate joined punctuation characters, to make counting brackets easy.
        .flat_map(|(r, k)| {
            let parts: Vec<(std::ops::Range<usize>, Kind)> = if k == Kind::Text {
                text[r.clone()]
                    .char_indices()
                    .filter(|(_, c)| !c.is_whitespace())
                    .map(|(i, c)| (r.start + i..r.start + i + c.len_utf8(), k))
                    .collect()
            } else {
                vec![(r, k)]
            };
            parts
        })
        .collect();
    let s = |i: usize| toks.get(i).map_or("", |t| &text[t.0.clone()]);
    for i in 0..toks.len() {
        if s(i) != name || matches!(toks[i].1, Kind::Str | Kind::Number) {
            continue;
        }
        let at = toks[i].0.start;
        let prev = if i > 0 { s(i - 1) } else { "" };
        let next = s(i + 1);
        if matches!(prev, "struct" | "class" | "enum" | "union" | "namespace") {
            if next == "{" || next == ":" {
                out.push((at, true));
            } else if next == ";" {
                out.push((at, false));
            }
            continue;
        }
        if prev == "using" && next == "=" {
            out.push((at, true));
            continue;
        }
        // `typedef struct {…} name;` and `typedef type name;`
        let stmt = (0..i).rev().take(400).find(|&j| matches!(s(j), ";" | "{" | "}"));
        let stmt_start = stmt.map_or(0, |j| j + 1);
        if next == ";" && (prev == "}" || s(stmt_start) == "typedef") {
            out.push((at, true));
            continue;
        }
        let typed = i > 0
            && (prev == "*"
                || prev == "&"
                || (prev == ":" && i > 1 && s(i - 2) == ":")
                || matches!(toks[i - 1].1, Kind::Ident | Kind::Type | Kind::Constant)
                || matches!(prev, "const" | "volatile" | "auto" | "inline"));
        // `a * b;` or `x = &b;` are expressions, not declarations.
        let expression = (stmt_start..i).any(|j| {
            matches!(s(j), "=" | "return" | "(" | "." | "?" | "case" | "goto" | "throw" | "delete" | "new")
        });
        if !typed || expression {
            continue;
        }
        let external = (stmt_start..i).any(|j| s(j) == "extern") && prev != "{";
        if next == "(" {
            let mut depth = 0;
            let mut j = i + 1;
            while j < toks.len() {
                match s(j) {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            // Between `)` and `{` there may be qualifiers or attributes.
            let end = (j + 1..toks.len().min(j + 12)).find(|&k| matches!(s(k), "{" | ";" | "}" | "="));
            match end.map(s) {
                Some("{") => out.push((at, true)),
                Some(";") => out.push((at, false)),
                _ => {}
            }
        } else if matches!(next, "=" | ";" | "[") {
            out.push((at, !external));
        }
    }
    out.sort_unstable();
    out
}

/// Searches for definitions and declarations in turn: in the project, in the compiled ESP-IDF files (the right variant for the chip), and
/// finally in the whole ESP-IDF. Ends after a definition is found.
pub fn find_symbol(
    project: &Path,
    compiled: &[PathBuf],
    idf: Option<&Path>,
    name: &str,
) -> (Vec<Location>, Vec<Location>) {
    let (mut defs, mut decls) = (vec![], vec![]);
    let mut visit = |p: &Path| {
        if !is_code(p) || defs.len() + decls.len() > 300 {
            return !defs.is_empty();
        }
        if let Ok(text) = std::fs::read_to_string(p) {
            for (at, def) in sites(&text, name) {
                if def { &mut defs } else { &mut decls }.push(Location::at(p, &text, at));
            }
        }
        !defs.is_empty()
    };
    let mut found = false;
    walk(project, &["build"], &mut |p| found = visit(p));
    if !found {
        for p in compiled {
            found = visit(p);
        }
    }
    if let Some(idf) = idf.filter(|_| !found) {
        walk(&idf.join("components"), &["test_apps", "test", "docs"], &mut |p| {
            visit(p);
        });
    }
    (defs, decls)
}

const HEADER_SKIP: &[&str] = &["test_apps", "test", "build"];

fn is_header(path: &Path) -> bool {
    path.extension().is_some_and(|e| matches!(e.to_str(), Some("h" | "hpp" | "hh")))
}

/// Internal and low-level headers, suggested only after the public ones.
fn is_inner(name: &str) -> bool {
    ["private", "rom/", "hal/", "soc/", "mock", "linux/", "internal", "_ll.", "/impl"].iter().any(|p| name.contains(p))
}

/// Headers from subdirectories of `dirs`, e.g. `driver/gpio.h`, from the best. Skips those visible without the subdirectory.
pub fn nested_headers(dirs: &[PathBuf]) -> Vec<String> {
    let roots: std::collections::HashSet<_> = dirs.iter().map(PathBuf::as_path).collect();
    let mut found = vec![];
    for dir in dirs {
        walk(dir, HEADER_SKIP, &mut |p| {
            if is_header(p) && p.parent().is_some_and(|d| !roots.contains(d)) && let Ok(r) = p.strip_prefix(dir) {
                found.push(r.to_string_lossy().replace('\\', "/"));
            }
        });
    }
    found.sort_by_cached_key(|h| (is_inner(h), h.len(), h.clone()));
    found.dedup();
    found
}

/// Headers with the function declaration, macro or type, in a form ready for `#include`, from the best.
/// `dirs` are the project and ESP-IDF directories, and `system` those of the standard library. `names`: the name and whether it is called.
pub fn find_headers(dirs: &[PathBuf], system: &[PathBuf], names: &[(String, bool)]) -> Vec<Vec<String>> {
    let mut found: Vec<Vec<(usize, String)>> = vec![vec![]; names.len()];
    let mut seen = std::collections::HashSet::new();
    let mut check = |path: &Path, spelled: String| {
        if !is_header(path) || !seen.insert(path.to_owned()) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else { return };
        for ((name, call), out) in names.iter().zip(&mut found) {
            if sites(&text, name).iter().any(|(at, _)| provides(&text, *at, name.len(), *call)) {
                out.push((spelled.len() + if is_inner(&spelled) { 1000 } else { 0 }, spelled.clone()));
            }
        }
    };
    for dir in dirs {
        walk(dir, HEADER_SKIP, &mut |p| {
            if let Ok(r) = p.strip_prefix(dir) {
                check(p, format!("\"{}\"", r.to_string_lossy().replace('\\', "/")));
            }
        });
    }
    for dir in system {
        // Subdirectories are internal parts of the library.
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            check(&e.path(), format!("<{}>", e.file_name().to_string_lossy()));
        }
    }
    found
        .into_iter()
        .map(|mut v| {
            v.sort();
            let mut v: Vec<_> = v.into_iter().map(|(_, s)| s).collect();
            v.dedup();
            v.truncate(8);
            v
        })
        .collect()
}

/// Whether a place from [`sites`] makes the name available to other files; structure fields do not.
fn provides(text: &str, at: usize, len: usize, call: bool) -> bool {
    let line = text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at].trim_start();
    let define = line.strip_prefix('#').is_some_and(|l| l.trim_start().starts_with("define"));
    define
        || if call {
            text[at + len..].trim_start().starts_with('(')
        } else {
            line.starts_with("typedef") && !line.contains('{') || text[..at].trim_end().ends_with('}')
        }
}

/// The name unknown to the compiler, from a clangd message.
pub fn undeclared(message: &str) -> Option<&str> {
    let start = ["undeclared identifier '", "undeclared function '", "nknown type name '"]
        .iter()
        .find_map(|p| message.find(p).map(|i| i + p.len()))?;
    let name = &message[start..];
    let name = &name[..name.find('\'')?];
    name.bytes().all(is_ident).then_some(name)
}

/// The header from an `#include` line, including the quotes or brackets.
fn included(line: &str) -> Option<&str> {
    let path = line.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
    let end = match path.chars().next()? {
        '"' => '"',
        '<' => '>',
        _ => return None,
    };
    path[1..].find(end).map(|i| &path[..i + 2])
}

/// All headers from the `#include` lines, including the quotes or brackets.
pub fn includes(text: &str) -> Vec<String> {
    text.lines().filter_map(included).map(str::to_owned).collect()
}

/// Names available to the file `file` with the content `text`: all identifiers from the headers included directly and indirectly, searched
/// for in `dirs`.
pub fn included_names(file: &Path, text: &str, dirs: &[PathBuf]) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::from([file.to_owned()]);
    let mut known: std::collections::HashMap<String, Vec<PathBuf>> = Default::default();
    let mut queue = vec![(file.to_owned(), text.to_owned())];
    while let Some((path, text)) = queue.pop() {
        if path != file {
            for w in text.split(|c: char| !c.is_ascii() || !is_ident(c as u8)) {
                if !w.is_empty() && !names.contains(w) {
                    names.insert(w.to_owned());
                }
            }
        }
        for line in text.lines().filter(|l| l.trim_start().starts_with('#')) {
            // `#include_next` skips the current directory, so we take files from all of them.
            let next = line.contains("include_next");
            let plain = if next { line.replacen("include_next", "include", 1) } else { line.to_owned() };
            let Some(spec) = included(&plain) else { continue };
            let name = &spec[1..spec.len() - 1];
            let own = path.with_file_name(name);
            let found = if spec.starts_with('"') && !next && own.is_file() {
                vec![own]
            } else {
                let all = known
                    .entry(format!("{next}{name}"))
                    .or_insert_with(|| dirs.iter().map(|d| d.join(name)).filter(|p| p.is_file()).take(if next { 9 } else { 1 }).collect());
                all.clone()
            };
            for p in found {
                if seen.insert(p.clone()) && let Ok(t) = std::fs::read_to_string(&p) {
                    queue.push((p, t));
                }
            }
        }
    }
    names
}

/// The path without `.` and `..`.
pub(crate) fn normalized(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The notation of the path `path`, which leads to `target`, after renaming `from` to `new`.
/// `None` when the renamed name does not occur in it.
fn renamed_path(path: &str, target: &Path, from: &Path, new: &str) -> Option<String> {
    let mut parts: Vec<&str> = path.split('/').collect();
    // How many path segments stand after the renamed name.
    let below = target.strip_prefix(from).ok()?.components().count();
    let at = parts.len().checked_sub(below + 1)?;
    if Some(parts[at]) != from.file_name()?.to_str() || parts[at..].iter().any(|p| matches!(*p, "." | "..")) {
        return None;
    }
    parts[at] = new;
    Some(parts.join("/"))
}

/// Arguments of CMake commands (without quotes and comments) with the last keyword, e.g. `SRCS`.
fn cmake_arguments(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let b = text.as_bytes();
    let (mut out, mut key, mut i) = (vec![], "", 0);
    while i < b.len() {
        match b[i] {
            b'#' => {
                let end = if text[i..].starts_with("#[[") { "]]" } else { "\n" };
                i = text[i..].find(end).map_or(b.len(), |n| i + n + end.len());
            }
            b'(' | b')' => {
                key = "";
                i += 1;
            }
            c if c.is_ascii_whitespace() || c == b';' => i += 1,
            c => {
                let quoted = c == b'"';
                let start = i + usize::from(quoted);
                i = start;
                while i < b.len() && !(if quoted { b[i] == b'"' } else { b[i].is_ascii_whitespace() || b"()\"#;".contains(&b[i]) }) {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = text.floor_char_boundary(i.min(b.len()));
                let word = &text[start..i];
                if !quoted && word.len() > 2 && word.bytes().all(|c| c.is_ascii_uppercase() || c == b'_') {
                    key = word;
                } else {
                    // There may be a list in the quotes: `"a.c;b.c"`.
                    let mut at = start;
                    for part in word.split(';') {
                        out.push((at..at + part.len(), key));
                        at += part.len() + 1;
                    }
                }
                i += usize::from(quoted);
            }
        }
    }
    out
}

/// A path from a CMake file in the directory `dir` without the directory variable at the beginning, and the directory it is relative to.
pub(crate) fn cmake_base<'a>(path: &'a str, dir: &'a Path, root: &'a Path) -> (&'a str, &'a Path) {
    [
        ("${CMAKE_CURRENT_LIST_DIR}/", dir), ("${CMAKE_CURRENT_SOURCE_DIR}/", dir), ("${COMPONENT_DIR}/", dir),
        ("${CMAKE_SOURCE_DIR}/", root), ("${PROJECT_DIR}/", root),
    ]
    .into_iter()
    .find_map(|(var, d)| Some((path.strip_prefix(var)?, d)))
    .unwrap_or((path, dir))
}

/// The place of the name of the main file `from` in an argument of the project's main CMake file, when the directory is not given or comes
/// from a variable: `main.cpp`, `${SOURCES}/main.cpp`. Only when no other file of the project can be meant.
fn main_file_name(arg: &str, root: &Path, from: &Path) -> Option<std::ops::Range<usize>> {
    let tail = match arg.rsplit_once('}') {
        // Files in the build directory are generated.
        Some((var, _)) if var.contains("BINARY_DIR") || var.contains("BUILD_DIR") => return None,
        Some((_, tail)) => tail.strip_prefix('/')?,
        None => arg,
    };
    let name = from.file_name()?.to_str()?;
    if tail.rsplit('/').next() != Some(name) || !from.ends_with(tail) || !from.starts_with(root.join("main")) || !from.is_file() {
        return None;
    }
    let mut only = true;
    walk(root, PROJECT_SKIP, &mut |p| only &= p == from || !p.ends_with(tail));
    only.then(|| arg.len() - name.len()..arg.len())
}

/// Like [`renamed_includes`], but for paths in CMake files: of files (`SRCS`, `EMBED_FILES`, `set(…)`) and directories (`SRC_DIRS`,
/// `INCLUDE_DIRS`).
pub fn renamed_sources(root: &Path, from: &Path, new: &str) -> Vec<(PathBuf, String, usize)> {
    let mut out = vec![];
    walk(root, PROJECT_SKIP, &mut |file| {
        if Lang::from_path(file) != Lang::CMake {
            return;
        }
        let (Ok(mut text), Some(dir)) = (std::fs::read_to_string(file), file.parent()) else { return };
        let mut edits = vec![];
        let top = dir == root && file.file_name().is_some_and(|n| n == crate::new_item::CMAKE);
        for (range, key) in cmake_arguments(&text) {
            let (path, base) = cmake_base(text[range.clone()].trim_end_matches('/'), dir, root);
            let target = normalized(&base.join(path));
            if top
                && !target.exists()
                && let Some(name) = main_file_name(&text[range.clone()], root, from)
            {
                edits.push((range.start + name.start..range.start + name.end, new.to_owned()));
                continue;
            }
            if path.is_empty() || path.contains('$') {
                continue;
            }
            // A component name, e.g. in `REQUIRES`, looks like a directory, but is not one.
            let known = target.is_file() || key.ends_with("_DIRS") && target.is_dir();
            if let Some(p) = renamed_path(path, &target, from, new).filter(|_| known) {
                let start = range.start + (path.as_ptr() as usize - text[range].as_ptr() as usize);
                edits.push((start..start + path.len(), p));
            }
        }
        for (r, p) in edits.iter().rev() {
            text.replace_range(r.clone(), p);
        }
        if !edits.is_empty() {
            out.push((file.to_owned(), text, edits.len()));
        }
    });
    out
}

/// Project files with corrected `#include` lines after renaming the file or directory `from` to `new`: the path, the new content and the
/// number of changes. Called before renaming. `dirs` gives the header directories for a file.
pub fn renamed_includes(
    root: &Path,
    from: &Path,
    new: &str,
    mut dirs: impl FnMut(&Path) -> Vec<PathBuf>,
) -> Vec<(PathBuf, String, usize)> {
    let mut files = vec![];
    walk(root, PROJECT_SKIP, &mut |p| files.push(p.to_owned()));
    let mut out = vec![];
    for file in files.iter().filter(|f| is_code(f)) {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let mut search: Option<Vec<PathBuf>> = None;
        let mut changed = String::new();
        let mut count = 0;
        for line in text.split_inclusive('\n') {
            let edit = included(line).and_then(|spec| {
                let path = &spec[1..spec.len() - 1];
                let tail: PathBuf = path.split('/').filter(|p| !matches!(*p, "." | "..")).collect();
                let mut same = files.iter().filter(|f| f.ends_with(&tail));
                let candidates: Vec<_> = same.by_ref().collect();
                if tail.as_os_str().is_empty() || !candidates.iter().any(|f| f.starts_with(from)) {
                    return None;
                }
                // The same header may be in several directories; the one the compiler chooses counts.
                let own = normalized(&file.with_file_name(path));
                let target = if spec.starts_with('"') && own.is_file() {
                    own
                } else {
                    let found = search.get_or_insert_with(|| dirs(file)).iter().map(|d| normalized(&d.join(path))).find(|p| p.is_file());
                    found.or_else(|| (candidates.len() == 1).then(|| candidates[0].clone()))?
                };
                // By position: the same text may also occur earlier, in the word `include`.
                let at = line.find(spec)? + 1;
                Some(format!("{}{}{}", &line[..at], renamed_path(path, &target, from, new)?, &line[at + path.len()..]))
            });
            count += usize::from(edit.is_some());
            changed.push_str(edit.as_deref().unwrap_or(line));
        }
        if count > 0 {
            out.push((file.clone(), changed, count));
        }
    }
    out
}

/// Headers of the C standard library and POSIX, without `.h`.
const STANDARD: &[&str] = &[
    "alloca", "assert", "complex", "ctype", "dirent", "endian", "errno", "fcntl", "fenv", "float", "getopt", "iconv",
    "inttypes", "iso646", "langinfo", "libgen", "limits", "locale", "malloc", "math", "memory", "netdb", "poll",
    "pthread", "pwd", "sched", "search", "semaphore", "setjmp", "signal", "stdalign", "stdarg", "stdatomic", "stdbool",
    "stddef", "stdint", "stdio", "stdlib", "stdnoreturn", "string", "strings", "termios", "tgmath", "threads", "time",
    "uchar", "unistd", "utime", "wchar", "wctype",
];

/// The characters around a header or a directory (with `/` at the end) added in the file `file`: `<>` for the standard library, and quotes
/// for ESP-IDF and own files.
pub fn include_quotes(file: &Path, name: &str) -> (char, char) {
    let standard = if ["sys/", "arpa/", "net/", "netinet/", "experimental/"].iter().any(|d| name.starts_with(d)) {
        true
    } else if let Some(base) = name.strip_suffix(".h") {
        STANDARD.contains(&base)
    } else {
        // C++ headers, e.g. `vector`, have no extension.
        !name.contains(['.', '/'])
    };
    // An own file with the same name takes precedence.
    if standard && !file.with_file_name(name).exists() { ('<', '>') } else { ('"', '"') }
}

pub fn has_include(text: &str, header: &str) -> bool {
    let bare = |h: &str| h.trim_matches(['"', '<', '>']).to_owned();
    text.lines().filter_map(included).any(|h| bare(h) == bare(header))
}

/// The place and the text of a new `#include` line: after the last existing one, and without any at the beginning of the file, after the
/// license comment and the header guard.
pub fn include_edit(text: &str, header: &str) -> (usize, String) {
    let mut new = String::new();
    // FreeRTOS headers require this one to be before them.
    const RTOS: &str = "\"freertos/FreeRTOS.h\"";
    if header.starts_with("\"freertos/") && header != RTOS && !has_include(text, RTOS) {
        new = format!("#include {RTOS}\n");
    }
    new += &format!("#include {header}\n");

    let mut last: Option<(usize, usize)> = None;
    let (mut depth, mut at) = (0usize, 0);
    let (mut top, mut leading, mut comment) = (0, true, false);
    for line in text.split_inclusive('\n') {
        at += line.len();
        let t = line.trim();
        let directive = t.strip_prefix('#').map(str::trim_start).unwrap_or("");
        if directive.starts_with("if") {
            depth += 1;
        } else if directive.starts_with("endif") {
            depth = depth.saturating_sub(1);
        } else if included(line).is_some() && last.is_none_or(|(d, _)| depth <= d) {
            // Headers in `#if` may be inactive, so we prefer a place outside it.
            last = Some((depth, at));
        }
        if leading {
            if comment || t.starts_with("/*") {
                comment = !t.contains("*/");
            } else if t.is_empty() || directive.starts_with("pragma once") || directive.starts_with("define") {
                top = at;
            } else if !t.starts_with("//") && !directive.starts_with("ifndef") {
                leading = false;
            }
        }
    }
    let pos = last.map_or(top, |(_, p)| p);
    if pos > 0 && !text[..pos].ends_with('\n') {
        new.insert(0, '\n');
    }
    if last.is_none() && !text[pos..].starts_with('\n') {
        new.push('\n');
    }
    (pos, new)
}

/// Positions of a phrase in the text.
pub fn find_text(text: &str, query: &str, case: bool, word: bool) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let b = text.as_bytes();
    let q = query.as_bytes();
    let hits: Vec<std::ops::Range<usize>> = if case {
        text.match_indices(query).map(|(i, m)| i..i + m.len()).collect()
    } else if query.is_ascii() {
        let mut out = vec![];
        let mut i = 0;
        while i + q.len() <= b.len() {
            if b[i..i + q.len()].eq_ignore_ascii_case(q) {
                out.push(i..i + q.len());
                i += q.len();
            } else {
                i += 1;
            }
        }
        out
    } else {
        // Non-ASCII letters: we compare character by character, because changing the case may change the length.
        let ql: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        let found = |start: usize| {
            let mut left = ql.as_slice();
            for (i, c) in text[start..].char_indices() {
                for l in c.to_lowercase() {
                    left = left.strip_prefix(&[l])?;
                }
                if left.is_empty() {
                    return Some(start..start + i + c.len_utf8());
                }
            }
            None
        };
        let mut out: Vec<std::ops::Range<usize>> = vec![];
        for (i, _) in text.char_indices() {
            if out.last().is_none_or(|r| r.end <= i) {
                out.extend(found(i));
            }
        }
        out
    };
    hits.into_iter()
        .filter(|r| {
            !word
                || ((r.start == 0 || !is_ident(b[r.start - 1]))
                    && !b.get(r.end).is_some_and(|c| is_ident(*c)))
        })
        .collect()
}

/// The most search results in the list.
const MAX: usize = 2000;

/// Occurrences of a phrase in the text of the file `path`.
pub fn search_text(path: &Path, text: &str, query: &str, case: bool, word: bool) -> Vec<Location> {
    find_text(text, query, case, word).iter().take(MAX).map(|r| Location::at(path, text, r.start)).collect()
}

pub fn search_project(root: &Path, query: &str, case: bool, word: bool) -> Vec<Location> {
    let mut out = vec![];
    walk(root, PROJECT_SKIP, &mut |p| {
        if out.len() >= MAX {
            return;
        }
        let Ok(text) = std::fs::read_to_string(p) else { return };
        out.extend(search_text(p, &text, query, case, word));
    });
    out.truncate(MAX);
    out
}

/// Project files with occurrences of an identifier (without comments and strings).
pub fn text_rename(root: &Path, name: &str) -> Vec<(PathBuf, Vec<std::ops::Range<usize>>)> {
    let mut out = vec![];
    walk(root, PROJECT_SKIP, &mut |p| {
        if !is_code(p) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(p) else { return };
        let hits = occurrences(&text, Lang::C, name);
        if !hits.is_empty() {
            out.push((p.to_owned(), hits));
        }
    });
    out
}

/// The words a name consists of: `LedDriver` and `led_driver_t` are `led`, `driver`.
fn name_words(name: &str) -> Vec<String> {
    let c: Vec<char> = name.strip_suffix("_t").unwrap_or(name).chars().collect();
    let mut words = vec![String::new()];
    for (i, &x) in c.iter().enumerate() {
        // A capital letter starts a word, but an abbreviation (`HTTPClient`) stays whole.
        let start = x.is_ascii_uppercase()
            && i > 0
            && (!c[i - 1].is_ascii_uppercase() || c.get(i + 1).is_some_and(char::is_ascii_lowercase));
        if x == '_' || start {
            words.push(String::new());
        }
        if let Some(w) = words.last_mut().filter(|_| x != '_') {
            w.push(x.to_ascii_lowercase());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// Whether the name means a type: a class starting with a capital letter, `name_t` or a type defined in this file.
fn is_type_name(text: &str, name: &str) -> bool {
    let camel = name.starts_with(|c: char| c.is_ascii_uppercase()) && name.contains(|c: char| c.is_ascii_lowercase());
    camel || name.len() > 2 && name.ends_with("_t") || is_tagged(text, name)
}

/// Whether the text contains `class name`, `struct name`, `enum name` or `union name`.
fn is_tagged(text: &str, name: &str) -> bool {
    find_text(text, name, true, true).iter().any(|r| {
        let before = &text[..r.start];
        let word = before.trim_end();
        word.len() < before.len() && ["class", "struct", "enum", "union"].iter().any(|k| word.ends_with(k))
    })
}

/// Variable name suggestions for the declaration `Type name` with the cursor `at` in the name: the beginning of the name and the list,
/// e.g. `LedDriver` → `ledDriver`, `led_driver`, `driver`…
pub fn variable_names(text: &str, at: usize) -> Option<(usize, Vec<String>)> {
    let all = text.get(..at)?;
    let line_start = all.rfind('\n').map_or(0, |i| i + 1);
    let line = &all[line_start..];
    let ident_start = |s: &str| s.bytes().rposition(|c| !is_ident(c)).map_or(0, |i| i + 1);
    let typed = ident_start(line);
    let gap = &line[..typed];
    let mut rest = gap.trim_end_matches([' ', '\t', '*', '&']);
    if rest.len() == gap.len() {
        return None;
    }
    if rest.ends_with('>') {
        // Template parameters: `List<int> list`.
        let mut depth = 0;
        let open = rest.char_indices().rev().find(|(_, c)| {
            depth += match c {
                '>' => 1,
                '<' => -1,
                _ => 0,
            };
            depth == 0
        })?;
        rest = &rest[..open.0];
    }
    let type_start = ident_start(rest);
    let name = &rest[type_start..];
    let mut before = &rest[..type_start];
    while let Some(b) = before.strip_suffix("::") {
        before = &b[..ident_start(b)];
    }
    // Before the type there can only be the beginning of a statement or a parameter, and qualifiers.
    let mut tagged = false;
    loop {
        before = before.trim_end();
        let word = &before[ident_start(before)..];
        match word {
            "const" | "static" | "volatile" | "extern" | "inline" | "constexpr" | "mutable" | "register" => {}
            "struct" | "enum" | "union" => tagged = true,
            _ => break,
        }
        before = &before[..before.len() - word.len()];
    }
    if !(before.is_empty() || before.ends_with([';', '{', '}', '(', ',', ':'])) {
        return None;
    }
    // `struct name` without an earlier definition is the very beginning of one.
    let known = if tagged { is_tagged(&text[..line_start + type_start.min(line.len() - 1)], name) || is_tagged(&text[at..], name) } else { is_type_name(text, name) };
    if name.is_empty() || !known {
        return None;
    }
    let type_at = line_start + type_start;
    let last = tokenize(all, Lang::C).into_iter().find(|(r, _)| r.contains(&type_at));
    if last.is_none_or(|(_, k)| matches!(k, Kind::Comment | Kind::Str | Kind::Preproc)) {
        return None;
    }

    let words = name_words(name);
    let snake = words.join("_");
    let mut camel = words.first()?.clone();
    for w in &words[1..] {
        camel.push_str(&w[..1].to_ascii_uppercase());
        camel.push_str(&w[1..]);
    }
    // The name style is the same as in the type name.
    let (main, other) = if name.contains('_') { (snake, camel) } else { (camel, snake) };
    let mut names = vec![main.clone(), other];
    if main != name && !find_text(text, &main, true, true).iter().all(|r| r.start == line_start + typed) {
        // The name is already in the file, so the next one will be useful too.
        let free = (2..100).map(|i| format!("{main}{i}")).find(|n| find_text(text, n, true, true).is_empty());
        names.extend(free);
    }
    names.extend((1..words.len()).map(|i| words[i..].join("_")));
    names.extend([format!("_{main}"), format!("m_{main}"), format!("s_{main}"), format!("g_{main}")]);
    names.push(words.iter().map(|w| &w[..1]).collect());
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| n != name && crate::highlight::valid_ident(n) && seen.insert(n.clone()));
    Some((line_start + typed, names))
}

/// Occurrences of an identifier in the project files (without comments and strings).
pub fn find_occurrences(root: &Path, name: &str) -> Vec<Location> {
    let mut out = vec![];
    for (path, hits) in text_rename(root, name) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        out.extend(hits.iter().filter(|r| text.is_char_boundary(r.start)).map(|r| Location::at(&path, &text, r.start)));
    }
    out
}

/// Divides the occurrences of a name into definitions, declarations and the other references.
pub fn split_sites(name: &str, found: Vec<Location>) -> (Vec<Location>, Vec<Location>, Vec<Location>) {
    let mut files: std::collections::HashMap<PathBuf, Vec<(usize, usize, bool)>> = Default::default();
    let (mut defs, mut decls, mut refs) = (vec![], vec![], vec![]);
    for l in found {
        let known = files.entry(l.path.clone()).or_insert_with(|| {
            let text = std::fs::read_to_string(&l.path).unwrap_or_default();
            let place = |(at, def)| {
                let x = Location::at(&l.path, &text, at);
                (x.line, x.col, def)
            };
            sites(&text, name).into_iter().map(place).collect()
        });
        match known.iter().find(|k| (k.0, k.1) == (l.line, l.col)) {
            Some((_, _, true)) => &mut defs,
            Some(_) => &mut decls,
            None => &mut refs,
        }
        .push(l);
    }
    (defs, decls, refs)
}

/// The identifier at the given place in the text.
pub fn word_at(text: &str, byte: usize) -> Option<std::ops::Range<usize>> {
    let b = text.as_bytes();
    let mut s = byte.min(b.len());
    let mut e = s;
    while s > 0 && is_ident(b[s - 1]) {
        s -= 1;
    }
    while e < b.len() && is_ident(b[e]) {
        e += 1;
    }
    (s < e && !b[s].is_ascii_digit()).then_some(s..e)
}

/// The name at the given place whose definition can be searched for. Words built into C and C++, preprocessor directives and
/// the text of strings and characters have none; `operator` stays, because it begins the name of a function.
pub fn name_at(path: &Path, text: &str, byte: usize) -> Option<std::ops::Range<usize>> {
    word_at(text, byte).filter(|w| {
        let word = &text[w.clone()];
        let directive = text[..w.start].trim_end_matches([' ', '\t']).ends_with('#');
        !is_code(path)
            || !(directive || word == "defined" || word != "operator" && crate::highlight::is_reserved(word)) && !in_quotes(text, w.start)
    })
}

/// The header from the `#include` line at the given place, including the quotes or brackets. A comment after it does not count.
pub fn header_at(path: &Path, text: &str, byte: usize) -> Option<std::ops::Range<usize>> {
    let start = text.get(..byte)?.rfind('\n').map_or(0, |i| i + 1);
    let line = text[start..].lines().next()?;
    let rest = line.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?;
    let rest = rest.strip_prefix("_next").unwrap_or(rest).trim_start();
    let close = match rest.as_bytes().first()? {
        b'"' => '"',
        b'<' => '>',
        _ => return None,
    };
    let from = start + line.len() - rest.len();
    let end = from + rest[1..].find(close)? + 2;
    (is_code(path) && byte <= end).then_some(from..end)
}

/// The file of the header `spec` (with its quotes or brackets) included in `file`: from the folder of the file, from `dirs` and, when
/// the project has not been configured yet, the file of the project with the nearest path.
pub fn find_header(project: &Path, file: &Path, spec: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let name = spec.get(1..spec.len().checked_sub(1)?).filter(|n| !n.is_empty())?;
    let own = file.parent().filter(|_| spec.starts_with('"'));
    let found = own.into_iter().chain(dirs.iter().map(PathBuf::as_path)).map(|d| normalized(&d.join(name))).find(|p| p != file && p.is_file());
    found.or_else(|| {
        let common = |p: &Path| p.components().zip(file.components()).take_while(|(a, b)| a == b).count();
        let mut best: Option<PathBuf> = None;
        walk(project, PROJECT_SKIP, &mut |p| {
            if p != file && p.ends_with(name) && best.as_ref().is_none_or(|b| common(p) > common(b)) {
                best = Some(p.to_owned());
            }
        });
        best
    })
}

/// Whether the place is inside a string, a character or the file name in `#include`.
fn in_quotes(text: &str, byte: usize) -> bool {
    tokenize(text, Lang::C).into_iter().find(|(r, _)| r.contains(&byte)).is_some_and(|(_, k)| k == Kind::Str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_words_are_not_names() {
        let name = |path: &str, text: &str, word: &str| name_at(Path::new(path), text, text.find(word).unwrap() + 1).is_some();
        let code = "#include <led.h>\n  # define MAX 1\n#if defined(MAX)\n#endif\nextern \"C\" void run(void)\n{\n    if (on) { } else { this->x = nullptr; }\n}\nbool operator<(Led a);\n";
        for w in ["include", "define", "if defined", "defined", "endif", "extern", "void", "if (", "else", "this", "nullptr", "bool"] {
            assert!(!name("a.cpp", code, w), "{w}");
        }
        for w in ["MAX", "run", "on)", "operator", "Led"] {
            assert!(name("a.cpp", code, w), "{w}");
        }
        assert!(name("a.txt", "if", "if"));
    }

    #[test]
    fn quoted_text_has_no_names() {
        let name = |path: &str, text: &str, word: &str| name_at(Path::new(path), text, text.find(word).unwrap()).is_some();
        let code = "#include \"led.h\"\n# include <wifi.h>\n#define TAG \"tag\"\nlog(\"one \\\" two operator\", first, 'x', '\\n', second); // it's note\nputs(R\"(raw\n\"more)\" PRIu32 \"żółw end\");\nlast();\n";
        for w in ["led", "wifi", "tag", "one", "two", "operator", "x'", "n'", "raw", "more", "żółw", "end"] {
            assert!(!name("a.cpp", code, w), "{w}");
        }
        // Also right before the closing quote.
        assert!(name_at(Path::new("a.c"), code, code.find("tag\"").unwrap() + 3).is_none());
        for w in ["TAG", "log", "first", "second", "note", "puts", "PRIu32", "last"] {
            assert!(name("a.cpp", code, w), "{w}");
        }
        assert!(name("a.txt", "\"word\"", "word"));
    }

    #[test]
    fn header_of_an_include_line() {
        let at = |text: &str, word: &str| header_at(Path::new("a.c"), text, text.find(word).unwrap()).map(|r| text[r].to_owned());
        let code = "int a;\r\n  # include <sys/time.h>\r\n#include \"led.h\" // note\n#include_next <x.h>\n#include MACRO\n#include \"open\nputs(\"b.h\");";
        for (word, header) in [("include <sys", "<sys/time.h>"), ("time", "<sys/time.h>"), ("led", "\"led.h\""), ("x.h", "<x.h>")] {
            assert_eq!(at(code, word).as_deref(), Some(header), "{word}");
        }
        for word in ["int", "note", "MACRO", "open", "b.h"] {
            assert_eq!(at(code, word), None, "{word}");
        }
        assert_eq!(header_at(Path::new("a.txt"), "#include <a.h>", 3), None);
    }

    #[test]
    fn header_file_is_found() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        for f in ["main/a.c", "main/led.h", "inc/led.h", "inc/sys/time.h", "parts/x/include/far.h", "build/gone.h"] {
            std::fs::create_dir_all(p(f).parent().unwrap()).unwrap();
            std::fs::write(p(f), "").unwrap();
        }
        let find = |spec: &str| find_header(t.path(), &p("main/a.c"), spec, &[p("inc")]);
        for (spec, file) in [
            ("\"led.h\"", "main/led.h"), ("<led.h>", "inc/led.h"), ("\"../inc/led.h\"", "inc/led.h"), ("<sys/time.h>", "inc/sys/time.h"),
            ("\"far.h\"", "parts/x/include/far.h"),
        ] {
            assert_eq!(find(spec), Some(p(file)), "{spec}");
        }
        for spec in ["<gone.h>", "\"none.h\"", "\"\"", "<sys>"] {
            assert_eq!(find(spec), None, "{spec}");
        }
    }

    fn kinds(text: &str, name: &str) -> Vec<bool> {
        sites(text, name).into_iter().map(|(_, d)| d).collect()
    }

    #[test]
    fn functions() {
        let t = "// blink\nextern \"C\" {\nvoid blink(int n);\n}\nstatic void blink(int n)\n{\n  blink(1);\n  int x = blink(2);\n  if (blink(3)) { return blink(4); }\n}\n";
        assert_eq!(kinds(t, "blink"), [false, true]);
        let t = "#if ( INCLUDE_f == 1 )\n    void f( const T_t x )\n    {\n    }\n#endif\n#define G(x) \\\n  f(x);\n";
        assert_eq!(kinds(t, "f"), [true]);
        assert_eq!(kinds(t, "G"), [true]);
        assert_eq!(kinds("esp_err_t *a::f(void) const { }", "f"), [true]);
    }

    #[test]
    fn types_and_variables() {
        assert_eq!(kinds("typedef struct { int a; } led_t;\nled_t x;\n", "led_t"), [true]);
        assert_eq!(kinds("typedef uint32_t tick_t;", "tick_t"), [true]);
        assert_eq!(kinds("class Led;\nclass Led : public A { };\nLed l;", "Led"), [false, true]);
        assert_eq!(kinds("#define PIN 5\nint a = PIN;", "PIN"), [true]);
        assert_eq!(kinds("extern int cnt;\nint cnt = 0;\ncnt = 1;\nfoo(cnt);", "cnt"), [false, true]);
    }

    #[test]
    fn missing_header_is_found() {
        let t = tempfile::tempdir().unwrap();
        let (a, sys) = (t.path().join("a"), t.path().join("sys"));
        std::fs::create_dir_all(a.join("esp_private")).unwrap();
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(a.join("led_driver.h"), "void led_set(int on);\ntypedef struct { int level; } led_t;\n").unwrap();
        std::fs::write(a.join("esp_private/led.h"), "void led_set(int on);\n").unwrap();
        std::fs::write(a.join("log.h"), "#define LOGI(x) led_set(x)\n").unwrap();
        std::fs::write(sys.join("string.h"), "void *\t memset (void *, int, size_t);\n").unwrap();
        let names = [("led_set", true), ("LOGI", true), ("led_t", false), ("level", false), ("memset", true), ("missing", true)];
        let names = names.map(|(n, c)| (n.to_owned(), c));
        let found = find_headers(&[a], &[sys], &names);
        assert_eq!(found, [
            vec!["\"led_driver.h\"", "\"esp_private/led.h\""], vec!["\"log.h\""], vec!["\"led_driver.h\""],
            vec![], vec!["<string.h>"], vec![],
        ]);
        assert_eq!(undeclared("Use of undeclared identifier 'a_b'; did you mean 'c'?"), Some("a_b"));
        assert_eq!(undeclared("Call to undeclared function 'f'; ISO C99"), Some("f"));
        assert_eq!(undeclared("Unknown type name 'led_t'"), Some("led_t"));
        assert_eq!(undeclared("Expected ';'"), None);
    }

    #[test]
    fn nested_headers_are_listed() {
        let t = tempfile::tempdir().unwrap();
        for f in ["a/log.h", "a/hal/gpio.h", "a/driver/gpio.h", "a/driver/gpio.c", "a/own/x.h", "b/driver/gpio.h"] {
            std::fs::create_dir_all(t.path().join(f).parent().unwrap()).unwrap();
            std::fs::write(t.path().join(f), "").unwrap();
        }
        let dirs = ["a", "a/own", "b"].map(|d| t.path().join(d));
        assert_eq!(nested_headers(&dirs), ["driver/gpio.h", "hal/gpio.h"]);
    }

    #[test]
    fn include_quotes_match_the_header() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("main.c");
        for h in ["stdio.h", "string.h", "sys/time.h", "sys/", "vector"] {
            assert_eq!(include_quotes(&file, h), ('<', '>'), "{h}");
        }
        for h in ["esp_log.h", "driver/gpio.h", "driver/", "freertos/FreeRTOS.h", "led.hpp"] {
            assert_eq!(include_quotes(&file, h), ('"', '"'), "{h}");
        }
        std::fs::write(t.path().join("time.h"), "").unwrap();
        assert_eq!(include_quotes(&file, "time.h"), ('"', '"'));
    }

    #[test]
    fn include_goes_to_the_right_place() {
        let add = |t: &str, h: &str| {
            let (at, new) = include_edit(t, h);
            format!("{}{new}{}", &t[..at], &t[at..])
        };
        assert_eq!(add("#include <a.h>\n#ifdef X\n#include <x.h>\n#endif\n\nint a;\n", "\"b.h\""),
            "#include <a.h>\n#include \"b.h\"\n#ifdef X\n#include <x.h>\n#endif\n\nint a;\n");
        assert_eq!(add("void f(void)\n", "\"b.h\""), "#include \"b.h\"\n\nvoid f(void)\n");
        assert_eq!(add("/*\n * MIT\n */\n\n// about f\nvoid f(void)\n", "\"b.h\""),
            "/*\n * MIT\n */\n\n#include \"b.h\"\n\n// about f\nvoid f(void)\n");
        assert_eq!(add("#ifndef A_H\n#define A_H\n\nint a;\n#endif\n", "\"b.h\""), "#ifndef A_H\n#define A_H\n\n#include \"b.h\"\n\nint a;\n#endif\n");
        assert_eq!(add("#include <a.h>", "\"b.h\""), "#include <a.h>\n#include \"b.h\"\n");
        assert_eq!(add("#include <a.h>\n", "\"freertos/task.h\""), "#include <a.h>\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n");
        assert!(has_include("  # include <a/b.h> // x\n", "\"a/b.h\"") && !has_include("// #include <b.h>\n", "<b.h>"));
    }

    #[test]
    fn text_search() {
        assert_eq!(find_text("Żółw żÓŁW", "żółw", false, false).len(), 2);
        // The results must not overlap, because all of them can be replaced.
        let found = find_text("ąąą", "Ąą", false, false);
        assert_eq!((found.len(), found[0].clone()), (1, 0..4));
        assert_eq!(find_text("led LED led2", "led", false, true).len(), 2);
        assert_eq!(find_text("led LED", "led", true, false).len(), 1);
    }

    #[test]
    fn variable_names_follow_the_type() {
        let names = |t: &str| variable_names(t, t.len()).map(|n| n.1).unwrap_or_default();
        assert_eq!(names("Example "), ["example", "_example", "m_example", "s_example", "g_example", "e"]);
        assert_eq!(names("    static const LedDriver *")[..3], ["ledDriver", "led_driver", "driver"]);
        assert_eq!(names("void f(int a, led_config_t c")[..3], ["led_config", "ledConfig", "config"]);
        assert_eq!(names("HTTPClient ")[..2], ["httpClient", "http_client"]);
        assert_eq!(names("app::List<std::pair<int, A>> ")[0], "list");
        assert_eq!(names("Example example;\nExample ")[..2], ["example", "example2"]);
        // A lowercase letter is enough when the type is defined in the file.
        assert_eq!(names("class engine {};\nengine ")[0], "_engine");
        assert_eq!(names("struct led { int a; };\nstruct led ")[0], "_led");
        assert_eq!(variable_names("Example te;", 10).unwrap().0, 8);
        for t in ["Example", "class Example ", "struct Example ", "new Example ", "return Example ", "x = Example ", "counter ",
            "int ", "GPIO_NUM ", "// Example ", "/* a\nExample ", "#define Example ", "typedef Example ", "\"a; Example ", "żółw ", " ", ""] {
            assert!(names(t).is_empty(), "{t}: {:?}", names(t));
        }
    }

    #[test]
    fn names_from_included_headers() {
        let t = tempfile::tempdir().unwrap();
        for (f, text) in [
            ("a/one.h", "#include <two.h>\nint one(void);\n"), ("b/two.h", "#include_next <two.h>\nint two;\n"),
            ("c/two.h", "#include \"sub/x.h\"\n#include \"one.h\"\nint far;\n"), ("c/sub/x.h", "int deep;\n"), ("c/other.h", "int hidden;\n"),
        ] {
            std::fs::create_dir_all(t.path().join(f).parent().unwrap()).unwrap();
            std::fs::write(t.path().join(f), text).unwrap();
        }
        let dirs = ["a", "b", "c"].map(|d| t.path().join(d));
        let names = included_names(&t.path().join("main.c"), "#include \"one.h\"\nint own;\n", &dirs);
        for n in ["one", "two", "far", "deep"] {
            assert!(names.contains(n), "{n}");
        }
        assert!(!names.contains("hidden") && !names.contains("own"));
    }

    #[test]
    fn includes_follow_renamed_file() {
        let t = tempfile::tempdir().unwrap();
        let p = |f: &str| t.path().join(f);
        for (f, text) in [
            ("main/led.h", ""), ("main/drv/pin.h", "#include \"../led.h\"\n"), ("other/led.h", ""), ("other/o.c", "#include \"led.h\"\n"),
            ("main/main.c", "#include \"led.h\" // led.h\r\n  # include <drv/pin.h>\r\n// #include \"led.h\"\r\n#include \"my_led.h\"\r\nchar *s = \"led.h\";\r\n"),
            ("app/app.c", "#include \"led.h\"\n#include \"drv/pin.h\"\n"), ("build/x.c", "#include \"led.h\"\n"),
        ] {
            std::fs::create_dir_all(p(f).parent().unwrap()).unwrap();
            std::fs::write(p(f), text).unwrap();
        }
        let main = p("main");
        let run = |from: &str, new: &str, dirs: Vec<PathBuf>| {
            let v = renamed_includes(t.path(), &p(from), new, |_| dirs.clone());
            v.into_iter().map(|(f, text, n)| (f.strip_prefix(t.path()).unwrap().display().to_string(), text, n)).collect::<Vec<_>>()
        };
        let v = run("main/led.h", "lamp.h", vec![main.clone()]);
        assert_eq!(v.iter().map(|x| (x.0.as_str(), x.2)).collect::<Vec<_>>(), [("app/app.c", 1), ("main/drv/pin.h", 1), ("main/main.c", 1)]);
        assert_eq!(v[1].1, "#include \"../lamp.h\"\n");
        assert!(v[2].1.starts_with("#include \"lamp.h\" // led.h\r\n  # include <drv/pin.h>\r\n// #include \"led.h\"\r\n#include \"my_led.h\""));
        // Without the compilation database the file `app.c` is ambiguous, so it stays unchanged.
        assert_eq!(run("main/led.h", "lamp.h", vec![]).len(), 2);
        let v = run("main/drv", "io", vec![]);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["app/app.c", "main/main.c"]);
        assert!(v[0].1.contains("\"io/pin.h\"") && v[1].1.contains("<io/pin.h>"));
        // The name of the header is also a part of the word `include`.
        std::fs::write(p("main/in"), "").unwrap();
        std::fs::write(p("main/b.c"), "#include \"in\"\n").unwrap();
        assert_eq!(run("main/in", "out", vec![]), [("main/b.c".into(), "#include \"out\"\n".into(), 1)]);
    }

    #[test]
    fn cmake_follows_renamed_file() {
        let t = tempfile::tempdir().unwrap();
        let p = |f: &str| t.path().join(f);
        let main = "# led.c\nset(more \"src/pin.c;led.c\")\r\nidf_component_register(SRCS \"main.c\" \"led.c\" my_led.c led.c\n    ${more} \"${CMAKE_CURRENT_LIST_DIR}/src/pin.c\"\n    INCLUDE_DIRS \".\" \"src\"\n    REQUIRES src led) # \"led.c\"\n";
        for (f, text) in [
            ("CMakeLists.txt", "project(main)\n"), ("main/CMakeLists.txt", main), ("main/main.c", ""), ("main/led.c", ""), ("main/my_led.c", ""),
            ("main/src/pin.c", ""), ("other/led.c", ""), ("other/CMakeLists.txt", "idf_component_register(SRCS \"led.c\" \"../main/led.c\")\n"),
            ("build/CMakeLists.txt", "add(led.c)"),
        ] {
            std::fs::create_dir_all(p(f).parent().unwrap()).unwrap();
            std::fs::write(p(f), text).unwrap();
        }
        let v = renamed_sources(t.path(), &p("main/led.c"), "lamp.c");
        assert_eq!(v.iter().map(|x| (x.0.clone(), x.2)).collect::<Vec<_>>(), [(p("main/CMakeLists.txt"), 3), (p("other/CMakeLists.txt"), 1)]);
        assert_eq!(v[0].1, main.replace(";led.c", ";lamp.c").replace("\"main.c\" \"led.c\" my_led.c led.c", "\"main.c\" \"lamp.c\" my_led.c lamp.c"));
        assert_eq!(v[1].1, "idf_component_register(SRCS \"led.c\" \"../main/lamp.c\")\n");
        // Separate lists, the same as in new projects.
        let split = "set(SRCS\n    \"src/a.c\"\n)\nset(INCLUDE_DIRS\n    \".\"\n    \"src\"\n)\nset(REQUIRES\n    src\n)\n";
        let s = tempfile::tempdir().unwrap();
        std::fs::create_dir(s.path().join("src")).unwrap();
        std::fs::write(s.path().join("src/a.c"), "").unwrap();
        std::fs::write(s.path().join("CMakeLists.txt"), split).unwrap();
        let v = renamed_sources(s.path(), &s.path().join("src"), "code");
        assert_eq!(v[0].1, split.replace("\"src", "\"code"));
        // A directory: `REQUIRES src` is a component name, so it stays.
        let v = renamed_sources(t.path(), &p("main/src"), "drv");
        assert_eq!((v.len(), v[0].2), (1, 3));
        assert_eq!(v[0].1, main.replace("src/pin.c", "drv/pin.c").replace("\"src\"", "\"drv\""));
    }

    #[test]
    fn main_cmake_follows_renamed_main_file() {
        let t = tempfile::tempdir().unwrap();
        let p = |f: &str| t.path().join(f);
        let top = "# main.cpp\nset(MAIN_FILE main.cpp)\nset(ALL \"main/main.cpp;${SOURCES}/main.cpp\" ${CMAKE_SOURCE_DIR}/main/main.cpp)\n\
                   add(${CMAKE_BINARY_DIR}/main.cpp my_main.cpp ${X}main.cpp ${X}/other/main.cpp \"${X}/main/main.cpp\" main.cpp.obj)\nproject(main)\n";
        std::fs::create_dir_all(p("main")).unwrap();
        for (f, text) in [("CMakeLists.txt", top), ("main/CMakeLists.txt", "idf_component_register(SRCS \"main.cpp\")\n"), ("main/main.cpp", "")] {
            std::fs::write(p(f), text).unwrap();
        }
        let changed = || {
            let mut v = renamed_sources(t.path(), &p("main/main.cpp"), "start.cpp");
            v.sort();
            v
        };
        let want = "# main.cpp\nset(MAIN_FILE start.cpp)\nset(ALL \"main/start.cpp;${SOURCES}/start.cpp\" ${CMAKE_SOURCE_DIR}/main/start.cpp)\n\
                    add(${CMAKE_BINARY_DIR}/main.cpp my_main.cpp ${X}main.cpp ${X}/other/main.cpp \"${X}/main/start.cpp\" main.cpp.obj)\nproject(main)\n";
        assert_eq!(changed(), [
            (p("CMakeLists.txt"), want.into(), 5),
            (p("main/CMakeLists.txt"), "idf_component_register(SRCS \"start.cpp\")\n".into(), 1),
        ]);
        // With another file of this name only full paths are certain.
        std::fs::create_dir_all(p("components/a")).unwrap();
        std::fs::write(p("components/a/main.cpp"), "").unwrap();
        assert!(changed()[0].1.contains("set(MAIN_FILE main.cpp)") && changed()[0].2 == 3, "{:?}", changed()[0]);
        let other = renamed_sources(t.path(), &p("components/a/main.cpp"), "b.cpp");
        assert!(other.is_empty(), "{other:?}");
    }

    #[test]
    fn words() {
        assert_eq!(word_at("a gpio_num;", 4), Some(2..10));
        assert_eq!(word_at("a gpio_num;", 10), Some(2..10));
        assert_eq!(word_at("12 ", 1), None);
    }
}
