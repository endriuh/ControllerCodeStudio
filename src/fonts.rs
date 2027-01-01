//! The fonts of the program and the font of the “Terminal” and “AI” tabs, chosen from the monospaced fonts of the system.

use crate::terminal;
use crate::ui::LIGHT_FONT;
use egui::{FontData, FontDefinitions, FontFamily};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The font family of the “Terminal” and “AI” tabs.
pub const TERMINAL: &str = "terminal";
/// The family of the preview in the settings, so that a font being chosen does not change the running terminals.
pub const PREVIEW: &str = "terminal-preview";

const DEJAVU: &str = "DejaVu Sans Mono";
const JETBRAINS: &str = "JetBrains Mono NL Light";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Font {
    pub name: String,
    /// Empty for a font built into the program.
    file: PathBuf,
    /// The number of the font in a `.ttc` file.
    index: u32,
}

impl Default for Font {
    fn default() -> Self {
        Self::built_in(DEJAVU)
    }
}

impl Font {
    fn built_in(name: &str) -> Self {
        Self { name: name.into(), file: PathBuf::new(), index: 0 }
    }

    /// A missing or damaged file gives the default font: `egui` would end the program because of it.
    fn data(&self) -> FontData {
        if let Ok(bytes) = std::fs::read(&self.file)
            && skrifa::FontRef::from_index(&bytes, self.index).is_ok()
        {
            return FontData { index: self.index, ..FontData::from_owned(bytes) };
        }
        FontData::from_static(if self.name == JETBRAINS { LIGHT } else { include_bytes!("../assets/DejaVuSansMono.ttf") })
    }
}

const LIGHT: &[u8] = include_bytes!("../assets/JetBrainsMonoNL-Light.ttf");

/// Hack supplements the interface font with arrows and symbols. The console has its own, lighter font.
pub fn install(ctx: &egui::Context, chosen: &Font, preview: &Font) {
    let mut fonts = FontDefinitions::default();
    if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
        f.push("Hack".into());
    }
    let mut add = |name: &str, data: FontData, rest: &[&str], base: FontFamily| {
        fonts.font_data.insert(name.into(), data.into());
        let mut family: Vec<String> = std::iter::once(&name).chain(rest).map(|n| (*n).to_owned()).collect();
        family.extend(fonts.families.get(&base).into_iter().flatten().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    };
    add(terminal::FONT, FontData::from_static(LIGHT), &[], FontFamily::Monospace);
    add(TERMINAL, chosen.data(), &[terminal::FONT], FontFamily::Monospace);
    add(PREVIEW, preview.data(), &[terminal::FONT], FontFamily::Monospace);
    add(LIGHT_FONT, FontData::from_static(include_bytes!("../assets/Ubuntu-R.ttf")), &[], FontFamily::Proportional);
    ctx.set_fonts(fonts);
}

/// The built-in fonts and the monospaced fonts of the system, if it has `fc-list` (Linux).
pub fn available() -> Vec<Font> {
    let out = std::process::Command::new("fc-list")
        .args([":spacing=100:lang=en", "--format", "%{family[0]}|%{weight}|%{slant}|%{index}|%{file}\n"])
        .output();
    let mut all: Vec<_> = [DEJAVU, JETBRAINS].map(Font::built_in).into();
    all.extend(parse(&out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()));
    all.sort_by_key(|f| f.name.to_lowercase());
    all
}

/// One font of each family: upright and with the weight closest to the regular one.
fn parse(list: &str) -> Vec<Font> {
    const REGULAR: i32 = 80;
    let mut best: BTreeMap<String, (i32, Font)> = BTreeMap::new();
    for line in list.lines() {
        let mut it = line.splitn(5, '|');
        let (Some(name), Some(weight), Some("0"), Some(index), Some(file)) = (it.next(), it.next(), it.next(), it.next(), it.next()) else {
            continue;
        };
        let file = PathBuf::from(file);
        let known = file.extension().is_some_and(|e| ["ttf", "otf", "ttc"].iter().any(|k| e.eq_ignore_ascii_case(k)));
        // The upper half of the number means a variant of a variable font, whose weight is a range.
        let index = index.parse::<u32>().unwrap_or(0) & 0xffff;
        let far = weight.parse::<f32>().map_or(0, |w| (w as i32 - REGULAR).abs());
        if !known || name.is_empty() || name == DEJAVU || best.get(name).is_some_and(|(d, _)| *d <= far) {
            continue;
        }
        best.insert(name.into(), (far, Font { name: name.into(), file, index }));
    }
    best.into_values().map(|(_, f)| f).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_regular_font_of_each_family() {
        let list = "Mono A|200|0|0|/f/a-bold.ttf\nMono A|80|0|0|/f/a.ttf\nMono A|80|100|0|/f/a-italic.ttf\nOld|80|0|0|/f/old.pfb\n\
                    DejaVu Sans Mono|80|0|0|/f/dejavu.ttf\nVariable|[0 210]|0|65538|/f/v.ttc\nbroken\n";
        let found: Vec<_> = parse(list).into_iter().map(|f| (f.name, f.file, f.index)).collect();
        assert_eq!(found, [("Mono A".into(), "/f/a.ttf".into(), 0), ("Variable".into(), "/f/v.ttc".into(), 2)]);
    }

    #[test]
    fn damaged_file_gives_the_default_font() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("bad.ttf");
        std::fs::write(&file, "not a font").unwrap();
        let len = |f: &Font| f.data().font.as_ref().as_ref().len();
        for file in [file, t.path().join("missing.ttf")] {
            assert_eq!(len(&Font { name: "Bad".into(), file, index: 0 }), len(&Font::default()));
        }
        assert_ne!(len(&Font::built_in(JETBRAINS)), len(&Font::default()));
    }
}
