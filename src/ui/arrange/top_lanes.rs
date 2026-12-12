//! The lanes between the ruler and the tracks: markers and lyrics, and the play start flag.

use super::{ArrangeState, LOOP_BAND_H};
use crate::model::session::Session;
use crate::theme::S1Colors;
use crate::ui::UiAction;
use egui::{Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

/// A flag in the marker lane or the ruler.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MarkerRef {
    Marker(u32),
    SongStart,
    SongEnd,
    PlayStart,
}

/// Markers and the song start / end under the ruler: click to go there, drag to
/// move, double-click to rename.
#[allow(clippy::too_many_arguments)]
pub(super) fn marker_lane(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    lane: Rect,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
    actions: &mut Vec<UiAction>,
) {
    let p = ui.painter_at(lane);
    p.rect_filled(lane, CornerRadius::ZERO, S1Colors::BG_LCD());
    let mut flags: Vec<(MarkerRef, f64, String)> = session
        .markers
        .iter()
        .enumerate()
        .map(|(i, m)| (MarkerRef::Marker(m.id), m.beat, session.marker_label(i)))
        .collect();
    flags.extend(session.song_start.map(|b| (MarkerRef::SongStart, b, "Start".into())));
    flags.extend(session.song_end.map(|b| (MarkerRef::SongEnd, b, "End".into())));
    flags.sort_by(|a, b| a.1.total_cmp(&b.1));

    let pointer = ui.input(|i| i.pointer.interact_pos());
    for (what, beat, label) in flags {
        let x = x_of(beat);
        let text = p.layout_no_wrap(label, FontId::proportional(10.0), Color32::BLACK);
        let r = Rect::from_min_size(
            Pos2::new(x, lane.top() + 1.0),
            Vec2::new(text.size().x + 8.0, lane.height() - 2.0),
        );
        let visible = r.intersect(lane);
        let dragging = st.marker_drag == Some(what);
        if visible.width() <= 0.0 && !dragging {
            continue;
        }
        let id = match what {
            MarkerRef::Marker(m) => Id::new(("marker", m)),
            MarkerRef::SongStart => Id::new("song_start"),
            _ => Id::new("song_end"),
        };
        let resp = ui.interact(visible, id, Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            if let MarkerRef::Marker(m) = what {
                st.selected_marker = Some(m);
                st.events.clear();
            }
        }
        if resp.clicked() {
            actions.push(UiAction::Locate(beat));
        }
        if resp.drag_started() {
            st.marker_drag = Some(what);
        }
        if let (true, Some(pos)) = (resp.dragged(), pointer) {
            move_marker(session, what, snap(beat_at(pos.x)).max(0.0));
        }
        if resp.drag_stopped() {
            st.marker_drag = None;
            session.sort_markers();
        }
        if let MarkerRef::Marker(m) = what {
            if resp.double_clicked() {
                actions.push(UiAction::RenameMarker(m));
            }
        }
        resp.context_menu(|ui| {
            if let MarkerRef::Marker(m) = what {
                if ui.button("名前を変更").clicked() {
                    actions.push(UiAction::RenameMarker(m));
                    ui.close_menu();
                }
            }
            if ui.button("削除").clicked() {
                match what {
                    MarkerRef::Marker(m) => session.markers.retain(|x| x.id != m),
                    MarkerRef::SongStart => session.song_start = None,
                    _ => session.song_end = None,
                }
                ui.close_menu();
            }
        });

        let selected = matches!(what, MarkerRef::Marker(m) if st.selected_marker == Some(m));
        let fill = match what {
            MarkerRef::Marker(_) if selected => Color32::WHITE,
            MarkerRef::Marker(_) => S1Colors::TEXT_SECONDARY(),
            _ => S1Colors::SOLO_YELLOW(),
        };
        p.rect_filled(r, crate::theme::rad(2), fill);
        p.galley(
            Pos2::new(r.left() + 4.0, r.center().y - text.size().y / 2.0),
            text,
            Color32::BLACK,
        );
    }
}

/// The lyrics track: double-click to write, drag to move.
#[allow(clippy::too_many_arguments)]
pub(super) fn lyric_lane(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    lane: Rect,
    singing: Option<u32>,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
    actions: &mut Vec<UiAction>,
) {
    let p = ui.painter_at(lane);
    p.rect_filled(lane, CornerRadius::ZERO, S1Colors::BG_DEEP());
    p.line_segment(
        [lane.left_bottom(), lane.right_bottom()],
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
    );
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let back = ui.interact(lane, Id::new("lyric_lane"), Sense::click());
    if let Some(pos) = pointer {
        let beat = snap(beat_at(pos.x)).max(0.0);
        if back.double_clicked() {
            actions.push(UiAction::NewLyric(beat));
        }
        if back.secondary_clicked() {
            ui.data_mut(|d| d.insert_temp(back.id, beat));
        }
    }
    let at: f64 = ui.data(|d| d.get_temp(back.id)).unwrap_or(0.0);
    back.context_menu(|ui| {
        if ui.button("歌詞を追加…").clicked() {
            actions.push(UiAction::NewLyric(at));
            ui.close_menu();
        }
        if ui.button("テキストを貼り付け…").clicked() {
            actions.push(UiAction::PasteLyrics(at));
            ui.close_menu();
        }
    });

    let lyrics = session.lyrics.clone();
    let mut remove = None;
    for (i, lyric) in lyrics.iter().enumerate() {
        let x = x_of(lyric.beat);
        let text = p.layout_no_wrap(
            lyric.text.clone(),
            FontId::proportional(10.5),
            S1Colors::TEXT_PRIMARY(),
        );
        // Up to the next lyric
        let room = lyrics
            .get(i + 1)
            .map_or(f32::MAX, |n| (x_of(n.beat) - x - 1.0).max(6.0));
        let r = Rect::from_min_size(
            Pos2::new(x, lane.top() + 1.0),
            Vec2::new((text.size().x + 8.0).min(room), lane.height() - 3.0),
        );
        let visible = r.intersect(lane);
        if visible.width() <= 0.0 {
            continue;
        }
        let resp = ui.interact(visible, Id::new(("lyric", lyric.id)), Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            st.selected_lyric = Some(lyric.id);
            st.events.clear();
        }
        if let (true, Some(pos)) = (resp.dragged(), pointer) {
            if let Some(l) = session.lyrics.iter_mut().find(|l| l.id == lyric.id) {
                l.beat = snap(beat_at(pos.x)).max(0.0);
            }
        }
        if resp.drag_stopped() {
            session.sort_lyrics();
        }
        if resp.double_clicked() {
            actions.push(UiAction::EditLyric(lyric.id));
        }
        resp.context_menu(|ui| {
            if ui.button("編集").clicked() {
                actions.push(UiAction::EditLyric(lyric.id));
                ui.close_menu();
            }
            if ui.button("削除").clicked() {
                remove = Some(lyric.id);
                ui.close_menu();
            }
        });
        let fill = if st.selected_lyric == Some(lyric.id) {
            S1Colors::ACCENT()
        } else if singing == Some(lyric.id) {
            Color32::from_gray(110)
        } else {
            Color32::from_gray(62)
        };
        p.rect_filled(r, crate::theme::rad(2), fill);
        p.with_clip_rect(visible).galley(
            Pos2::new(r.left() + 4.0, r.center().y - text.size().y / 2.0),
            text,
            S1Colors::TEXT_PRIMARY(),
        );
    }
    if let Some(id) = remove {
        session.lyrics.retain(|l| l.id != id);
    }
}

pub(super) fn move_marker(session: &mut Session, what: MarkerRef, beat: f64) {
    match what {
        MarkerRef::Marker(id) => {
            if let Some(m) = session.markers.iter_mut().find(|m| m.id == id) {
                m.beat = beat;
            }
        }
        MarkerRef::SongStart => session.song_start = Some(beat),
        MarkerRef::SongEnd => session.song_end = Some(beat),
        MarkerRef::PlayStart => session.play_start = Some(beat),
    }
}

/// The play start marker: a green triangle on the ruler that can be dragged.
pub(super) fn play_start_flag(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    ruler: Rect,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
) {
    let Some(beat) = session.play_start else {
        return;
    };
    let x = x_of(beat);
    let r = Rect::from_min_max(
        Pos2::new(x, ruler.top() + LOOP_BAND_H),
        Pos2::new(x + 10.0, ruler.bottom()),
    );
    let visible = r.intersect(ruler);
    if visible.width() <= 0.0 && st.marker_drag != Some(MarkerRef::PlayStart) {
        return;
    }
    let resp = ui.interact(visible, Id::new("play_start"), Sense::drag());
    if resp.drag_started() {
        st.marker_drag = Some(MarkerRef::PlayStart);
    }
    if let (true, Some(pos)) = (resp.dragged(), ui.input(|i| i.pointer.interact_pos())) {
        move_marker(session, MarkerRef::PlayStart, snap(beat_at(pos.x)).max(0.0));
    }
    if resp.drag_stopped() {
        st.marker_drag = None;
    }
    ui.painter_at(ruler).add(Shape::convex_polygon(
        vec![
            Pos2::new(x, r.top() + 2.0),
            Pos2::new(x + 9.0, r.center().y + 1.0),
            Pos2::new(x, r.bottom()),
        ],
        S1Colors::PLAY_GREEN(),
        Stroke::NONE,
    ));
}
