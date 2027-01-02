//! Icons of files, folders and buttons. The images are in `assets/icons`; as SVG they are sharp at every zoom level. Button marks
//! (`assets/icons/mark`) are white and get the color of the text.

use egui::{Atom, AtomExt, Button, Color32, Image, ImageSource, Response, RichText, Ui, WidgetInfo, vec2};

/// The side of an icon on the screen.
const SIZE: f32 = 16.0;

/// The side of a mark on an ordinary button.
const MARK: f32 = 12.0;
/// The space between the mark and the text.
pub const GAP: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Icon {
    uri: &'static str,
    svg: &'static [u8],
    /// The name of a button with just a mark, for screen readers; it is not drawn.
    alt: &'static str,
}

/// The same icon that project files have in the system (`assoc.rs`).
const PROJECT: Icon = Icon { uri: "bytes://icons/project.svg", svg: include_bytes!("../assets/project.svg"), alt: "" };

macro_rules! icon {
    ($name:expr) => {
        Icon {
            uri: concat!("bytes://icons/", $name, ".svg"),
            svg: include_bytes!(concat!("../assets/icons/", $name, ".svg")),
            alt: "",
        }
    };
}

macro_rules! mark {
    ($name:literal, $alt:literal) => {
        Icon { alt: $alt, ..icon!(concat!("mark/", $name)) }
    };
}

impl Icon {
    /// Scrolling the tabs.
    pub const NEXT: Self = mark!("right", "▶");
    pub const PREVIOUS: Self = mark!("left", "◀");
    pub const CLOSE: Self = mark!("close", "✖");
    pub const DOWN: Self = mark!("down", "⏷");
    pub const UP: Self = mark!("up", "⏶");
    pub const RIGHT: Self = mark!("right", "⏵");
    pub const LEFT: Self = mark!("left", "⏴");
    pub const PLAY: Self = mark!("play", "");
    pub const STOP: Self = mark!("stop", "");
    pub const PLUS: Self = mark!("plus", "");
    pub const CHECK: Self = mark!("check", "");
    pub const DOWNLOAD: Self = mark!("download", "");
    pub const IMPORT: Self = mark!("import", "");
    pub const OPEN: Self = mark!("open", "");
    pub const BUILD: Self = mark!("build", "");
    pub const SETTINGS: Self = mark!("settings", "");
    pub const TOOLS: Self = mark!("tools", "");
    /// A chip, like the program icon.
    pub const CHIP: Self = mark!("chip", "");
    pub const WARNING: Self = mark!("warning", "");
    pub const BULB: Self = mark!("bulb", "");
    pub const INFO: Self = mark!("info", "");
    /// The “Help” menu on the start screen.
    pub const HELP: Self = mark!("help", "");
    pub const LOCK: Self = mark!("lock", "");
    pub const MONITOR: Self = mark!("monitor", "");
    pub const RESET: Self = mark!("reset", "");
    pub const DEBUG: Self = mark!("debug", "");
    pub const PAUSE: Self = mark!("pause", "");
    pub const STEP_OVER: Self = mark!("step-over", "");
    pub const STEP_INTO: Self = mark!("step-into", "");
    pub const STEP_OUT: Self = mark!("step-out", "");
    pub const SUN: Self = mark!("sun", "");
    pub const MOON: Self = mark!("moon", "");

    pub const PULL: Self = mark!("pull", "");
    pub const PUSH: Self = mark!("push", "");
    pub const MERGE: Self = mark!("merge", "");
    pub const BRANCH: Self = mark!("branch", "");
    pub const UNDO: Self = mark!("undo", "");
    pub const LOG: Self = mark!("log", "");
    pub const HISTORY: Self = mark!("history", "");
    /// The only mark with its own colors: a blue and a green arrow. Draw it in white.
    pub const DIFF: Self = mark!("diff", "");
    pub const IGNORE: Self = mark!("ignore", "");

    pub const FUNCTION: Self = mark!("function", "");
    /// A class function, a virtual function and one overriding a base class function.
    pub const MEMBER: Self = mark!("member", "");
    pub const VIRTUAL: Self = mark!("virtual", "");
    pub const OVERRIDE: Self = mark!("override", "");
    pub const FOLD: Self = mark!("fold", "");
    pub const UNFOLD: Self = mark!("unfold", "");
    /// Grouping files by folder.
    pub const GROUP: Self = mark!("group", "");
    pub const TYPE: Self = mark!("type", "");
    pub const ENUM: Self = mark!("enum", "");
    pub const VARIABLE: Self = mark!("variable", "");
    pub const NAMESPACE: Self = mark!("namespace", "");

    pub const FOLDER: Self = icon!("folder");

    /// `top` means a folder directly in the project directory: only there do `main` and `build` have their meaning.
    pub fn folder(name: &str, top: bool) -> Self {
        match name {
            "build" if top => icon!("folder-build"),
            "main" if top => icon!("folder-main"),
            _ => Self::FOLDER,
        }
    }

    pub fn file(name: &str) -> Self {
        let name = name.to_lowercase();
        if name == "cmakelists.txt" {
            return icon!("cmake");
        }
        if name == "sdkconfig" || name.starts_with("sdkconfig.") {
            return icon!("config");
        }
        match name.rsplit_once('.').map_or("", |(_, ext)| ext) {
            "c" => icon!("c"),
            "cpp" | "cc" | "cxx" => icon!("cpp"),
            "h" => icon!("h"),
            "hpp" | "hh" | "hxx" => icon!("hpp"),
            "yml" | "yaml" => icon!("yml"),
            "md" => icon!("md"),
            "cmake" => icon!("cmake"),
            "json" => icon!("json"),
            "xml" | "xsd" | "xsl" => icon!("xml"),
            "html" | "htm" => icon!("html"),
            "py" | "pyw" | "pyi" => icon!("py"),
            "sh" | "bash" | "zsh" | "fish" | "bat" | "cmd" | "ps1" => icon!("script"),
            crate::project::EXT => PROJECT,
            "gitignore" => icon!("ignore"),
            _ => icon!("text"),
        }
    }

    fn image(self) -> Image<'static> {
        Image::new(ImageSource::Bytes { uri: self.uri.into(), bytes: self.svg.into() })
    }

    /// An icon as a part of a button.
    pub fn atom(self) -> Atom<'static> {
        self.image().atom_size(vec2(SIZE, SIZE))
    }

    /// A mark with the given side and color.
    pub fn mark(self, size: f32, color: Color32) -> Image<'static> {
        self.image().alt_text(self.alt).fit_to_exact_size(vec2(size, size)).tint(color)
    }

    /// A mark as a part of a button whose color does not depend on the state.
    pub fn mark_atom(self, color: Color32) -> Atom<'static> {
        self.mark(MARK, color).atom_size(vec2(MARK, MARK))
    }

    /// A mark in the color of the button text, from `image_tint_follows_text_color`.
    pub fn follows_text(self) -> Atom<'static> {
        self.image().alt_text(self.alt).atom_size(vec2(MARK, MARK))
    }

    /// A button with just a mark.
    pub fn only(self) -> Button<'static> {
        Button::new(self.follows_text()).image_tint_follows_text_color(true)
    }

    /// A button with a mark and text.
    pub fn button(self, text: &str) -> Button<'static> {
        Button::new((self.follows_text(), text.to_owned())).image_tint_follows_text_color(true).gap(GAP)
    }

    /// Text with a mark at the beginning.
    pub fn label(self, ui: &mut Ui, color: Color32, text: impl Into<RichText>) -> Response {
        let text = text.into();
        let name = text.text().to_owned();
        let r = egui::WidgetAtom::new((self.mark_atom(color), text.color(color))).gap(GAP).show(ui).response;
        r.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Label, ui.is_enabled(), &name));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Icons are our own files, so the texts contain no characters that may be missing from the font.
    #[test]
    fn texts_have_no_symbols() {
        for text in [include_str!(concat!("../lang/", "pl.ccsl")), include_str!(concat!("../lang/", "en.ccsl"))] {
            let bad: Vec<_> = text.lines().filter(|l| l.contains(|c| matches!(c, '\u{2300}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}'))).collect();
            assert!(bad.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn icon_depends_on_name() {
        for (name, icon) in [
            ("main.c", "c"), ("a.cpp", "cpp"), ("a.h", "h"), ("a.hpp", "hpp"), ("A.HPP", "hpp"),
            ("idf_component.yml", "yml"), ("README.md", "md"), ("sdkconfig", "config"), ("sdkconfig.old", "config"),
            ("CMakeLists.txt", "cmake"), ("CMakePresets.json", "json"), (".gitignore", "ignore"),
            ("sample.ccsproj", "project"),
            ("a.xml", "xml"), ("index.html", "html"), ("a.htm", "html"), ("idf.py", "py"), ("export.sh", "script"), ("export.fish", "script"), ("install.bat", "script"), ("install.ps1", "script"),
            ("LICENSE", "text"), ("version.txt", "text"), ("h", "text"), ("", "text"),
        ] {
            assert_eq!(Icon::file(name).uri, format!("bytes://icons/{icon}.svg"), "{name}");
        }
        assert_ne!(Icon::folder("main", true), Icon::FOLDER);
        assert_eq!(Icon::folder("main", false), Icon::FOLDER);
    }
}
