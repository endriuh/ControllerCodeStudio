//! Text fields with a right-click menu: copying, pasting, cutting and deleting.

use eframe::egui::{self, text::CCursorRange, Button, PointerButton, Response, TextEdit, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Copy,
    Paste,
    Cut,
    Delete,
}

/// The menu items; `selected` tells whether there is a selection, and `editable` whether the text may be changed.
pub fn items(ui: &mut Ui, selected: bool, editable: bool) -> Option<Edit> {
    let mut chosen = None;
    for (on, label, key, what) in [
        (selected, tr!("menu.copy"), "Ctrl+C", Edit::Copy),
        (editable, tr!("menu.paste"), "Ctrl+V", Edit::Paste),
        (selected && editable, tr!("menu.cut"), "Ctrl+X", Edit::Cut),
        (selected && editable, tr!("menu.delete"), "Del", Edit::Delete),
    ] {
        if ui.add_enabled(on, Button::new(label).shortcut_text(key)).clicked() {
            chosen = Some(what);
            ui.close();
        }
    }
    chosen
}

/// Draws a text field with the menu. Use it instead of `ui.add(TextEdit…)`.
pub fn text_field(ui: &mut Ui, edit: TextEdit<'_>) -> Response {
    let (mut out, text) = edit.show_returning_text(ui);
    let mut r = out.response.response;
    // The selection from the previous frame. egui forgets it when a mouse button is pressed or the field loses the focus.
    let last_id = r.id.with("menu-selection");
    let last = ui.data(|d| d.get_temp::<CCursorRange>(last_id));
    let kept_id = r.id.with("menu-kept");
    if ui.input(|i| i.pointer.button_pressed(PointerButton::Secondary)) {
        let pos = ui.input(|i| i.pointer.interact_pos()).filter(|_| r.contains_pointer());
        let at = pos.map(|p| out.galley.cursor_from_pos(p - out.galley_pos).index);
        let kept = last.filter(|s| {
            let s = s.as_sorted_char_range();
            at.is_some_and(|at| s.start < s.end && (s.start..=s.end).contains(&at))
        });
        ui.data_mut(|d| match kept {
            Some(s) => {
                d.insert_temp(kept_id, s);
            }
            None => d.remove::<CCursorRange>(kept_id),
        });
    } else if !ui.input(|i| i.pointer.button_down(PointerButton::Secondary) || i.pointer.button_released(PointerButton::Secondary)) {
        ui.data_mut(|d| d.remove::<CCursorRange>(kept_id));
    }
    if let Some(s) = ui.data(|d| d.get_temp::<CCursorRange>(kept_id)) {
        out.state.cursor.set_char_range(Some(s));
        out.state.clone().store(ui.ctx(), r.id);
    }
    let mut range = last.unwrap_or_default();
    if r.has_focus() {
        range = out.state.cursor.char_range().unwrap_or_default();
        ui.data_mut(|d| d.insert_temp(last_id, range));
    } else if last.is_some() && !r.context_menu_opened() {
        ui.data_mut(|d| d.remove::<CCursorRange>(last_id));
    }

    let mut chosen = None;
    r.context_menu(|ui| chosen = items(ui, !range.is_empty(), text.is_mutable()));
    let Some(what) = chosen else { return r };
    let selected = range.as_sorted_char_range();
    if what != Edit::Paste && what != Edit::Delete {
        ui.copy_text(text.char_range(selected.clone()).to_owned());
    }
    if matches!(what, Edit::Cut | Edit::Delete) {
        range = CCursorRange::one(text.delete_selected(&range));
        r.mark_changed();
    }
    // Pasted text goes where the focus is and replaces the selection.
    out.state.cursor.set_char_range(Some(range));
    out.state.store(ui.ctx(), r.id);
    r.request_focus();
    if what == Edit::Paste {
        // Only the system knows the clipboard contents; they will come as an event in the next frame.
        ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
    ui.ctx().request_repaint();
    r
}
