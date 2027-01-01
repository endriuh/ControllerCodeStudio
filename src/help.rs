//! Windows of the “Help” menu: information about the program and its license.

use crate::app::App;
use crate::dialogs::title;
use crate::icons::Icon;
use egui::{OpenUrl, RichText, ScrollArea, Ui, vec2};

const NAME: &str = "ControllerCodeStudio";
pub const PAGE: &str = "https://github.com/endriuh/ControllerCodeStudio";
/// The user guide is the README of the repository.
pub const GUIDE: &str = "https://github.com/endriuh/ControllerCodeStudio#readme";
pub const ISSUES: &str = "https://github.com/endriuh/ControllerCodeStudio/issues";
const LICENSE: &str = include_str!("../LICENSE.md");
const LICENSE_NAME: &str = "PolyForm Noncommercial 1.0.0";

pub fn open(ui: &Ui, url: &str) {
    ui.ctx().open_url(OpenUrl::new_tab(url));
}

/// The copyright line, taken from the license so that it is in one place.
fn copyright() -> &'static str {
    let line = LICENSE.lines().next().unwrap_or_default().trim_start_matches("Required Notice: ");
    line.split(" (").next().unwrap_or(line)
}

/// The program version and the system, for problem reports.
fn details() -> String {
    format!("{NAME} {} ({} {})", crate::VERSION, std::env::consts::OS, std::env::consts::ARCH)
}

/// Returns whether to open the license.
pub fn about(app: &App, ui: &mut Ui) -> bool {
    ui.set_width(460.0);
    title(ui, tr!("help.about"));
    ui.horizontal(|ui| {
        ui.add(egui::Image::new(&app.icon).fit_to_exact_size(vec2(64.0, 64.0)).alt_text(tr!("start.icon")));
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(NAME).size(18.0).strong());
            ui.label(tr!("start.tagline"));
            ui.weak(tr!("start.version", version = crate::VERSION));
        });
    });
    ui.add_space(10.0);
    ui.label(copyright());
    ui.label(tr!("help.license_name", name = LICENSE_NAME));
    ui.label(tr!("help.system", system = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)));
    if ui.link(PAGE).clicked() {
        open(ui, PAGE);
    }
    ui.add_space(10.0);
    let mut license = false;
    ui.horizontal(|ui| {
        license = ui.button(tr!("help.license")).clicked();
        if ui.button(tr!("help.copy")).on_hover_text(tr!("help.copy_hint")).clicked() {
            ui.ctx().copy_text(details());
        }
        if ui.button(tr!("common.close")).clicked() {
            ui.close();
        }
    });
    license
}

pub fn license(ui: &mut Ui) {
    let screen = ui.ctx().content_rect().size();
    ui.set_width((screen.x - 80.0).min(720.0));
    title(ui, tr!("help.license"));
    Icon::INFO.label(ui, ui.visuals().strong_text_color(), RichText::new(tr!("help.summary")).strong());
    ui.weak(tr!("help.binding"));
    ui.add_space(6.0);
    ui.separator();
    // A fixed height: opened from the “About” window, the text would otherwise grow for a few frames and move the button.
    let height = (screen.y - 260.0).clamp(120.0, 460.0);
    ScrollArea::vertical().id_salt("license").min_scrolled_height(height).max_height(height).auto_shrink(false).show(ui, |ui| {
        for line in LICENSE.lines().filter(|l| !l.is_empty()) {
            let text = plain(line);
            if let Some(head) = text.strip_prefix("## ") {
                ui.add_space(6.0);
                ui.label(RichText::new(head).size(15.0).strong());
            } else if let Some(head) = text.strip_prefix("# ") {
                ui.add_space(6.0);
                ui.label(RichText::new(head).size(18.0).strong());
            } else if let Some(quote) = text.strip_prefix("> ") {
                ui.indent("quote", |ui| ui.label(quote));
            } else {
                ui.label(text);
            }
        }
    });
    ui.add_space(10.0);
    if ui.button(tr!("common.close")).clicked() {
        ui.close();
    }
}

/// A line of the license without the Markdown marks: emphasis, code, addresses in `<…>` and links to other sections.
fn plain(line: &str) -> String {
    let mut text = line.replace("**", "").replace(['*', '`'], "");
    if let Some(url) = text.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
        return url.to_owned();
    }
    while let Some(middle) = text.find("](#") {
        let (Some(start), Some(end)) = (text[..middle].rfind('['), text[middle..].find(')')) else { break };
        text = format!("{}{}{}", &text[..start], &text[start + 1..middle], &text[middle + end + 1..]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_has_no_markdown_marks() {
        assert!(copyright().starts_with("Copyright 2") && copyright().ends_with("endriuh"), "{}", copyright());
        assert!(LICENSE.contains("# PolyForm Noncommercial License 1.0.0"));
        let text: Vec<_> = LICENSE.lines().map(plain).collect();
        assert!(text.iter().all(|l| !l.contains(['*', '`', '[', ']', '<'])), "{text:?}");
        assert!(text.iter().any(|l| l.contains("according to Distribution License and make changes")));
    }
}
