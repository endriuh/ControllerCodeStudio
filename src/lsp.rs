//! An LSP client for clangd (code analysis, definitions, renaming) and preparing the compilation database.

use crate::idf::Env;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

#[derive(Debug)]
pub enum Incoming {
    Response { id: u64, result: Result<Value, String> },
    Notification { method: String, params: Value },
    /// The server has ended.
    Exited,
}

pub struct Client {
    child: Child,
    tx: Sender<Value>,
    rx: Receiver<Incoming>,
    next_id: u64,
}

impl Client {
    pub fn start(
        clangd: &Path,
        db_dir: &Path,
        root: &Path,
        env: &Env,
        background_index: bool,
        config_home: &Path,
        repaint: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let mut child = Command::new(clangd)
            .arg(format!("--compile-commands-dir={}", db_dir.display()))
            .arg(format!("--background-index={background_index}"))
            .arg(format!("--query-driver={}", drivers(env)))
            .args([
                // Marks with • the names from headers that the file does not include itself. The program adds the headers.
                "--header-insertion=iwyu",
                // Most of the results may be taken by `CONFIG_…` macros, which the program rejects.
                "--limit-results=1000",
                "--completion-style=detailed",
                "--limit-references=0",
                "--rename-file-limit=0",
                "--pch-storage=memory",
                "--log=error",
                "-j=3",
            ])
            .current_dir(root)
            .envs(env.vars.iter().map(|(k, v)| (k, v)))
            .env("XDG_CONFIG_HOME", config_home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| tr!("analysis.clangd_failed", error = e))?;
        let mut stdin = child.stdin.take().ok_or(tr!("analysis.clangd_no_input"))?;
        let stdout = child.stdout.take().ok_or(tr!("analysis.clangd_no_output"))?;
        let (tx, out_rx) = channel::<Value>();
        let (in_tx, rx) = channel();
        let (ready_tx, ready_rx) = channel::<()>();

        let init = json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "rootUri": to_uri(root),
                "capabilities": {
                    "general": { "positionEncodings": ["utf-8"] },
                    "offsetEncoding": ["utf-8"],
                    "window": { "workDoneProgress": true },
                    "textDocument": {
                        // clangd extensions: code disabled by `#if`.
                        "inactiveRegionsCapabilities": { "inactiveRegions": true },
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        // A clangd extension: fixes come together with the errors.
                        "publishDiagnostics": { "relatedInformation": false, "codeActionsInline": true },
                        "hover": { "contentFormat": ["plaintext"] },
                        "completion": { "completionItem": { "snippetSupport": false } },
                        "signatureHelp": { "signatureInformation": { "parameterInformation": { "labelOffsetSupport": true } } },
                        "rename": { "prepareSupport": true }
                    }
                }
            }
        });
        std::thread::spawn(move || {
            let mut send = |v: &Value| {
                let body = v.to_string();
                write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())
                    .and_then(|()| stdin.flush())
                    .is_ok()
            };
            // According to the protocol the other messages wait for the `initialize` answer.
            if !send(&init)
                || ready_rx.recv_timeout(Duration::from_secs(60)).is_err()
                || !send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
            {
                return;
            }
            for v in out_rx {
                if !send(&v) {
                    return;
                }
            }
        });
        let reply = tx.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Some(mut v) = read_message(&mut r) {
                let id = v.get("id").cloned();
                let msg = match (v.get("method").and_then(Value::as_str).map(str::to_owned), id) {
                    // We confirm the server's requests (e.g. creating a progress indicator).
                    (Some(_), Some(id)) => {
                        let _ = reply.send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
                        continue;
                    }
                    (Some(method), None) => {
                        Incoming::Notification { method, params: v["params"].take() }
                    }
                    (None, Some(id)) if id == 0 => {
                        let _ = ready_tx.send(());
                        continue;
                    }
                    (None, id) => Incoming::Response {
                        id: id.and_then(|i| i.as_u64()).unwrap_or(0),
                        result: match v.get("error") {
                            Some(e) => Err(e["message"].as_str().unwrap_or(tr!("analysis.clangd_error")).into()),
                            None => Ok(v["result"].take()),
                        },
                    },
                };
                if in_tx.send(msg).is_err() {
                    return;
                }
                repaint();
            }
            let _ = in_tx.send(Incoming::Exited);
            repaint();
        });
        Ok(Self { child, tx, rx, next_id: 1 })
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.tx.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = self
            .tx
            .send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    pub fn poll(&self) -> Option<Incoming> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // clangd writes the index atomically, so it can simply be terminated.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// clangd runs the compilers from the project database to learn about their headers. We allow only those of the selected ESP-IDF
/// installation, because the database comes from the project and can point to anything.
fn drivers(env: &Env) -> String {
    std::env::split_paths(&env.path())
        .filter_map(|d| {
            let gcc = |n: &str| d.join(format!("{n}-gcc{}", crate::idf::EXE)).is_file();
            let found = gcc("riscv32-esp-elf")
                || gcc("avr")
                || ["xtensa-esp-elf", "xtensa-esp32-elf", "xtensa-esp32s2-elf", "xtensa-esp32s3-elf", "xtensa-lx106-elf"]
                    .into_iter()
                    .any(gcc);
            found.then(|| format!("{}/*", d.display()))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn read_message(r: &mut impl BufRead) -> Option<Value> {
    let mut len = 0;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

// ---------------------------------------------------------------- URIs and positions

pub fn to_uri(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if s.starts_with('/') { "file://" } else { "file:///" });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < raw.len() {
        let hex = (raw[i] == b'%')
            .then(|| raw.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let s = String::from_utf8(out).ok()?;
    // Windows: `/C:/…`
    let s = if s.as_bytes().get(2) == Some(&b':') { &s[1..] } else { &s[..] };
    Some(PathBuf::from(s))
}

/// Removes the `\\?\` prefix that `canonicalize` adds on Windows.
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// The LSP position (line and column in UTF-8 bytes) for a byte offset.
pub fn position(text: &str, byte: usize) -> Value {
    let before = &text[..byte.min(text.len())];
    let line = before.matches('\n').count();
    let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1);
    json!({"line": line, "character": col})
}

pub fn offset(text: &str, pos: &Value) -> usize {
    let line = pos["line"].as_u64().unwrap_or(0) as usize;
    let col = pos["character"].as_u64().unwrap_or(0) as usize;
    line_col(text, line, col)
}

/// Byte ranges from a list of LSP ranges.
pub fn ranges(text: &str, list: &Value) -> Vec<std::ops::Range<usize>> {
    let list = list.as_array().into_iter().flatten();
    list.map(|r| offset(text, &r["start"])..offset(text, &r["end"])).filter(|r| r.start < r.end).collect()
}

/// The byte offset for a line and a column counted from 0.
pub fn line_col(text: &str, line: usize, col: usize) -> usize {
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line - 1).map_or(text.len(), |(i, _)| i + 1)
    };
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    let mut at = (start + col).min(end);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Changes in files from a `WorkspaceEdit` answer.
pub fn workspace_edits(v: &Value) -> Vec<(PathBuf, Vec<Value>)> {
    let edits = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out: Vec<(PathBuf, Vec<Value>)> = vec![];
    if let Some(ch) = v["changes"].as_object() {
        out.extend(ch.iter().filter_map(|(u, e)| Some((from_uri(u)?, edits(e)))));
    }
    if let Some(ch) = v["documentChanges"].as_array() {
        out.extend(ch.iter().filter_map(|c| {
            Some((from_uri(c["textDocument"]["uri"].as_str()?)?, edits(&c["edits"])))
        }));
    }
    out
}

/// Applies changes to the text. LSP changes refer to the text from before the edit.
pub fn apply_edits(text: &str, edits: &[Value]) -> String {
    let mut list: Vec<(usize, usize, &str)> = edits
        .iter()
        .filter_map(|e| {
            let r = &e["range"];
            Some((offset(text, &r["start"]), offset(text, &r["end"]), e["newText"].as_str()?))
        })
        .collect();
    list.sort_by_key(|e| (e.0, e.1));
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for (s, e, new) in list {
        if s < pos || e < s {
            continue;
        }
        out.push_str(&text[pos..s]);
        out.push_str(new);
        pos = e;
    }
    out.push_str(&text[pos..]);
    out
}

// ---------------------------------------------------------------- compile_commands.json

pub fn db_dir(project: &Path) -> PathBuf {
    project.join("build/.ccs")
}

/// Writes the clangd configuration with the warnings chosen in the settings and returns its directory. The user's own configuration is
/// included at the beginning, because clangd reads only one.
pub fn write_config(project: &Path, warnings: &crate::naming::Warnings) -> Result<PathBuf, String> {
    let tidy = own_tidy(project);
    let own_names = tidy.as_ref().is_some_and(|t| t.contains(crate::naming::RULE));
    let mut text = warnings.clangd_config(tidy.is_some(), own_names);
    if let Some(user) = dirs::config_dir().and_then(|d| std::fs::read_to_string(d.join("clangd/config.yaml")).ok()) {
        text = format!("{}\n---\n{text}", user.trim_end());
    }
    let home = db_dir(project).join("config");
    let file = home.join("clangd/config.yaml");
    std::fs::create_dir_all(home.join("clangd"))
        .and_then(|()| std::fs::write(&file, text))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(home)
}

/// The content of the project's `.clang-tidy` file.
pub fn own_tidy(project: &Path) -> Option<String> {
    project.ancestors().find_map(|d| std::fs::read_to_string(d.join(".clang-tidy")).ok())
}

/// Source files compiled in the project.
pub fn db_files(project: &Path) -> Vec<PathBuf> {
    #[derive(serde::Deserialize)]
    struct Entry {
        file: PathBuf,
    }
    std::fs::read_to_string(project.join("build/compile_commands.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Entry>>(&t).ok())
        .map(|v| v.into_iter().map(|e| e.file).collect())
        .unwrap_or_default()
}

/// Header directories for a file: those of the project with ESP-IDF and of the standard library. A file outside the database, e.g. a
/// header, gets the directories of the nearest source file.
pub fn include_dirs(project: &Path, file: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    #[derive(serde::Deserialize)]
    struct Entry {
        directory: PathBuf,
        file: PathBuf,
        arguments: Vec<String>,
    }
    let mut dirs: Vec<PathBuf> = file.parent().map(Path::to_owned).into_iter().collect();
    let common = |e: &Entry| e.file.components().zip(file.components()).take_while(|(a, b)| a == b).count();
    let entry = std::fs::read_to_string(db_dir(project).join("compile_commands.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Entry>>(&t).ok())
        .and_then(|v| v.into_iter().max_by_key(common));
    let Some(e) = entry else { return (dirs, vec![]) };
    let mut args = e.arguments.iter();
    while let Some(a) = args.next() {
        let dir = match a.strip_prefix("-isystem").or(a.strip_prefix("-I")) {
            Some("") => args.next().map(String::as_str),
            d => d,
        };
        if let Some(d) = dir.map(|d| e.directory.join(d)).filter(|d| !dirs.contains(d)) {
            dirs.push(d);
        }
    }
    // The standard library is not in the database: the compiler knows it itself.
    let root = e.arguments.first().and_then(|c| Path::new(c).parent()?.parent());
    let picolibc = e.arguments.iter().any(|a| a.contains("picolibc"));
    let system = root.into_iter().flat_map(|r| {
        let triple = ["riscv32-esp-elf", "xtensa-lx106-elf", "avr"].into_iter().find(|t| r.join(t).is_dir()).unwrap_or("xtensa-esp-elf");
        [r.join("picolibc/include"), r.join(triple).join("include")]
    });
    let system: Vec<_> = system.filter(|d| d.is_dir() && (picolibc || !d.ends_with("picolibc/include"))).take(1).collect();
    (dirs, system)
}

/// The C++ header directories (`<string>`) and those of the compiler itself (`<stdarg.h>`) next to the `system` directories from
/// [`include_dirs`].
pub fn compiler_dirs(system: &[PathBuf]) -> Vec<PathBuf> {
    let list = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let roots: Vec<_> = system.iter().filter_map(|s| s.parent()?.parent()).collect();
    let versions = roots.iter().flat_map(|r| list(r.to_path_buf())).flat_map(|r| list(r.join("include/c++")));
    let own = roots.iter().flat_map(|r| list(r.join("lib/gcc"))).flat_map(list).map(|d| d.join("include"));
    versions.flat_map(|v| {
        let triple = list(v.clone()).find(|d| d.join("bits/c++config.h").is_file());
        [Some(v), triple].into_iter().flatten()
    }).chain(own).collect()
}

/// Prepares a copy of `build/compile_commands.json` that clangd understands: expands `@…` files and removes flags known only to GCC.
/// Returns `true` when the content has changed.
pub fn prepare_db(project: &Path, env: &Env) -> Result<bool, String> {
    let src = project.join("build/compile_commands.json");
    let text = std::fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let db: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", src.display()))?;
    let mut cache = std::collections::HashMap::new();
    let out: Vec<Value> = db
        .into_iter()
        .filter_map(|mut e| {
            let dir = PathBuf::from(e["directory"].as_str()?);
            let args = match e["arguments"].as_array() {
                Some(a) => a.iter().filter_map(|a| a.as_str().map(str::to_owned)).collect(),
                None => split_command(e["command"].as_str()?),
            };
            let mut args = clean_args(args, &dir).into_iter();
            let compiler = args.next()?;
            let extra = cache.entry(compiler.clone()).or_insert_with(|| builtin_includes(&compiler, env));
            let mut full = vec![compiler];
            full.extend(extra.iter().cloned());
            full.push("-Wno-unknown-warning-option".into());
            full.extend(args);
            let o = e.as_object_mut()?;
            o.remove("command");
            o.insert("arguments".into(), json!(full));
            Some(e)
        })
        .collect();
    let new = serde_json::to_string(&out).map_err(|e| e.to_string())?;
    let dir = db_dir(project);
    let dst = dir.join("compile_commands.json");
    if std::fs::read_to_string(&dst).is_ok_and(|old| old == new) {
        return Ok(false);
    }
    std::fs::create_dir_all(&dir)
        .and_then(|()| crate::settings::write_atomic(&dst, new.as_bytes()))
        .map_err(|e| format!("{}: {e}", dst.display()))?;
    Ok(true)
}

/// The `esp-clangd` package does not contain the compiler headers (`stddef.h` etc.), so we point to those in `esp-clang`, and when it is
/// missing, in GCC.
fn builtin_includes(compiler: &str, env: &Env) -> Vec<String> {
    let resource = |bin: PathBuf| {
        let lib = bin.parent()?.parent()?.join("lib/clang");
        std::fs::read_dir(lib)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("include/stddef.h").is_file())
    };
    if env.find("clangd").and_then(resource).is_some() {
        return vec![];
    }
    if let Some(dir) = env.find("clang").and_then(resource) {
        return vec![format!("-resource-dir={}", dir.display())];
    }
    let find_child = |dir: PathBuf| {
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir())
    };
    Path::new(compiler)
        .parent()
        .and_then(Path::parent)
        .and_then(|p| find_child(p.join("lib/gcc")))
        .and_then(find_child)
        .map(|p| vec!["-isystem".into(), p.join("include").display().to_string()])
        .unwrap_or_default()
}

fn clean_args(args: Vec<String>, dir: &Path) -> Vec<String> {
    let mut out = vec![];
    for a in args {
        if let Some(file) = a.strip_prefix('@') {
            if let Ok(text) = std::fs::read_to_string(dir.join(file)) {
                out.extend(clean_args(split_command(&text), dir));
            }
            continue;
        }
        let known_f = |f: &str| {
            let f = f.strip_prefix("no-").unwrap_or(f);
            f.starts_with("builtin")
                || matches!(
                    f,
                    "rtti" | "exceptions" | "short-enums" | "signed-char" | "unsigned-char"
                        | "freestanding" | "permissive" | "char8_t"
                )
        };
        // `-mtune` affects only optimization, and an unknown core name (e.g. `esp-base` for C3) stops the whole analysis.
        if a.strip_prefix("-f").is_some_and(|f| !known_f(f)) || a.starts_with("-Werror") || a.starts_with("-mtune=") {
            continue;
        }
        // Vendor extensions (`_xesploop`, `_xespv`) depend on the clang version.
        if let Some(march) = a.strip_prefix("-march=rv") {
            let base: Vec<_> = march.split('_').filter(|e| !e.starts_with("xesp")).collect();
            out.push(format!("-march=rv{}", base.join("_")));
            continue;
        }
        out.push(a);
    }
    out
}

/// Splitting a command line by the rules of the POSIX shell (that is how CMake/Ninja writes it).
fn split_command(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur: Option<String> = None;
    let mut it = s.chars().peekable();
    let mut quote = None;
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') if it.peek().is_some_and(|n| matches!(n, '"' | '\\' | '$' | '`')) => {
                cur.get_or_insert_default().extend(it.next());
            }
            (Some(_), c) => cur.get_or_insert_default().push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.get_or_insert_default();
            }
            // On Windows `\` is an ordinary path character unless it precedes a quote.
            (None, '\\') if !cfg!(windows) || it.peek() == Some(&'"') => {
                cur.get_or_insert_default().extend(it.next());
            }
            (None, c) if c.is_whitespace() => out.extend(cur.take()),
            (None, c) => cur.get_or_insert_default().push(c),
        }
    }
    out.extend(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris() {
        let p = Path::new("/home/ż x/a+b.c");
        assert_eq!(from_uri(&to_uri(p)).unwrap(), p);
        assert_eq!(to_uri(Path::new("C:\\a\\b.c")), "file:///C:/a/b.c");
        assert_eq!(from_uri("file:///C:/a/b.c").unwrap(), Path::new("C:/a/b.c"));
    }

    #[test]
    fn positions_round_trip() {
        let t = "ab\nżółw x\n\nk";
        for (i, _) in t.char_indices().chain([(t.len(), ' ')]) {
            assert_eq!(offset(t, &position(t, i)), i);
        }
        assert_eq!(line_col(t, 0, 99), 2);
        assert_eq!(line_col(t, 99, 0), t.len());
    }

    #[test]
    fn edits_apply_against_original() {
        let t = "int a;\na = a;\n";
        let e = |l: u64, s: u64, n: &str| {
            json!({"range": {"start": {"line": l, "character": s}, "end": {"line": l, "character": s + 1}}, "newText": n})
        };
        assert_eq!(apply_edits(t, &[e(1, 4, "led"), e(0, 4, "led"), e(1, 0, "led")]), "int led;\nled = led;\n");
    }

    #[test]
    fn commands_are_cleaned() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("fl"), "-mlongcalls\n\"-specs=/a b/x.specs\" -fno-rtti\n").unwrap();
        let args = split_command(
            r#"gcc -DV=\"v1\" "-DW=\"q\"" @"fl" -fno-tree-switch-conversion -Werror=all -mtune=esp-base -march=rv32imc_zicsr_xespv -c 'a b.c'"#,
        );
        assert_eq!(
            clean_args(args, d.path()),
            ["gcc", "-DV=\"v1\"", "-DW=\"q\"", "-mlongcalls", "-specs=/a b/x.specs", "-fno-rtti",
             "-march=rv32imc_zicsr", "-c", "a b.c"]
        );
    }

    #[test]
    fn reads_framed_messages() {
        let raw = b"Content-Length: 8\r\n\r\n{\"id\":1}Content-Length: 2\r\n\r\n{}";
        let mut r = BufReader::new(&raw[..]);
        assert_eq!(read_message(&mut r).unwrap()["id"], 1);
        assert!(read_message(&mut r).is_some());
        assert!(read_message(&mut r).is_none());
    }
}
