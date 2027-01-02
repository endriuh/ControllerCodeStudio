//! The ESP8266 family: ESP8266_RTOS_SDK from Espressif, which works like an old version of ESP-IDF.
//!
//! Everything that depends on the age of this SDK is here: its installation and environment, other names of `idf.py` commands, boards.

use crate::idf::{self, Env, Installation};
use crate::settings::write_atomic;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const TARGET: &str = "esp8266";
pub const SDK: &str = "ESP8266_RTOS_SDK";
pub const DOCS: &str = "https://docs.espressif.com/projects/esp8266-rtos-sdk/en/latest/";
/// Speeds of the monitor that the SDK settings know.
pub const MONITOR_BAUDS: [u32; 7] = [9600, 57_600, 74_880, 115_200, 230_400, 921_600, 2_000_000];

const INSTALLER: &str = include_str!("esp8266_install.py");
const SCRIPT: &str = "esp8266_install.py";
const STATE: &str = "ccs-install.json";

/// A board from the list in the new project window. The chip is the same everywhere, only the flash size differs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Board {
    pub name: &'static str,
    pub flash_mb: u32,
}

const fn board(name: &'static str, flash_mb: u32) -> Board {
    Board { name, flash_mb }
}

pub const BOARDS: [Board; 6] = [
    board("D1 mini", 4),
    board("D1 (R1, R2)", 4),
    board("NodeMCU", 4),
    board("ESP-12E, ESP-12F", 4),
    board("ESP-01S", 1),
    board("ESP8266 (2 MB)", 2),
];

/// The flash size of a board from `platformio.ini`; `None` when it is not known for certain.
pub fn board_flash(board: &str) -> Option<u32> {
    match board {
        "d1_mini_lite" | "esp01_1m" => Some(1),
        "d1" | "d1_mini" | "d1_wroom_02" | "nodemcu" | "nodemcuv2" | "esp12e" => Some(4),
        _ => None,
    }
}

/// Writes the flash size to the defaults of a new project, unless the project sets it itself.
pub fn set_flash(dir: &Path, mb: u32) -> std::io::Result<()> {
    let file = dir.join("sdkconfig.defaults");
    let mut text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text?,
    };
    if text.contains("CONFIG_ESPTOOLPY_FLASHSIZE_") {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    std::fs::write(file, format!("{text}CONFIG_ESPTOOLPY_FLASHSIZE_{mb}MB=y\n"))
}

// ---------------------------------------------------------------- installation

pub fn default_root() -> PathBuf {
    idf::default_root().join(TARGET)
}

pub fn is_sdk(dir: &Path) -> bool {
    dir.join("components/esp8266").is_dir()
}

#[derive(Deserialize)]
struct State {
    status: String,
}

/// The folder of an installation made by the program.
pub fn own_root(sdk: &Path) -> Option<&Path> {
    sdk.parent().filter(|r| sdk.ends_with(SDK) && r.join(STATE).is_file())
}

/// The state of an installation made by the program; empty for a directory indicated by the user.
pub fn status(sdk: &Path) -> String {
    let Some(root) = own_root(sdk) else { return String::new() };
    let state = std::fs::read_to_string(root.join(STATE)).ok().and_then(|t| serde_json::from_str::<State>(&t).ok());
    state.map_or_else(|| "in_progress".into(), |s| s.status)
}

pub fn version(sdk: &Path) -> Option<String> {
    if let Some(v) = std::fs::read_to_string(sdk.join("version.txt")).ok().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
        return Some(v);
    }
    let text = std::fs::read_to_string(sdk.join("components/esp8266/include/esp_idf_version.h")).ok()?;
    let get = |key: &str| {
        text.lines().find_map(|l| {
            let mut words = l.split_whitespace();
            (words.next() == Some("#define") && words.next() == Some(key)).then(|| words.next()).flatten()
        })
    };
    Some(format!("v{}.{}.{}", get("ESP_IDF_VERSION_MAJOR")?, get("ESP_IDF_VERSION_MINOR")?, get("ESP_IDF_VERSION_PATCH")?))
}

/// The command that installs or repairs the SDK in the folder `root`. The installer is a Python script kept in the same folder.
pub fn installer(root: &Path) -> Result<Vec<String>, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let python = ["python3", "python"].iter().find_map(|p| idf::find_in(&path, p)).ok_or(tr!("esp8266.no_python"))?;
    let script = root.join(SCRIPT);
    std::fs::create_dir_all(root)
        .and_then(|()| write_atomic(&script, INSTALLER.as_bytes()))
        .map_err(|error| tr!("file.save_failed", file = script.display(), error))?;
    // With `-I` Python does not look for modules in the folder of the script, where the user may have other files.
    Ok([&python, Path::new("-I"), &script, root].map(|p| p.to_string_lossy().into_owned()).into())
}

/// Older versions kept the installer next to the settings.
pub fn remove_old_installer(settings_dir: &Path) {
    let _ = std::fs::remove_file(settings_dir.join(SCRIPT));
}

/// The environment of an installation made by the program. `None` for another directory: that one has its own `export.sh`.
pub fn env(inst: &Installation) -> Option<Env> {
    let root = own_root(&inst.path)?;
    let children = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let tool = |name: &str, bin: &str| {
        let mut found: Vec<_> = children(root.join("tools").join(name)).map(|v| v.join(bin)).filter(|d| d.is_dir()).collect();
        found.sort();
        found.pop()
    };
    let venv = root.join("venv");
    let own = [
        tool("esp-clangd", "esp-clangd/bin"),
        tool("xtensa-lx106-elf", "xtensa-lx106-elf/bin"),
        tool("mconf", ""),
        Some(venv.join(if cfg!(windows) { "Scripts" } else { "bin" })),
        Some(inst.path.join("tools")),
    ];
    let system = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(own.into_iter().flatten().chain(std::env::split_paths(&system))).ok()?;
    let vars = [
        ("PATH", path.to_string_lossy().into_owned()),
        ("IDF_PATH", inst.path.to_string_lossy().into_owned()),
        ("IDF_TOOLS_PATH", root.to_string_lossy().into_owned()),
        ("IDF_PYTHON_ENV_PATH", venv.to_string_lossy().into_owned()),
    ];
    Some(Env { vars: vars.map(|(k, v)| (k.to_owned(), v)).into(), idf: inst.path.clone() })
}

// ---------------------------------------------------------------- project

/// The name of an `idf.py` command in this SDK; `None` when the SDK does not have it.
pub fn command(name: &str) -> Option<&str> {
    Some(match name {
        "partition-table" => "partition_table",
        "partition-table-flash" => "partition_table-flash",
        "erase-flash" => "erase_flash",
        "read-otadata" => "read_otadata",
        "erase-otadata" => "erase_otadata",
        "build" | "flash" | "monitor" | "menuconfig" | "reconfigure" | "clean" | "fullclean" | "app" | "bootloader" | "app-flash"
        | "bootloader-flash" | "size" | "size-components" | "size-files" => name,
        _ => return None,
    })
}

/// The additional `idf.py` arguments without the Release build type. CMake adds `NDEBUG` to it, and this SDK starts the system inside
/// `assert(…)`, so the program would be built without `app_main` and would stay silent. The optimization comes from `sdkconfig` anyway.
/// The type is always given, because CMake remembers the previous one.
pub fn idf_args(args: &str) -> String {
    let mut args = args.to_owned();
    crate::project::set_release_in_args(&mut args, false);
    args
}

/// Sets the speed of the monitor in `sdkconfig`, because `idf.py` of this SDK has no option for it.
pub fn set_monitor_baud(dir: &Path, baud: u32) -> std::io::Result<()> {
    let file = dir.join("sdkconfig");
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        text => text?,
    };
    let new = with_monitor_baud(&text, baud);
    if new == text { Ok(()) } else { write_atomic(&file, new.as_bytes()) }
}

fn with_monitor_baud(sdkconfig: &str, baud: u32) -> String {
    const KEY: &str = "ESPTOOLPY_MONITOR_BAUD";
    if !MONITOR_BAUDS.contains(&baud) {
        return sdkconfig.to_owned();
    }
    let chosen = if baud == 2_000_000 { format!("{KEY}_2MB") } else { format!("{KEY}_{baud}B") };
    let out = crate::partitions::choose(sdkconfig, &chosen, |k| k.starts_with(&format!("{KEY}_")));
    let start = format!("CONFIG_{KEY}=");
    out.lines().map(|l| if l.starts_with(&start) { format!("{start}{baud}\n") } else { format!("{l}\n") }).collect()
}

/// Makes a component like `idf.py create-component`, which this SDK does not have.
pub fn create_component(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let dir = parent.join(name);
    if dir.exists() {
        return Err(tr!("project.not_empty", path = dir.display()));
    }
    let header = format!("#pragma once\n\n#ifdef __cplusplus\nextern \"C\" {{\n#endif\n\nvoid {0}_func(void);\n\n#ifdef __cplusplus\n}}\n#endif\n", name.replace('-', "_"));
    let source = format!("#include \"{name}.h\"\n\nvoid {}_func(void)\n{{\n}}\n", name.replace('-', "_"));
    let cmake = format!("idf_component_register(SRCS \"{name}.c\"\n                    INCLUDE_DIRS \"include\")\n");
    let file = dir.join(format!("{name}.c"));
    std::fs::create_dir_all(dir.join("include"))
        .and_then(|()| std::fs::write(dir.join("include").join(format!("{name}.h")), header))
        .and_then(|()| std::fs::write(&file, source))
        .and_then(|()| std::fs::write(dir.join("CMakeLists.txt"), cmake))
        .map_err(|error| tr!("file.save_failed", file = dir.display(), error))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_is_in_the_installation_folder() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("esp8266");
        let command = installer(&root).unwrap();
        let script = root.join(SCRIPT);
        assert_eq!(command[1..], ["-I".to_owned(), script.display().to_string(), root.display().to_string()]);
        assert_eq!(std::fs::read_to_string(&script).unwrap(), INSTALLER);
        remove_old_installer(&root);
        assert!(!script.exists());
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn own_installation_has_environment_and_state() {
        let t = tempfile::tempdir().unwrap();
        let sdk = t.path().join(SDK);
        write(sdk.join("tools/idf.py"), "");
        write(
            sdk.join("components/esp8266/include/esp_idf_version.h"),
            "#define ESP_IDF_VERSION_MAJOR   3\n#define ESP_IDF_VERSION_MINOR   4\n#define ESP_IDF_VERSION_PATCH   0\n",
        );
        // A directory indicated by the user.
        let found = &idf::scan_root(t.path())[0];
        assert_eq!((found.name.as_str(), found.family(), found.is_finished()), ("v3.4.0", idf::Family::Esp8266, true));
        assert!(env(found).is_none());
        assert_eq!(idf::targets(&sdk), [(TARGET.to_owned(), false)]);

        write(t.path().join(STATE), r#"{"version": "x", "status": "in_progress"}"#);
        write(sdk.join("version.txt"), "v3.4-test\n");
        let gcc = format!("tools/xtensa-lx106-elf/1/xtensa-lx106-elf/bin/xtensa-lx106-elf-gcc{}", idf::EXE);
        write(t.path().join(gcc), "");
        let found = &idf::scan_root(t.path())[0];
        assert!(!found.is_finished() && found.name == "v3.4-test");
        write(t.path().join(STATE), r#"{"version": "x", "status": "finished"}"#);
        let found = &idf::scan_root(t.path())[0];
        let env = idf::load_env(found).unwrap();
        assert!(found.is_finished() && env.has_toolchain(TARGET) && !env.has_python());
        assert!(env.vars.contains(&("IDF_PATH".into(), sdk.display().to_string())));
    }

    #[test]
    fn commands_have_old_names() {
        assert_eq!(command("partition-table-flash"), Some("partition_table-flash"));
        assert_eq!(command("build"), Some("build"));
        for missing in ["set-target", "merge-bin", "efuse-summary", "docs", "diag"] {
            assert_eq!(command(missing), None);
        }
    }

    #[test]
    fn monitor_speed_goes_to_sdkconfig() {
        let text = "CONFIG_ESPTOOLPY_MONITOR_BAUD_74880B=y\n# CONFIG_ESPTOOLPY_MONITOR_BAUD_115200B is not set\n\
                    CONFIG_ESPTOOLPY_MONITOR_BAUD_OTHER_VAL=74880\nCONFIG_ESPTOOLPY_MONITOR_BAUD=74880\n";
        let new = with_monitor_baud(text, 115_200);
        assert_eq!(
            new,
            "# CONFIG_ESPTOOLPY_MONITOR_BAUD_74880B is not set\nCONFIG_ESPTOOLPY_MONITOR_BAUD_115200B=y\n\
             CONFIG_ESPTOOLPY_MONITOR_BAUD_OTHER_VAL=74880\nCONFIG_ESPTOOLPY_MONITOR_BAUD=115200\n"
        );
        assert_eq!(with_monitor_baud(&new, 115_200), new);
        assert_eq!(with_monitor_baud(text, 460_800), text);
    }

    #[test]
    fn release_type_does_not_reach_cmake() {
        for (args, want) in [
            ("", "-DCMAKE_BUILD_TYPE=Debug"),
            ("-DCMAKE_BUILD_TYPE=Release -v", "-DCMAKE_BUILD_TYPE=Debug -v"),
            ("-D CMAKE_BUILD_TYPE=MinSizeRel", "-DCMAKE_BUILD_TYPE=Debug"),
        ] {
            assert_eq!(idf_args(args), want);
        }
    }

    #[test]
    fn flash_size_of_the_board() {
        let t = tempfile::tempdir().unwrap();
        set_flash(t.path(), BOARDS[0].flash_mb).unwrap();
        set_flash(t.path(), 1).unwrap();
        assert_eq!(std::fs::read_to_string(t.path().join("sdkconfig.defaults")).unwrap(), "CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y\n");
    }

    #[test]
    fn component_is_not_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let file = create_component(t.path(), "my-led").unwrap();
        assert!(std::fs::read_to_string(file).unwrap().contains("void my_led_func(void)"));
        assert!(t.path().join("my-led/include/my-led.h").is_file());
        assert!(create_component(t.path(), "my-led").is_err());
    }
}
