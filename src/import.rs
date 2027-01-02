//! Importing projects from other programs (CLion, VS Code, Eclipse, PlatformIO) into a new directory.
//!
//! First a plan is made (what to copy and where), then it is carried out. The source directory stays unchanged.

use crate::idf::Family;
use crate::{avr, esp8266};
use crate::project::{self, Project};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// Protects against pointing to e.g. the whole home directory.
const MAX_FILES: usize = 30_000;

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub from: PathBuf,
    /// Recognized programs, e.g. “CLion, ESP-IDF”.
    pub origin: String,
    pub name: String,
    pub target: String,
    pub warnings: Vec<String>,
    /// The path relative to the source directory and to the new project.
    pub files: Vec<(PathBuf, PathBuf)>,
    generated: Vec<(PathBuf, String)>,
    /// The clock and the programmer of an AVR chip, if they are known.
    avr: Option<avr::Options>,
    /// The flash size of an ESP8266 board in MB.
    flash_mb: Option<u32>,
}

fn has_ext(p: &Path, list: &[&str]) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| list.contains(&e))
}

fn is_source(p: &Path) -> bool {
    has_ext(p, &["c", "cpp", "cc", "cxx", "S", "s"])
}

fn is_header(p: &Path) -> bool {
    has_ext(p, &["h", "hpp", "hh", "hxx", "inl"])
}

fn read(p: &Path) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Directories with build results and settings of other programs.
fn junk_dir(path: &Path, name: &str, top: bool) -> bool {
    matches!(
        name,
        ".git" | ".svn" | ".hg" | ".idea" | ".vscode" | ".vs" | ".settings" | ".metadata" | ".pio" | ".pioenvs" | ".piolibdeps" | ".cache"
    ) || path.join("CMakeCache.txt").is_file()
        || top && (name == "build" || name.starts_with("cmake-build-"))
        || matches!(name, "Debug" | "Release") && (path.join("makefile").is_file() || path.join("objects.mk").is_file())
}

fn junk_file(path: &Path, name: &str) -> bool {
    matches!(
        name,
        ".git" | ".project" | ".cproject" | ".DS_Store" | "sdkconfig.old" | "compile_commands.json" | "CMakeLists.txt.user"
    ) || has_ext(path, &[project::EXT, "o", "sln", "suo", "vcxproj", "filters", "user", "code-workspace"])
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let err = |e: std::io::Error| tr!("file.read_failed", file = dir.display(), error = e);
    let mut entries: Vec<_> = std::fs::read_dir(dir).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // We skip broken links.
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            // A link to a parent directory would give an infinite loop.
            let looped = e.file_type().is_ok_and(|t| t.is_symlink())
                && std::fs::canonicalize(&path)
                    .is_ok_and(|t| std::fs::canonicalize(dir).is_ok_and(|d| d.starts_with(t)));
            if !looped && !junk_dir(&path, &name, dir == root) {
                walk(&path, root, out)?;
            }
        } else if meta.is_file() && !junk_file(&path, &name) {
            out.extend(path.strip_prefix(root).map(Path::to_owned));
            if out.len() > MAX_FILES {
                return Err(tr!("import.too_many_files", max = MAX_FILES));
            }
        }
    }
    Ok(())
}

/// The chip given in a board name or a value, e.g. `esp32-s3-devkitc-1`.
fn target_in(text: &str) -> Option<String> {
    let t: String = text.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    if t.contains(esp8266::TARGET) {
        return Some(esp8266::TARGET.into());
    }
    let rest = &t[t.find("esp32")? + 5..];
    let model = ["c61", "s2", "s3", "s31", "c2", "c3", "c5", "c6", "h2", "h4", "h21", "p4"]
        .into_iter()
        .filter(|m| rest.starts_with(m))
        .max_by_key(|m| m.len())
        .unwrap_or("");
    Some(format!("esp32{model}"))
}

/// The value of a key from `platformio.ini`, without comments; the following indented lines belong to the same value.
fn ini(text: &str, key: &str) -> Option<String> {
    let mut out: Option<String> = None;
    for l in text.lines() {
        let line = l.split(';').next().unwrap_or("");
        if let Some(v) = out.as_mut() {
            if !l.starts_with([' ', '\t']) {
                break;
            }
            v.push(' ');
            v.push_str(line.trim());
        } else if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            out = Some(v.trim().to_owned());
        }
    }
    out.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn find_target(dir: &Path, pio: &str) -> Option<String> {
    let config = |f: &str| {
        read(&dir.join(f))
            .lines()
            .find_map(|l| l.strip_prefix("CONFIG_IDF_TARGET=").map(|v| v.trim().trim_matches('"').to_owned()))
    };
    let settings = read(&dir.join(".vscode/settings.json"));
    config("sdkconfig")
        .or_else(|| config("sdkconfig.defaults"))
        .or_else(|| ini(pio, "platform").filter(|p| p.contains("atmelavr")).and_then(|_| avr_target(dir, pio)))
        // Names of ESP8266 boards, e.g. `d1_mini`, do not contain the chip.
        .or_else(|| ini(pio, "platform").filter(|p| p.contains("espressif8266")).map(|_| esp8266::TARGET.into()))
        .or_else(|| ini(pio, "board_build.mcu").and_then(|v| target_in(&v)))
        .or_else(|| ini(pio, "board").and_then(|v| target_in(&v)))
        .or_else(|| {
            let at = settings.find("IDF_TARGET")?;
            target_in(settings[at..].lines().next()?)
        })
        .or_else(|| avr_target(dir, pio))
}

/// Files that describe the building of AVR projects outside PlatformIO.
fn avr_make(dir: &Path) -> String {
    ["Makefile", "makefile", "CMakeLists.txt"].map(|f| read(&dir.join(f))).join("\n")
}

fn avr_target(dir: &Path, pio: &str) -> Option<String> {
    let board = ini(pio, "board").unwrap_or_default();
    avr::platformio_board(&board)
        .map(|b| b.target)
        .or_else(|| avr::chip_in(&ini(pio, "board_build.mcu").unwrap_or_default()).map(|c| c.target))
        .or_else(|| avr::chip_in(&board).map(|c| c.target))
        .or_else(|| {
            // Only lines that are not comments, because example chips are often listed there.
            let make = avr_make(dir);
            make.lines().map(|l| l.split('#').next().unwrap_or("")).find_map(avr::chip_in).map(|c| c.target)
        })
        .map(str::to_owned)
}

/// The clock from `F_CPU = 16000000UL` or `f_cpu = 8000000L`.
fn clock_in(text: &str) -> Option<u32> {
    // The name alone may stand earlier, e.g. in the compiler options.
    let upper = text.to_ascii_uppercase();
    upper.split("F_CPU").skip(1).find_map(|rest| {
        let digits: String = rest.trim_start_matches([' ', '=', ':', '?', '\t']).chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|hz| (31_250..=32_000_000).contains(hz))
    })
}

fn avr_options(dir: &Path, pio: &str, target: &str) -> avr::Options {
    let board = ini(pio, "board").and_then(|b| avr::platformio_board(&b)).filter(|b| b.target == target);
    let mut out = board.map_or_else(|| avr::Options::for_target(target), avr::Board::options);
    if let Some(clock) = ini(pio, "board_build.f_cpu").and_then(|v| clock_in(&format!("F_CPU={v}"))).or_else(|| clock_in(&avr_make(dir))) {
        out.clock = clock;
    }
    out
}

fn clean_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    if project::valid_name(&s) { s } else { format!("p_{s}") }
}

/// Comments in project files are always in English, regardless of the program's language.
pub(crate) const REQUIRES_HINT: &str = "Used components, e.g. nvs_flash. When empty, main can use all of them, any other component only the common ones.";

/// The `CMakeLists.txt` file of a component with separate lists of files and dependencies. Paths are relative to the component directory.
/// Header directories have their own list only when there are subdirectories among them.
pub(crate) fn component_cmake(files: &[PathBuf]) -> String {
    let text = |p: &Path| crate::cmake::quoted(p);
    let list = |items: Vec<String>| items.iter().map(|s| format!("    {s}\n")).collect::<String>();
    let sources = files.iter().filter(|f| is_source(f)).map(|f| text(f)).collect();
    // Parent directories too, because code is sometimes included as “module/file.h”.
    let mut dirs: BTreeSet<&Path> = [Path::new("")].into();
    for f in files.iter().filter(|f| is_header(f)) {
        dirs.extend(f.ancestors().skip(1));
    }
    let (dirs_list, dirs) = if dirs.len() > 1 {
        (format!("set(INCLUDE_DIRS\n{})\n\n", list(dirs.into_iter().map(text).collect())), "${INCLUDE_DIRS}")
    } else {
        (String::new(), "\".\"")
    };
    // For ESP-IDF an empty `REQUIRES` list is the same as none.
    format!(
        "set(SRCS\n{})\n\n{dirs_list}# {}\nset(REQUIRES\n)\n\n\
         idf_component_register(SRCS ${{SRCS}}\n                    INCLUDE_DIRS {dirs}\n                    REQUIRES ${{REQUIRES}})\n",
        list(sources), REQUIRES_HINT,
    )
}

/// A `CMakeLists.txt` file for an existing folder: the sources directly in it, without subfolders.
pub(crate) fn folder_cmake(dir: &Path) -> String {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().into())
        .collect();
    files.sort();
    component_cmake(&files)
}

/// A `CMakeLists.txt` file for the folder of the component `name` in the project `root`: sources and headers also from all subfolders.
pub(crate) fn tree_cmake(root: &Path, name: &str) -> Result<String, String> {
    let mut files = vec![];
    // The paths are relative to the project, so that `main/build` is an ordinary folder and not a build result.
    walk(&root.join(name), root, &mut files)?;
    let hidden = |f: &Path| f.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    let files: Vec<PathBuf> =
        files.iter().filter_map(|f| f.strip_prefix(name).ok()).filter(|f| !hidden(f)).map(Path::to_owned).collect();
    Ok(component_cmake(&files))
}

/// Checks the directory and prepares the import plan. It reads many files, so it works in a thread.
pub fn inspect(from: &Path) -> Result<Plan, String> {
    if !from.is_dir() {
        return Err(tr!("import.not_a_dir", path = from.display()));
    }
    let from = std::fs::canonicalize(from).map(crate::lsp::strip_verbatim).map_err(|e| e.to_string())?;
    let mut all = vec![];
    walk(&from, &from, &mut all)?;
    let exists = |p: &str| from.join(p).exists();
    let cmake = read(&from.join("CMakeLists.txt"));
    let code: String = cmake.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let pio = read(&from.join("platformio.ini"));
    let is_pio = exists("platformio.ini");
    let is_idf = code.contains("tools/cmake/project.cmake") && !is_pio;

    let mut origin = vec![];
    let any_cmake_build = std::fs::read_dir(&from)
        .is_ok_and(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("cmake-build-")));
    for (on, name) in [
        (exists(".idea") || any_cmake_build, "CLion"),
        (exists(".vscode"), "Visual Studio Code"),
        (exists(".vs"), "Visual Studio"),
        (exists(".cproject") || exists(".project"), "Eclipse"),
        (is_pio, "PlatformIO"),
        (is_idf, "ESP-IDF"),
        (!is_idf && !is_pio && !cmake.is_empty(), "CMake"),
    ] {
        if on {
            origin.push(name);
        }
    }

    // Arduino code for ESP chips also includes some of these headers, e.g. <avr/pgmspace.h>.
    let uses_avr = || {
        !ini(&pio, "platform").is_some_and(|p| p.contains("espressif"))
            && all.iter().filter(|f| is_source(f) || is_header(f)).any(|f| read(&from.join(f)).contains("<avr/io.h>"))
    };
    let found = find_target(&from, &pio);
    let known = found.is_some();
    let target = found.or_else(|| uses_avr().then(|| avr::TARGET.into()));
    let mut plan = Plan {
        origin: if origin.is_empty() { tr!("import.plain_code").into() } else { origin.join(", ") },
        name: project::project_name(&code)
            .filter(|n| project::valid_name(n))
            .unwrap_or_else(|| clean_name(&from.file_name().unwrap_or_default().to_string_lossy())),
        target: target.clone().unwrap_or_else(|| "esp32".into()),
        flash_mb: ini(&pio, "board").and_then(|b| esp8266::board_flash(&b)),
        ..Default::default()
    };
    if Family::of_target(&plan.target) == Family::Avr {
        plan.avr = Some(avr_options(&from, &pio, &plan.target));
    }
    if !known {
        plan.warnings.push(tr!("import.unknown_target").into());
    }
    if is_idf {
        plan.files = all.iter().map(|f| (f.clone(), f.clone())).collect();
        if code.contains("..") {
            plan.warnings.push(tr!("import.outside_paths").into());
        }
    } else {
        convert(&from, &all, is_pio, &mut plan)?;
    }

    let text: Vec<String> = all.iter().filter(|f| is_source(f)).map(|f| read(&from.join(f))).collect();
    let arduino = ini(&pio, "framework").is_some_and(|f| f.contains("arduino"))
        || text.iter().any(|t| t.contains("Arduino.h"))
        || all.iter().any(|f| has_ext(f, &["ino"]));
    if arduino {
        plan.warnings.push(if plan.target == esp8266::TARGET { tr!("import.arduino_esp8266") } else if plan.avr.is_some() { tr!("avr.import_arduino") } else { tr!("import.arduino") }.into());
    } else if plan.avr.is_some() {
        if !text.iter().any(|t| t.contains("main(")) {
            plan.warnings.push(tr!("avr.import_no_main").into());
        }
    } else if !text.iter().any(|t| t.contains("app_main")) {
        plan.warnings.push(tr!("import.no_app_main").into());
    }
    if let Some(libs) = ini(&pio, "lib_deps") {
        plan.warnings.push(tr!("import.pio_libs", libs));
    }
    if let Some(flags) = ini(&pio, "build_flags") {
        plan.warnings.push(tr!("import.pio_flags", flags));
    }
    plan.from = from;
    Ok(plan)
}

/// A project without CMake from ESP-IDF: the code goes to `main`, and the CMake files are created anew.
fn convert(from: &Path, all: &[PathBuf], is_pio: bool, plan: &mut Plan) -> Result<(), String> {
    let top = |f: &Path| -> Option<String> {
        let mut c = f.components();
        match (c.next(), c.next()) {
            (Some(Component::Normal(d)), Some(_)) => Some(d.to_string_lossy().into_owned()),
            _ => None,
        }
    };
    let tests = |d: &str| matches!(d, "test" | "tests" | "example" | "examples");
    let keep_main = all.iter().any(|f| is_source(f) && top(f).as_deref() == Some("main"));
    let code_dirs: BTreeSet<String> = all
        .iter()
        .filter(|f| is_source(f) || is_header(f))
        .filter_map(|f| top(f))
        .filter(|d| !matches!(d.as_str(), "main" | "components" | "managed_components") && !tests(d))
        .collect();
    let env_config = all
        .iter()
        .find(|f| is_pio && top(f).is_none() && f.to_string_lossy().starts_with("sdkconfig.") && !f.to_string_lossy().contains("defaults"))
        .filter(|_| !from.join("sdkconfig").exists());

    for f in all {
        let dir = top(f);
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        let to = match dir.as_deref() {
            None if matches!(&*name, "CMakeLists.txt" | "platformio.ini" | "Makefile" | "makefile" | "component.mk") => continue,
            None if Some(f) == env_config => PathBuf::from("sdkconfig"),
            None if !keep_main && (is_source(f) || is_header(f) || has_ext(f, &["ino"])) => Path::new("main").join(f),
            Some(d) if is_pio && (d == "test" || matches!(d, "lib" | "include") && name == "README") => continue,
            Some("src") if !keep_main && code_dirs.contains("src") => {
                if &**f == Path::new("src/CMakeLists.txt") {
                    let t = read(&from.join(f));
                    if ["EMBED_", "target_", "REQUIRES", "LDFRAGMENTS"].iter().any(|w| t.contains(w)) {
                        plan.warnings.push(tr!("import.old_cmake").into());
                        plan.files.push((f.clone(), "main/CMakeLists.old.txt".into()));
                    }
                    continue;
                }
                Path::new("main").join(f.strip_prefix("src").unwrap_or(f))
            }
            Some(d) if !keep_main && code_dirs.contains(d) => {
                // Examples and tests of libraries have their own `app_main` or `main`.
                if f.components().skip(1).any(|c| tests(&c.as_os_str().to_string_lossy())) {
                    continue;
                }
                Path::new("main").join(f)
            }
            _ => f.clone(),
        };
        plan.files.push((f.clone(), to));
    }

    let mut seen = BTreeSet::new();
    if let Some((f, to)) = plan.files.iter().find(|(_, to)| !seen.insert(to.clone())) {
        return Err(tr!("import.file_clash", target = to.display(), file = f.display()));
    }
    // Components without CMake come from the old build system (component.mk).
    let mut parts: BTreeSet<PathBuf> = [PathBuf::from("main")].into();
    parts.extend(plan.files.iter().filter(|(_, f)| f.starts_with("components") && f.components().count() > 2).map(|(_, f)| f.components().take(2).collect()));
    for part in parts {
        let files: Vec<PathBuf> =
            plan.files.iter().filter_map(|(_, f)| f.strip_prefix(&part).ok().map(Path::to_owned)).collect();
        let main = part == Path::new("main");
        if main && !files.iter().any(|f| is_source(f)) {
            return Err(tr!("import.no_sources").into());
        }
        if files.iter().any(|f| f == Path::new("CMakeLists.txt")) || !files.iter().any(|f| is_source(f) || is_header(f)) {
            continue;
        }
        if !main {
            plan.warnings.push(tr!("import.component_cmake", name = part.display()));
        }
        plan.generated.push((part.join("CMakeLists.txt"), component_cmake(&files)));
    }
    plan.generated.push((
        "CMakeLists.txt".into(),
        "cmake_minimum_required(VERSION 3.16)\n\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(main)\n".into(),
    ));
    Ok(())
}

/// Copies the files of the plan to `parent/name` and creates the project file.
pub fn run(plan: &Plan, idf: &Path, parent: &Path, name: &str, target: &str) -> Result<Project, String> {
    let dir = project::new_dir(parent, name)?;
    // Comparison on canonical paths; the project directory itself does not exist yet.
    let real = parent.ancestors().find_map(|p| std::fs::canonicalize(p).ok()).map(crate::lsp::strip_verbatim);
    if real.is_some_and(|p| p.starts_with(&plan.from)) || dir.starts_with(&plan.from) {
        return Err(tr!("import.inside_source").into());
    }
    let existed = dir.exists();
    let flash = || match plan.flash_mb.filter(|_| target == esp8266::TARGET) {
        Some(mb) => esp8266::set_flash(&dir, mb).map_err(|e| tr!("project.create_failed", error = e)),
        None => Ok(()),
    };
    let r = copy(plan, &dir, Family::of_target(target)).and_then(|()| flash()).and_then(|()| project::finish(&dir, idf, name, target)).and_then(|mut p| {
        if p.family() == Family::Avr {
            p.avr = Some(plan.avr.clone().filter(|_| plan.target == target).unwrap_or_else(|| avr::Options::for_target(target)));
            p.save()?;
        }
        Ok(p)
    });
    if r.is_err() && !existed {
        let _ = std::fs::remove_dir_all(&dir);
    }
    r
}

fn copy(plan: &Plan, dir: &Path, family: Family) -> Result<(), String> {
    let write = |to: &Path, data: &[u8]| {
        let to = dir.join(to);
        std::fs::create_dir_all(to.parent().unwrap_or(dir))
            .and_then(|()| std::fs::write(&to, data))
            .map_err(|e| tr!("file.save_failed", file = to.display(), error = e))
    };
    for (from, to) in &plan.files {
        let from = plan.from.join(from);
        let data = std::fs::read(&from).map_err(|e| tr!("file.read_failed", file = from.display(), error = e))?;
        write(to, &data)?;
    }
    plan.generated.iter().try_for_each(|(to, text)| write(to, family.cmake(text.clone()).as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (f, text) in files {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        d
    }

    const ROOT: &str = "include($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(old)\n";
    const MAIN: &str = "void app_main(void) {}\n";

    #[test]
    fn idf_project_is_copied_without_junk() {
        let d = tree(&[
            ("CMakeLists.txt", ROOT),
            ("main/CMakeLists.txt", "idf_component_register(SRCS \"a.c\")"),
            ("main/a.c", MAIN),
            ("components/x/build/x.h", ""),
            ("sdkconfig", "CONFIG_IDF_TARGET=\"esp32c6\"\n"),
            ("partitions.csv", "p"),
            (".idea/x.xml", ""),
            (".git/HEAD", ""),
            ("build/x.bin", ""),
            ("cmake-build-debug/x", ""),
            ("result/CMakeCache.txt", ""),
            (".cproject", ""),
        ]);
        let p = inspect(d.path()).unwrap();
        assert_eq!((p.name.as_str(), p.target.as_str()), ("old", "esp32c6"));
        assert_eq!(p.origin, "CLion, Eclipse, ESP-IDF");
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        let out = tempfile::tempdir().unwrap();
        let new = run(&p, Path::new("/idf"), out.path(), "fresh", "esp32c6").unwrap();
        assert!(read(&new.dir().join("CMakeLists.txt")).contains("project(fresh)"));
        for f in ["main/a.c", "sdkconfig", "partitions.csv", "components/x/build/x.h", "fresh.ccsproj"] {
            assert!(new.dir().join(f).is_file(), "{f}");
        }
        for f in [".idea", ".git", "build", "cmake-build-debug", "result", ".cproject"] {
            assert!(!new.dir().join(f).exists(), "{f}");
        }
        assert!(read(&d.path().join("CMakeLists.txt")).contains("project(old)"));
        assert!(run(&p, Path::new("/idf"), out.path(), "fresh", "esp32").is_err(), "must not overwrite");
        assert!(run(&p, Path::new("/idf"), d.path(), "other", "esp32").is_err(), "inside the source");
        assert!(!d.path().join("other").exists());
    }

    #[test]
    fn platformio_is_converted() {
        let d = tree(&[
            ("platformio.ini", "[env:x]\nboard = esp32-s3-devkitc-1 ; board\nframework = espidf\nlib_deps =\n  foo/bar@1\n  baz\nmonitor_speed = 1\n"),
            ("CMakeLists.txt", ROOT),
            ("src/CMakeLists.txt", "FILE(GLOB_RECURSE s ${CMAKE_SOURCE_DIR}/src/*.*)"),
            ("src/main.c", MAIN),
            ("include/app.h", ""),
            ("lib/led/src/led.c", ""),
            ("lib/led/src/drv/led.h", ""),
            ("lib/led/examples/x.c", "void app_main(void) {}"),
            ("sdkconfig.x", "A"),
            ("test/t.c", ""),
        ]);
        let p = inspect(d.path()).unwrap();
        assert_eq!(p.target, "esp32s3");
        assert_eq!(p.warnings, ["PlatformIO libraries must be added separately: foo/bar@1 baz"]);
        let out = tempfile::tempdir().unwrap();
        let new = run(&p, Path::new("/idf"), out.path(), "fresh", "esp32s3").unwrap();
        let cm = read(&new.dir().join("main/CMakeLists.txt"));
        for s in ["\"main.c\"", "\"lib/led/src/led.c\"", "\"include\"", "\"lib/led/src\"", "\"lib/led/src/drv\"", "\".\""] {
            assert!(cm.contains(s), "{s}\n{cm}");
        }
        assert!(cm.contains("set(INCLUDE_DIRS\n    \".\"\n") && cm.contains("INCLUDE_DIRS ${INCLUDE_DIRS}\n"), "{cm}");
        assert!(!cm.contains("examples") && !new.dir().join("test").exists() && !new.dir().join("src").exists());
        assert!(read(&new.dir().join("CMakeLists.txt")).contains("project(fresh)"));
        assert_eq!(read(&new.dir().join("sdkconfig")), "A");
        assert_eq!(new.open_files, [PathBuf::from("main/main.c")]);
    }

    #[test]
    fn avr_projects_are_recognized() {
        let code = "#include <avr/io.h>\nint main(void) { return 0; }\n";
        type Case<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str, u32, usize);
        let cases: [Case; 4] = [
            (&[("platformio.ini", "[env:x]\nplatform = atmelavr\nboard = uno\n"), ("src/main.c", code)], "atmega328p", "arduino", 16_000_000, 0),
            (&[("platformio.ini", "[env:x]\nplatform = atmelavr\nboard = ATmega8A\nboard_build.f_cpu = 8000000L\n"), ("src/main.c", code)], "atmega8a", "usbasp", 8_000_000, 0),
            (&[("Makefile", "# atmega16\nCFLAGS = -DF_CPU=$(F_CPU)\nMCU = attiny85\nF_CPU = 8000000UL\n"), ("main.c", code)], "attiny85", "usbasp", 8_000_000, 0),
            // The chip is not known, only its family.
            (&[("main.c", code)], "atmega328p", "usbasp", 1_000_000, 1),
        ];
        for (files, target, programmer, clock, warnings) in cases {
            let (from, to) = (tree(files), tempfile::tempdir().unwrap());
            let plan = inspect(from.path()).unwrap();
            assert_eq!((plan.target.as_str(), plan.warnings.len()), (target, warnings), "{:?}", plan.warnings);
            let p = run(&plan, Path::new("/sdk"), to.path(), "a", target).unwrap();
            let o = Project::open(p.dir()).unwrap().avr();
            assert_eq!((o.programmer.as_str(), o.clock), (programmer, clock));
            assert!(read(&p.dir().join("CMakeLists.txt")).contains("$ENV{AVR_SDK_PATH}"));
            assert!(read(&p.dir().join("main/CMakeLists.txt")).contains("avr_component_register(SRCS ${SRCS}"));
        }
        let esp = tree(&[("platformio.ini", "[env:x]\nplatform = espressif32\n"), ("src/main.cpp", "#include <avr/io.h>\n#include <avr/pgmspace.h>\n")]);
        assert_eq!(inspect(esp.path()).unwrap().target, "esp32");
    }

    #[test]
    fn esp8266_board_is_recognized() {
        let d = tree(&[("platformio.ini", "[env:d1]\nplatform = espressif8266\nboard = d1_mini\n"), ("src/main.c", MAIN)]);
        let p = inspect(d.path()).unwrap();
        assert_eq!(p.target, "esp8266");
        let out = tempfile::tempdir().unwrap();
        let defaults = |name: &str, target: &str| read(&run(&p, Path::new("/sdk"), out.path(), name, target).unwrap().dir().join("sdkconfig.defaults"));
        assert!(defaults("a", "esp8266").contains("CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y"));
    }

    #[test]
    fn plain_code_and_bad_folders() {
        let d = tree(&[("a.c", "int main(void) {}"), ("util/u.h", ""), ("data/x.bin", ""), ("CMakeLists.txt", "project(Żółw)\nadd_executable(x a.c)")]);
        let p = inspect(d.path()).unwrap();
        assert!(p.warnings.iter().any(|w| w.contains("app_main")) && p.origin == "CMake");
        let to: Vec<_> = p.files.iter().map(|(_, t)| t.to_str().unwrap()).collect();
        assert_eq!(to, ["main/a.c", "data/x.bin", "main/util/u.h"]);
        assert!(inspect(tree(&[("x.txt", "")]).path()).is_err());
        assert!(inspect(tree(&[("a.c", ""), ("src/a.c", "")]).path()).unwrap_err().contains("Two files"));
        assert!(inspect(Path::new("/missing/directory")).is_err());
    }

    #[test]
    fn component_is_described_with_subfolders() {
        let d = tree(&[
            ("main/main.c", MAIN), ("main/drv/spi/spi.cpp", ""), ("main/drv/spi/spi.h", ""), ("main/build/b.c", ""),
            ("main/only/z.c", ""), ("main/.copy/x.c", ""), ("main/web/index.html", ""), ("other/y.c", ""),
        ]);
        let cm = tree_cmake(d.path(), "main").unwrap();
        assert!(cm.starts_with(
            "set(SRCS\n    \"build/b.c\"\n    \"drv/spi/spi.cpp\"\n    \"main.c\"\n    \"only/z.c\"\n)\n\n\
             set(INCLUDE_DIRS\n    \".\"\n    \"drv\"\n    \"drv/spi\"\n)\n"
        ), "{cm}");
        assert!(tree_cmake(d.path(), "missing").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_loop() {
        let d = tree(&[("src/a.c", MAIN)]);
        std::os::unix::fs::symlink(d.path(), d.path().join("src/loop")).unwrap();
        std::os::unix::fs::symlink("missing", d.path().join("src/broken.c")).unwrap();
        assert_eq!(inspect(d.path()).unwrap().files.len(), 1);
    }

    #[test]
    fn targets_and_names() {
        for (t, want) in [("esp32dev", "esp32"), ("esp32cam", "esp32"), ("seeed_xiao_esp32s3", "esp32s3"), ("esp32-c61-x", "esp32c61")] {
            assert_eq!(target_in(t).as_deref(), Some(want));
        }
        assert_eq!(target_in("nucleo_f401re"), None);
        assert_eq!(clean_name("My prójekt"), "My_pr_jekt");
        assert_eq!(clean_name("3d"), "p_3d");
    }
}
