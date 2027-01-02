//! The `.ccsproj` project file and creating projects from ESP-IDF templates and examples.

use crate::avr;
use crate::idf::Family;
use crate::settings::write_atomic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const EXT: &str = "ccsproj";

/// Project data saved in the `<name>.ccsproj` file in the project directory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub format: u32,
    pub name: String,
    pub target: String,
    /// The ESP-IDF path; `None` means the default installation from the settings.
    pub idf_path: Option<PathBuf>,
    pub port: String,
    /// 0 = the ESP-IDF default.
    pub flash_baud: u32,
    pub monitor_baud: u32,
    /// Additional arguments appended to every `idf.py` call.
    pub idf_args: String,
    /// Files to open for the first time. Later they are in the settings (`workspace.rs`); only older versions saved them here.
    #[serde(skip_serializing)]
    pub open_files: Vec<PathBuf>,
    #[serde(skip_serializing)]
    pub active_file: Option<PathBuf>,
    /// Lines with breakpoints, counted from one, for each file.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// The debugger connection: empty is automatic, `uart` or an OpenOCD probe file.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub debug: String,
    /// The clock and the programmer of an AVR chip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avr: Option<avr::Options>,
    #[serde(skip)]
    pub file: PathBuf,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            format: 1,
            name: String::new(),
            target: "esp32".into(),
            idf_path: None,
            port: String::new(),
            flash_baud: 0,
            monitor_baud: 0,
            idf_args: String::new(),
            open_files: vec![],
            active_file: None,
            breakpoints: BTreeMap::new(),
            debug: String::new(),
            avr: None,
            file: PathBuf::new(),
        }
    }
}

impl Project {
    pub fn dir(&self) -> &Path {
        self.file.parent().unwrap_or(Path::new("."))
    }

    pub fn family(&self) -> Family {
        Family::of_target(&self.target)
    }

    /// The settings of an AVR chip, also when the project file does not have them.
    pub fn avr(&self) -> avr::Options {
        self.avr.clone().unwrap_or_else(|| avr::Options::for_target(&self.target))
    }

    pub fn load(file: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| tr!("file.read_failed", file = file.display(), error = e))?;
        let mut p: Project = serde_json::from_str(&text)
            .map_err(|e| tr!("project.corrupted", file = file.display(), error = e))?;
        p.file = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
        // `idf.py set-target` may have been run outside the IDE.
        if let Some(t) = target_from_sdkconfig(p.dir()) {
            p.target = t;
        }
        Ok(p)
    }

    pub fn save(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if std::fs::read(&self.file).is_ok_and(|old| old == json.as_bytes()) {
            return Ok(());
        }
        write_atomic(&self.file, json.as_bytes())
            .map_err(|e| tr!("file.save_failed", file = self.file.display(), error = e))
    }

    /// Opens a `.ccsproj` file or an ESP-IDF project directory (creating the missing project file).
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_file() {
            return Self::load(path);
        }
        if let Ok(rd) = std::fs::read_dir(path) {
            let mut files: Vec<_> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == EXT) && p.is_file())
                .collect();
            files.sort();
            if let Some(f) = files.first() {
                return Self::load(f);
            }
        }
        let cmake = std::fs::read_to_string(path.join("CMakeLists.txt")).map_err(|_| {
            tr!("project.no_cmake", path = path.display())
        })?;
        let dir = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let name = project_call(&cmake)
            .map(|r| cmake[r].to_owned())
            .filter(|n| valid_name(n))
            .ok_or_else(|| {
                tr!("project.no_project_call", path = path.display())
            })?;
        let p = Project {
            target: target_from_sdkconfig(&dir).unwrap_or_else(|| if avr::is_project(&cmake) { Family::Avr } else { Family::Esp32 }.target().into()),
            file: dir.join(format!("{name}.{EXT}")),
            open_files: main_source(&dir).into_iter().collect(),
            name,
            ..Default::default()
        };
        p.save()?;
        Ok(p)
    }
}

/// The main source file (with `app_main`, and for AVR chips with `main`), relative to the project directory.
pub fn main_source(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir.join("main"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "c" || e == "cpp"))
        .collect();
    files.sort();
    let pick = files
        .iter()
        .find(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("app_main") || t.contains("int main(")))
        .or(files.first())?;
    pick.strip_prefix(dir).ok().map(Path::to_owned)
}

pub fn target_from_sdkconfig(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("sdkconfig")).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("CONFIG_IDF_TARGET=\""))
        .map(|v| v.trim_end_matches('"').to_owned())
}

/// Prepares the project for an SDK of another chip family: the same that `idf.py set-target` does within one SDK.
pub fn forget_configuration(dir: &Path) -> std::io::Result<()> {
    let (config, build) = (dir.join("sdkconfig"), dir.join("build"));
    if config.is_file() {
        std::fs::rename(&config, dir.join("sdkconfig.old"))?;
    }
    if build.join("CMakeCache.txt").is_file() {
        std::fs::remove_dir_all(&build)?;
    }
    Ok(())
}

const BUILD_TYPE: &str = "CMAKE_BUILD_TYPE=";
/// ESP-IDF optimization levels; `true` means Release. The first one of a given mode is the default.
const OPTIMIZATION: [(&str, bool); 6] = [
    ("CONFIG_COMPILER_OPTIMIZATION_DEBUG", false),
    ("CONFIG_COMPILER_OPTIMIZATION_NONE", false),
    ("CONFIG_COMPILER_OPTIMIZATION_SIZE", true),
    ("CONFIG_COMPILER_OPTIMIZATION_PERF", true),
    // ESP8266_RTOS_SDK.
    ("CONFIG_COMPILER_OPTIMIZATION_LEVEL_DEBUG", false),
    ("CONFIG_COMPILER_OPTIMIZATION_LEVEL_RELEASE", true),
];

/// The mode from the additional `idf.py` options: `true` is Release, `false` is Debug.
pub fn release_in_args(args: &str) -> Option<bool> {
    let value = args.split_whitespace().rev().find_map(|a| a.strip_prefix("-D").unwrap_or(a).strip_prefix(BUILD_TYPE))?;
    match value {
        "Release" => Some(true),
        "Debug" => Some(false),
        _ => None,
    }
}

/// Writes the mode to the additional options and leaves the others.
pub fn set_release_in_args(args: &mut String, release: bool) {
    let mut words: Vec<&str> = args.split_whitespace().collect();
    // The notation with a space is two words: `-D CMAKE_BUILD_TYPE=…`.
    while let Some(i) = words.iter().position(|a| a.strip_prefix("-D").unwrap_or(a).starts_with(BUILD_TYPE)) {
        words.remove(i);
        if i > 0 && words[i - 1] == "-D" {
            words.remove(i - 1);
        }
    }
    let own = format!("-D{BUILD_TYPE}{}", if release { "Release" } else { "Debug" });
    words.insert(0, &own);
    *args = words.join(" ");
}

/// The mode resulting from the optimization level in `sdkconfig`.
pub fn release_in_sdkconfig(dir: &Path) -> Option<bool> {
    optimization(&std::fs::read_to_string(dir.join("sdkconfig")).ok()?)
}

fn optimization(text: &str) -> Option<bool> {
    text.lines().find_map(|l| {
        let key = l.strip_suffix("=y")?;
        OPTIMIZATION.iter().find(|(k, _)| *k == key).map(|(_, release)| *release)
    })
}

/// Adjusts the optimization in `sdkconfig` to the mode, because ESP-IDF does not take it from `CMAKE_BUILD_TYPE`. A level that matches the
/// mode, e.g. -O2 chosen in menuconfig for Release, stays unchanged.
pub fn apply_release(dir: &Path, release: bool) -> std::io::Result<()> {
    let file = dir.join("sdkconfig");
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        text => text?,
    };
    if optimization(&text).is_none_or(|now| now == release) {
        return Ok(());
    }
    fn switch(line: &str) -> Option<&str> {
        line.strip_suffix("=y").or_else(|| line.strip_prefix("# ")?.strip_suffix(" is not set"))
    }
    // Each SDK has its own names.
    let known = |key: &str| text.lines().any(|l| switch(l) == Some(key));
    let chosen = OPTIMIZATION.iter().find(|(k, r)| *r == release && known(k)).map(|(k, _)| *k);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let key = switch(line);
        match key.filter(|k| OPTIMIZATION.iter().any(|(o, _)| o == k)) {
            Some(k) if Some(k) == chosen => out += &format!("{k}=y"),
            Some(k) => out += &format!("# {k} is not set"),
            None => out += line,
        }
        out.push('\n');
    }
    crate::settings::write_atomic(&file, out.as_bytes())
}

pub fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

const ROOT_CMAKE: &str =
    "cmake_minimum_required(VERSION 3.16)\n\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(main)\n";

/// The project's main CMake file. A name that CMake would not accept is replaced with `main`.
pub(crate) fn root_cmake(name: &str) -> String {
    ROOT_CMAKE.replace("(main)", &format!("({})", if valid_name(name) { name } else { "main" }))
}

/// The name from the `project()` call in a CMake file.
pub(crate) fn project_name(cmake: &str) -> Option<String> {
    project_call(cmake).map(|r| cmake[r].to_owned())
}

/// The byte range of the name in the `project(name ...)` call of a CMake file (skipping comments).
pub(crate) fn project_call(cmake: &str) -> Option<std::ops::Range<usize>> {
    let mut pos = 0;
    for line in cmake.split_inclusive('\n') {
        let start = pos;
        pos += line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.len() < 8 || !trimmed.is_char_boundary(7) || !trimmed[..7].eq_ignore_ascii_case("project") {
            continue;
        }
        let rest = trimmed[7..].trim_start();
        let Some(args) = rest.strip_prefix('(') else { continue };
        let args_off = start + indent + trimmed.len() - args.len();
        let mut lead = args.len() - args.trim_start().len();
        // The name may be in quotes, which stay when it is replaced.
        let quoted = args[lead..].starts_with('"');
        lead += usize::from(quoted);
        let len = args[lead..]
            .find(|c: char| if quoted { c == '"' } else { c.is_whitespace() || c == ')' })
            .unwrap_or(args.len() - lead);
        return (len > 0).then_some(args_off + lead..args_off + lead + len);
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    TemplateC,
    TemplateCpp,
    /// The path of an example relative to `$IDF_PATH/examples`.
    Example(PathBuf),
}

/// The list of ESP-IDF examples that are complete projects.
pub fn list_examples(idf: &Path) -> Vec<PathBuf> {
    if avr::is_sdk(idf) {
        return avr::list_examples(idf);
    }
    fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
        if std::fs::read_to_string(dir.join("CMakeLists.txt"))
            .is_ok_and(|t| project_call(&t).is_some())
        {
            out.extend(dir.strip_prefix(root).map(Path::to_owned));
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&e.path(), root, out);
            }
        }
    }
    let root = idf.join("examples");
    let mut out = vec![];
    walk(&root, &root, &mut out);
    out.sort();
    out
}

/// Creates a new project in `parent/name`. Unlike in `idf.py create-project`, the main file keeps its name from the template: `main.c` or
/// `main.cpp`.
pub fn create(
    idf: &Path,
    source: &Source,
    parent: &Path,
    name: &str,
    target: &str,
) -> Result<Project, String> {
    let dir = new_dir(parent, name)?;
    if Family::of_target(target) == Family::Avr {
        return create_avr(idf, source, &dir, name, target);
    }
    let from = match source {
        Source::TemplateC => idf.join("tools/templates/sample_project"),
        Source::TemplateCpp => idf.join("tools/templates/sample_project_cpp"),
        Source::Example(rel) => idf.join("examples").join(rel),
    };
    let io = |e: std::io::Error| tr!("project.create_failed", error = e);
    match source {
        // Older ESP-IDF versions (before v5.4) have no C++ template, and ESP8266_RTOS_SDK has none at all.
        Source::TemplateC | Source::TemplateCpp if !from.is_dir() && (*source == Source::TemplateCpp || Family::of_target(target) == Family::Esp8266) => {
            std::fs::create_dir_all(dir.join("main")).map_err(io)?;
            std::fs::write(dir.join("CMakeLists.txt"), ROOT_CMAKE).map_err(io)?;
        }
        _ if !from.is_dir() => return Err(tr!("project.no_template", path = from.display())),
        _ => copy_dir(&from, &dir).map_err(io)?,
    }
    // ESP-IDF templates have an empty `app_main`; the examples stay unchanged.
    let start = "#include <stdio.h>\n\nvoid app_main(void)\n{\n    printf(\"\\tHelloWorld\\n\");\n}\n";
    let main = match source {
        Source::TemplateC => Some(("main.c", start.to_owned())),
        Source::TemplateCpp => Some(("main.cpp", start.replace("void app_main", "extern \"C\" void app_main"))),
        Source::Example(_) => None,
    };
    if let Some((file, text)) = main {
        std::fs::write(dir.join("main").join(file), text).map_err(io)?;
        std::fs::write(dir.join("main/CMakeLists.txt"), crate::import::component_cmake(&[file.into()])).map_err(io)?;
    }
    set_flash_size(&dir, target).map_err(io)?;

    finish(&dir, idf, name, target)
}

/// An AVR project has the same folders, and an example is a single file.
fn create_avr(sdk: &Path, source: &Source, dir: &Path, name: &str, target: &str) -> Result<Project, String> {
    let (file, text) = match source {
        Source::TemplateC => ("main.c", avr::start_code(target)),
        Source::TemplateCpp => ("main.cpp", avr::start_code(target)),
        Source::Example(e) => {
            let file = avr::example(sdk, e);
            ("main.c", std::fs::read_to_string(&file).map_err(|_| tr!("project.no_template", path = file.display()))?)
        }
    };
    let cmake = avr::cmake(&crate::import::component_cmake(&[file.into()]));
    std::fs::create_dir_all(dir.join("main"))
        .and_then(|()| std::fs::write(dir.join("CMakeLists.txt"), avr::cmake(ROOT_CMAKE)))
        .and_then(|()| std::fs::write(dir.join("main/CMakeLists.txt"), cmake))
        .and_then(|()| std::fs::write(dir.join("main").join(file), text))
        .map_err(|e| tr!("project.create_failed", error = e))?;
    finish(dir, sdk, name, target)
}

/// Chips whose modules have at least 4 MB of flash. C2 and H2 sometimes come with 2 MB, and with a size larger than the real one the
/// program does not start, so the other chips stay with the 2 MB from ESP-IDF.
const FLASH_4MB: [&str; 8] = ["esp32", "esp32s2", "esp32s3", "esp32c3", "esp32c5", "esp32c6", "esp32c61", "esp32p4"];

/// Sets 4 MB of flash for the chip `target`, unless the example sets the size itself. The file concerns a single chip, so after the chip
/// is changed the size does not pass to another one.
fn set_flash_size(dir: &Path, target: &str) -> std::io::Result<()> {
    if !FLASH_4MB.contains(&target) {
        return Ok(());
    }
    let read = |file: &Path| match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        text => text.map(Some),
    };
    let common = dir.join("sdkconfig.defaults");
    let own = dir.join(format!("sdkconfig.defaults.{target}"));
    let (common_text, mut text) = (read(&common)?, read(&own)?.unwrap_or_default());
    if [common_text.as_deref().unwrap_or_default(), &text].iter().any(|t| t.contains("CONFIG_ESPTOOLPY_FLASHSIZE_")) {
        return Ok(());
    }
    if common_text.is_none() {
        // Without the common file, even an empty one, ESP-IDF skips the chip files.
        std::fs::write(&common, "")?;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    std::fs::write(own, text + "CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y\n")
}

/// Checks the name and returns the path of the new project directory; an existing one must not be overwritten.
pub(crate) fn new_dir(parent: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err(tr!("project.bad_name").into());
    }
    let dir = std::path::absolute(parent.join(name)).map_err(|e| e.to_string())?;
    if dir.to_string_lossy().contains(char::is_whitespace) {
        return Err(tr!("project.no_spaces").into());
    }
    if std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) || dir.is_file() {
        return Err(tr!("project.not_empty", path = dir.display()));
    }
    Ok(dir)
}

/// Writes the name to CMake and saves the file of the new project.
pub(crate) fn finish(dir: &Path, idf: &Path, name: &str, target: &str) -> Result<Project, String> {
    let io = |e: std::io::Error| tr!("project.create_failed", error = e);
    let cm = dir.join("CMakeLists.txt");
    let mut text = std::fs::read_to_string(&cm).map_err(io)?;
    if let Some(r) = project_call(&text) {
        text.replace_range(r, name);
        std::fs::write(&cm, text).map_err(io)?;
    }
    let p = Project {
        name: name.into(),
        target: target.into(),
        idf_path: Some(idf.to_owned()),
        open_files: main_source(dir).into_iter().collect(),
        file: dir.join(format!("{name}.{EXT}")),
        ..Default::default()
    };
    p.save()?;
    Ok(p)
}

/// Copies the file data (without permissions, because ESP-IDF files may be read-only).
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        if name == "build" || name == "sdkconfig" || name == "managed_components" {
            continue;
        }
        let dst = to.join(&name);
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst)?;
        } else {
            std::fs::write(dst, std::fs::read(e.path())?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_idf() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("tools/templates/sample_project/main");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("main.c"), "void app_main(void)\n{\n}\n").unwrap();
        std::fs::write(t.join("CMakeLists.txt"), "idf_component_register(SRCS \"main.c\")").unwrap();
        std::fs::write(
            t.join("../CMakeLists.txt"),
            "# project(not)\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(main)\n",
        )
        .unwrap();
        d
    }

    #[test]
    fn creates_and_reopens_c_project() {
        let idf = fake_idf();
        let out = tempfile::tempdir().unwrap();
        let p = create(idf.path(), &Source::TemplateC, out.path(), "blinking", "esp32s3").unwrap();
        let cm = std::fs::read_to_string(p.dir().join("CMakeLists.txt")).unwrap();
        assert!(cm.contains("project(blinking)") && cm.contains("# project(not)"));
        let main = std::fs::read_to_string(p.dir().join("main/main.c")).unwrap();
        assert_eq!(main, "#include <stdio.h>\n\nvoid app_main(void)\n{\n    printf(\"\\tHelloWorld\\n\");\n}\n");
        assert!(!p.dir().join(".gitignore").exists(), "the project is not a repository");
        let sub = std::fs::read_to_string(p.dir().join("main/CMakeLists.txt")).unwrap();
        assert_eq!(
            sub.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n"),
            "set(SRCS\n    \"main.c\"\n)\n\nset(REQUIRES\n)\n\n\
             idf_component_register(SRCS ${SRCS}\n                    INCLUDE_DIRS \".\"\n                    REQUIRES ${REQUIRES})"
        );
        assert_eq!(p.open_files, [PathBuf::from("main/main.c")]);
        // The open files do not go to the project file.
        assert_eq!(Project::open(p.dir()).unwrap(), Project { open_files: vec![], ..p });
        // The second time an existing project must not be overwritten.
        assert!(create(idf.path(), &Source::TemplateC, out.path(), "blinking", "esp32").is_err());
    }

    #[test]
    fn name_from_project_call() {
        for (text, name) in [
            ("project(a)", "a"),
            ("PROJECT( b C CXX)", "b"),
            ("# project(x)\nproject(\n", ""),
            ("project(\"c-1\")", "c-1"),
            ("project( \"d\" C)", "d"),
        ] {
            assert_eq!(project_name(text).unwrap_or_default(), name, "{text}");
        }
        let mut text = "project(\"old\")\n".to_owned();
        text.replace_range(project_call(&text).unwrap(), "new");
        assert_eq!(text, "project(\"new\")\n");
    }

    #[test]
    fn build_mode_in_args() {
        for (args, mode, release, debug) in [
            ("", None, "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_BUILD_TYPE=Debug"),
            ("--ccache", None, "-DCMAKE_BUILD_TYPE=Release --ccache", "-DCMAKE_BUILD_TYPE=Debug --ccache"),
            ("-v -DCMAKE_BUILD_TYPE=Debug -DX=1", Some(false), "-DCMAKE_BUILD_TYPE=Release -v -DX=1", "-DCMAKE_BUILD_TYPE=Debug -v -DX=1"),
            ("-D CMAKE_BUILD_TYPE=Release -v", Some(true), "-DCMAKE_BUILD_TYPE=Release -v", "-DCMAKE_BUILD_TYPE=Debug -v"),
            ("-DCMAKE_BUILD_TYPE=MinSizeRel", None, "-DCMAKE_BUILD_TYPE=Release", "-DCMAKE_BUILD_TYPE=Debug"),
        ] {
            assert_eq!(release_in_args(args), mode, "{args}");
            for (on, expected) in [(true, release), (false, debug)] {
                let mut now = args.to_owned();
                set_release_in_args(&mut now, on);
                assert_eq!(now, expected);
            }
        }
    }

    #[test]
    fn build_mode_in_sdkconfig() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sdkconfig");
        apply_release(d.path(), true).unwrap();
        assert!(!file.exists());
        let text = |on: &str| {
            let line = |k: &str| if k == on { format!("CONFIG_COMPILER_OPTIMIZATION_{k}=y\n") } else { format!("# CONFIG_COMPILER_OPTIMIZATION_{k} is not set\n") };
            format!("CONFIG_A=y\n{}{}{}{}CONFIG_COMPILER_OPTIMIZATION_ASSERTIONS_ENABLE=y\n", line("DEBUG"), line("SIZE"), line("PERF"), line("NONE"))
        };
        for (before, release, after) in [
            ("DEBUG", true, "SIZE"), ("NONE", true, "SIZE"), ("PERF", true, "PERF"), ("SIZE", false, "DEBUG"), ("NONE", false, "NONE"),
        ] {
            std::fs::write(&file, text(before)).unwrap();
            apply_release(d.path(), release).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text(after), "{before} {release}");
            assert_eq!(release_in_sdkconfig(d.path()), Some(release));
        }
    }

    #[test]
    fn build_mode_in_old_sdkconfig() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sdkconfig");
        let (debug, release) = ("CONFIG_COMPILER_OPTIMIZATION_LEVEL_DEBUG", "CONFIG_COMPILER_OPTIMIZATION_LEVEL_RELEASE");
        std::fs::write(&file, format!("{debug}=y\n# {release} is not set\n")).unwrap();
        apply_release(d.path(), true).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("# {debug} is not set\n{release}=y\n"));
        assert_eq!(release_in_sdkconfig(d.path()), Some(true));
    }

    #[test]
    fn esp8266_project_needs_no_template() {
        let (sdk, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (source, file) in [(Source::TemplateC, "main/main.c"), (Source::TemplateCpp, "main/main.cpp")] {
            let p = create(sdk.path(), &source, out.path(), &file[file.len() - 3..].replace('.', "_"), "esp8266").unwrap();
            assert!(p.dir().join(file).is_file() && p.dir().join("CMakeLists.txt").is_file());
        }
    }

    #[test]
    fn flash_size_fits_target() {
        let size = "CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y\n";
        let own = "CONFIG_ESPTOOLPY_FLASHSIZE_8MB=y\n";
        // The chip, and the contents of the common file and the chip file before and after the change.
        for (target, before, after) in [
            ("esp32", [None, None], [Some(String::new()), Some(size.to_owned())]),
            ("esp32s3", [Some("CONFIG_A=y"), Some("CONFIG_B=y")], [Some("CONFIG_A=y".to_owned()), Some(format!("CONFIG_B=y\n{size}"))]),
            ("esp32s3", [Some(own), None], [Some(own.to_owned()), None]),
            ("esp32s3", [None, Some(own)], [None, Some(own.to_owned())]),
            ("esp32c2", [None, None], [None, None]),
            ("esp32h2", [None, None], [None, None]),
        ] {
            let d = tempfile::tempdir().unwrap();
            let files = [d.path().join("sdkconfig.defaults"), d.path().join(format!("sdkconfig.defaults.{target}"))];
            for (f, text) in files.iter().zip(before) {
                if let Some(t) = text {
                    std::fs::write(f, t).unwrap();
                }
            }
            set_flash_size(d.path(), target).unwrap();
            let now = files.each_ref().map(|f| std::fs::read_to_string(f).ok());
            assert_eq!(now, after, "{target} {before:?}");
        }
    }

    const CPP: &str = "#include <stdio.h>\n\nextern \"C\" void app_main(void)\n{\n    printf(\"\\tHelloWorld\\n\");\n}\n";

    /// The main file does not take over the project name.
    #[test]
    fn cpp_project_keeps_main_cpp() {
        let idf = fake_idf();
        let t = idf.path().join("tools/templates/sample_project_cpp");
        std::fs::create_dir_all(t.join("main")).unwrap();
        std::fs::write(t.join("CMakeLists.txt"), "project(main)\n").unwrap();
        std::fs::write(t.join("main/CMakeLists.txt"), "idf_component_register(SRCS \"main.cpp\")").unwrap();
        std::fs::write(t.join("main/main.cpp"), "extern \"C\" void app_main(void)\n{\n}\n").unwrap();
        let out = tempfile::tempdir().unwrap();
        let p = create(idf.path(), &Source::TemplateCpp, out.path(), "Example", "esp32").unwrap();
        assert_eq!(p.open_files, [PathBuf::from("main/main.cpp")]);
        assert!(!p.dir().join("main/Example.cpp").exists());
        assert_eq!(std::fs::read_to_string(p.dir().join("main/main.cpp")).unwrap(), CPP);
        let sub = std::fs::read_to_string(p.dir().join("main/CMakeLists.txt")).unwrap();
        assert!(sub.contains("\"main.cpp\""));
    }

    #[test]
    fn cpp_fallback_for_old_idf() {
        let idf = fake_idf();
        let out = tempfile::tempdir().unwrap();
        let p = create(idf.path(), &Source::TemplateCpp, out.path(), "x", "esp32").unwrap();
        assert_eq!(std::fs::read_to_string(p.dir().join("main/main.cpp")).unwrap(), CPP);
    }

    #[test]
    fn opens_plain_idf_folder_and_reads_target() {
        let d = tempfile::tempdir().unwrap();
        assert!(Project::open(d.path()).is_err());
        std::fs::write(d.path().join("CMakeLists.txt"), "  PROJECT ( foo VERSION 1)").unwrap();
        std::fs::write(d.path().join("sdkconfig"), "# x\nCONFIG_IDF_TARGET=\"esp32c3\"\n").unwrap();
        let p = Project::open(d.path()).unwrap();
        assert_eq!((p.name.as_str(), p.target.as_str()), ("foo", "esp32c3"));
        assert!(d.path().join("foo.ccsproj").exists());
    }

    #[test]
    fn names() {
        assert!(valid_name("a_1-b"));
        for bad in ["", "1a", "a b", "../x", "żółw"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
