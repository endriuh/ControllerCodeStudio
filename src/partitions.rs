//! The partition table editor: a table instead of writing `partitions.csv` by hand, a flash usage bar and error checking.
//!
//! The rules are the same as in `gen_esp32part.py` from ESP-IDF; the test `idf_partition_rules_match` takes care of this.
//! ESP8266_RTOS_SDK has an older copy of this file with milder rules (`Config::old`), checked by `esp8266_partition_rules_match`.

use crate::app::App;
use crate::dialogs::{self, Dialog};
use crate::icons::Icon;
use crate::size::bytes;
use crate::text_menu::text_field;
use egui::{Color32, ComboBox, Grid, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, vec2};
use std::path::{Path, PathBuf};

/// The file name ESP-IDF suggests for a custom table.
const FILE: &str = "partitions.csv";
/// The table itself takes one sector.
const TABLE_SIZE: u64 = 0x1000;
/// ESP-IDF silently cuts a longer name.
const MAX_NAME: usize = 15;
/// The number of entries the table can hold together with the checksum.
const MAX_ROWS: usize = 94;

const DATA: &[(&str, u64)] = &[
    ("nvs", 2), ("ota", 0), ("phy", 1), ("coredump", 3), ("nvs_keys", 4), ("efuse", 5), ("undefined", 6),
    ("esphttpd", 0x80), ("fat", 0x81), ("spiffs", 0x82), ("littlefs", 0x83), ("tee_ota", 0x90),
];

/// Ready-made tables from ESP-IDF.
const TEMPLATES: [&str; 5] = [
    "partitions_singleapp.csv", "partitions_singleapp_large.csv", "partitions_two_ota.csv", "partitions_two_ota_large.csv",
    // Only in ESP8266_RTOS_SDK.
    "partitions_two_ota.1MB.csv",
];
/// Data subtypes that ESP8266_RTOS_SDK does not know.
const NEW_DATA: [&str; 3] = ["undefined", "littlefs", "tee_ota"];

/// Partition colors on the bar; consecutive rows take consecutive colors.
const COLORS: [u32; 6] = [0x4C8FD0, 0xD98E3F, 0x5FA86A, 0xB277C9, 0xC9605F, 0x3FA5A8];

const NAME: usize = 0;
const TYPE: usize = 1;
const SUBTYPE: usize = 2;
const OFFSET: usize = 3;
const SIZE: usize = 4;
const FLAGS: usize = 5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// Fields in file order, without whitespace.
    pub fields: [String; 6],
    /// The line from the file and its fields: an unchanged row is written the way it was.
    original: Option<(String, [String; 6])>,
}

impl Row {
    fn parse(line: &str) -> Self {
        let mut parts = line.split(',').map(|f| f.trim().to_owned());
        let fields: [String; 6] = std::array::from_fn(|_| parts.next().unwrap_or_default());
        Self { original: Some((line.to_owned(), fields.clone())), fields }
    }

    fn line(&self) -> String {
        match &self.original {
            Some((line, fields)) if *fields == self.fields => line.clone(),
            _ => format!("{},", self.fields[..5].join(", ")) + &(if self.fields[FLAGS].is_empty() { String::new() } else { format!(" {}", self.fields[FLAGS]) }),
        }
    }

    fn has_flag(&self, flag: &str) -> bool {
        self.fields[FLAGS].split(':').any(|f| f.trim() == flag)
    }

    fn set_flag(&mut self, flag: &str, on: bool) {
        let mut flags: Vec<_> = self.fields[FLAGS].split(':').map(str::trim).filter(|f| !f.is_empty() && *f != flag).collect();
        if on {
            flags.push(flag);
        }
        self.fields[FLAGS] = flags.join(":");
    }
}

/// The table from the file. Comments and empty lines stay in their places.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub rows: Vec<Row>,
    /// Lines before the row with the same index; the last ones are after all rows.
    comments: Vec<Vec<String>>,
}

impl Table {
    pub fn parse(text: &str) -> Self {
        let mut t = Self { rows: vec![], comments: vec![vec![]] };
        for line in text.trim_start_matches('\u{feff}').lines() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                t.comments.last_mut().unwrap().push(line.to_owned());
            } else {
                t.rows.push(Row::parse(line));
                t.comments.push(vec![]);
            }
        }
        t
    }

    pub fn text(&self) -> String {
        let mut lines = self.comments[0].clone();
        for (row, after) in self.rows.iter().zip(&self.comments[1..]) {
            lines.push(row.line());
            lines.extend(after.iter().cloned());
        }
        lines.join("\n") + "\n"
    }

    fn push(&mut self, row: Row) {
        self.rows.push(row);
        self.comments.push(vec![]);
    }

    /// Removes a row and leaves the comments above it.
    fn remove(&mut self, i: usize) {
        self.rows.remove(i);
        let after = self.comments.remove(i + 1);
        self.comments[i].extend(after);
    }

    /// A name that does not exist yet.
    fn free_name(&self) -> String {
        (1..).map(|n| format!("part{n}")).find(|n| self.rows.iter().all(|r| r.fields[NAME] != *n)).unwrap()
    }
}

/// Settings from `sdkconfig` that the table depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub table_offset: u64,
    /// Flash size; zero when unknown.
    pub flash: u64,
    /// The old version of secure boot requires a program size that is a multiple of 64 KB.
    secure_v1: bool,
    bootloader: Option<u64>,
    /// The rules of ESP8266_RTOS_SDK.
    old: bool,
}

fn option<'a>(sdkconfig: &'a str, key: &str) -> Option<&'a str> {
    sdkconfig.lines().find_map(|l| l.strip_prefix("CONFIG_")?.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim().trim_matches('"'))
}

fn megabytes(v: &str) -> Option<u64> {
    Some(v.strip_suffix("MB")?.parse::<u64>().ok()? << 20)
}

impl Config {
    pub fn parse(sdkconfig: &str) -> Self {
        let get = |key| option(sdkconfig, key);
        Self {
            table_offset: get("PARTITION_TABLE_OFFSET").and_then(number).and_then(|n| n.try_into().ok()).unwrap_or(0x8000),
            flash: get("ESPTOOLPY_FLASHSIZE").and_then(megabytes).unwrap_or(0),
            secure_v1: get("SECURE_BOOT_V1_ENABLED") == Some("y"),
            old: get("IDF_TARGET") == Some(crate::esp8266::TARGET),
            bootloader: get("BOOTLOADER_OFFSET_IN_FLASH").and_then(number).and_then(|n| n.try_into().ok()),
        }
    }

    /// The first byte after the table.
    fn first(&self) -> u64 {
        self.table_offset + TABLE_SIZE
    }
}

/// Where the files of a project go in flash according to its configuration, also before the first build.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Places {
    pub bootloader: Option<u64>,
    pub table: Option<u64>,
    /// The partition from which the program starts when the board has no data about updates.
    pub app: Option<u64>,
}

impl Places {
    /// `sdk` is needed for the ready-made tables.
    pub(crate) fn read(project: &Path, sdk: Option<&Path>) -> Self {
        let Ok(sdkconfig) = std::fs::read_to_string(project.join("sdkconfig")) else { return Self::default() };
        let config = Config::parse(&sdkconfig);
        let file = if option(&sdkconfig, "PARTITION_TABLE_CUSTOM") == Some("y") {
            option(&sdkconfig, "PARTITION_TABLE_CUSTOM_FILENAME").map(|f| project.join(f))
        } else {
            sdk.zip(option(&sdkconfig, "PARTITION_TABLE_FILENAME")).map(|(sdk, f)| sdk.join("components/partition_table").join(f))
        };
        let table = file.and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Table::parse(&t));
        let app = table.and_then(|t| {
            let places = check(&t.rows, &config, None).places;
            let programs = t.rows.iter().zip(places).filter(|(r, _)| type_number(&r.fields[TYPE]) == Some(APP));
            // The factory program has the lowest number, then come the places for updates.
            let first = programs.filter_map(|(r, place)| Some((subtype_number(APP, &r.fields[SUBTYPE])?, place?.0))).min()?;
            Some(first.1)
        });
        Self { bootloader: config.bootloader, table: Some(config.table_offset), app }
    }
}

/// The key of a yes/no option from a line `CONFIG_X=y` or `# CONFIG_X is not set`.
fn switch(line: &str) -> Option<&str> {
    line.strip_suffix("=y").or_else(|| line.strip_prefix("# ")?.strip_suffix(" is not set"))?.strip_prefix("CONFIG_")
}

fn is_table_choice(key: &str) -> bool {
    key.starts_with("PARTITION_TABLE_") && key != "PARTITION_TABLE_MD5"
}

fn flash_choice(key: &str) -> Option<u64> {
    megabytes(key.strip_prefix("ESPTOOLPY_FLASHSIZE_")?)
}

/// Enables `chosen` and disables the other options from the same list.
pub(crate) fn choose(sdkconfig: &str, chosen: &str, same_list: impl Fn(&str) -> bool) -> String {
    let mut found = false;
    let mut lines: Vec<String> = sdkconfig
        .lines()
        .map(|l| match switch(l).filter(|k| same_list(k)) {
            Some(k) if k == chosen => {
                found = true;
                format!("CONFIG_{k}=y")
            }
            Some(k) => format!("# CONFIG_{k} is not set"),
            None => l.to_owned(),
        })
        .collect();
    if !found {
        lines.push(format!("CONFIG_{chosen}=y"));
    }
    lines.join("\n") + "\n"
}

fn set_text(sdkconfig: &str, key: &str, value: &str) -> String {
    let start = format!("CONFIG_{key}=");
    let new = format!("{start}\"{value}\"");
    let mut lines: Vec<&str> = sdkconfig.lines().collect();
    match lines.iter_mut().find(|l| l.starts_with(&start)) {
        Some(l) => *l = &new,
        None => lines.push(&new),
    }
    lines.join("\n") + "\n"
}

/// `sdkconfig` with which the project uses its own table `file` and flash of the size `flash`.
pub fn configure(sdkconfig: &str, file: &str, flash: u64) -> String {
    let mut out = sdkconfig.to_owned();
    if option(sdkconfig, "PARTITION_TABLE_CUSTOM") != Some("y") {
        out = choose(&out, "PARTITION_TABLE_CUSTOM", is_table_choice);
        for key in ["PARTITION_TABLE_CUSTOM_FILENAME", "PARTITION_TABLE_FILENAME"] {
            out = set_text(&out, key, file);
        }
    }
    if flash > 0 && Config::parse(sdkconfig).flash != flash {
        let size = format!("{}MB", flash >> 20);
        out = choose(&out, &format!("ESPTOOLPY_FLASHSIZE_{size}"), |k| flash_choice(k).is_some());
        out = set_text(&out, "ESPTOOLPY_FLASHSIZE", &size);
    }
    out
}

/// A number written the way ESP-IDF understands it: `0x1000`, `4096`, `24K`, `1M`, also negative.
pub fn number(text: &str) -> Option<i64> {
    let text = text.trim();
    let last = text.chars().last()?;
    let shift = match last {
        'k' | 'K' => 10,
        'm' | 'M' => 20,
        _ => 0,
    };
    if shift > 0 {
        return number(&text[..text.len() - 1])?.checked_mul(1 << shift);
    }
    let (sign, digits) = match text.strip_prefix('-') {
        Some(d) => (-1, d),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let lower = digits.to_ascii_lowercase();
    let (radix, digits) = [("0x", 16), ("0o", 8), ("0b", 2)]
        .iter()
        .find_map(|(p, r)| lower.strip_prefix(p).map(|d| (*r, d)))
        .unwrap_or((10, lower.as_str()));
    // Python does not accept decimal numbers with a leading zero.
    if radix == 10 && digits.len() > 1 && digits.starts_with('0') && digits.bytes().any(|b| b != b'0') || digits.starts_with(['+', '-']) {
        return None;
    }
    // Addresses in the table have 32 bits.
    i64::from_str_radix(digits, radix).ok().filter(|n| *n <= i64::from(u32::MAX)).map(|n| sign * n)
}

const APP: u64 = 0;
const DATA_TYPE: u64 = 1;
const BOOTLOADER: u64 = 2;
const TABLE: u64 = 3;

fn type_number(text: &str) -> Option<u64> {
    match text {
        "app" => Some(APP),
        "data" => Some(DATA_TYPE),
        "bootloader" => Some(BOOTLOADER),
        "partition_table" => Some(TABLE),
        t => number(t).and_then(|n| u64::try_from(n).ok()).filter(|n| *n <= 0xFF),
    }
}

/// Subtypes to choose from the list.
fn subtypes(kind: Option<u64>, old: bool) -> Vec<String> {
    match kind {
        Some(APP) => ["factory".to_owned()].into_iter().chain((0..16).map(|n| format!("ota_{n}"))).chain(["test".to_owned()]).collect(),
        Some(DATA_TYPE) => DATA.iter().filter(|(n, _)| !(old && NEW_DATA.contains(n))).map(|(n, _)| (*n).to_owned()).collect(),
        _ => vec![],
    }
}

fn subtype_number(kind: u64, text: &str) -> Option<u64> {
    let slot = |prefix: &str, count: u64| text.strip_prefix(prefix)?.parse::<u64>().ok().filter(|n| *n < count && text == format!("{prefix}{n}"));
    let named = match (kind, text) {
        (_, "") => Some(6),
        (APP, "factory") => Some(0),
        (APP, "test") => Some(0x20),
        (APP, _) => slot("ota_", 16).map(|n| 0x10 + n).or_else(|| slot("tee_", 2).map(|n| 0x30 + n)),
        (DATA_TYPE, _) => DATA.iter().find(|(n, _)| *n == text).map(|(_, v)| *v),
        (BOOTLOADER | TABLE, "primary") => Some(0),
        (BOOTLOADER | TABLE, "ota") => Some(1),
        (BOOTLOADER, "recovery") => Some(2),
        _ => None,
    };
    named.or_else(|| number(text).and_then(|n| u64::try_from(n).ok()).filter(|n| *n <= 0xFF))
}

/// A note on a row (or on the whole table).
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub row: Option<usize>,
    /// With an error ESP-IDF will not build the project; without it this is only a warning.
    pub error: bool,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    /// The start and size of every row, if they can be determined.
    pub places: Vec<Option<(u64, u64)>>,
    pub problems: Vec<Problem>,
}

impl Checked {
    pub fn ok(&self) -> bool {
        self.problems.iter().all(|p| !p.error)
    }
}

fn hex(n: u64) -> String {
    format!("0x{n:x}")
}

/// Lays out the partitions in flash and looks for errors. `program` is the size of the most recently built program.
pub fn check(rows: &[Row], config: &Config, program: Option<u64>) -> Checked {
    let mut out = Checked { places: vec![None; rows.len()], problems: vec![] };
    let mut problems = vec![];
    let mut note = |row: usize, error: bool, text: String| problems.push(Problem { row: Some(row), error, text });
    let old = config.old;
    let mut last_end = Some(config.first());
    let mut special = [vec![], vec![]];
    for (i, row) in rows.iter().enumerate() {
        let f = &row.fields;
        if f[NAME].is_empty() {
            note(i, false, tr!("partitions.no_name").into());
        } else if rows[..i].iter().any(|r| r.fields[NAME] == f[NAME]) {
            note(i, true, tr!("partitions.same_name").into());
        }
        if f[NAME].len() > MAX_NAME {
            note(i, false, tr!("partitions.long_name", max = MAX_NAME));
        }
        for flag in f[FLAGS].split(':').map(str::trim).filter(|x| !(matches!(*x, "" | "encrypted") || *x == "readonly" && !old)) {
            note(i, true, tr!("partitions.bad_flag", flag));
        }
        // Environment variables are expanded only by ESP-IDF.
        if f.iter().any(|x| x.contains('$')) {
            note(i, false, tr!("partitions.variable").into());
            last_end = None;
            continue;
        }
        let Some(kind) = type_number(&f[TYPE]).filter(|_| !(old && matches!(&*f[TYPE], "bootloader" | "partition_table"))) else {
            note(i, true, tr!("partitions.bad_type", value = f[TYPE]));
            last_end = None;
            continue;
        };
        let subtype = match f[SUBTYPE].as_str() {
            "" if old => Some(0),
            name if old && (NEW_DATA.contains(&name) || name.starts_with("tee_")) => None,
            // The old SDK gives the types other than `app` and `data` no names.
            name if old && kind > DATA_TYPE && number(name).is_none() => None,
            name => subtype_number(kind, name),
        };
        if kind == APP && f[SUBTYPE].is_empty() && !old {
            note(i, true, tr!("partitions.no_subtype").into());
        } else if subtype.is_none() {
            // A component may add its own subtype name, so this does not have to be an error. A number out of range is one.
            note(i, old || number(&f[SUBTYPE]).is_some(), tr!("partitions.unknown_subtype", value = f[SUBTYPE]));
        }
        // The place of the main bootloader and of the table itself results from the settings, not from the file.
        if !old && matches!((kind, subtype), (BOOTLOADER, Some(0 | 2)) | (TABLE, Some(0))) {
            continue;
        }
        let align = match (kind, old) {
            (APP, false) => 0x10000,
            (APP, true) | (_, false) => 0x1000,
            (_, true) => 4,
        };
        let start = match f[OFFSET].as_str() {
            "" => last_end.map(|e| e.next_multiple_of(align)),
            text => {
                let start = number(text).and_then(|n| u64::try_from(n).ok());
                if start.is_none() {
                    note(i, true, tr!("partitions.bad_number", value = text));
                }
                start
            }
        };
        let size = match kind {
            BOOTLOADER if !old => config.bootloader.and_then(|b| config.table_offset.checked_sub(b)),
            TABLE if !old => Some(TABLE_SIZE),
            _ if f[SIZE].is_empty() => {
                note(i, true, tr!("partitions.no_size").into());
                None
            }
            _ => match (number(&f[SIZE]), start) {
                (None, _) => {
                    note(i, true, tr!("partitions.bad_number", value = f[SIZE]));
                    None
                }
                // A negative size means the address of the partition's end.
                (Some(n), Some(s)) if n < 0 => {
                    let size = n.unsigned_abs().checked_sub(s).filter(|x| *x > 0);
                    if size.is_none() {
                        note(i, true, tr!("partitions.end_before_start").into());
                    }
                    size
                }
                (Some(n), _) if n < 0 => None,
                (Some(n), _) => {
                    if n == 0 {
                        note(i, false, tr!("partitions.no_size").into());
                    }
                    Some(n.unsigned_abs())
                }
            },
        };
        if let Some(s) = start {
            if s % align != 0 {
                note(i, true, tr!("partitions.offset_align", align = hex(align)));
            }
            if s < config.first() {
                note(i, true, tr!("partitions.below_table", first = hex(config.first())));
            } else if last_end.is_some_and(|e| s < e) {
                note(i, true, tr!("partitions.overlap", end = hex(last_end.unwrap_or(0))));
            }
        }
        last_end = start.zip(size).map(|(s, n)| s + n);
        out.places[i] = start.zip(size);
        let Some(size) = size else { continue };
        let align = if config.secure_v1 { 0x10000 } else { 0x1000 };
        if kind == APP && size % align != 0 && !old {
            note(i, true, tr!("partitions.size_align", align = hex(align)));
        }
        if kind == APP && program.is_some_and(|p| p > size) {
            note(i, false, tr!("partitions.program_too_big", size = bytes(program.unwrap_or(0))));
        }
        if config.flash > 0 && last_end.is_some_and(|e| e > config.flash) {
            note(i, true, tr!("partitions.outside_flash", flash = bytes(config.flash)));
        }
        if kind != DATA_TYPE {
            continue;
        }
        match subtype {
            Some(s @ (0 | 0x90)) => {
                let list = &mut special[usize::from(s != 0)];
                list.push(i);
                if list.len() > 1 {
                    note(i, !old, tr!("partitions.second_ota", subtype = f[SUBTYPE]));
                }
                if size != 0x2000 {
                    note(i, !old, tr!("partitions.ota_size", subtype = f[SUBTYPE]));
                }
            }
            Some(2) if size < 0x3000 && !row.has_flag("readonly") => note(i, !old, tr!("partitions.small_nvs").into()),
            _ => {}
        }
        if !old && matches!(subtype, Some(0 | 3)) && row.has_flag("readonly") {
            note(i, true, tr!("partitions.not_readonly", subtype = f[SUBTYPE]));
        }
    }
    if rows.len() > MAX_ROWS {
        problems.push(Problem { row: None, error: true, text: tr!("partitions.too_many", max = MAX_ROWS) });
    }
    let slot = |r: &Row| type_number(&r.fields[TYPE]) == Some(APP) && subtype_number(APP, &r.fields[SUBTYPE]).is_some_and(|s| (0x10..0x20).contains(&s));
    if !rows.iter().any(|r| type_number(&r.fields[TYPE]) == Some(APP)) {
        problems.push(Problem { row: None, error: false, text: tr!("partitions.no_app").into() });
    } else if rows.iter().any(slot) && special[0].is_empty() {
        problems.push(Problem { row: None, error: false, text: tr!("partitions.no_otadata").into() });
    }
    out.problems = problems;
    out
}

/// The editor window.
pub struct Editor {
    pub table: Table,
    pub config: Config,
    pub path: PathBuf,
    /// Until now the project used a ready-made ESP-IDF table with this name.
    builtin: Option<String>,
    /// Flash sizes to choose from.
    flash_sizes: Vec<u64>,
    /// Ready-made tables: name and content.
    templates: Vec<(String, String)>,
    error: Option<String>,
    /// Scrolls to the added row.
    added: bool,
}

impl App {
    /// Opens the editor with the table used by the project.
    pub fn partitions_dialog(&mut self) {
        let dir = self.dir();
        let Ok(sdkconfig) = std::fs::read_to_string(dir.join("sdkconfig")) else {
            return self.toast(tr!("partitions.no_config"), true);
        };
        let custom = option(&sdkconfig, "PARTITION_TABLE_CUSTOM") == Some("y");
        let own = option(&sdkconfig, "PARTITION_TABLE_CUSTOM_FILENAME").filter(|f| custom && !f.is_empty());
        let path = dir.join(own.unwrap_or(FILE));
        let templates = self.env.as_ref().map(|e| e.idf.join("components/partition_table"));
        let builtin = (!custom).then(|| option(&sdkconfig, "PARTITION_TABLE_FILENAME").unwrap_or(TEMPLATES[0]).to_owned());
        // A file from the editor may have changes that are not on disk yet.
        let text = match self.docs.iter().find(|d| d.path == path) {
            Some(d) => Ok(d.text.clone()),
            None => std::fs::read_to_string(&path),
        };
        let text = match (text, &templates) {
            (Ok(t), _) => t,
            (Err(e), _) if e.kind() != std::io::ErrorKind::NotFound => {
                return self.toast(tr!("partitions.unreadable", path = path.display(), error = e), true);
            }
            (_, None) => return self.toast(self.env_error.clone().unwrap_or(tr!("idf.env_still_loading").into()), true),
            (_, Some(t)) => match std::fs::read_to_string(t.join(builtin.as_deref().unwrap_or(TEMPLATES[0]))) {
                Ok(t) => t,
                Err(e) => return self.toast(tr!("partitions.unreadable", path = t.display(), error = e), true),
            },
        };
        let mut flash_sizes: Vec<_> = sdkconfig.lines().filter_map(switch).filter_map(flash_choice).collect();
        flash_sizes.sort_unstable();
        flash_sizes.dedup();
        let templates = templates.map_or_else(Vec::new, |d| {
            TEMPLATES.iter().filter_map(|n| Some(((*n).to_owned(), std::fs::read_to_string(d.join(n)).ok()?))).collect()
        });
        let config = Config::parse(&sdkconfig);
        self.dialog = Some(Dialog::Partitions(Box::new(Editor {
            table: Table::parse(&text), config, path, builtin, flash_sizes, templates, error: None, added: false,
        })));
    }

    /// Saves the table and enables it in `sdkconfig`.
    fn save_partitions(&mut self, w: &Editor) -> Result<(), String> {
        let file = self.dir().join("sdkconfig");
        for d in self.docs.iter_mut().filter(|d| d.path == w.path || d.path == file) {
            d.check_disk();
            if d.conflict.is_some() {
                return Err(tr!("app.resolve_conflict_first").into());
            }
            d.keep();
            d.refocus();
        }
        let old = match self.docs.iter().find(|d| d.path == file) {
            Some(d) => d.text.clone(),
            None => std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
        };
        let name = w.path.strip_prefix(self.dir()).unwrap_or(&w.path).to_string_lossy().replace('\\', "/");
        let new = configure(&old, &name, w.config.flash);
        let mut changes = vec![(w.path.clone(), w.table.text())];
        if new != old {
            changes.push((file, new));
        }
        let errors = self.write_changes(changes);
        self.tree_cache.clear();
        if let Some(e) = errors.into_iter().next() {
            return Err(e);
        }
        self.toast(tr!("partitions.saved", file = name), false);
        Ok(())
    }
}

fn color(row: usize) -> Color32 {
    let c = COLORS[row % COLORS.len()];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// The bar of the whole flash memory. Its beginning is taken by the bootloader and the table.
fn flash_bar(ui: &mut Ui, w: &Editor, checked: &Checked) {
    let end = checked.places.iter().flatten().map(|(s, n)| s + n).max().unwrap_or(0).max(w.config.first());
    // When partitions extend beyond flash, the bar shows all of them, and the end of flash is marked.
    let total = end.max(w.config.flash);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let v = ui.visuals();
    let (empty, system, limit) = (v.text_color().gamma_multiply(0.12), v.text_color().gamma_multiply(0.45), v.error_fg_color);
    ui.painter().rect_filled(rect, 3.0, empty);
    let x = |at: u64| rect.left() + rect.width() * (at as f64 / total as f64) as f32;
    let part = |ui: &mut Ui, id: usize, from: u64, size: u64, fill: Color32, name: &str| {
        // A small partition must be visible too.
        let r = Rect::from_min_max(egui::pos2(x(from), rect.top()), egui::pos2(x(from + size).max(x(from) + 2.0), rect.bottom()));
        ui.painter().rect_filled(r.shrink2(vec2(0.5, 0.0)), 1.0, fill);
        let text = ui.painter().layout_no_wrap(name.to_owned(), egui::FontId::proportional(12.0), Color32::WHITE);
        if text.size().x + 6.0 < r.width() {
            ui.painter().galley(r.center() - text.size() / 2.0, text, Color32::WHITE);
        }
        let hint = format!("{name}\n{} – {}\n{}", hex(from), hex(from + size), bytes(size));
        ui.interact(r, ui.scope_id().with(("partition", id)), Sense::hover()).on_hover_text(hint);
    };
    part(ui, usize::MAX, 0, w.config.first(), system, tr!("partitions.system"));
    for (i, place) in checked.places.iter().enumerate() {
        if let Some((from, size)) = place {
            part(ui, i, *from, *size, color(i), &w.table.rows[i].fields[NAME]);
        }
    }
    if w.config.flash > 0 && end > w.config.flash {
        ui.painter().vline(x(w.config.flash), rect.y_range(), (2.0, limit));
    }
}

/// Shows the window; returns it if it is to stay open.
pub fn show(app: &mut App, ui: &mut Ui, mut w: Box<Editor>) -> Option<Box<Editor>> {
    ui.set_width(790.0);
    dialogs::title(ui, tr!("partitions.title"));
    let name = w.path.strip_prefix(app.dir()).unwrap_or(&w.path).display().to_string();
    ui.weak(match &w.builtin {
        Some(b) => tr!("partitions.builtin", builtin = b, file = name),
        None => name,
    });
    ui.add_space(6.0);
    let program = app.size.as_ref().and_then(|s| s.now.regions.first()).map(|r| r.used);
    let checked = check(&w.table.rows, &w.config, program);
    flash_bar(ui, &w, &checked);
    ui.horizontal(|ui| {
        let l = ui.label(tr!("partitions.flash"));
        let mut flash = w.config.flash;
        let shown = |n: u64| if n == 0 { "?".to_owned() } else { format!("{} MB", n >> 20) };
        let r = ComboBox::from_id_salt("flash-size").selected_text(shown(flash)).width(80.0).show_ui(ui, |ui| {
            for n in &w.flash_sizes {
                ui.selectable_value(&mut flash, *n, shown(*n));
            }
        });
        r.response.labelled_by(l.id).on_hover_text(tr!("partitions.flash_hint"));
        w.config.flash = flash;
        let end = checked.places.iter().flatten().map(|(s, n)| s + n).max().unwrap_or(0).max(w.config.first());
        if let Some(free) = w.config.flash.checked_sub(end) {
            ui.label(tr!("partitions.free", size = bytes(free)));
        }
    });
    ui.add_space(6.0);
    let height = (ui.ctx().content_rect().height() - 375.0).clamp(80.0, 380.0);
    rows(ui, &mut w, &checked, height);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.add(Icon::PLUS.button(tr!("partitions.add"))).clicked() {
            let fields = [w.table.free_name(), "data".into(), "nvs".into(), String::new(), "0x6000".into(), String::new()];
            w.table.push(Row { fields, original: None });
            w.added = true;
        }
        let templates = std::mem::take(&mut w.templates);
        ui.add_enabled_ui(!templates.is_empty(), |ui| {
            ui.menu_button(tr!("partitions.templates"), |ui| {
                for (file, text) in &templates {
                    if ui.button(file).clicked() {
                        w.table = Table::parse(text);
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(tr!("partitions.templates_hint"));
        });
        w.templates = templates;
    });
    // A fixed height, so that the window does not jump while errors are being corrected.
    ui.add_space(4.0);
    ScrollArea::vertical().id_salt("partition-notes").max_height(58.0).min_scrolled_height(58.0).auto_shrink(false).show(ui, |ui| {
        let (red, yellow) = (ui.visuals().error_fg_color, ui.visuals().warn_fg_color);
        let mut problems: Vec<_> = checked.problems.iter().collect();
        problems.sort_by_key(|p| !p.error);
        for p in problems {
            let text = match p.row {
                Some(r) if !w.table.rows[r].fields[NAME].is_empty() => format!("{}: {}", w.table.rows[r].fields[NAME], p.text),
                Some(r) => format!("{}: {}", r + 1, p.text),
                None => p.text.clone(),
            };
            let (icon, color) = if p.error { (Icon::CLOSE, red) } else { (Icon::WARNING, yellow) };
            icon.label(ui, color, text);
        }
        if checked.problems.is_empty() {
            ui.weak(tr!("partitions.no_problems"));
        }
    });
    ui.label(RichText::new(tr!("partitions.about")).weak().small());
    dialogs::error(ui, w.error.as_ref());
    match dialogs::buttons(ui, tr!("common.save"), checked.ok()) {
        Some(true) => match app.save_partitions(&w) {
            Ok(()) => None,
            Err(e) => {
                w.error = Some(e);
                Some(w)
            }
        },
        Some(false) => None,
        None => Some(w),
    }
}

fn rows(ui: &mut Ui, w: &mut Editor, checked: &Checked, height: f32) {
    let added = std::mem::take(&mut w.added);
    let count = w.table.rows.len();
    let old = w.config.old;
    let (mut remove, mut up) = (None, None);
    let area = ScrollArea::vertical().id_salt("partitions").max_height(height).min_scrolled_height(height).auto_shrink(false);
    area.show(ui, |ui| {
        Grid::new("partitions").num_columns(9).min_col_width(12.0).spacing(vec2(6.0, 6.0)).show(ui, |ui| {
            ui.label("");
            for head in [tr!("common.name"), tr!("partitions.type"), tr!("partitions.subtype"), tr!("partitions.offset"), tr!("partitions.size"), tr!("partitions.place"), tr!("partitions.flags"), ""] {
                ui.strong(head);
            }
            ui.end_row();
            for (i, row) in w.table.rows.iter_mut().enumerate() {
                let error = checked.problems.iter().any(|p| p.row == Some(i) && p.error);
                if error {
                    ui.add(Icon::CLOSE.mark(12.0, ui.visuals().error_fg_color));
                } else {
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color(i));
                }
                let field = |ui: &mut Ui, text: &mut String, width: f32, hint: String, label: &str| {
                    // The grid itself would narrow the field to the header width.
                    let r = text_field(ui, TextEdit::singleline(text).id_salt((label, i)).hint_text(hint).min_size(vec2(width, 0.0)));
                    r.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, format!("{label} {}", i + 1));
                        info.current_text_value = Some(text.clone());
                        info
                    });
                    r
                };
                let name = field(ui, &mut row.fields[NAME], 98.0, String::new(), tr!("common.name"));
                if added && i + 1 == count {
                    name.scroll_to_me(None);
                    name.request_focus();
                }
                let kind = type_number(&row.fields[TYPE]);
                ComboBox::from_id_salt(("type", i)).selected_text(&row.fields[TYPE]).width(64.0).show_ui(ui, |ui| {
                    for (name, first) in [("app", "factory"), ("data", "nvs")] {
                        if ui.selectable_label(row.fields[TYPE] == name, name).clicked() && row.fields[TYPE] != name {
                            row.fields[TYPE] = name.into();
                            row.fields[SUBTYPE] = first.into();
                        }
                    }
                });
                ComboBox::from_id_salt(("subtype", i)).selected_text(&row.fields[SUBTYPE]).width(92.0).show_ui(ui, |ui| {
                    for name in subtypes(kind, old) {
                        let label = name.clone();
                        ui.selectable_value(&mut row.fields[SUBTYPE], name, label);
                    }
                });
                field(ui, &mut row.fields[OFFSET], 70.0, tr!("partitions.auto").into(), tr!("partitions.offset"));
                field(ui, &mut row.fields[SIZE], 66.0, String::new(), tr!("partitions.size"));
                match checked.places[i] {
                    Some((from, size)) => ui.weak(format!("{} · {}", hex(from), bytes(size))),
                    None => ui.weak("?"),
                };
                ui.horizontal(|ui| {
                    for (flag, name, hint) in [
                        ("encrypted", tr!("partitions.encrypted"), tr!("partitions.encrypted_hint")),
                        ("readonly", tr!("partitions.readonly"), tr!("partitions.readonly_hint")),
                    ] {
                        if old && flag == "readonly" {
                            continue;
                        }
                        let mut on = row.has_flag(flag);
                        if ui.toggle_value(&mut on, name).on_hover_text(hint).clicked() {
                            row.set_flag(flag, on);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ui.add_enabled(i > 0, Icon::UP.only()).on_hover_text(tr!("partitions.move_up")).clicked() {
                        up = Some(i);
                    }
                    if ui.add_enabled(i + 1 < count, Icon::DOWN.only()).on_hover_text(tr!("partitions.move_down")).clicked() {
                        up = Some(i + 1);
                    }
                    if ui.add(Icon::CLOSE.only()).on_hover_text(tr!("partitions.remove")).clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
        });
    });
    if let Some(i) = up {
        w.table.rows.swap(i - 1, i);
    }
    if let Some(i) = remove {
        w.table.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDKCONFIG: &str = "CONFIG_ESPTOOLPY_FLASHSIZE_2MB=y\n# CONFIG_ESPTOOLPY_FLASHSIZE_4MB is not set\nCONFIG_ESPTOOLPY_FLASHSIZE=\"2MB\"\nCONFIG_PARTITION_TABLE_SINGLE_APP=y\n# CONFIG_PARTITION_TABLE_TWO_OTA is not set\n# CONFIG_PARTITION_TABLE_CUSTOM is not set\nCONFIG_PARTITION_TABLE_CUSTOM_FILENAME=\"partitions.csv\"\nCONFIG_PARTITION_TABLE_FILENAME=\"partitions_singleapp.csv\"\nCONFIG_PARTITION_TABLE_OFFSET=0x8000\nCONFIG_PARTITION_TABLE_MD5=y\n";

    fn checked(text: &str) -> Checked {
        check(&Table::parse(text).rows, &Config::parse(SDKCONFIG), None)
    }

    #[test]
    fn numbers_as_in_python() {
        for (text, want) in [
            ("0x1000", Some(4096)), ("4096", Some(4096)), ("24K", Some(24576)), ("1m", Some(1 << 20)), ("-0x10", Some(-16)), ("0b11", Some(3)),
            ("0", Some(0)), ("010", None), ("", None), ("K", None), ("1.5M", None), ("1 M", Some(1 << 20)), ("0x", None), ("żółć", None), ("99999999999", None), ("--1", None),
        ] {
            assert_eq!(number(text), want, "{text}");
        }
    }

    #[test]
    fn unchanged_lines_stay_as_they_were() {
        let text = "# Name,   Type\nnvs,      data, nvs,     ,        0x4000,\n\n# program\nfactory,  app,  factory, ,        1M,\n# end\n";
        let mut t = Table::parse(text);
        assert_eq!(t.text(), text);
        t.rows[1].fields[SIZE] = "1500K".into();
        t.rows[1].set_flag("encrypted", true);
        assert!(t.text().contains("nvs,      data, nvs,     ,        0x4000,\n") && t.text().contains("\nfactory, app, factory, , 1500K, encrypted\n"));
        t.rows[1].set_flag("readonly", true);
        t.rows[1].set_flag("encrypted", false);
        assert_eq!(t.rows[1].fields[FLAGS], "readonly");
        t.remove(0);
        assert_eq!(t.text(), "# Name,   Type\n\n# program\nfactory, app, factory, , 1500K, readonly\n# end\n");
        assert_eq!(Table::parse("a,data,nvs,,4K").text(), "a,data,nvs,,4K\n");
    }

    #[test]
    fn missing_offsets_are_filled_in() {
        let c = checked("nvs,data,nvs,,0x6000\nphy_init,data,phy,,0x1000\nfactory,app,factory,,1M\nremaining,data,fat,,-0x200000\n");
        assert_eq!(c.places, [Some((0x9000, 0x6000)), Some((0xF000, 0x1000)), Some((0x10000, 0x10_0000)), Some((0x11_0000, 0xF_0000))]);
        assert!(c.problems.is_empty(), "{c:?}");
    }

    #[test]
    fn configuration_says_where_files_go() {
        let t = tempfile::tempdir().unwrap();
        let read = |sdk| Places::read(t.path(), sdk);
        assert_eq!(read(None), Places::default());
        let sdkconfig = format!("{SDKCONFIG}CONFIG_BOOTLOADER_OFFSET_IN_FLASH=0x1000\n");
        std::fs::write(t.path().join("sdkconfig"), &sdkconfig).unwrap();
        // The ready-made table is in the SDK.
        assert_eq!(read(None), Places { bootloader: Some(0x1000), table: Some(0x8000), app: None });
        let sdk = t.path().join("sdk");
        std::fs::create_dir_all(sdk.join("components/partition_table")).unwrap();
        std::fs::write(sdk.join("components/partition_table/partitions_singleapp.csv"), "nvs,data,nvs,,0x6000\nfactory,app,factory,,1M\n").unwrap();
        assert_eq!(read(Some(&sdk)).app, Some(0x10000));
        // The project's own table: without the factory program the first place for updates counts.
        std::fs::write(t.path().join("sdkconfig"), configure(&sdkconfig, "partitions.csv", 4 << 20)).unwrap();
        for (factory, app) in [("", 0x20000), ("f,app,factory,0x220000,1M\n", 0x220000)] {
            let text = format!("otadata,data,ota,,0x2000\nb,app,ota_1,0x120000,1M\na,app,ota_0,0x20000,1M\n{factory}");
            std::fs::write(t.path().join("partitions.csv"), text).unwrap();
            assert_eq!(read(Some(&sdk)).app, Some(app));
        }
    }

    #[test]
    fn mistakes_are_found() {
        for (text, row) in [
            ("a,app,factory,,1M\na,data,nvs,,0x6000", 1),
            ("a,app,factory,,3M", 0),
            ("a,app,factory,0x11000,1M", 0),
            ("a,app,factory,0x0,1M", 0),
            ("a,app,factory,0x10000,1M\nb,data,nvs,0x20000,0x6000", 1),
            ("a,app,factory,,1000", 0),
            ("a,app,,,1M", 0),
            ("a,app,factory,,", 0),
            ("a,xyz,factory,,1M", 0),
            ("a,app,factory,,1M,fast", 0),
            ("a,data,nvs,,0x2000", 0),
            ("a,data,ota,,0x3000", 0),
            ("a,data,ota,,0x2000\nb,data,ota,,0x2000", 1),
            ("a,data,coredump,,64K,readonly", 0),
            ("a,data,fat,,-0x100", 0),
            ("a,data,0x100,,4K", 0),
        ] {
            let c = checked(text);
            let errors: Vec<_> = c.problems.iter().filter(|p| p.error).collect();
            assert!(errors.len() == 1 && errors[0].row == Some(row), "{text}: {c:?}");
        }
        // These notes do not block saving.
        for text in ["a,app,ota_0,,1M", "nvs,data,nvs,,0x6000", "a_very_long_name_x,app,factory,,1M", "a,app,own,,1M", "a,app,ota_16,,1M", "a,data,fat,,0", "a,app,factory,,$SIZE"] {
            let c = checked(text);
            assert!(c.ok() && !c.problems.is_empty(), "{text}: {c:?}");
        }
        let rows = Table::parse("a,app,factory,,1M").rows;
        assert_eq!(check(&rows, &Config::parse(SDKCONFIG), Some(2 << 20)).problems.len(), 1);
        assert!(check(&rows, &Config::parse(SDKCONFIG), Some(1 << 20)).problems.is_empty());
    }

    #[test]
    fn old_sdk_has_milder_rules() {
        let config = Config::parse(&format!("{SDKCONFIG}CONFIG_IDF_TARGET=\"esp8266\"\n"));
        let check = |text: &str| check(&Table::parse(text).rows, &config, None);
        for text in ["a,app,ota_0,0x11000,1000K\nb,data,ota,,0x2000", "a,app,,,1000", "a,data,nvs,0x9004,0x1000", "a,app,factory,,512K"] {
            assert!(check(text).ok(), "{text}: {:?}", check(text));
        }
        for text in ["a,data,littlefs,,64K", "a,data,nvs,,24K,readonly", "a,bootloader,primary,,", "a,app,factory,0x10800,1M", "a,app,own,,1M", "a,app,factory,,3M"] {
            assert!(!check(text).ok(), "{text}");
        }
    }

    #[test]
    fn sdkconfig_switches_to_own_table() {
        let new = configure(SDKCONFIG, FILE, 4 << 20);
        for line in [
            "# CONFIG_ESPTOOLPY_FLASHSIZE_2MB is not set", "CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y", "CONFIG_ESPTOOLPY_FLASHSIZE=\"4MB\"",
            "# CONFIG_PARTITION_TABLE_SINGLE_APP is not set", "CONFIG_PARTITION_TABLE_CUSTOM=y", "CONFIG_PARTITION_TABLE_FILENAME=\"partitions.csv\"",
            "CONFIG_PARTITION_TABLE_MD5=y",
        ] {
            assert!(new.lines().any(|l| l == line), "{line}\n{new}");
        }
        assert_eq!(new.lines().count(), SDKCONFIG.lines().count());
        assert_eq!(configure(&new, FILE, 4 << 20), new);
    }
}
