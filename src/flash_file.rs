//! Flashing a chosen `.bin` file without building the project.

use crate::app::{App, Pick};
use crate::dialogs::title;
use crate::avr;
use crate::esp8266;
use crate::icons::Icon;
use crate::idf::{Env, Family, target_label};
use crate::partitions::Places;
use crate::text_menu::text_field;
use egui::{Align, Button, Color32, Grid, Layout, RichText, TextEdit, Ui};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Where ESP-IDF puts the program and the partition table when the project does not say otherwise.
const APP: u32 = 0x10000;
const TABLE: u32 = 0x8000;
/// Flash is erased in whole sectors.
const SECTOR: u32 = 0x1000;
/// Where the bootloader can begin in a whole flash image, depending on the chip.
const BOOTLOADERS: [usize; 3] = [0, 0x1000, 0x2000];
/// The program description follows the headers of the image and of its first segment.
const DESCRIPTION: std::ops::Range<usize> = 32..36;
const DESCRIBED: [u8; 4] = [0x32, 0x54, 0xCD, 0xAB];

/// The chip numbers from image headers: `esp_chip_id_t` in ESP-IDF and `IMAGE_CHIP_ID` in esptool.
const CHIPS: [(u16, &str); 14] = [
    (0, "esp32"),
    (2, "esp32s2"),
    (5, "esp32c3"),
    (9, "esp32s3"),
    (12, "esp32c2"),
    (13, "esp32c6"),
    (16, "esp32h2"),
    (18, "esp32p4"),
    (20, "esp32c61"),
    (23, "esp32c5"),
    (25, "esp32h21"),
    (28, "esp32h4"),
    (31, "esp32e22"),
    (32, "esp32s31"),
];

/// Runs two commands in one console, the second one only after the first one succeeds. The first argument is the length of the first command.
const IN_TURN: &str = "import subprocess, sys; n = int(sys.argv[1]) + 2; \
                       sys.exit(subprocess.call(sys.argv[2:n]) or subprocess.call(sys.argv[n:]))";

#[derive(Deserialize)]
struct Part {
    offset: String,
    file: PathBuf,
}

type Parts = HashMap<String, serde_json::Value>;

/// The description of the last build.
fn parts(project: &Path) -> Parts {
    let text = std::fs::read_to_string(project.join("build/flasher_args.json"));
    text.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn part(parts: &Parts, name: &str) -> Option<Part> {
    Part::deserialize(parts.get(name)?).ok()
}

/// The program file from the last build, if it still exists.
pub fn built_app(project: &Path) -> Option<PathBuf> {
    let esp = part(&parts(project), "app").map(|p| project.join("build").join(p.file));
    esp.or_else(|| avr::built_app(project)).filter(|f| f.is_file())
}

/// What the last build made and where it goes in flash. Before the first build the configuration of the project gives the addresses.
#[derive(Default)]
pub struct Built {
    app_at: Option<u32>,
    table_at: Option<u32>,
    bootloader_at: Option<u32>,
    /// All files written to the board after the build.
    files: Vec<(PathBuf, u32)>,
}

impl Built {
    /// `sdk` is the folder of the SDK, which has the ready-made partition tables.
    pub fn read(project: &Path, sdk: Option<&Path>) -> Self {
        let (build, parts) = (project.join("build"), parts(project));
        let part = |name| part(&parts, name);
        let app = part("app");
        let files: HashMap<String, PathBuf> = parts.get("flash_files").and_then(|f| HashMap::deserialize(f).ok()).unwrap_or_default();
        let planned_at = Places::read(project, sdk);
        let planned = |at: Option<u64>| at.and_then(|a| a.try_into().ok());
        Self {
            files: files.into_iter().filter_map(|(at, file)| Some((build.join(file).canonicalize().ok()?, address(&at)?))).collect(),
            bootloader_at: part("bootloader").and_then(|p| address(&p.offset)).or_else(|| planned(planned_at.bootloader)),
            app_at: app.as_ref().and_then(|p| address(&p.offset)).or_else(|| planned(planned_at.app)),
            // The second name comes from ESP8266_RTOS_SDK.
            table_at: part("partition-table").or_else(|| part("partition_table")).and_then(|p| address(&p.offset)).or_else(|| planned(planned_at.table)),
        }
    }

    /// The right address for the file, if it is certain.
    fn address_of(&self, file: &Path, content: Content, family: Family) -> Option<u32> {
        let listed = file.canonicalize().ok().and_then(|f| self.files.iter().find(|(path, _)| *path == f));
        listed.map(|(_, at)| *at).or_else(|| match content {
            Content::App => Some(self.app_at.unwrap_or(APP)),
            Content::Full => Some(0),
            Content::Table => Some(self.table_at.unwrap_or(TABLE)),
            Content::Bootloader => self.bootloader_at.or((family == Family::Esp8266).then_some(0)),
            Content::Unknown => None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Content {
    /// Only the program: it needs a bootloader and a partition table that are already on the board.
    App,
    /// The bootloader, the partition table and the program in one file, e.g. from `merge-bin`.
    Full,
    Bootloader,
    Table,
    Unknown,
}

/// The chip for which the file was built.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Chip {
    Target(&'static str),
    /// A number that is not in `CHIPS`.
    Number(u16),
}

impl Chip {
    /// Reads the chip from the beginning of a program or a bootloader.
    fn of_image(data: &[u8]) -> Option<Self> {
        if data.first() != Some(&0xE9) {
            return None;
        }
        let described = data.get(DESCRIPTION) == Some(&DESCRIBED);
        let entry = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
        let segments = (1..=16).contains(&data[1]);
        // The ESP8266 has a shorter header without the number, but its programs start at addresses where the other chips have none.
        if !described && segments && matches!(entry, 0x4010_0000..0x4011_0000 | 0x4020_0000..0x4030_0000) {
            return Some(Self::Target(esp8266::TARGET));
        }
        let number = u16::from_le_bytes(data.get(12..14)?.try_into().ok()?);
        let known = CHIPS.iter().find(|(n, _)| *n == number).map(|(_, target)| Self::Target(target));
        if described {
            return Some(known.unwrap_or(Self::Number(number)));
        }
        // Other data can also begin with 0xE9, so the flash mode and the checksum flag must make sense too.
        known.filter(|_| segments && data[2] <= 5 && data.get(23).is_some_and(|hash| *hash <= 1))
    }

    fn of_file(data: &[u8], content: Content) -> Option<Self> {
        BOOTLOADERS
            .into_iter()
            .filter(|at| content == Content::Full || data.iter().take(*at).all(|b| *b == 0xFF))
            .find_map(|at| Self::of_image(data.get(at..)?))
    }

    /// Whether the file suits the chip of the project. `None` when neither chip is known.
    fn suits(self, target: &str) -> Option<bool> {
        match self {
            Self::Target(t) => Some(t == target),
            Self::Number(_) => (target == esp8266::TARGET || CHIPS.iter().any(|(_, t)| *t == target)).then_some(false),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Target(t) => target_label(t),
            Self::Number(n) => tr!("flash_file.chip_number", number = n),
        }
    }
}

fn recognize(file: &Path, built: &Built, family: Family) -> (Content, Option<Chip>) {
    let table = built.table_at.unwrap_or(TABLE) as usize;
    let length = (table + 2).max(BOOTLOADERS[2] + DESCRIPTION.end);
    let mut data = vec![];
    let read = |f: std::fs::File| {
        let size = f.metadata()?.len();
        f.take(length as u64).read_to_end(&mut data)?;
        Ok(size)
    };
    let Ok(size) = std::fs::File::open(file).and_then(read) else { return (Content::Unknown, None) };
    let image = data.first() == Some(&0xE9);
    let described = data.get(DESCRIPTION) == Some(&DESCRIBED);
    // The ESP8266 has no such description there, but its program starts in flash and the bootloader in RAM.
    let in_flash = family == Family::Esp8266 && data.get(6..8).is_some_and(|b| b[1] == 0x40 && b[0] >= 0x20);
    let content = if image && (described || in_flash) {
        Content::App
    } else if data.get(table..table + 2) == Some(&[0xAA, 0x50]) {
        Content::Full
    } else if data.starts_with(&[0xAA, 0x50]) && size <= u64::from(SECTOR) {
        Content::Table
    } else if size <= table as u64 && Chip::of_image(&data).is_some() {
        // Programs have a description and are too large to fit before the partition table.
        Content::Bootloader
    } else {
        Content::Unknown
    };
    (content, Chip::of_file(&data, content))
}

fn address(text: &str) -> Option<u32> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        // `from_str_radix` also accepts a sign.
        Some(hex) if hex.starts_with(|c: char| c.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok(),
        Some(_) => None,
        None => text.parse().ok(),
    }
}

/// The window for choosing the file.
pub struct Window {
    pub path: String,
    pub address: String,
    /// Whether the user gives the address. Otherwise the program sets it.
    pub advanced: bool,
    built: Built,
    checked: Option<Checked>,
}

/// What was found in the file.
struct Checked {
    path: String,
    /// The file may be built again or appear while the window is open.
    changed: Option<SystemTime>,
    content: Content,
    chip: Option<Chip>,
    /// The right address, if it is certain.
    at: Option<u32>,
}

impl Checked {
    fn address(&self) -> String {
        self.at.map(|a| format!("{a:#x}")).unwrap_or_default()
    }
}

impl Window {
    pub fn new(app: &App) -> Self {
        let built = Built::read(&app.dir(), app.env.as_ref().map(|e| e.idf.as_path()));
        let path = built_app(&app.dir()).map(|f| f.display().to_string()).unwrap_or_default();
        Self { path, address: String::new(), advanced: false, built, checked: None }
    }
}

/// Returns the window while it stays open.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    if app.family() == Family::Avr {
        return show_avr(app, ui, w);
    }
    ui.set_width(600.0);
    title(ui, tr!("flash_file.title"));
    let project = app.dir();
    Grid::new("flash-file").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
        let l = ui.label(tr!("flash_file.file"));
        ui.horizontal(|ui| {
            text_field(ui, TextEdit::singleline(&mut w.path).desired_width(400.0)).labelled_by(l.id);
            if ui.button(tr!("common.choose")).clicked() {
                let start = project.join(w.path.trim()).parent().filter(|d| d.is_dir()).map_or_else(|| project.clone(), Path::to_owned);
                app.pick(Pick::Firmware, &start);
            }
        });
        ui.end_row();
        // After the path field, so that a new path sets the address right away.
        let file = project.join(w.path.trim());
        let changed = file.metadata().and_then(|m| m.modified()).ok();
        let new_path = w.checked.as_ref().is_none_or(|c| c.path != w.path);
        if new_path || w.checked.as_ref().is_some_and(|c| c.changed != changed) {
            let (content, chip) = recognize(&file, &w.built, app.family());
            let at = w.built.address_of(&file, content, app.family());
            w.checked = Some(Checked { path: w.path.clone(), changed, content, chip, at });
        }
        ui.label("");
        ui.checkbox(&mut w.advanced, tr!("flash_file.advanced")).on_hover_text(tr!("flash_file.advanced_hint"));
        ui.end_row();
        if (new_path || !w.advanced)
            && let Some(c) = &w.checked
        {
            w.address = c.address();
        }
        let l = ui.label(tr!("flash_file.address"));
        ui.add_enabled_ui(w.advanced, |ui| {
            text_field(ui, TextEdit::singleline(&mut w.address).desired_width(120.0)).labelled_by(l.id);
        });
        ui.end_row();
    });
    ui.add_space(6.0);
    let file = project.join(w.path.trim());
    let exists = file.is_file();
    let at = address(&w.address).filter(|a| a % SECTOR == 0);
    let target = app.project.as_ref().map(|p| p.target.clone()).unwrap_or_default();
    let chip = w.checked.as_ref().and_then(|c| c.chip);
    let right = w.checked.as_ref().and_then(|c| c.at);
    let suits = chip.and_then(|c| c.suits(&target));
    let (hint, wrong) = if w.path.trim().is_empty() {
        (tr!("flash_file.choose"), false)
    } else if !exists {
        (tr!("flash_file.missing"), true)
    } else if at.is_none() && !w.address.trim().is_empty() {
        (tr!("flash_file.wrong_address"), true)
    } else {
        let text = match w.checked.as_ref().map(|c| c.content) {
            Some(Content::App) => tr!("flash_file.app"),
            Some(Content::Full) => tr!("flash_file.full"),
            Some(Content::Bootloader) if right.is_some() => tr!("flash_file.bootloader"),
            Some(Content::Table) => tr!("flash_file.table"),
            _ if right.is_some() => tr!("flash_file.from_build"),
            _ if w.advanced => tr!("flash_file.unknown"),
            _ => tr!("flash_file.unknown_locked"),
        };
        (text, false)
    };
    ui.label(RichText::new(hint).color(if wrong { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() }));
    if exists {
        if let (Some(right), Some(at)) = (right, at)
            && right != at
        {
            ui.add_space(4.0);
            Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("flash_file.other_address", address = format!("{right:#x}")));
        }
        ui.add_space(4.0);
        let project = target_label(&target);
        match (chip, suits) {
            (Some(c), Some(false)) => {
                let text = tr!("flash_file.wrong_chip", file = c.label(), project = project);
                Icon::WARNING.label(ui, ui.visuals().error_fg_color, text);
            }
            (_, Some(true)) => {
                ui.label(RichText::new(tr!("flash_file.chip_matches", project = project)).color(ui.visuals().weak_text_color()));
            }
            _ => {
                Icon::WARNING.label(ui, ui.visuals().warn_fg_color, tr!("flash_file.chip_unknown", project = project));
            }
        }
    }
    ui.add_space(10.0);
    let mut chosen = None;
    ui.horizontal(|ui| {
        // From the right edge, so the last button comes first.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr!("common.close")).clicked() {
                ui.close();
            }
            for (text, monitor) in [(tr!("flash_file.flash_monitor"), true), (tr!("flash_file.flash"), false)] {
                let b = Button::new(RichText::new(text).color(Color32::WHITE)).fill(crate::ui::ACCENT);
                if ui.add_enabled(exists && at.is_some() && suits != Some(false), b).clicked() {
                    chosen = Some(monitor);
                }
            }
        });
    });
    // When flashing cannot start, e.g. without a port, the window stays with the chosen file.
    let started = chosen.zip(at).is_some_and(|(monitor, at)| app.flash_file(&file, at, monitor));
    (!started).then_some(w)
}

/// For AVR chips a file always has one place, and AVRDUDE checks its size and the connected chip.
fn show_avr(app: &mut App, ui: &mut Ui, mut w: Box<Window>) -> Option<Box<Window>> {
    ui.set_width(600.0);
    title(ui, tr!("flash_file.title"));
    let project = app.dir();
    ui.horizontal(|ui| {
        let l = ui.label(tr!("avr.file"));
        text_field(ui, TextEdit::singleline(&mut w.path).desired_width(400.0)).labelled_by(l.id);
        if ui.button(tr!("common.choose")).clicked() {
            let start = project.join(w.path.trim()).parent().filter(|d| d.is_dir()).map_or_else(|| project.clone(), Path::to_owned);
            app.pick(Pick::Firmware, &start);
        }
    });
    ui.add_space(6.0);
    let file = project.join(w.path.trim());
    let exists = file.is_file();
    let known = file.extension().is_some_and(|e| ["hex", "bin", "elf"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    let (hint, wrong) = match (w.path.trim().is_empty(), exists, known) {
        (true, ..) | (_, true, false) => (tr!("avr.choose_file").to_owned(), !w.path.trim().is_empty()),
        (_, false, _) => (tr!("flash_file.missing").to_owned(), true),
        _ => (tr!("avr.file_hint", chip = target_label(&app.project.as_ref()?.target)), false),
    };
    ui.label(RichText::new(hint).color(if wrong { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() }));
    ui.add_space(10.0);
    let mut chosen = None;
    let (target, options) = app.project.as_ref().map(|p| (p.target.clone(), p.avr()))?;
    let monitor = options.monitor_after_flash(&target, !app.ports.is_empty());
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr!("common.close")).clicked() {
                ui.close();
            }
            for (text, monitor) in [(tr!("flash_file.flash_monitor"), true), (tr!("flash_file.flash"), false)].into_iter().filter(|(_, m)| monitor || !m) {
                let b = Button::new(RichText::new(text).color(Color32::WHITE)).fill(crate::ui::ACCENT);
                if ui.add_enabled(exists && known, b).clicked() {
                    chosen = Some(monitor);
                }
            }
        });
    });
    let started = chosen.is_some_and(|monitor| app.flash_avr_file(&file, monitor));
    (!started).then_some(w)
}

/// The `esptool` command that writes the file.
pub fn command(env: &Env, target: &str, port: &str, baud: u32, file: &Path, at: u32) -> Result<Vec<String>, String> {
    let python = env.idf_py()?.swap_remove(0);
    let sdk = env.idf.join("components/esptool_py");
    let mut argv = vec![python];
    // Older SDKs have the whole program in their own folder, and newer ones in the Python environment.
    if sdk.join("esptool/setup.py").is_file() {
        argv.push(sdk.join("esptool/esptool.py").to_string_lossy().into_owned());
    } else {
        argv.extend(["-m".into(), "esptool".into()]);
    }
    // esptool 5 warns about the old name, and the earlier versions do not know the new one.
    let new = std::fs::read_to_string(sdk.join("project_include.cmake")).is_ok_and(|t| t.contains("write-flash"));
    // The same speed as in `idf.py`.
    let baud = if baud > 0 { baud } else { 460_800 };
    argv.extend(["--chip", target, "-p", port, "-b", &baud.to_string()].map(str::to_owned));
    argv.extend([if new { "write-flash" } else { "write_flash" }.to_owned(), format!("{at:#x}"), file.to_string_lossy().into_owned()]);
    Ok(argv)
}

/// One command that runs `first` and then `second`.
pub fn in_turn(first: Vec<String>, second: Vec<String>) -> Vec<String> {
    // With `-I` Python does not look for modules in the project folder.
    let mut argv = vec![first[0].clone(), "-I".into(), "-c".into(), IN_TURN.into(), first.len().to_string()];
    argv.extend(first);
    argv.extend(second);
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_is_hex_or_decimal() {
        assert_eq!([" 0x10000 ", "0X0", "4096"].map(address), [Some(0x10000), Some(0), Some(4096)]);
        assert_eq!(["", "0x", "0x+1", "x", "-1", "0x1FFFFFFFF"].map(address), [None; 6]);
    }

    #[test]
    fn content_sets_the_address() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("a.bin");
        let check = |data: &[u8], built: &Built, family| {
            std::fs::write(&file, data).unwrap();
            recognize(&file, built, family).0
        };
        let none = Built::default();
        let mut app = vec![0xE9; 40];
        app[32..36].copy_from_slice(&[0x32, 0x54, 0xCD, 0xAB]);
        assert_eq!(check(&app, &none, Family::Esp32), Content::App);
        // A program long enough to have any bytes in place of the table.
        app.resize(0x8000, 0);
        app.extend([0xAA, 0x50]);
        assert_eq!(check(&app, &none, Family::Esp32), Content::App);
        let mut full = vec![0xFF; 0x9000];
        full[0x8000..0x8002].copy_from_slice(&[0xAA, 0x50]);
        assert_eq!(check(&full, &none, Family::Esp32), Content::Full);
        assert_eq!(check(&full, &Built { table_at: Some(0xC000), ..none }, Family::Esp32), Content::Unknown);
        // Beginnings of real ESP8266 files: the program and the bootloader.
        let none = Built::default();
        assert_eq!(check(&[0xE9, 5, 2, 0x20, 0x80, 9, 0x21, 0x40], &none, Family::Esp8266), Content::App);
        assert_eq!(check(&[0xE9, 3, 2, 0x40, 0x38, 3, 0x10, 0x40], &none, Family::Esp8266), Content::Bootloader);
        assert_eq!(check(&[], &none, Family::Esp32), Content::Unknown);
    }

    /// The beginning of a program or a bootloader, as `esptool` writes it.
    fn image(number: u16, described: bool) -> Vec<u8> {
        let mut data = vec![0; 40];
        data[..8].copy_from_slice(&[0xE9, 4, 2, 0x20, 0, 0, 0x38, 0x40]);
        data[12..14].copy_from_slice(&number.to_le_bytes());
        data[23] = 1;
        if described {
            data[DESCRIPTION].copy_from_slice(&DESCRIBED);
        }
        data
    }

    #[test]
    fn chip_is_read_from_the_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("a.bin");
        let check = |data: &[u8], family| {
            std::fs::write(&file, data).unwrap();
            recognize(&file, &Built::default(), family).1
        };
        for family in [Family::Esp32, Family::Esp8266] {
            for (number, target) in CHIPS {
                for described in [true, false] {
                    assert_eq!(check(&image(number, described), family), Some(Chip::Target(target)));
                }
                // The whole flash image, with the bootloader in each of its places.
                for at in BOOTLOADERS {
                    let mut full = vec![0xFF; 0x9000];
                    full[at..at + 40].copy_from_slice(&image(number, false));
                    assert_eq!(check(&full, family), Some(Chip::Target(target)), "{at:#x}");
                    full[0x8000..0x8002].copy_from_slice(&[0xAA, 0x50]);
                    assert_eq!(check(&full, family), Some(Chip::Target(target)), "{at:#x}");
                }
            }
            assert_eq!(check(&image(99, true), family), Some(Chip::Number(99)));
            // Without the description an unknown number may be any data.
            assert_eq!(check(&image(99, false), family), None);
            for data in [&[][..], b"text", &[0xE9], &[0xE9; 40], &[0xFF; 0x3000]] {
                assert_eq!(check(data, family), None);
            }
            // The program and the bootloader of the ESP8266.
            for start in [[0xE9, 5, 2, 0x20, 0x80, 9, 0x21, 0x40], [0xE9, 3, 2, 0x40, 0x38, 3, 0x10, 0x40]] {
                assert_eq!(check(&start, family), Some(Chip::Target("esp8266")));
            }
        }
        // An image further in the file does not count when something else is before it.
        let mut data = vec![0; 0x1000];
        data.extend(image(5, true));
        assert_eq!(check(&data, Family::Esp32), None);
    }

    #[test]
    fn address_is_known_for_every_recognized_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("a.bin");
        let built = Built { bootloader_at: Some(0x2000), table_at: Some(0x9000), app_at: Some(0x20000), ..Built::default() };
        let check = |data: &[u8], built: &Built, family| {
            std::fs::write(&file, data).unwrap();
            let content = recognize(&file, built, family).0;
            (content, built.address_of(&file, content, family))
        };
        let none = Built::default();
        let (boot, mut table) = (image(0, false), vec![0xFF; 0xC00]);
        table[..2].copy_from_slice(&[0xAA, 0x50]);
        assert_eq!(check(&boot, &built, Family::Esp32), (Content::Bootloader, Some(0x2000)));
        assert_eq!(check(&table, &built, Family::Esp32), (Content::Table, Some(0x9000)));
        assert_eq!(check(&image(0, true), &built, Family::Esp32), (Content::App, Some(0x20000)));
        // Without a build and a configuration. The place of the bootloader depends on the chip, so it is not guessed.
        assert_eq!(check(&boot, &none, Family::Esp32), (Content::Bootloader, None));
        assert_eq!(check(&[0xE9, 3, 2, 0x40, 0x38, 3, 0x10, 0x40], &none, Family::Esp8266), (Content::Bootloader, Some(0)));
        assert_eq!(check(&table, &none, Family::Esp32), (Content::Table, Some(TABLE)));
        // Too large for a bootloader, e.g. a program of an old SDK without the description.
        let mut large = boot.clone();
        large.resize(0x9001, 0);
        assert_eq!(check(&large, &built, Family::Esp32), (Content::Unknown, None));
        // The build knows the address of its files also when their content says nothing.
        let listed = Built { files: vec![(file.canonicalize().unwrap(), 0x110000)], ..Built::default() };
        assert_eq!(check(b"data", &listed, Family::Esp32), (Content::Unknown, Some(0x110000)));
        assert_eq!(check(b"data", &none, Family::Esp32), (Content::Unknown, None));
    }

    #[test]
    fn chip_must_be_the_same() {
        assert_eq!(["esp32", "esp32s3", "esp8266"].map(|t| Chip::Target("esp32").suits(t)), [Some(true), Some(false), Some(false)]);
        // A new chip that neither the program nor the file names.
        assert_eq!(["esp32", "esp8266", "esp32x9"].map(|t| Chip::Number(99).suits(t)), [Some(false), Some(false), None]);
    }

    #[test]
    fn build_says_where_the_program_goes() {
        let t = tempfile::tempdir().unwrap();
        assert!(built_app(t.path()).is_none());
        std::fs::create_dir(t.path().join("build")).unwrap();
        for table in ["partition-table", "partition_table"] {
            std::fs::write(t.path().join("build/b.bin"), "").unwrap();
            let text = format!(r#"{{"flash_files": {{"0x0": "b.bin"}}, "bootloader": {{"offset": "0x1000", "file": "b.bin"}},
                 "app": {{"offset": "0x20000", "file": "a.bin", "encrypted": "false"}},
                "{table}": {{"offset": "0x9000", "file": "t.bin"}}}}"#);
            std::fs::write(t.path().join("build/flasher_args.json"), text).unwrap();
            let b = Built::read(t.path(), None);
            assert_eq!((b.bootloader_at, b.files), (Some(0x1000), vec![(t.path().join("build/b.bin").canonicalize().unwrap(), 0)]));
            assert_eq!((b.app_at, b.table_at), (Some(0x20000), Some(0x9000)));
        }
    }

    #[cfg(unix)]
    #[test]
    fn second_command_waits_for_success() {
        let run = |code: &str| {
            let sh = |script: &str| vec!["python3".to_owned(), "-c".into(), script.into()];
            let argv = in_turn(sh(&format!("print('first', flush=True); exit({code})")), sh("print('second')"));
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
            (String::from_utf8(out.stdout).unwrap(), out.status.code())
        };
        assert_eq!(run("0"), ("first\nsecond\n".into(), Some(0)));
        assert_eq!(run("2"), ("first\n".into(), Some(2)));
    }
}
