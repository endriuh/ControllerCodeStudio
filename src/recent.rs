//! A row of the project list on the start screen and its menu.

use crate::idf::Family;
use crate::settings::RecentProject;
use egui::{Align2, Button, Color32, CornerRadius, FontId, Id, Popup, Rect, Response, Sense, Ui, pos2, vec2};
use std::path::Path;

const HEIGHT: f32 = 50.0;
const ICON: f32 = 28.0;
/// Colors to choose from; on the light ones in the last row the letter is dark (`letter_color`).
const PALETTE: [u32; 24] = [
    0xC0392B, 0xC4572B, 0xA8680F, 0x8A6D1F, 0x6B7A1E, 0x2E8B57,
    0x2B6B40, 0x1F8A8A, 0x17738F, 0x2F80C2, 0x2C5AA0, 0x4B4FC4,
    0x7A55C7, 0x9A3FB0, 0xB8478F, 0xB83260, 0x7A5240, 0x5B6672,
    0xFFFFFF, 0xBFC4CB, 0xF2C230, 0x8BC34A, 0x6EC1F0, 0xF48FB1,
];
const PALETTE_COLUMNS: usize = 6;

pub enum RowAction {
    Open,
    /// `None` restores the default color.
    Color(Option<[u8; 3]>),
    CopyPath,
    OpenFolder,
    Forget,
}

/// Draws a project: an icon with a letter, the name, the path and the menu under the three dots.
pub fn row(ui: &mut Ui, r: &RecentProject, color: Option<[u8; 3]>, opened: &str) -> Option<RowAction> {
    let exists = r.path.is_file();
    let dir = r.path.parent().unwrap_or(&r.path);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let id = Id::unique(("project", &r.path));
    let platform = Family::of_target(&r.target).name();
    let sense = if exists { Sense::click() } else { Sense::hover() };
    let row = ui.interact(rect, id, sense);
    row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, exists, format!("{}\n{}\n{platform}", r.name, dir.display())));
    // The dots added after the row lie above it, so they are the ones that get the click.
    let dots_rect = Rect::from_center_size(pos2(rect.right() - 22.0, rect.center().y), vec2(28.0, 32.0));
    let dots = ui.interact(dots_rect, id.with("menu"), Sense::click());
    dots.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr!("start.project_menu")));
    let menu_open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&dots));
    let active = ui.rect_contains_pointer(rect) || row.has_focus() || dots.has_focus() || menu_open;

    if ui.is_rect_visible(rect) {
        let shown = color.map_or_else(|| icon_color(&r.name), rgb);
        paint(ui, rect, r, shown, dir, exists, opened, active);
        if active {
            paint_dots(ui, &dots, menu_open);
        }
    }

    let mut action = (exists && row.clicked()).then_some(RowAction::Open);
    if !menu_open {
        row.on_hover_text(dir.display().to_string());
    }
    let mut picked = None;
    Popup::menu(&dots).show(|ui| {
        ui.set_min_width(170.0);
        let mut item = |ui: &mut Ui, on: bool, text: &str, hint: &str, a: RowAction| {
            let mut b = ui.add_enabled(on, Button::new(text));
            if !hint.is_empty() {
                b = b.on_hover_text(hint);
            }
            if b.clicked() {
                action = Some(a);
                ui.close();
            }
        };
        item(ui, exists, tr!("start.menu_open"), "", RowAction::Open);
        ui.menu_button(tr!("start.menu_color"), |ui| {
            if let Some(c) = palette(ui, color) {
                picked = Some(RowAction::Color(c));
                ui.close();
            }
        });
        item(ui, true, tr!("start.menu_copy_path"), "", RowAction::CopyPath);
        item(ui, dir.is_dir(), tr!("start.menu_open_folder"), "", RowAction::OpenFolder);
        item(ui, true, tr!("start.menu_forget"), tr!("start.menu_forget_hint"), RowAction::Forget);
    });
    picked.or(action)
}

/// Color boxes and returning to the default; returns the choice.
fn palette(ui: &mut Ui, current: Option<[u8; 3]>) -> Option<Option<[u8; 3]>> {
    let mut chosen = None;
    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
    for line in PALETTE.chunks(PALETTE_COLUMNS) {
        ui.horizontal(|ui| {
            for &hex in line {
                let [_, r, g, b] = hex.to_be_bytes();
                let c = [r, g, b];
                let (rect, field) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                let on = current == Some(c);
                field.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("#{hex:06X}")));
                paint_tile(ui.painter(), ui.visuals(), rect, rgb(c));
                if on || field.hovered() || field.has_focus() {
                    let stroke = egui::Stroke::new(2.0, ui.visuals().strong_text_color());
                    ui.painter().rect_stroke(rect, CornerRadius::same(6), stroke, egui::StrokeKind::Outside);
                }
                if field.clicked() {
                    chosen = Some(Some(c));
                }
            }
        });
    }
    if ui.add_enabled(current.is_some(), Button::new(tr!("start.color_default"))).clicked() {
        chosen = Some(None);
    }
    chosen
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// A square in the icon color. White and light gray get an outline in the light theme, because otherwise they would blend with the
/// background or with a highlighted row.
fn paint_tile(p: &egui::Painter, v: &egui::Visuals, rect: Rect, color: Color32) {
    p.rect_filled(rect, CornerRadius::same(6), color);
    if !v.dark_mode && color.r().min(color.g()).min(color.b()) > 0xB0 {
        let stroke = egui::Stroke::new(1.0, Color32::from_gray(0x8C));
        p.rect_stroke(rect, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
    }
}

/// A white letter, and a dark one on a light color.
fn letter_color(background: Color32) -> Color32 {
    let [r, g, b, _] = background.to_array().map(u32::from);
    if 299 * r + 587 * g + 114 * b > 150_000 { Color32::from_rgb(0x21, 0x25, 0x2C) } else { Color32::WHITE }
}

#[allow(clippy::too_many_arguments)]
fn paint(ui: &Ui, rect: Rect, r: &RecentProject, color: Color32, dir: &Path, exists: bool, opened: &str, active: bool) {
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let v = ui.visuals();
    if active {
        p.rect_filled(rect, CornerRadius::same(6), v.widgets.hovered.weak_bg_fill);
    }
    let icon = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(ICON, ICON));
    paint_tile(&p, v, icon, if exists { color } else { color.gamma_multiply(0.4) });
    let letter = r.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    p.text(icon.center(), Align2::CENTER_CENTER, letter, FontId::proportional(15.0), letter_color(color));

    let left = icon.right() + 12.0;
    let right = rect.right() - 44.0;
    let small = FontId::proportional(12.5);
    let name_color = if exists { v.strong_text_color() } else { v.weak_text_color() };
    p.text(pos2(left, rect.top() + 6.0), Align2::LEFT_TOP, &r.name, FontId::proportional(16.0), name_color);
    let (note, note_color) = if exists { (opened, v.weak_text_color()) } else { (tr!("start.file_missing"), v.error_fg_color) };
    p.text(pos2(right, rect.top() + 8.0), Align2::RIGHT_TOP, note, small.clone(), note_color);
    let platform = p.text(pos2(right, rect.bottom() - 6.0), Align2::RIGHT_BOTTOM, Family::of_target(&r.target).name(), small.clone(), v.weak_text_color());
    let fits = |t: &str| p.layout_no_wrap(t.to_owned(), small.clone(), Color32::WHITE).size().x <= platform.left() - 16.0 - left;
    let path = shorten(&home_relative(dir, dirs::home_dir().as_deref()), fits);
    p.text(pos2(left, rect.bottom() - 6.0), Align2::LEFT_BOTTOM, path, small, v.weak_text_color());
}

/// Drawn, because the “⋮” character in the fallback font is small and unevenly placed.
fn paint_dots(ui: &Ui, dots: &Response, open: bool) {
    let look = if open { &ui.visuals().widgets.open } else { ui.style().interact(dots) };
    if open || dots.hovered() || dots.has_focus() {
        ui.painter().rect_filled(dots.rect, CornerRadius::same(6), look.bg_fill);
    }
    for dy in [-6.0, 0.0, 6.0] {
        ui.painter().circle_filled(dots.rect.center() + vec2(0.0, dy), 1.8, ui.visuals().strong_text_color());
    }
}

/// A fixed color depending on the name, on which a white letter is readable.
fn icon_color(name: &str) -> Color32 {
    const COLORS: [u32; 8] = [0x2F80C2, 0xB8478F, 0xC4572B, 0x2E8B57, 0x7A55C7, 0xB0403C, 0x1F8A8A, 0x8A6D1F];
    let n = name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    let c = COLORS[n as usize % COLORS.len()];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn home_relative(dir: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| dir.strip_prefix(h).ok()) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => dir.display().to_string(),
    }
}

/// Shortens the text in the middle, because the end of a path is the most important.
fn shorten(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| -> String {
        let head = keep / 2;
        chars[..head].iter().chain(&['…']).chain(&chars[chars.len() - (keep - head)..]).collect()
    };
    let (mut low, mut high) = (0, chars.len());
    while high - low > 1 {
        let mid = (low + high) / 2;
        if fits(&cut(mid)) { low = mid } else { high = mid }
    }
    cut(low)
}

/// Opens a directory in the default file manager.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let status = std::process::Command::new(program)
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    // Windows Explorer returns an error even when it has opened the window.
    if status.success() || cfg!(windows) { Ok(()) } else { Err(format!("{program}: {status}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_path_is_shortened_in_the_middle() {
        let fits = |t: &str| t.chars().count() <= 11;
        assert_eq!(shorten("~/shórty", fits), "~/shórty");
        assert_eq!(shorten("~/projects/żółw-hut", fits), "~/pro…w-hut");
        assert_eq!(shorten("abc", |_| false), "…");
    }

    #[test]
    fn letter_is_dark_only_on_the_light_row() {
        for (i, hex) in PALETTE.into_iter().enumerate() {
            let [_, r, g, b] = hex.to_be_bytes();
            assert_eq!(letter_color(rgb([r, g, b])) == Color32::WHITE, i < 18, "#{hex:06X}");
        }
    }

    #[test]
    fn home_is_replaced_by_tilde() {
        let home = Some(Path::new("/home/ola"));
        assert_eq!(home_relative(Path::new("/home/ola/a/b"), home), Path::new("~/a/b").display().to_string());
        assert_eq!(home_relative(Path::new("/home/olaf/a"), home), "/home/olaf/a");
    }
}
