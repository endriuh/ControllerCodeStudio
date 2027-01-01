//! Two versions of a file side by side, with the line numbers and a line to drag between them, or in a single column.

use crate::changes::{self, Row};
use crate::commit_ui::{divide, halves};
use crate::editor::{self, MAX_HIGHLIGHT};
use crate::highlight::{self, Colors, Kind, Lang};
use crate::icons::Icon;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Button, Color32, FontId, Label, Rangef, Rect, ScrollArea, Sense, TextStyle, Ui, UiBuilder, pos2, vec2};
use std::ops::Range;

/// Unchanged lines that stay visible next to every difference.
const AROUND: usize = 3;
/// Longer lines are cut, because laying them out would take too long.
const MAX_LINE: usize = 2000;
const BAR: f32 = 12.0;
const LEFT: f32 = 6.0;
/// The least room for the text of one version.
const MIN_TEXT: f32 = 80.0;

struct Side {
    text: String,
    lines: Vec<Range<usize>>,
    tokens: Vec<(Range<usize>, Kind)>,
}

impl Side {
    fn new(text: String, lang: Lang) -> Self {
        let mut at = 0;
        let lines = text
            .split_inclusive('\n')
            .map(|l| {
                let start = at;
                at += l.len();
                start..start + l.trim_end_matches('\n').len()
            })
            .collect();
        let tokens = highlight::tokenize(&text, if text.len() > MAX_HIGHLIGHT { Lang::Plain } else { lang });
        Self { text, lines, tokens }
    }

    /// The line with syntax colors.
    fn job(&self, line: usize, font: &FontId, height: f32, colors: &Colors, dark: bool) -> LayoutJob {
        let mut r = self.lines[line].clone();
        r.end = self.text.floor_char_boundary(r.end.min(r.start + MAX_LINE));
        let mut job = LayoutJob::default();
        let first = self.tokens.partition_point(|(t, _)| t.end <= r.start);
        for (t, kind) in self.tokens[first..].iter().take_while(|(t, _)| t.start < r.end) {
            let mut format = TextFormat::simple(font.clone(), colors.get(*kind, dark));
            format.line_height = Some(height);
            format.valign = egui::Align::Center;
            job.append(&self.text[t.start.max(r.start)..t.end.min(r.end)], 0.0, format);
        }
        job
    }
}

pub struct Diff {
    old: Side,
    new: Side,
    rows: Vec<Row>,
    /// Rows where the differences start.
    starts: Vec<usize>,
    /// Long unchanged parts are hidden.
    folded: bool,
    /// A single column: deleted lines above the added ones.
    unified: bool,
    /// The difference chosen with the arrows.
    at: usize,
    /// The row to scroll to.
    goto: Option<usize>,
    /// The longest line, in characters.
    widest: usize,
    /// The sideways scroll, common to both sides.
    shift: f32,
}

impl Diff {
    /// Compares the texts, so call it in a thread.
    pub fn new(old: String, new: String, lang: Lang) -> Self {
        let width = |l: &str| l.chars().take(MAX_LINE).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        let widest = old.lines().chain(new.lines()).map(width).max().unwrap_or(0);
        let (old, new) = (Side::new(old, lang), Side::new(new, lang));
        let mut d = Self { old, new, rows: vec![], starts: vec![], folded: true, unified: false, at: 0, goto: None, widest, shift: 0.0 };
        d.arrange();
        d
    }

    /// Keeps the view from before the file was read again.
    pub fn keep_view(&mut self, before: &Self) {
        self.shift = before.shift;
        if (self.folded, self.unified) != (before.folded, before.unified) {
            (self.folded, self.unified) = (before.folded, before.unified);
            self.arrange();
        }
        self.at = before.at.min(self.starts.len().saturating_sub(1));
    }

    fn arrange(&mut self) {
        let (old, new): (Vec<_>, Vec<_>) = (self.old.text.split_inclusive('\n').collect(), self.new.text.split_inclusive('\n').collect());
        (self.rows, self.starts) = changes::side_by_side(&old, &new, self.folded.then_some(AROUND));
        if self.unified {
            (self.rows, self.starts) = changes::one_column(&self.rows);
        }
    }

    pub fn set_unified(&mut self, unified: bool) {
        if self.unified != unified {
            self.unified = unified;
            self.arrange();
            self.goto = self.starts.get(self.at).copied();
        }
    }

    fn set_folded(&mut self, folded: bool) {
        self.folded = folded;
        self.arrange();
        self.goto = self.starts.get(self.at).copied();
    }

    /// The arrows, the switch for unchanged lines and the number of differences.
    pub fn toolbar(&mut self, ui: &mut Ui) {
        let count = self.starts.len();
        // With a single difference the arrows return to it.
        for (icon, hint, back) in [(Icon::UP, tr!("git.previous_difference"), true), (Icon::DOWN, tr!("git.next_difference"), false)] {
            if ui.add_enabled(count > 0, icon.only()).on_hover_text(hint).clicked() {
                self.at = if back { self.at.saturating_sub(1) } else { (self.at + 1).min(count - 1) };
                self.goto = self.starts.get(self.at).copied();
            }
        }
        let mut folded = self.folded;
        if ui.checkbox(&mut folded, tr!("git.hide_same")).clicked() {
            self.set_folded(folded);
        }
        ui.weak(tr!("git.differences_count", count));
    }

    /// Fills the remaining place. `revisions` describe the old and the new text, `share` is the part of the width for the old one.
    pub fn show(&mut self, ui: &mut Ui, colors: &Colors, dark: bool, revisions: [&str; 2], share: &mut f32) {
        let font = TextStyle::Monospace.resolve(ui.style());
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let row_h = (ui.fonts_mut(|f| f.row_height(&font)) * 1.15).round();
        let digits = self.old.lines.len().max(self.new.lines.len()).max(100).ilog10() as f32 + 1.0;
        let numbers = (digits + 1.5) * char_w;
        let mut area = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(area);
        // The bars have their own place, so that they do not cover the text.
        let inside = area.with_max_x((area.right() - BAR).max(area.left()));
        let min = [numbers + MIN_TEXT; 2];
        let columns = if self.unified {
            // The numbers of both versions come before the text.
            let text = Rangef::new(inside.left() + 2.0 * numbers, inside.right());
            [1.0, 2.0].map(|n| Column { whole: inside.x_range(), text, number: inside.left() + n * numbers })
        } else {
            let (old, new) = halves(inside, false, *share, min);
            let middle = new.left() + numbers;
            [
                Column { whole: old.x_range(), text: Rangef::new(old.left(), old.right() - numbers), number: old.right() },
                Column { whole: new.x_range(), text: Rangef::new(middle, new.right()), number: middle },
            ]
        };

        let weak = ui.visuals().weak_text_color();
        let body = TextStyle::Body.resolve(ui.style());
        let head = area.with_max_y(area.top() + 20.0);
        let both = if self.unified { format!("{} → {}", revisions[0], revisions[1]) } else { String::new() };
        let heads = if self.unified { [(inside.x_range(), both.as_str()), (inside.x_range(), "")] } else { [(columns[0].whole, revisions[0]), (columns[1].text, revisions[1])] };
        for (x, text) in heads {
            let clip = Rect::from_x_y_ranges(x, head.y_range());
            ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(pos2(x.min + LEFT, head.center().y), Align2::LEFT_CENTER, text, body.clone(), weak);
        }
        area.min.y = head.bottom();
        ui.painter().rect_filled(area, 0.0, editor::background(dark));

        let inner = self.widest as f32 * char_w + 2.0 * LEFT;
        let hidden = columns.each_ref().map(|c| (inner - c.text.span()).max(0.0));
        // The narrower side decides how far the text can be moved.
        let hidden_most = hidden[0].max(hidden[1]);
        if hidden_most > 0.0 {
            let bar = area.with_min_y(area.bottom() - BAR);
            area.max.y = bar.top();
            if ui.rect_contains_pointer(area) {
                self.shift -= ui.input(|i| i.smooth_scroll_delta().x);
            }
            self.shift = self.shift.clamp(0.0, hidden_most);
            let mut child = ui.new_child(UiBuilder::new().id_salt("diff-sideways").max_rect(bar));
            child.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            let out = ScrollArea::horizontal().auto_shrink(false).horizontal_scroll_offset(self.shift).show(&mut child, |ui| {
                ui.allocate_space(vec2(bar.width() + hidden_most, 1.0));
            });
            self.shift = out.state.clamped_offset().x.clamp(0.0, hidden_most);
        } else {
            self.shift = 0.0;
        }

        let mut child = ui.new_child(UiBuilder::new().id_salt("diff-rows").max_rect(area));
        child.set_clip_rect(area.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing.y = 0.0;
        child.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        let mut scroll = ScrollArea::vertical().min_scrolled_height(0.0).auto_shrink(false);
        if let Some(row) = self.goto.take() {
            scroll = scroll.vertical_scroll_offset(row.saturating_sub(AROUND) as f32 * row_h);
        }
        let mut unfold = false;
        let marks = Marks::new(dark);
        let border = ui.visuals().widgets.noninteractive.bg_stroke;
        scroll.show_rows(&mut child, row_h, self.rows.len(), |ui, rows| {
            for n in rows {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                let (old, new, fills) = match self.rows[n] {
                    Row::Skipped(count) => {
                        let b = Button::new(egui::RichText::new(tr!("git.skipped", count)).small().weak()).frame(false);
                        ui.painter().rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
                        // Beside the line between the versions.
                        unfold |= ui.put(Rect::from_x_y_ranges(columns[0].whole, rect.y_range()), b).clicked();
                        continue;
                    }
                    Row::Same(a, b) => (Some(a), Some(b), [Color32::TRANSPARENT; 2]),
                    Row::Changed(a, b) => {
                        let fills = match (a, b) {
                            (Some(_), Some(_)) => [marks.changed; 2],
                            (None, _) => [marks.missing, marks.added],
                            (_, None) => [marks.deleted, marks.missing],
                        };
                        (a, b, fills)
                    }
                };
                let borders = if self.unified { [inside.left(), columns[1].number] } else { [columns[0].text.max, columns[1].text.min] };
                let chosen = self.starts.get(self.at) == Some(&n);
                for (side, line, salt) in [(&self.old, old, 0), (&self.new, new, 1)] {
                    let column = &columns[salt];
                    let text = Rect::from_x_y_ranges(column.text, rect.y_range());
                    if line.is_some() || !self.unified {
                        ui.painter().rect_filled(Rect::from_x_y_ranges(column.whole, rect.y_range()), 0.0, fills[salt]);
                    }
                    let Some(line) = line else { continue };
                    let color = if chosen { ui.visuals().strong_text_color() } else { weak };
                    let at = pos2(column.number - 0.75 * char_w, rect.center().y);
                    ui.painter().text(at, Align2::RIGHT_CENTER, line + 1, font.clone(), color);
                    // An unchanged line in a single column is drawn once.
                    if side.lines[line].is_empty() || self.unified && salt == 0 && new.is_some() {
                        continue;
                    }
                    let place = Rect::from_min_size(text.min + vec2(LEFT - self.shift.min(hidden[salt]), 0.0), vec2(inner, row_h));
                    let mut cell = ui.new_child(UiBuilder::new().id_salt((n, salt)).max_rect(place));
                    cell.set_clip_rect(text.intersect(ui.clip_rect()));
                    cell.add(Label::new(side.job(line, &font, row_h, colors, dark)).extend());
                }
                ui.painter().extend(borders.map(|x| egui::Shape::vline(x, rect.y_range(), border)));
            }
        });
        if !self.unified {
            // After the rows, so that they do not take the dragging away.
            divide(ui, "diff-sides", inside.with_max_y(area.bottom()), false, share, min);
        }
        if unfold {
            self.set_folded(false);
        }
    }
}

/// The place of one version, across the width.
struct Column {
    whole: Rangef,
    text: Rangef,
    /// The right edge of the line numbers.
    number: f32,
}

/// Backgrounds of changed lines.
struct Marks {
    added: Color32,
    deleted: Color32,
    changed: Color32,
    /// The side without the line.
    missing: Color32,
}

impl Marks {
    fn new(dark: bool) -> Self {
        let [added, deleted, changed, missing] = if dark {
            [[0x24, 0x42, 0x32], [0x45, 0x2C, 0x59], [0x25, 0x3A, 0x57], [0x25, 0x28, 0x2F]]
        } else {
            [[0xD3, 0xF0, 0xDA], [0xEE, 0xDC, 0xF9], [0xD3, 0xE4, 0xF8], [0xF0, 0xF1, 0xF3]]
        }
        .map(|[r, g, b]| Color32::from_rgb(r, g, b));
        Self { added, deleted, changed, missing }
    }
}
