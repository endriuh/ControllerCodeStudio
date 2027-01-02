//! Program size after building: flash and RAM usage and the difference from the previous build.

use crate::avr;
use crate::icons::{self, Icon};
use crate::idf::{Env, Family};
use egui::{Atom, Button, Color32, Grid, IdSalt, Popup, PopupCloseBehavior, Rect, RichText, Ui, Vec2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

pub const FLASH: &str = "Flash";

/// From this usage on ESP-IDF also warns that the partition is almost full.
const NEARLY_FULL: f32 = 0.95;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub used: u64,
    /// Zero when the capacity is unknown.
    pub total: u64,
}

impl Region {
    fn fraction(&self) -> Option<f32> {
        (self.total > 0).then_some(self.used as f32 / self.total as f32)
    }

    /// In ESP32-S3 the small IRAM area is always full and the rest of the code goes to DIRAM, so IRAM does not warn.
    fn nearly_full(&self) -> bool {
        self.name != "IRAM" && self.fraction().is_some_and(|f| f > NEARLY_FULL)
    }

    fn percent(&self) -> String {
        self.fraction().map_or_else(|| bytes(self.used), |f| format!("{:.0}%", f * 100.0))
    }
}

/// The result of one build. The first area is flash, the following ones are RAM.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Size {
    target: String,
    /// The modification time of the `.bin` file: the same one means that nothing new was built.
    stamp: u128,
    pub regions: Vec<Region>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub now: Size,
    before: Option<Size>,
}

impl Report {
    fn new(now: Size, last: Option<Report>) -> Self {
        let before = match last {
            Some(r) if r.now.stamp == now.stamp => r.before,
            Some(r) => Some(r.now),
            None => None,
        };
        // It makes no sense to compare program sizes for different chips.
        let before = before.filter(|b| b.target == now.target);
        Self { now, before }
    }

    /// By how many bytes the area has changed since the previous build.
    pub fn change(&self, name: &str) -> Option<i64> {
        let used = |s: &Size| s.regions.iter().find(|r| r.name == name).map(|r| r.used as i64);
        Some(used(&self.now)? - used(self.before.as_ref()?)?)
    }

    /// Data memory: separate in ESP32, and shared with code in newer chips.
    fn ram(&self) -> Option<&Region> {
        self.now.regions.iter().find(|r| matches!(r.name.as_str(), "DRAM" | "DIRAM" | "RAM"))
    }
}

/// Measures the built program. `None` when there is none. It runs Python, so it works in a thread.
pub fn measure(project: &Path, env: &Env) -> Option<Report> {
    let build = project.join("build");
    let about: Value = serde_json::from_str(&std::fs::read_to_string(build.join("project_description.json")).ok()?).ok()?;
    let bin = std::fs::metadata(build.join(about["app_bin"].as_str()?)).ok()?;
    let family = Family::of_sdk(&env.idf);
    let table = std::fs::read(build.join("partition_table/partition-table.bin")).unwrap_or_default();
    let regions = if family == Family::Avr {
        avr_regions(&build.join(about["app_elf"].as_str()?), env, project, about["target"].as_str()?)?
    } else {
        let mut regions = vec![Region { name: FLASH.into(), used: bin.len(), total: smallest_app(&table).unwrap_or(0) }];
        regions.extend(ram(&build.join(format!("{}.map", about["project_name"].as_str()?)), env, family).unwrap_or_default());
        regions
    };
    let now = Size {
        // ESP8266_RTOS_SDK does not write the chip there.
        target: about["target"].as_str().unwrap_or(family.target()).into(),
        stamp: bin.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos(),
        regions,
    };
    let file = crate::lsp::db_dir(project).join("size.json");
    let last: Option<Report> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
    let report = Report::new(now, last.clone());
    if last.as_ref() != Some(&report)
        && let Ok(text) = serde_json::to_string(&report)
    {
        // Without saving only the comparison with the next build will be missing.
        let _ = std::fs::create_dir_all(crate::lsp::db_dir(project)).and_then(|()| std::fs::write(&file, text));
    }
    Some(report)
}

/// Flash and RAM of an AVR chip. The `.hex` file is text, so its size says nothing.
fn avr_regions(elf: &Path, env: &Env, project: &Path, target: &str) -> Option<Vec<Region>> {
    let mut cmd = std::process::Command::new(env.find("avr-size")?);
    hide_window(&mut cmd);
    let out = cmd.arg("-A").arg(elf).stdin(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let (flash, ram) = avr::parse_size(&String::from_utf8_lossy(&out.stdout))?;
    let chip = avr::find_chip(target);
    // The bootloader takes a part of the flash.
    let options = crate::project::Project::open(project).ok().map(|p| p.avr());
    let room = chip.map_or(0, |c| options.map_or(c.flash, |o| o.flash(c)));
    Some(vec![
        Region { name: FLASH.into(), used: flash, total: room.into() },
        Region { name: "RAM".into(), used: ram, total: chip.map_or(0, |c| c.ram).into() },
    ])
}

/// On Windows a console program would flash its own window.
fn hide_window(_cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        _cmd.creation_flags(0x0800_0000);
    }
}

/// The smallest program partition: every version of the program must fit in it.
fn smallest_app(table: &[u8]) -> Option<u64> {
    table
        .as_chunks::<32>()
        .0
        .iter()
        .take_while(|e| e[..2] != [0xFF, 0xFF])
        .filter(|e| e[..2] == [0xAA, 0x50] && e[2] == 0)
        .map(|e| u64::from(u32::from_le_bytes([e[8], e[9], e[10], e[11]])))
        .min()
}

fn ram(map: &Path, env: &Env, family: Family) -> Option<Vec<Region>> {
    let python = env.find("python").or_else(|| env.find("python3"))?;
    let mut cmd = std::process::Command::new(python);
    match family {
        Family::Esp32 => cmd.args(["-m", "esp_idf_size", "--format", "json2"]),
        Family::Esp8266 => cmd.arg(env.idf.join("tools/idf_size.py")).arg("--json"),
        Family::Avr => return None,
    };
    cmd.arg(map);
    cmd.envs(env.vars.iter().map(|(k, v)| (k, v)));
    // Older versions of the tool know the `json2` format only with this setting.
    cmd.env("ESP_IDF_SIZE_NG", "1");
    hide_window(&mut cmd);
    let out = cmd.stdin(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    let v = serde_json::from_slice(&out.stdout).ok()?;
    match family {
        Family::Esp32 => parse_ram(&v),
        Family::Esp8266 => parse_old_ram(&v),
        Family::Avr => None,
    }
}

/// The output of `idf_size.py` from ESP8266_RTOS_SDK.
fn parse_old_ram(v: &Value) -> Option<Vec<Region>> {
    let region = |name: &str, used: &str, free: &str| {
        let used = v[used].as_u64()?;
        Some(Region { name: name.into(), used, total: used + v[free].as_u64()? })
    };
    Some(vec![region("DRAM", "used_dram", "available_dram")?, region("IRAM", "used_iram", "available_iram")?])
}

fn parse_ram(v: &Value) -> Option<Vec<Region>> {
    let regions = v["layout"].as_array()?.iter().filter_map(|l| {
        let name = l["name"].as_str().filter(|n| matches!(*n, "DRAM" | "DIRAM" | "IRAM"))?;
        Some(Region { name: name.into(), used: l["used"].as_u64()?, total: l["total"].as_u64()? })
    });
    let mut regions: Vec<_> = regions.collect();
    regions.sort_by_key(|r| r.name == "IRAM");
    Some(regions)
}

pub fn bytes(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.2} MB", n as f64 / 1_048_576.0),
    }
}

fn signed(n: i64) -> String {
    let sign = match n {
        0 => "",
        1.. => "+",
        _ => "-",
    };
    sign.to_owned() + &bytes(n.unsigned_abs())
}

/// The usage bar: one color, and an almost full one in the warning color.
fn meter(ui: &Ui, rect: Rect, r: &Region) {
    let v = ui.visuals();
    let color = match (r.nearly_full(), v.dark_mode) {
        (true, _) => v.warn_fg_color,
        (_, true) => Color32::from_rgb(0x5B, 0x9B, 0xD8),
        (_, false) => Color32::from_rgb(0x2B, 0x6C, 0xA8),
    };
    let round = rect.height() / 2.0;
    ui.painter().rect_filled(rect, round, v.text_color().gamma_multiply(0.2));
    let part = r.fraction().unwrap_or(0.0).min(1.0) * rect.width();
    if part > 0.0 {
        let part = Rect::from_min_size(rect.min, vec2(part.max(rect.height()), rect.height()));
        ui.painter().rect_filled(part, round, color);
    }
}

/// The size on the status bar; a click shows a chart with all areas. In a tight bar the charts and the difference disappear first, and
/// then the whole.
pub fn status(ui: &mut Ui, report: &Report) {
    const BAR: Vec2 = vec2(44.0, 6.0);
    let shown: Vec<_> = report.now.regions.first().map(|r| (FLASH, r)).into_iter().chain(report.ram().map(|r| ("RAM", r))).collect();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let change = report.change(FLASH).filter(|c| *c != 0).map(|c| format!("({})", signed(c)));
    let texts: Vec<_> = shown.iter().map(|(name, r)| format!("{name} {}", r.percent())).collect();
    let warn = shown.iter().any(|(_, r)| r.nearly_full());
    let color = ui.visuals().warn_fg_color;
    let gap = ui.spacing().icon_spacing;
    let width = |t: &str| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), color).size().x + gap;
    // The separator, the button margins and the warning icon.
    let small = texts.iter().map(|t| width(t)).sum::<f32>() + 2.0 * ui.spacing().button_padding.x + 40.0;
    let full = small + change.as_deref().map_or(0.0, width) + shown.len() as f32 * (BAR.x + gap);
    let room = ui.available_width();
    if room < small {
        return;
    }
    let wide = room >= full;
    ui.separator();
    let mut atoms = egui::Atoms::default();
    if warn {
        atoms.push_right(Icon::WARNING.mark_atom(color));
    }
    let slots = [IdSalt::new("flash"), IdSalt::new("ram")];
    for (i, text) in texts.iter().enumerate() {
        atoms.push_right(text.clone());
        if wide {
            atoms.push_right(Atom::custom(slots[i], BAR));
            if i == 0 && let Some(c) = &change {
                atoms.push_right(c.clone());
            }
        }
    }
    let button = Button::new(atoms).frame_when_inactive(false).atom_ui(ui);
    if wide {
        for (slot, (_, r)) in slots.into_iter().zip(&shown) {
            if let Some(rect) = button.rect(slot) {
                meter(ui, rect, r);
            }
        }
    }
    let r = button.response.on_hover_text(tr!("size.hint"));
    Popup::menu(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| details(ui, report));
}

/// The usage chart of all areas.
fn details(ui: &mut Ui, report: &Report) {
    ui.set_max_width(460.0);
    ui.strong(tr!("menu.size"));
    ui.add_space(4.0);
    Grid::new("size").num_columns(4).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
        for r in &report.now.regions {
            if r.nearly_full() {
                Icon::WARNING.label(ui, ui.visuals().warn_fg_color, &r.name);
            } else {
                ui.label(&r.name);
            }
            let (rect, _) = ui.allocate_exact_size(vec2(150.0, 10.0), egui::Sense::hover());
            meter(ui, rect, r);
            ui.label(match r.total {
                0 => bytes(r.used),
                t => format!("{} / {} ({})", bytes(r.used), bytes(t), r.percent()),
            });
            ui.label(report.change(&r.name).map_or_else(String::new, signed));
            ui.end_row();
        }
    });
    ui.add_space(icons::GAP);
    ui.label(RichText::new(if report.before.is_some() { tr!("size.compared") } else { tr!("size.first") }).weak());
    ui.label(RichText::new(tr!("size.about")).weak());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn size(target: &str, stamp: u128, used: u64) -> Size {
        Size { target: target.into(), stamp, regions: vec![Region { name: FLASH.into(), used, total: 1000 }] }
    }

    #[test]
    fn change_is_counted_from_previous_build() {
        let change = |r: &Report| r.change(FLASH);
        let a = Report::new(size("esp32", 1, 100), None);
        assert_eq!(change(&a), None);
        let b = Report::new(size("esp32", 2, 150), Some(a));
        assert_eq!(change(&b), Some(50));
        // Running again without changes in the code does not reset the difference.
        let c = Report::new(size("esp32", 2, 150), Some(b));
        assert_eq!(change(&c), Some(50));
        let d = Report::new(size("esp32", 3, 120), Some(c));
        assert_eq!(change(&d), Some(-30));
        assert_eq!(change(&Report::new(size("esp32c3", 4, 90), Some(d))), None);
    }

    #[test]
    fn smallest_app_partition_is_found() {
        let entry = |kind: u8, size: u32| {
            let mut e = vec![0xAA, 0x50, kind, 0, 0, 0, 1, 0];
            e.extend(size.to_le_bytes());
            e.resize(32, 0);
            e
        };
        let mut t = [entry(1, 0x1000), entry(0, 0x20_0000), entry(0, 0x10_0000)].concat();
        t.extend([0xEB; 32]);
        t.extend([0xFF; 64]);
        assert_eq!(smallest_app(&t), Some(0x10_0000));
        assert_eq!(smallest_app(&entry(1, 0x1000)), None);
        assert_eq!(smallest_app(&[]), None);
    }

    #[test]
    fn only_program_memory_is_listed() {
        let v = json!({"layout": [
            {"name": "Flash Code", "total": 0, "used": 5}, {"name": "IRAM", "total": 16384, "used": 16384},
            {"name": "DIRAM", "total": 1000, "used": 960}, {"name": "RTC SLOW", "total": 8192, "used": 64},
        ]});
        let r = parse_ram(&v).unwrap();
        assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["DIRAM", "IRAM"]);
        assert_eq!([r[0].nearly_full(), r[1].nearly_full()], [true, false]);
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!([bytes(0), bytes(1023), bytes(142_256), bytes(1 << 20)], ["0 B", "1023 B", "138.9 KB", "1.00 MB"]);
        assert_eq!([signed(0), signed(-300), signed(2048)], ["0 B", "-300 B", "+2.0 KB"]);
    }
}
