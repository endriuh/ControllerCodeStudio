//! Global program settings (shared by all projects).

use crate::ai::AiSettings;
use crate::fonts::Font;
use crate::highlight::Colors;
use crate::naming::Warnings;
use crate::shortcuts::Shortcuts;
use crate::style::CodeStyle;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentProject {
    pub name: String,
    /// The path of the `.ccsproj` file.
    pub path: PathBuf,
    /// The time of the last opening (seconds of the Unix epoch).
    pub opened: u64,
    /// The chip; empty in files from older versions, which knew only the ESP32 family.
    #[serde(default)]
    pub target: String,
}

/// Bottom panel tabs checked in the “View” menu.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelTabs {
    pub cmake: bool,
    pub terminal: bool,
    pub problems: bool,
    pub symbols: bool,
    pub ai: bool,
}

impl Default for PanelTabs {
    fn default() -> Self {
        Self { cmake: true, terminal: true, problems: true, symbols: true, ai: false }
    }
}

/// The look of the “Terminal” and “AI” tabs; the other consoles have `console_font_size`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    pub font: Font,
    pub font_size: f32,
    /// The shade of gray of the background, from 0 (black). `None` means the default one: [`Self::BACKGROUND`], and in the light theme a light one.
    pub background: Option<u8>,
    /// The color of ordinary text (RGB). `None` means the default one: white, and black on the light background of the light theme.
    pub text: Option<[u8; 3]>,
}

impl TerminalSettings {
    /// 95% of the way from light gray (192) to black.
    pub const BACKGROUND: u8 = 10;
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self { font: Font::default(), font_size: 10.0, background: None, text: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub recent: Vec<RecentProject>,
    /// Icon colors chosen by the user (RGB), by `.ccsproj` file. Separate from the list, so that they survive removing the project from
    /// it.
    pub icon_colors: BTreeMap<PathBuf, [u8; 3]>,
    /// “espressif” directories (or ESP-IDF itself) indicated manually by the user.
    pub idf_roots: Vec<PathBuf>,
    /// The default ESP-IDF for new projects.
    pub default_idf: Option<PathBuf>,
    /// The default ESP8266_RTOS_SDK.
    pub default_esp8266: Option<PathBuf>,
    pub default_avr: Option<PathBuf>,
    /// The folder suggested for new and imported projects.
    pub projects_dir: PathBuf,
    /// The language code, i.e. the name of the `.ccsl` file. Files from older versions do not have this field, and that program was in
    /// Polish.
    #[serde(default = "old_language")]
    pub language: String,
    pub dark: bool,
    pub font_size: f32,
    pub console_font_size: f32,
    pub autosave: bool,
    pub autosave_ms: u64,
    pub background_index: bool,
    /// The `--do-not-track` option passed to EIM.
    pub eim_do_not_track: bool,
    /// Whether the bottom panel and the file tree were last expanded.
    pub show_bottom: bool,
    pub show_tree: bool,
    pub panel_tabs: PanelTabs,
    /// Whether the file tree shows hidden files (names starting with a dot).
    pub show_hidden: bool,
    /// “Match case” and “Whole words” in the “Search” tab.
    pub search_case: bool,
    pub search_word: bool,
    /// Time at the lines of the serial monitor.
    pub monitor_time: bool,
    /// Panel sizes chosen by the user.
    pub bottom_height: f32,
    pub tree_width: f32,
    /// The height of the console on the start screen.
    pub start_console_height: f32,
    /// Whether the user left this console expanded.
    pub show_start_console: bool,
    pub colors: Colors,
    pub style: CodeStyle,
    pub warnings: Warnings,
    pub shortcuts: Shortcuts,
    pub terminal: TerminalSettings,
    pub ai: AiSettings,
    /// The directory the settings were loaded from.
    #[serde(skip)]
    pub dir: PathBuf,
}

fn old_language() -> String {
    "pl".into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            recent: vec![],
            icon_colors: BTreeMap::new(),
            idf_roots: vec![],
            default_idf: None,
            default_esp8266: None,
            default_avr: None,
            projects_dir: dirs::home_dir().unwrap_or_default().join("ControllerCodeStudio"),
            language: crate::lang::DEFAULT.into(),
            dark: true,
            font_size: 14.0,
            console_font_size: 9.0,
            autosave: true,
            autosave_ms: 1000,
            background_index: true,
            eim_do_not_track: true,
            show_bottom: true,
            show_tree: true,
            panel_tabs: PanelTabs::default(),
            show_hidden: false,
            search_case: true,
            search_word: false,
            monitor_time: false,
            bottom_height: 250.0,
            tree_width: 230.0,
            start_console_height: 280.0,
            show_start_console: true,
            colors: Colors::default(),
            style: CodeStyle::default(),
            warnings: Warnings::default(),
            shortcuts: Shortcuts::default(),
            terminal: TerminalSettings::default(),
            ai: AiSettings::default(),
            dir: PathBuf::new(),
        }
    }
}

impl Settings {
    pub fn default_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ControllerCodeStudio")
    }

    /// Loads the settings. A damaged file is put aside and not overwritten.
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("settings.json");
        let mut s: Settings = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                let _ = std::fs::rename(&file, dir.join("settings.json.damaged"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        s.dir = dir.to_owned();
        s.style.normalize();
        s.font_size = s.font_size.clamp(8.0, 40.0);
        s.console_font_size = s.console_font_size.clamp(7.0, 40.0);
        s.terminal.font.update_name();
        s.terminal.font_size = s.terminal.font_size.clamp(7.0, 40.0);
        s.bottom_height = s.bottom_height.clamp(100.0, 4000.0);
        s.tree_width = s.tree_width.clamp(100.0, 4000.0);
        s.start_console_height = s.start_console_height.clamp(120.0, 4000.0);
        // The settings window shows full seconds, from 1 to 10; older versions allowed other values.
        s.autosave_ms = (s.autosave_ms.clamp(1000, 10_000) + 500) / 1000 * 1000;
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_atomic(
            &self.dir.join("settings.json"),
            serde_json::to_string_pretty(self)?.as_bytes(),
        )
    }

    pub fn add_recent(&mut self, name: &str, path: &Path) {
        self.recent.retain(|r| r.path != path);
        let opened = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.recent.insert(
            0,
            RecentProject { name: name.into(), path: path.into(), opened, target: String::new() },
        );
        self.recent.truncate(MAX_RECENT);
    }

    /// Corrects the paths after renaming the project with the `.ccsproj` file `old`.
    pub fn project_moved(&mut self, old: &Path, new: &crate::project::Project) {
        let from = old.parent().unwrap_or(Path::new("."));
        let fix = |p: &mut PathBuf| {
            if p == old {
                p.clone_from(&new.file);
            } else {
                crate::rename_project::rebase(p, from, new.dir());
            }
        };
        self.recent.iter_mut().filter(|r| r.path == old).for_each(|r| r.name.clone_from(&new.name));
        self.recent.iter_mut().for_each(|r| fix(&mut r.path));
        self.icon_colors = std::mem::take(&mut self.icon_colors)
            .into_iter()
            .map(|(mut path, color)| {
                fix(&mut path);
                (path, color)
            })
            .collect();
        self.idf_roots.iter_mut().chain(&mut self.default_idf).chain(&mut self.default_esp8266).chain(&mut self.default_avr).for_each(fix);
        fix(&mut self.projects_dir);
    }
}

/// Saving through a temporary file and `rename`, so that a crash while saving does not destroy the file. Symbolic links and the
/// permissions of the target file are preserved.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let tmp = target.with_file_name(format!(".{name}.ccs-tmp"));
    let result = (|| {
        std::fs::write(&tmp, data)?;
        if let Ok(meta) = std::fs::metadata(&target) {
            if meta.permissions().readonly() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    tr!("file.readonly"),
                ));
            }
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_is_deduplicated_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::load(dir.path());
        assert_eq!(s.language, "en");
        s.add_recent("a", Path::new("/a"));
        s.add_recent("b", Path::new("/b"));
        s.add_recent("a", Path::new("/a"));
        s.save().unwrap();
        let s = Settings::load(dir.path());
        let names: Vec<_> = s.recent.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn autosave_delay_is_in_whole_seconds() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::default().autosave_ms, 1000);
        for (saved, loaded) in [(200, 1000), (1000, 1000), (2400, 2000), (2500, 3000), (10_000, 10_000), (60_000, 10_000)] {
            std::fs::write(dir.path().join("settings.json"), format!(r#"{{"autosave_ms": {saved}}}"#)).unwrap();
            assert_eq!(Settings::load(dir.path()).autosave_ms, loaded, "{saved}");
        }
    }

    #[test]
    fn console_font_defaults_and_is_limited() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        // A file from an older version does not have this field.
        std::fs::write(&file, r#"{"font_size": 20.0}"#).unwrap();
        let s = Settings::load(dir.path());
        assert_eq!((s.font_size, s.console_font_size), (20.0, 9.0));
        assert_eq!(s.language, "pl");
        std::fs::write(&file, r#"{"console_font_size": 0.0}"#).unwrap();
        assert_eq!(Settings::load(dir.path()).console_font_size, 7.0);
    }

    #[test]
    fn broken_settings_are_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), "{broken").unwrap();
        assert!(Settings::load(dir.path()).recent.is_empty());
        assert!(dir.path().join("settings.json.damaged").exists());
    }
}
