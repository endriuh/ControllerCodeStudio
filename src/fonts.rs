//! The fonts of the program and the font of the “Terminal” and “AI” tabs, which can also be a monospaced font of the system.
//!
//! The program has its own fonts (`assets/fonts`, made by `scripts/build-fonts.py`), so it looks the same on every system.

use crate::terminal;
use crate::ui::LIGHT_FONT;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The font family of the “Terminal” and “AI” tabs.
pub const TERMINAL: &str = "terminal";
/// The family of the preview in the settings, so that a font being chosen does not change the running terminals.
pub const PREVIEW: &str = "terminal-preview";

const MONO: &str = "CCS Mono";
const MONO_LIGHT: &str = "CCS Mono Light";
/// The names of the built-in fonts in the settings of older versions.
const OLD_NAMES: [(&str, &str); 2] = [("DejaVu Sans Mono", MONO), ("JetBrains Mono NL Light", MONO_LIGHT)];

const LIGHT: &[u8] = include_bytes!("../assets/fonts/CcsMono-Light.ttf");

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
        Self::built_in(MONO)
    }
}

impl Font {
    fn built_in(name: &str) -> Self {
        Self { name: name.into(), file: PathBuf::new(), index: 0 }
    }

    /// Renames a built-in font saved by an older version. A font of the system has a file and keeps its name.
    pub(crate) fn update_name(&mut self) {
        if self.file.as_os_str().is_empty()
            && let Some((_, new)) = OLD_NAMES.iter().find(|(old, _)| *old == self.name)
        {
            self.name = (*new).into();
        }
    }

    /// A missing or damaged file gives the default font: `egui` would end the program because of it.
    fn data(&self) -> FontData {
        if let Ok(bytes) = std::fs::read(&self.file)
            && skrifa::FontRef::from_index(&bytes, self.index).is_ok()
        {
            return FontData { index: self.index, ..FontData::from_owned(bytes) };
        }
        FontData::from_static(if self.name == MONO_LIGHT { LIGHT } else { include_bytes!("../assets/fonts/CcsMono.ttf") })
    }
}

/// The fonts of the interface and the code. The fonts of `egui` are not used: the program is built without them.
fn base() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let all: [(&str, &'static [u8], f32); 4] = [
        ("sans", include_bytes!("../assets/fonts/CcsSans-Light.ttf"), 1.0),
        ("code", include_bytes!("../assets/fonts/CcsCode.ttf"), 1.0),
        // Symbols are larger than letters, so they are made smaller.
        ("emoji", include_bytes!("../assets/fonts/CcsEmoji.ttf"), 0.81),
        ("symbols", include_bytes!("../assets/fonts/CcsSymbols.ttf"), 0.9),
    ];
    for (name, bytes, scale) in all {
        let data = FontData::from_static(bytes).tweak(FontTweak { scale, ..FontTweak::default() });
        fonts.font_data.insert(name.into(), data.into());
    }
    let family = |names: [&str; 4]| names.map(str::to_owned).to_vec();
    // The code font supplements the interface font with arrows and symbols, and the interface font supplements it with e.g. √.
    fonts.families.insert(FontFamily::Proportional, family(["sans", "emoji", "symbols", "code"]));
    fonts.families.insert(FontFamily::Monospace, family(["code", "sans", "emoji", "symbols"]));
    fonts
}

/// The console has its own, lighter font.
pub fn install(ctx: &egui::Context, chosen: &Font, preview: &Font) {
    let mut fonts = base();
    let mut add = |name: &str, data: FontData, rest: &[&str], base: FontFamily| {
        fonts.font_data.insert(name.into(), data.into());
        let mut family: Vec<String> = std::iter::once(&name).chain(rest).map(|n| (*n).to_owned()).collect();
        family.extend(fonts.families.get(&base).into_iter().flatten().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    };
    add(terminal::FONT, FontData::from_static(LIGHT), &[], FontFamily::Monospace);
    add(TERMINAL, chosen.data(), &[terminal::FONT], FontFamily::Monospace);
    add(PREVIEW, preview.data(), &[terminal::FONT], FontFamily::Monospace);
    add(LIGHT_FONT, FontData::from_static(include_bytes!("../assets/fonts/CcsSans.ttf")), &[], FontFamily::Proportional);
    ctx.set_fonts(fonts);
}

/// The built-in fonts and the monospaced fonts of the system, if it has `fc-list` (Linux).
pub fn available() -> Vec<Font> {
    let out = std::process::Command::new("fc-list")
        .args([":spacing=100:lang=en", "--format", "%{family[0]}|%{weight}|%{slant}|%{index}|%{file}\n"])
        .output();
    let mut all: Vec<_> = [MONO, MONO_LIGHT].map(Font::built_in).into();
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
        if !known || name.is_empty() || best.get(name).is_some_and(|(d, _)| *d <= far) {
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
                    Variable|[0 210]|0|65538|/f/v.ttc\nbroken\n";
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
        assert_ne!(len(&Font::built_in(MONO_LIGHT)), len(&Font::default()));
    }

    #[test]
    fn built_in_fonts_of_older_settings_get_new_names() {
        for (old, new) in OLD_NAMES {
            let mut font = Font::built_in(old);
            font.update_name();
            assert_eq!(font, Font::built_in(new));
        }
        let system = Font { name: OLD_NAMES[0].0.into(), file: "/f/dejavu.ttf".into(), index: 0 };
        let mut font = system.clone();
        font.update_name();
        assert_eq!(font, system);
    }

    #[test]
    fn every_font_of_the_program_is_valid_and_its_own() {
        use skrifa::{MetadataProvider, string::StringId};
        let builtin = [Font::built_in(MONO).data(), Font::built_in(MONO_LIGHT).data()];
        let light = FontData::from_static(include_bytes!("../assets/fonts/CcsSans.ttf"));
        let base = base();
        for data in base.font_data.values().map(|d| &**d).chain(&builtin).chain([&light]) {
            let font = skrifa::FontRef::new(data.font.as_ref().as_ref()).unwrap();
            let text = |id| font.localized_strings(id).english_or_first().unwrap().to_string();
            assert!(text(StringId::FAMILY_NAME).contains("CCS "));
            // The licenses require the information about the original authors.
            assert!(text(StringId::COPYRIGHT_NOTICE).starts_with("Copyright") && text(StringId::LICENSE_DESCRIPTION).len() > 1000);
        }
    }
}
