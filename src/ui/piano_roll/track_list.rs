use super::{roll_palette, EditorState, LIST_ROW_H};
use crate::model::session::{Session, TrackId};
use crate::theme::S1Colors;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Ui, Vec2};

/// The track list: color and name, click to show that track; mute and solo.
pub(super) fn track_list(ui: &mut Ui, session: &mut Session, st: &mut EditorState, rect: Rect, order: &[TrackId]) {
    let p = ui.painter_at(rect);
    let modifiers = ui.input(|i| i.modifiers);
    let mut onion = session.onion.clone();
    let pal = roll_palette();
    p.rect_filled(rect, CornerRadius::ZERO, pal.chrome);
    let rows = order.len() as f32 * LIST_ROW_H;
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| rect.contains(h)) {
        st.list_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    st.list_scroll = st.list_scroll.clamp(0.0, (rows - rect.height()).max(0.0));
    for (k, &id) in order.iter().enumerate() {
        let top = rect.top() + k as f32 * LIST_ROW_H - st.list_scroll;
        let row = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), LIST_ROW_H));
        if !row.intersects(rect) {
            continue;
        }
        let layered = onion.contains(&id);
        let Some(t) = session.tracks.iter_mut().find(|t| t.id == id) else {
            continue;
        };
        let current = st.track == Some(id);
        let resp = ui.interact(row.intersect(rect), Id::new(("pr_list", id)), Sense::click());
        if current {
            p.rect_filled(row, CornerRadius::ZERO, pal.row_selected);
        } else if resp.hovered() {
            p.rect_filled(row, CornerRadius::ZERO, pal.row_hover);
        }
        let c = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
        p.rect_filled(
            Rect::from_min_size(row.min + Vec2::new(3.0, 4.0), Vec2::new(3.0, LIST_ROW_H - 8.0)),
            CornerRadius::ZERO,
            c,
        );
        // Shown faintly behind the track being edited
        if layered && !current {
            p.rect_filled(row, CornerRadius::ZERO, c.gamma_multiply(0.12));
        }
        // M and S at the right end
        let button = |n: f32| {
            Rect::from_min_size(
                Pos2::new(row.right() - 18.0 * n, row.top() + 4.0),
                Vec2::new(15.0, LIST_ROW_H - 8.0),
            )
        };
        let (o, m, s) = (button(3.0), button(2.0), button(1.0));
        let name_room = Rect::from_min_max(row.min + Vec2::new(10.0, 0.0), Pos2::new(m.left() - 2.0, row.bottom()));
        ui.painter_at(name_room.intersect(rect)).text(
            Pos2::new(name_room.left(), row.center().y),
            Align2::LEFT_CENTER,
            &t.name,
            FontId::proportional(10.5),
            if current { pal.text } else { pal.text_dim },
        );
        // O: this track on / off the onion skin (the one being edited is always shown)
        {
            let b = ui.interact(o.intersect(rect), Id::new(("pr_list", id, "o")), Sense::click());
            let on = layered && !current;
            p.rect_filled(o, crate::theme::rad(2), if on { c } else { pal.button });
            p.text(
                o.center(),
                Align2::CENTER_CENTER,
                "O",
                FontId::proportional(9.0),
                if on {
                    Color32::BLACK
                } else if current {
                    pal.text_dim.gamma_multiply(0.35)
                } else {
                    pal.text_dim
                },
            );
            if b.clicked() && !current {
                if layered {
                    onion.retain(|x| *x != id);
                } else {
                    onion.push(id);
                }
            }
        }
        for (r, on, label, col, key) in [
            (m, t.mute, "M", S1Colors::MUTE_RED(), "m"),
            (s, t.solo, "S", S1Colors::SOLO_YELLOW(), "s"),
        ] {
            let b = ui.interact(r.intersect(rect), Id::new(("pr_list", id, key)), Sense::click());
            p.rect_filled(r, crate::theme::rad(2), if on { col } else { pal.button });
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(9.0),
                if on { Color32::BLACK } else { pal.text_dim },
            );
            if b.clicked() {
                if key == "m" {
                    t.mute = !t.mute;
                } else {
                    t.solo = !t.solo;
                }
            }
        }
        if resp.clicked() {
            if modifiers.command {
                // Ctrl: this track on / off the onion skin
                if !onion.contains(&id) {
                    onion.push(id);
                } else {
                    onion.retain(|o| *o != id);
                }
            } else if modifiers.shift {
                // Shift: only this one
                onion = vec![id];
            } else if !current {
                st.switch_to = Some(id);
            }
        }
    }
    session.onion = onion;
}
