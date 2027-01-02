//! Detecting ESP-IDF installations, the build environment and cooperation with EIM.

use crate::{avr, esp8266};
use serde::Deserialize;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const EXE: &str = std::env::consts::EXE_SUFFIX;

/// A fallback list; the proper one comes from the selected ESP-IDF version.
pub const FALLBACK_TARGETS: &[&str] = &[
    "esp32", "esp32s2", "esp32s3", "esp32c2", "esp32c3", "esp32c5", "esp32c6", "esp32c61",
    "esp32h2", "esp32p4",
];

/// A chip family with its own SDK.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Family {
    #[default]
    Esp32,
    Esp8266,
    Avr,
}

impl Family {
    pub const ALL: [Self; 3] = [Self::Esp32, Self::Esp8266, Self::Avr];

    pub fn of_target(target: &str) -> Self {
        match target {
            esp8266::TARGET => Self::Esp8266,
            t if avr::is_target(t) => Self::Avr,
            _ => Self::Esp32,
        }
    }

    pub fn of_sdk(dir: &Path) -> Self {
        if avr::is_sdk(dir) {
            Self::Avr
        } else if esp8266::is_sdk(dir) {
            Self::Esp8266
        } else {
            Self::Esp32
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Esp32 => "ESP32",
            Self::Esp8266 => "ESP8266",
            Self::Avr => "AVR",
        }
    }

    pub fn sdk_name(self) -> &'static str {
        match self {
            Self::Esp32 => "ESP-IDF",
            Self::Esp8266 => "ESP8266 SDK",
            Self::Avr => "AVR SDK",
        }
    }

    /// The chip of a new project.
    pub fn target(self) -> &'static str {
        match self {
            Self::Esp32 => "esp32",
            Self::Esp8266 => esp8266::TARGET,
            Self::Avr => avr::TARGET,
        }
    }

    /// The name of an `idf.py` command in the SDK of this family; `None` when the SDK does not have it.
    pub fn command(self, name: &str) -> Option<&str> {
        match self {
            // Only programmers of AVR chips have these.
            Self::Esp32 => Some(name).filter(|n| !matches!(*n, "fuses" | "eeprom-flash")),
            Self::Esp8266 => esp8266::command(name),
            Self::Avr => avr::command(name),
        }
    }

    /// Whether a project can be moved to a chip of the other family. AVR programs use registers and libraries that ESP chips do not have.
    pub fn compatible(self, other: Self) -> bool {
        (self == Self::Avr) == (other == Self::Avr)
    }

    /// The text of `CMakeLists.txt` for the SDK of this family.
    pub fn cmake(self, text: String) -> String {
        if self == Self::Avr { avr::cmake(&text) } else { text }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    pub name: String,
    /// `IDF_PATH`
    pub path: PathBuf,
    pub tools_path: Option<PathBuf>,
    pub activation: Option<PathBuf>,
    /// The status from EIM, e.g. `finished` or `being_repaired`.
    pub status: String,
}

impl Installation {
    pub fn family(&self) -> Family {
        Family::of_sdk(&self.path)
    }

    pub fn is_managed(&self) -> bool {
        self.activation.is_some()
    }

    /// Whether EIM has finished the installation. The user's own ESP-IDF directories have no status.
    pub fn is_finished(&self) -> bool {
        matches!(self.status.as_str(), "" | "finished")
    }

    /// Whether this is a finished installation of the release `release`, e.g. `v6.1.1`.
    pub fn is_release(&self, release: &str) -> bool {
        // The release is called `v6.0`, and the version read from the ESP-IDF files is `v6.0.0`.
        let full = |v: &str| if !v.contains('-') && v.matches('.').count() == 1 { format!("{v}.0") } else { v.to_owned() };
        self.is_finished() && full(&self.name) == full(release)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EimJson {
    #[serde(default)]
    idf_installed: Vec<EimEntry>,
    eim_path: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EimEntry {
    /// It is missing until the installation ends, also after an interrupted one.
    activation_script: Option<PathBuf>,
    idf_tools_path: Option<PathBuf>,
    name: String,
    path: PathBuf,
    #[serde(default)]
    status: String,
}

pub fn is_idf(dir: &Path) -> bool {
    avr::is_sdk(dir) || dir.join("tools/idf.py").is_file() && dir.join("components").is_dir()
}

/// The “espressif” directory. EIM always keeps its registry and the tools here, also when ESP-IDF is somewhere else.
pub fn default_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("C:\\Espressif")
    } else {
        dirs::home_dir().unwrap_or_default().join(".espressif")
    }
}

/// The directory proposed for a new ESP-IDF version. Versions installed directly in “espressif” stay there together with the next ones,
/// because other programs may use them too.
pub fn install_root() -> PathBuf {
    install_root_in(&default_root())
}

fn install_root_in(espressif: &Path) -> PathBuf {
    let own = espressif.join("esp32");
    let old = |i: &Installation| i.family() == Family::Esp32 && i.path.starts_with(espressif) && !i.path.starts_with(&own);
    if scan_root(espressif).iter().any(old) { espressif.to_owned() } else { own }
}

fn read_eim_json(root: &Path) -> Option<EimJson> {
    [root.join("tools/eim_idf.json"), root.join("eim_idf.json")]
        .iter()
        .find_map(|f| serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok())
}

/// Finds installations in the indicated directory: `espressif` (EIM or the older installer) or the ESP-IDF directory itself.
pub fn scan_root(root: &Path) -> Vec<Installation> {
    let mut out: Vec<Installation> = vec![];
    if let Some(json) = read_eim_json(root) {
        out.extend(json.idf_installed.into_iter().filter(|e| is_idf(&e.path)).map(|e| {
            Installation {
                name: e.name,
                path: e.path,
                activation: e.activation_script.filter(|p| p.is_file()),
                tools_path: e.idf_tools_path,
                status: e.status,
            }
        }));
    }
    let mut found = vec![];
    if is_idf(root) {
        found.push(root.to_owned());
    } else {
        let subdirs = |d: &Path| -> Vec<PathBuf> {
            std::fs::read_dir(d)
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
                .unwrap_or_default()
        };
        for d in subdirs(root) {
            if is_idf(&d) {
                found.push(d);
            } else {
                found.extend(subdirs(&d).into_iter().filter(|p| is_idf(p)));
            }
        }
    }
    found.sort();
    let tools = [root, root.parent().unwrap_or(root)]
        .into_iter()
        .find(|r| r.join("python_env").is_dir())
        .map(Path::to_owned);
    for path in found {
        if out.iter().any(|i| i.path == path) {
            continue;
        }
        out.push(Installation {
            name: version(&path).unwrap_or_else(|| {
                path.file_name().unwrap_or_default().to_string_lossy().into_owned()
            }),
            tools_path: tools.clone(),
            activation: None,
            status: esp8266::status(&path),
            path,
        });
    }
    out
}

pub fn discover(roots: &[PathBuf]) -> Vec<Installation> {
    let mut out: Vec<Installation> = vec![];
    let env_idf = std::env::var_os("IDF_PATH").map(PathBuf::from);
    let main = default_root();
    for root in [&main, &main.join("esp32"), &avr::default_root()].into_iter().chain(roots).chain(env_idf.iter()) {
        for i in scan_root(root) {
            if !out.iter().any(|o| o.path == i.path) {
                out.push(i);
            }
        }
    }
    out
}

pub fn version(idf: &Path) -> Option<String> {
    match Family::of_sdk(idf) {
        Family::Esp32 => {}
        Family::Esp8266 => return esp8266::version(idf),
        Family::Avr => return avr::version(idf),
    }
    let text = std::fs::read_to_string(idf.join("tools/cmake/version.cmake")).ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(&format!("set(IDF_VERSION_{k} "))?.strip_suffix(')'))
            .map(|v| v.trim().to_owned())
    };
    Some(format!("v{}.{}.{}", get("MAJOR")?, get("MINOR")?, get("PATCH")?))
}

/// Chips supported by the given ESP-IDF version; `true` means preliminary support (preview).
pub fn targets(idf: &Path) -> Vec<(String, bool)> {
    match Family::of_sdk(idf) {
        Family::Esp32 => {}
        Family::Esp8266 => return vec![(esp8266::TARGET.into(), false)],
        Family::Avr => return avr::CHIPS.iter().map(|c| (c.target.into(), false)).collect(),
    }
    let text =
        std::fs::read_to_string(idf.join("tools/idf_py_actions/constants.py")).unwrap_or_default();
    let list = |name: &str| -> Vec<String> {
        let Some(at) = text.find(&format!("\n{name} = [")) else { return vec![] };
        let body = &text[at..];
        let body = &body[body.find('[').unwrap_or(0)..body.find(']').unwrap_or(body.len())];
        body.split(['\'', '"'])
            .filter(|s| s.starts_with("esp32"))
            .map(str::to_owned)
            .collect()
    };
    let mut out: Vec<_> = list("SUPPORTED_TARGETS").into_iter().map(|t| (t, false)).collect();
    if out.is_empty() {
        out = FALLBACK_TARGETS.iter().map(|t| (t.to_string(), false)).collect();
    }
    out.extend(list("PREVIEW_TARGETS").into_iter().map(|t| (t, true)));
    out
}

pub fn target_label(target: &str) -> String {
    if target == esp8266::TARGET {
        return Family::Esp8266.name().into();
    }
    if let Some(c) = avr::find_chip(target) {
        return c.name.into();
    }
    match target.strip_prefix("esp32") {
        Some("") => "ESP32".into(),
        Some(rest) => format!("ESP32-{}", rest.to_uppercase()),
        None => target.into(),
    }
}

pub fn is_xtensa(target: &str) -> bool {
    matches!(target, "esp32" | "esp32s2" | "esp32s3")
}

/// Environment variables needed to work with the given ESP-IDF installation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Env {
    pub vars: Vec<(String, String)>,
    pub idf: PathBuf,
}

impl Env {
    pub fn path(&self) -> OsString {
        self.vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .map(|(_, v)| v.into())
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default()
    }

    pub fn find(&self, program: &str) -> Option<PathBuf> {
        find_in(&self.path(), program)
    }

    pub fn has_toolchain(&self, target: &str) -> bool {
        if target == esp8266::TARGET {
            self.find("xtensa-lx106-elf-gcc").is_some()
        } else if avr::is_target(target) {
            self.find("avr-gcc").is_some() && self.find("avrdude").is_some()
        } else if is_xtensa(target) {
            self.find("xtensa-esp-elf-gcc").is_some()
                || self.find(&format!("xtensa-{target}-elf-gcc")).is_some()
        } else {
            self.find("riscv32-esp-elf-gcc").is_some()
        }
    }

    /// Whether the interpreter of the Python environment exists. Without it `idf_py` would end up using the system Python.
    pub fn has_python(&self) -> bool {
        let exe = if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" };
        self.vars
            .iter()
            .find(|(k, _)| k == "IDF_PYTHON_ENV_PATH" || k == avr::PYTHON_ENV)
            .is_none_or(|(_, v)| Path::new(v).join(exe).is_file())
    }

    /// The program and arguments for calling `idf.py` or its AVR counterpart.
    pub fn idf_py(&self) -> Result<Vec<String>, String> {
        let python = self
            .find("python")
            .or_else(|| self.find("python3"))
            .ok_or(tr!("idf.python_not_found"))?;
        Ok(vec![
            python.to_string_lossy().into_owned(),
            self.idf.join(if avr::is_sdk(&self.idf) { avr::TOOL } else { "tools/idf.py" }).to_string_lossy().into_owned(),
        ])
    }
}

/// Recognizes missing or damaged Python packages in the `idf.py` output.
pub fn python_broken(output: &str) -> bool {
    // The console wraps long lines anywhere, so we compare without whitespace.
    let text: String = output.split_whitespace().collect();
    ["pythonvirtualenvironmentusedby\"idf.py\"iscorrupted", "Pythonrequirementsarenotsatisfied"]
        .iter()
        .any(|m| text.contains(m))
}

/// Whether EIM (or `git` and `pip` started by it) ended with a download error.
pub fn download_failed(output: &str) -> bool {
    // Without whitespace, because the console wraps lines. Only the end, because earlier attempts may have succeeded later.
    let text: Vec<char> = output.chars().filter(|c| !c.is_whitespace()).collect();
    let end: String = text[text.len().saturating_sub(2000)..].iter().collect();
    ["errorsendingrequest", "Couldnotresolvehost", "Failedtoestablishanewconnection", "nameresolution"]
        .iter()
        .any(|m| end.contains(m))
}

pub fn find_in(path: &OsString, program: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|d| d.join(format!("{program}{EXE}")))
        .find(|p| p.is_file())
}

/// The command that runs an installer kept as a Python script in the installation folder.
pub(crate) fn python_installer(root: &Path, name: &str, text: &str) -> Result<Vec<String>, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let python = ["python3", "python"].iter().find_map(|p| find_in(&path, p)).ok_or(tr!("esp8266.no_python"))?;
    let script = root.join(name);
    std::fs::create_dir_all(root)
        .and_then(|()| crate::settings::write_atomic(&script, text.as_bytes()))
        .map_err(|error| tr!("file.save_failed", file = script.display(), error))?;
    // With `-I` Python does not look for modules in the folder of the script, where the user may have other files.
    Ok([&python, Path::new("-I"), &script, root].map(|p| p.to_string_lossy().into_owned()).into())
}

/// Reads the environment of an installation. The call takes time (it runs a script), so it works in a thread.
pub fn load_env(inst: &Installation) -> Result<Env, String> {
    if inst.family() == Family::Avr {
        return avr::env(inst);
    }
    if let Some(env) = esp8266::env(inst) {
        return Ok(env);
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    let current: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let mut vars = vec![];
    if let Some(script) = &inst.activation {
        // `-e` only prints the variables; a plain `source` would change the version selected in EIM.
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(script);
            c
        } else {
            let mut c = Command::new("sh");
            c.arg(script);
            c
        };
        let out = run(cmd.arg("-e"))?;
        for line in out.lines() {
            match line.split_once('=') {
                Some(("PATH", v)) => {
                    let old = std::env::var("PATH").unwrap_or_default();
                    vars.push(("PATH".into(), format!("{v}{sep}{old}")));
                }
                Some((k, v)) if k != "SYSTEM_PATH" && !k.is_empty() && !k.contains(' ') => {
                    vars.push((k.into(), v.trim_end().into()));
                }
                _ => {}
            }
        }
    } else {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/d", "/c", "call"]).arg(inst.path.join("export.bat"));
            c.args([">nul", "&&", "set"]);
            c
        } else {
            let mut c = Command::new("bash");
            c.args(["-c", ". \"$1/export.sh\" >&2 && env -0", "bash"]).arg(&inst.path);
            c
        };
        cmd.env_remove("IDF_PYTHON_ENV_PATH").env("IDF_PATH", &inst.path);
        if let Some(t) = &inst.tools_path {
            cmd.env("IDF_TOOLS_PATH", t);
        }
        let out = run(&mut cmd)?;
        let split = if cfg!(windows) { '\n' } else { '\0' };
        for (k, v) in out.split(split).filter_map(|l| l.trim_end_matches('\r').split_once('=')) {
            let same = current.iter().any(|(ck, cv)| ck == k && cv == v);
            if !same && !matches!(k, "_" | "SHLVL" | "PWD" | "OLDPWD") && !k.starts_with("BASH_FUNC") {
                vars.push((k.into(), v.into()));
            }
        }
    }
    if !vars.iter().any(|(k, _)| k == "IDF_PATH") {
        vars.push(("IDF_PATH".into(), inst.path.to_string_lossy().into_owned()));
    }
    Ok(Env { vars, idf: inst.path.clone() })
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| tr!("idf.script_failed", error = e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<_> = err.lines().rev().take(8).collect();
        let tail: Vec<_> = tail.into_iter().rev().collect();
        return Err(tr!("idf.activation_failed", output = tail.join("\n")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// ---------------------------------------------------------------- EIM

/// An ESP-IDF version available for download.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    pub name: String,
    #[serde(default)]
    pub pre_release: bool,
    #[serde(default)]
    pub old: bool,
    #[serde(default)]
    pub supported_targets: Vec<String>,
}

pub(crate) fn http() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(600)))
        .user_agent("ide-client")
        .build()
        .into()
}

/// A description of a network error that is clear without knowing the system messages.
pub(crate) fn http_error(what: &str, e: &ureq::Error) -> String {
    use ureq::Error::{ConnectionFailed, HostNotFound, Io, Timeout};
    match e {
        HostNotFound | ConnectionFailed | Io(_) => {
            tr!("net.offline", what)
        }
        Timeout(_) => tr!("net.timeout", what),
        e => format!("{what}: {e}"),
    }
}

pub fn fetch_releases() -> Result<Vec<Release>, String> {
    let text = http()
        .get("https://dl.espressif.com/dl/esp-idf/idf_versions.json")
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| http_error(tr!("idf.releases_failed"), &e))?;
    parse_releases(&text)
}

pub fn parse_releases(text: &str) -> Result<Vec<Release>, String> {
    #[derive(Deserialize)]
    struct File {
        #[serde(rename = "VERSIONS")]
        versions: Vec<Release>,
    }
    let f: File = serde_json::from_str(text).map_err(|e| tr!("idf.releases_invalid", error = e))?;
    // “latest” and “release-…” are names of documentation branches, not releases.
    Ok(f.versions
        .into_iter()
        .filter(|v| v.name.starts_with('v') && v.name[1..].starts_with(|c: char| c.is_ascii_digit()))
        .collect())
}

/// The folder for EIM downloaded by the program.
pub fn eim_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".eim")
}

/// Searches for `eim`: the copy downloaded by the program to `dir`, the EIM entry, `PATH`.
/// Older versions of the program kept their copy in the settings folder.
pub fn find_eim(dir: &Path, settings_dir: &Path) -> Option<PathBuf> {
    let name = format!("eim{EXE}");
    if let Some(own) = [dir.join(&name), settings_dir.join("eim").join(&name)].into_iter().find(|p| p.is_file()) {
        return Some(own);
    }
    read_eim_json(&default_root())
        .and_then(|j| j.eim_path)
        .filter(|p| p.is_file())
        .or_else(|| find_in(&std::env::var_os("PATH").unwrap_or_default(), "eim"))
}

fn eim_asset() -> Result<&'static str, String> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "eim-cli-linux-x64.zip",
        ("linux", "aarch64") => "eim-cli-linux-aarch64.zip",
        ("linux", "arm") => "eim-cli-linux-armv7.zip",
        ("macos", "x86_64") => "eim-cli-macos-x64.zip",
        ("macos", "aarch64") => "eim-cli-macos-aarch64.zip",
        ("windows", "x86_64") => "eim-cli-windows-x64.exe",
        (os, arch) => return Err(tr!("idf.eim_unsupported", os, arch)),
    })
}

/// Downloads EIM from the official Espressif releases on GitHub to the folder `dir`.
pub fn download_eim(dir: &Path) -> Result<PathBuf, String> {
    let asset = eim_asset()?;
    let url = format!("https://github.com/espressif/idf-im-ui/releases/latest/download/{asset}");
    let mut resp = http().get(&url).call().map_err(|e| http_error(tr!("idf.eim_download_failed"), &e))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(200 << 20)
        .read_to_vec()
        .map_err(|e| http_error(tr!("idf.eim_download_failed"), &e))?;
    let exe = if asset.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| tr!("idf.eim_bad_archive", error = e))?;
        let mut file = zip.by_name("eim").map_err(|e| tr!("idf.eim_not_in_archive", error = e))?;
        let mut buf = vec![];
        file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        buf
    } else {
        bytes
    };
    let path = dir.join(format!("eim{EXE}"));
    save_program(&path, &exe).map_err(|e| tr!("idf.eim_save_failed", error = e))?;
    Ok(path)
}

/// Writes under another name first, so that an interrupted write does not leave a broken program.
fn save_program(path: &Path, content: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let part = path.with_extension("part");
    std::fs::write(&part, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&part, path)
}

/// Whether EIM will install properly in this directory. It writes a path with a space to the activation script incorrectly, so the
/// downloaded version would not work. A relative path would depend on the current directory.
pub fn install_root_ok(root: &Path) -> bool {
    root.is_absolute() && !root.to_string_lossy().contains(char::is_whitespace)
}

/// The command that installs the selected ESP-IDF version.
pub fn eim_install(eim: &Path, version: &str, targets: &[String], root: &Path, dnt: bool) -> Vec<String> {
    let targets = if targets.is_empty() { "all".into() } else { targets.join(",") };
    [
        &*eim.to_string_lossy(), "install", "-n", "true", "-i", version, "-t", &targets, "-p",
        &*root.to_string_lossy(), "--do-not-track", if dnt { "true" } else { "false" },
    ]
    .map(str::to_owned)
    .into()
}

/// The command that repairs an installation (adds the missing tools for all chips).
pub fn eim_fix(eim: &Path, idf: &Path, dnt: bool) -> Vec<String> {
    [
        &*eim.to_string_lossy(), "fix", "-n", "true", "-t", "all", "-p", &*idf.to_string_lossy(),
        "--do-not-track", if dnt { "true" } else { "false" },
    ]
    .map(str::to_owned)
    .into()
}

/// The share in the whole bar: downloading the repository, tools, the Python environment.
const REPO_END: f32 = 0.30;
const TOOLS_END: f32 = 0.85;
const PYTHON_END: f32 = 0.95;

/// The progress of an installation or a repair, read from EIM messages. It never goes back.
#[derive(Clone, Debug, Default)]
pub struct EimProgress {
    /// From 0 to 1.
    pub fraction: f32,
    stage: String,
    tools: usize,
    done: usize,
    /// The fraction at which the tools start.
    tools_start: f32,
    tool: String,
    downloading: bool,
    repo_start: f32,
    last_bar: f32,
}

impl EimProgress {
    pub fn stage(&self) -> &str {
        if self.stage.is_empty() { tr!("eim.preparing") } else { &self.stage }
    }

    fn raise(&mut self, to: f32) {
        self.fraction = self.fraction.max(to);
    }

    fn raise_tool(&mut self, part: f32) {
        let ready = (self.done as f32 + part) / self.tools as f32;
        self.raise(self.tools_start + (TOOLS_END - self.tools_start) * ready.min(1.0));
    }

    /// A step of the ESP8266_RTOS_SDK installer: `==> [2/5] …`, or of the AVR one: `==> [2/4] …`.
    fn script_step(&mut self, line: &str) -> bool {
        let Some((step, _)) = line.trim_start().strip_prefix("==> [").and_then(|l| l.split_once("] ")) else { return false };
        let (start, stage) = match step {
            "1/5" => (0.02, tr!("esp8266.step_sdk")),
            "2/5" => (0.15, tr!("esp8266.step_libraries")),
            "3/5" => (0.45, tr!("esp8266.step_compiler")),
            "4/5" => (0.75, tr!("eim.python")),
            "5/5" => (0.90, tr!("esp8266.step_clangd")),
            "1/4" => (0.02, tr!("esp8266.step_compiler")),
            "2/4" => (0.40, tr!("avr.step_avrdude")),
            "3/4" => (0.50, tr!("eim.python")),
            "4/4" => (0.80, tr!("esp8266.step_clangd")),
            _ => return false,
        };
        self.raise(start);
        self.stage = stage.into();
        true
    }

    /// Accepts one line of output without ANSI codes.
    pub fn feed(&mut self, line: &str) {
        if self.script_step(line) {
            return;
        }
        if let Some(bar) = bar_fraction(line) {
            if self.downloading {
                // The second half of a tool's share is unpacking.
                self.raise_tool(bar * 0.5);
            } else if self.tools == 0 {
                // The repository and the modules have separate bars, and their number is not known in advance: each next one takes half of
                // the remaining space.
                if bar < self.last_bar {
                    self.repo_start = self.fraction;
                }
                self.last_bar = bar;
                self.stage = tr!("eim.downloading_idf").into();
                self.raise(self.repo_start + (REPO_END - self.repo_start) * 0.5 * bar);
            }
            return;
        }
        if let Some((_, rest)) = line.split_once("Filtered to ") {
            if let Some(n) = rest.split(' ').next().and_then(|n| n.parse().ok()).filter(|n| *n > 0) {
                self.tools = n;
                self.done = 0;
                self.raise(0.05);
                self.tools_start = self.fraction;
                self.stage = tr!("eim.checking_tools").into();
            }
            return;
        }
        if self.tools == 0 {
            return;
        }
        let nr = (self.done + 1).min(self.tools);
        // The detected tool version may have several lines, and the name is only in the first one.
        if let Some((name, _)) = line.split_once("Tool '").and_then(|(_, r)| r.split_once('\'')) {
            self.tool = name.into();
        }
        if line.contains("is not installed. Downloading") || line.trim_end().ends_with("Reinstalling...") {
            self.downloading = true;
            self.stage = tr!("eim.downloading_tool", tool = self.tool, total = self.tools, number = nr);
        } else if self.downloading && line.trim_end().ends_with(" verified") {
            self.downloading = false;
            self.raise_tool(0.5);
            self.stage = tr!("eim.extracting_tool", tool = self.tool, total = self.tools, number = nr);
        } else if line.contains("Successfully extracted") || line.contains("is already installed with") {
            self.downloading = false;
            self.done += 1;
            self.raise_tool(0.0);
            self.stage = tr!("eim.checking_tools_count", done = self.done.min(self.tools), total = self.tools);
        } else if line.contains("Python virtual environment") {
            self.raise(TOOLS_END);
            self.stage = tr!("eim.python").into();
        } else if line.contains("Python environment installed") {
            self.raise(PYTHON_END);
            self.stage = tr!("eim.components").into();
        }
    }
}

/// The fill of the text bar `[####>---]`.
fn bar_fraction(line: &str) -> Option<f32> {
    line.split('[').skip(1).filter_map(|s| s.split_once(']')).find_map(|(bar, _)| {
        let ok = bar.len() >= 5 && bar.chars().all(|c| matches!(c, '#' | '>' | '-'));
        ok.then(|| bar.matches('#').count() as f32 / bar.len() as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_installations_stay_in_their_directory() {
        let t = tempfile::tempdir().unwrap();
        let (root, own) = (t.path(), t.path().join("esp32"));
        let add = |dir: &Path, sdk: &str| {
            std::fs::create_dir_all(dir.join("components")).unwrap();
            std::fs::create_dir_all(dir.join("tools")).unwrap();
            std::fs::write(dir.join("tools/idf.py"), sdk).unwrap();
        };
        assert_eq!(install_root_in(root), own);
        add(&own.join("v6.1/esp-idf"), "");
        assert_eq!(install_root_in(root), own);
        add(&root.join("v6.0/esp-idf"), "");
        assert_eq!(install_root_in(root), root);
    }

    #[test]
    fn downloaded_eim_goes_before_the_old_copy() {
        let d = tempfile::tempdir().unwrap();
        let (dir, settings) = (d.path().join(".eim"), d.path().join("cfg"));
        let name = format!("eim{EXE}");
        let old = settings.join("eim").join(&name);
        save_program(&old, b"old").unwrap();
        assert_eq!(find_eim(&dir, &settings), Some(old));
        save_program(&dir.join(&name), b"new").unwrap();
        assert_eq!(find_eim(&dir, &settings), Some(dir.join(&name)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file");
    }

    #[test]
    fn eim_progress_follows_log() {
        let mut p = EimProgress::default();
        let mut last = 0.0;
        let mut feed = |p: &mut EimProgress, l: &str| {
            p.feed(l);
            assert!(p.fraction >= last && p.fraction <= 1.0, "{l}: {}", p.fraction);
            last = p.fraction;
        };
        feed(&mut p, "INFO - All prerequisites are satisfied!");
        assert_eq!((p.fraction, p.stage()), (0.0, "Preparing"));
        feed(&mut p, "INFO - Filtered to 2 tools based on user selection for v6.1.1");
        feed(&mut p, "  [00:00:00] [##########] 0 B/0 B (0.0s)");
        assert_eq!(p.fraction, 0.05);
        feed(&mut p, "INFO - a.tar.gz verified");
        feed(&mut p, "INFO - Tool 'a' is already installed with the correct version: 1");
        assert!((p.fraction - 0.45).abs() < 1e-4);
        feed(&mut p, "INFO - Tool 'gcc' is not installed. Downloading...");
        assert_eq!(p.stage(), "Downloading gcc (2/2)");
        feed(&mut p, "  [00:00:04] [####>-----] 20 MiB/41.05 MiB (0.0s)");
        assert!((p.fraction - 0.53).abs() < 1e-4);
        feed(&mut p, "INFO - gcc.tar.xz verified");
        assert_eq!(p.stage(), "Extracting gcc (2/2)");
        feed(&mut p, "INFO - Successfully extracted gcc.tar.xz to /x");
        assert!((p.fraction - TOOLS_END).abs() < 1e-4);
        p.tools = 3;
        feed(&mut p, "WARN - Tool 'esp-clang' is installed with version 'Unknown version from output: Debian clang version 19.1.7");
        feed(&mut p, "InstalledDir: /usr/bin', but expected '20.1.1'. Reinstalling...");
        assert_eq!(p.stage(), "Downloading esp-clang (3/3)");
        feed(&mut p, "INFO - Successfully extracted clang.tar.xz to /x");
        feed(&mut p, "INFO - Creating Python virtual environment at: /x");
        feed(&mut p, "INFO - Python environment installed");
        assert_eq!(p.fraction, PYTHON_END);
    }

    #[test]
    fn esp8266_progress_follows_steps() {
        let mut p = EimProgress::default();
        for (line, fraction) in [("==> [1/5] SDK", 0.02), ("Receiving objects: 50%", 0.02), ("==> [3/5] Compiler", 0.45), ("==> [2/5] x", 0.45), ("==> [7/5] x", 0.45)] {
            p.feed(line);
            assert_eq!(p.fraction, fraction, "{line}");
        }
    }

    #[test]
    fn eim_progress_of_repository_never_goes_back() {
        let mut p = EimProgress::default();
        p.feed("[#####-----] 1/2");
        p.feed("[##########] 2/2");
        assert!((p.fraction - 0.15).abs() < 1e-4);
        p.feed("[----------] 0/9");
        p.feed("[##########] 9/9");
        assert!(p.fraction > 0.15 && p.fraction < REPO_END);
        assert_eq!(bar_fraction("x [12/345] y [-----]"), Some(0.0));
        assert_eq!(bar_fraction("[00:00:04] a[1]"), None);
    }

    fn make_idf(dir: &Path) {
        std::fs::create_dir_all(dir.join("tools/cmake")).unwrap();
        std::fs::create_dir_all(dir.join("tools/idf_py_actions")).unwrap();
        std::fs::create_dir_all(dir.join("components")).unwrap();
        std::fs::write(dir.join("tools/idf.py"), "").unwrap();
        std::fs::write(
            dir.join("tools/cmake/version.cmake"),
            "set(IDF_VERSION_MAJOR 5)\nset(IDF_VERSION_MINOR 4)\nset(IDF_VERSION_PATCH 2)\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("tools/idf_py_actions/constants.py"),
            "X = 1\nSUPPORTED_TARGETS = ['esp32', 'esp32c3']\nPREVIEW_TARGETS = ['linux', 'esp32h4']\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("export.sh"),
            "echo noise\nexport IDF_X=\"a=b\"\nexport PATH=\"/ccs-test:$PATH\"\n",
        )
        .unwrap();
    }

    #[test]
    fn scans_manual_layouts() {
        let d = tempfile::tempdir().unwrap();
        make_idf(&d.path().join("v5.4.2/esp-idf"));
        let found = scan_root(d.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "v5.4.2");
        assert!(!found[0].is_managed());
        assert_eq!(scan_root(&d.path().join("v5.4.2/esp-idf")).len(), 1);
        assert_eq!(
            targets(&found[0].path),
            [("esp32".into(), false), ("esp32c3".into(), false), ("esp32h4".into(), true)]
        );
    }

    #[test]
    fn interrupted_install_does_not_hide_finished_ones() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (d.path().join("v5.4.1/esp-idf"), d.path().join("v5.4.2/esp-idf"));
        make_idf(&old);
        make_idf(&new);
        let script = d.path().join("activate.sh");
        std::fs::write(&script, "").unwrap();
        std::fs::create_dir(d.path().join("tools")).unwrap();
        // This is how EIM records an installation in progress: without an activation script.
        let json = serde_json::json!({ "idfInstalled": [
            { "name": "v5.4.2", "path": new, "idfToolsPath": d.path(), "status": "in_progress" },
            { "name": "v5.4.1", "path": old, "idfToolsPath": d.path(), "status": "finished", "activationScript": script },
        ]});
        std::fs::write(d.path().join("tools/eim_idf.json"), json.to_string()).unwrap();
        let found = scan_root(d.path());
        assert_eq!(found.len(), 2);
        assert!(!found[0].is_managed() && !found[0].is_finished() && !found[0].is_release("v5.4.2"));
        assert!(found[1].is_managed() && found[1].is_release("v5.4.1"));
    }

    #[cfg(unix)]
    #[test]
    fn network_errors_are_readable() {
        // The `.invalid` domain never exists, so the result does not depend on the connection.
        let e = http().get("https://ccs.invalid/").call().unwrap_err();
        let text = http_error("Cannot download X", &e);
        assert_eq!(text, "Cannot download X: no internet connection. Check the network and try again.");
    }

    #[test]
    fn download_errors_are_detected() {
        let e = "ERROR - Failed to fix IDF installation: Download failed: error sending requ\nest for url (https://x)\n";
        assert!(download_failed(e));
        assert!(!download_failed(&format!("{e}{}\nERROR - No space left on device", "INFO - ok\n".repeat(400))));
        assert!(!download_failed("ą"));
    }

    #[test]
    fn install_root_is_checked() {
        let root = std::env::temp_dir();
        assert!(install_root_ok(&root.join("esp")));
        assert!(install_root_ok(&root.join("esp/.espressif/esp32")));
        assert!(!install_root_ok(&root.join("my versions")));
        assert!(!install_root_ok(Path::new("~/esp")) && !install_root_ok(Path::new("")));
    }

    #[test]
    fn installed_release_is_recognized() {
        let inst = |name: &str, status: &str| Installation {
            name: name.into(),
            path: "/x".into(),
            tools_path: None,
            activation: None,
            status: status.into(),
        };
        assert!(inst("v6.1.1", "finished").is_release("v6.1.1"));
        assert!(inst("v6.0.0", "").is_release("v6.0"));
        assert!(!inst("v6.1.1", "finished").is_release("v6.1"));
        assert!(!inst("v6.1-rc1", "finished").is_release("v6.1"));
        assert!(!inst("v6.1.1", "being_repaired").is_release("v6.1.1"));
    }

    #[test]
    fn broken_python_is_detected() {
        let d = tempfile::tempdir().unwrap();
        let env = |v: Vec<(String, String)>| Env { vars: v, idf: d.path().into() };
        let vars = vec![("IDF_PYTHON_ENV_PATH".to_owned(), d.path().display().to_string())];
        assert!(env(vec![]).has_python());
        assert!(!env(vars.clone()).has_python());
        let exe = d.path().join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(exe, "").unwrap();
        assert!(env(vars).has_python());

        assert!(python_broken("or the python virtual environ\nment used by \"idf.py\" is corrupted."));
        assert!(python_broken("The following Python requirements are not satisfied:\nclick"));
        assert!(!python_broken("main.c:3: error: expected ';'\nninja failed"));
    }

    #[test]
    fn env_from_export_script() {
        let d = tempfile::tempdir().unwrap();
        make_idf(d.path());
        let env = load_env(&scan_root(d.path())[0]).unwrap();
        assert!(env.vars.contains(&("IDF_X".into(), "a=b".into())));
        assert!(env.path().to_string_lossy().starts_with("/ccs-test:"));
        std::fs::write(d.path().join("export.sh"), "echo 'no python' >&2; return 1").unwrap();
        assert!(load_env(&scan_root(d.path())[0]).unwrap_err().contains("no python"));
    }

    #[test]
    fn releases_are_filtered() {
        let r = parse_releases(
            r#"{"VERSIONS":[{"name":"latest"},{"name":"v6.1.1","old":false,"supported_targets":["esp32"]},{"name":"release-v5.0"}]}"#,
        )
        .unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "v6.1.1");
    }

    #[test]
    fn labels() {
        assert_eq!(target_label("esp32"), "ESP32");
        assert_eq!(target_label("esp32c61"), "ESP32-C61");
        assert_eq!(target_label("esp8266"), "ESP8266");
        assert_eq!(target_label("atmega328p"), "ATmega328P");
    }
}
