use super::lanes::*;
use super::paint::name_color;
use super::*;
use crate::model::controls::Lane;
use crate::model::pen;

/// A panel 300 px high: its note area starts at the bottom minus this
const AVAIL: f32 = 300.0;
const BOTTOM: f32 = 500.0;

/// The note area's height for `heights`, as the drawing lays it out
fn grid_height(avail: f32, heights: &[f32]) -> f32 {
    let lanes_top = stack_lanes(BOTTOM, heights).first().map_or(BOTTOM, |e| e.0);
    (lanes_top - LANE_GAP) - (BOTTOM - avail)
}

/// The top edge of lane `k` as drawn: the line above it
fn border_y(heights: &[f32], k: usize) -> f32 {
    stack_lanes(BOTTOM, heights)[k].0
}

#[test]
fn lanes_stack_up_from_the_bottom() {
    assert_eq!(stack_lanes(BOTTOM, &[58.0, 58.0]), vec![(384.0, 442.0), (442.0, 500.0)]);
    assert!(stack_lanes(BOTTOM, &[]).is_empty());
}

#[test]
fn stored_heights_are_drawn_as_they_are_when_the_panel_fits() {
    assert_eq!(fit_lanes(&[58.0], 200.0), vec![58.0]);
    assert_eq!(fit_lanes(&[58.0, 90.0], AVAIL), vec![58.0, 90.0]);
    assert_eq!(fit_lanes(&[], AVAIL), Vec::<f32>::new());
}

#[test]
fn short_panel_shares_the_room_but_keeps_the_note_area() {
    let heights = [58.0, 58.0];
    let drawn = fit_lanes(&heights, 100.0);
    let sum: f32 = drawn.iter().sum();
    assert!((sum - lane_room(100.0)).abs() < 1e-3);
    assert!(drawn.iter().all(|h| *h >= 25.0));
    assert!(grid_height(100.0, &drawn) >= MIN_GRID_H - 1e-3);
    // The stored heights are not touched by drawing
    assert_eq!(heights, [58.0, 58.0]);
}

#[test]
fn top_border_drag_on_one_lane_follows_the_pointer() {
    // Up 20 px: the lane grows 20 px and the border moves up with the pointer
    let up = drag_lanes(Border::Top, &[58.0], -20.0, AVAIL);
    assert_eq!(up, vec![78.0]);
    assert_eq!(border_y(&up, 0), border_y(&[58.0], 0) - 20.0);
    // Down 30 px: the lane shrinks, and stops at the minimum
    assert_eq!(drag_lanes(Border::Top, &[58.0], 30.0, AVAIL), vec![28.0]);
    assert_eq!(drag_lanes(Border::Top, &[58.0], 0.0, AVAIL), vec![58.0]);
}

#[test]
fn top_border_drag_stops_where_the_note_area_keeps_its_minimum() {
    let grown = drag_lanes(Border::Top, &[58.0], -1000.0, AVAIL);
    assert_eq!(grown, vec![251.0]);
    assert_eq!(grid_height(AVAIL, &grown), MIN_GRID_H);
}

#[test]
fn top_border_of_two_lanes_takes_only_from_the_note_area() {
    assert_eq!(drag_lanes(Border::Top, &[58.0, 58.0], -10.0, AVAIL), vec![68.0, 58.0]);
    // The second lane is kept: the first can only grow into what it leaves
    let grown = drag_lanes(Border::Top, &[58.0, 58.0], -1000.0, AVAIL);
    assert_eq!(grown, vec![193.0, 58.0]);
    assert_eq!(grid_height(AVAIL, &grown), MIN_GRID_H);
    assert_eq!(drag_lanes(Border::Top, &[58.0, 58.0], 1000.0, AVAIL), vec![MIN_LANE_H, 58.0]);
}

#[test]
fn border_between_two_lanes_moves_one_to_one_and_keeps_the_total() {
    let start = [58.0, 58.0];
    let moved = drag_lanes(Border::Between, &start, 10.0, AVAIL);
    assert_eq!(moved, vec![68.0, 48.0]);
    // The border between the lanes moved 10 px; the top border did not move
    assert_eq!(border_y(&moved, 1), border_y(&start, 1) + 10.0);
    assert_eq!(border_y(&moved, 0), border_y(&start, 0));
}

#[test]
fn border_between_two_lanes_clamps_both_lanes_to_the_minimum() {
    let start = [58.0, 58.0];
    assert_eq!(drag_lanes(Border::Between, &start, 1000.0, AVAIL), vec![88.0, MIN_LANE_H]);
    assert_eq!(drag_lanes(Border::Between, &start, -1000.0, AVAIL), vec![MIN_LANE_H, 88.0]);
    let total: f32 = drag_lanes(Border::Between, &start, 7.0, AVAIL).iter().sum();
    assert_eq!(total, 116.0);
}

#[test]
fn double_click_goes_back_to_the_default_heights() {
    assert_eq!(reset_lanes(Border::Between, &[100.0, 30.0], AVAIL), vec![VEL_H, VEL_H]);
    assert_eq!(reset_lanes(Border::Top, &[200.0], AVAIL), vec![VEL_H]);
    // The first lane's reset stays within what the second lane leaves
    assert_eq!(reset_lanes(Border::Top, &[150.0, 58.0], AVAIL), vec![58.0, 58.0]);
    assert_eq!(reset_lanes(Border::Top, &[150.0, 240.0], AVAIL)[1], 240.0);
}

#[test]
fn tiny_panels_never_invert_the_lanes() {
    for avail in [0.0_f32, 0.5, 5.0, 20.0, 60.0] {
        for heights in [vec![58.0], vec![58.0, 58.0]] {
            let drawn = fit_lanes(&heights, avail);
            assert!(drawn.iter().all(|h| h.is_finite() && *h >= 0.0));
            assert!(drawn.iter().sum::<f32>() <= lane_room(avail) + 1e-3);
            for (top, bottom) in stack_lanes(BOTTOM, &drawn) {
                assert!(top <= bottom);
            }
            for border in [Border::Top, Border::Between] {
                for dy in [-500.0_f32, -3.0, 0.0, 3.0, 500.0] {
                    let moved = drag_lanes(border, &drawn, dy, avail);
                    assert_eq!(moved.len(), drawn.len());
                    assert!(moved.iter().all(|h| h.is_finite() && *h >= 0.0));
                    let reset = reset_lanes(border, &moved, avail);
                    assert!(reset.iter().all(|h| h.is_finite() && *h >= 0.0));
                }
            }
        }
    }
    assert_eq!(clamp_span(5.0, 10.0, 2.0), 10.0);
    assert!(fit_lanes(&[58.0, 58.0], -10.0).iter().all(|h| *h == 0.0));
}

#[test]
fn lane_heights_follow_the_number_of_lanes() {
    let mut st = EditorState::default();
    assert_eq!(st.lane_heights, vec![VEL_H]);
    st.lanes.push(LaneView::Control(Lane::Bend));
    st.sync_lane_heights();
    assert_eq!(st.lane_heights, vec![VEL_H, VEL_H]);
    st.lanes.truncate(1);
    st.sync_lane_heights();
    assert_eq!(st.lane_heights, vec![VEL_H]);
}

#[test]
fn stale_note_refs_do_not_select_the_next_part() {
    let mut ed = Editor::new();
    let track = &mut ed.session.tracks[0];
    let mut second = track.clips[0].clone();
    second.id = 2;
    second.start = 4.0;
    track.clips.push(second);
    ed.st.select_note_refs(&[
        NoteRef { part: 2, index: 0 },
        NoteRef { part: 1, index: 1 }, // deleted from part 1
        NoteRef { part: 1, index: 0 },
    ]);
    ed.step(Vec::new());
    assert_eq!(ed.st.selected.items(), &[1, 0]);
    assert_eq!(ed.st.selected.focus(), Some(1));
}

// ---- The editor driven through egui frames: the borders against the lanes ----

use crate::model::session::Track;
use egui::{Event, Frame, Modifiers, PointerButton};

const WIN_W: f32 = 800.0;
const WIN_H: f32 = 600.0;

/// One frame of the editor with `events`; returns the UI actions it asked for.
#[allow(clippy::too_many_arguments)]
fn frame(
    ctx: &egui::Context,
    session: &mut Session,
    st: &mut EditorState,
    engine: &AudioEngine,
    time: &mut f64,
    width: f32,
    events: Vec<Event>,
    modifiers: Modifiers,
) -> Vec<UiAction> {
    *time += 1.0 / 60.0;
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, WIN_H))),
        time: Some(*time),
        events,
        modifiers,
        ..Default::default()
    };
    let mut actions = Vec::new();
    let _ = ctx.run(input, |ctx| {
        egui::CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            draw_piano_roll(ui, session, st, engine, 0.0, &mut actions);
        });
    });
    actions
}

/// A song with one instrument track holding a part of one note, shown in the editor.
struct Editor {
    ctx: egui::Context,
    session: Session,
    st: EditorState,
    engine: AudioEngine,
    time: f64,
    actions: Vec<UiAction>,
    /// Width of the window
    width: f32,
    /// Keys held during the coming frames
    mods: Modifiers,
}

impl Editor {
    fn new() -> Self {
        let mut session = Session::new_song();
        let mut track = Track::new(1, "Lead", TrackKind::Instrument);
        let mut part = Clip::new(
            1,
            "Part",
            ClipContent::Midi { notes: vec![MidiNote::new(60, 0.0, 1.0, 100)] },
        );
        part.length = 4.0;
        track.clips.push(part);
        session.tracks.push(track);
        let engine = AudioEngine::new(&session);
        let st = EditorState { track: Some(1), ..EditorState::default() };
        let mut editor = Editor {
            ctx: egui::Context::default(),
            session,
            st,
            engine,
            time: 0.0,
            actions: Vec::new(),
            width: WIN_W,
            mods: Modifiers::NONE,
        };
        // The first frames only learn where the widgets are
        for _ in 0..3 {
            editor.step(Vec::new());
        }
        editor
    }

    fn step(&mut self, events: Vec<Event>) {
        let actions = frame(
            &self.ctx,
            &mut self.session,
            &mut self.st,
            &self.engine,
            &mut self.time,
            self.width,
            events,
            self.mods,
        );
        self.actions.extend(actions);
    }

    /// Presses at `from`, moves in `steps` frames to `to`, and releases there.
    fn drag_in(&mut self, from: Pos2, to: Pos2, steps: usize) {
        self.step(vec![pointer_at(from), button(from, true)]);
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            self.step(vec![pointer_at(from + (to - from) * t)]);
        }
        self.step(vec![pointer_at(to), button(to, false)]);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_in(from, to, 1);
    }

    fn click(&mut self, at: Pos2) {
        self.step(vec![pointer_at(at), button(at, true)]);
        self.step(vec![button(at, false)]);
    }

    fn notes(&self) -> Vec<MidiNote> {
        match &self.session.tracks[0].clips[0].content {
            ClipContent::Midi { notes } => notes.clone(),
            _ => Vec::new(),
        }
    }

    /// The middle of the cell for `beat` and `pitch` in the note grid.
    fn cell(&self, beat: f64, pitch: u8) -> Pos2 {
        let x = LIST_W + KEYS_W + ((beat - self.st.scroll_beats) as f32) * self.st.px_per_beat;
        let y = TOOLBAR_H + RULER_H + (127 - pitch as i32) as f32 * self.st.row_h
            - self.st.scroll_y
            + self.st.row_h / 2.0;
        Pos2::new(x, y)
    }

    fn double_click(&mut self, at: Pos2) {
        self.click(at);
        self.click(at);
    }

    fn right_click(&mut self, at: Pos2) {
        let press = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.step(vec![pointer_at(at), press(true)]);
        self.step(vec![press(false)]);
    }

    /// The top edge of the first lane as drawn now.
    fn lanes_top(&self) -> f32 {
        WIN_H - self.st.lane_heights.iter().sum::<f32>()
    }
}

fn pointer_at(p: Pos2) -> Event {
    Event::PointerMoved(p)
}

fn button(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Where a grid button of the toolbar sits (they run right to left from the
/// panel's edge: 1/32, 1/16, 1/8, 1/4, 1/2, 1/1).
fn grid_button(index: usize) -> Pos2 {
    let right = WIN_W - 8.0;
    let x = right - 34.0 * (index as f32 + 0.5) - 2.0 * index as f32;
    Pos2::new(x, TOOLBAR_H / 2.0)
}

const BUTTON_1_8: usize = 2;

/// A second instrument track (id 2) with one note, pitch 72 at beat 0.
fn add_second_track(ed: &mut Editor) {
    let mut track = Track::new(2, "Bass", TrackKind::Instrument);
    let mut part = Clip::new(
        2,
        "Part",
        ClipContent::Midi { notes: vec![MidiNote::new(72, 0.0, 1.0, 100)] },
    );
    part.length = 4.0;
    track.clips.push(part);
    ed.session.tracks.push(track);
    for _ in 0..3 {
        ed.step(Vec::new());
    }
}

/// The onion button of track list row `k` (the left one of the three on the right).
fn onion_button(k: usize) -> Pos2 {
    let right = LIST_W - 1.0;
    Pos2::new(right - 18.0 * 3.0 + 7.5, TOOLBAR_H + k as f32 * LIST_ROW_H + LIST_ROW_H / 2.0)
}

fn row_name(k: usize) -> Pos2 {
    Pos2::new(14.0, TOOLBAR_H + k as f32 * LIST_ROW_H + LIST_ROW_H / 2.0)
}

#[test]
fn the_onion_button_puts_the_track_on_and_off_the_onion_skin() {
    let mut ed = Editor::new();
    add_second_track(&mut ed);
    assert!(ed.session.onion.is_empty());
    ed.click(onion_button(1));
    assert_eq!(ed.session.onion, vec![2]);
    ed.click(onion_button(1));
    assert!(ed.session.onion.is_empty());
}

#[test]
fn the_onion_button_does_not_switch_the_track() {
    let mut ed = Editor::new();
    add_second_track(&mut ed);
    ed.click(onion_button(1));
    ed.step(Vec::new());
    assert_eq!(ed.session.onion, vec![2]);
    assert_eq!(ed.st.track, Some(1));
    assert!(ed.st.switch_to.is_none());
    assert!(!ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(_))));
    // The row itself still switches
    ed.click(row_name(1));
    ed.step(Vec::new());
    assert_eq!(ed.st.track, Some(2));
    assert!(ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(2))));
}

#[test]
fn the_onion_button_of_the_edited_track_does_nothing() {
    let mut ed = Editor::new();
    add_second_track(&mut ed);
    ed.click(onion_button(0));
    assert!(ed.session.onion.is_empty());
    assert_eq!(ed.st.track, Some(1));
    assert!(ed.st.switch_to.is_none());
}

#[test]
fn ctrl_and_shift_click_on_a_row_still_set_the_onion_skin() {
    let mut ed = Editor::new();
    add_second_track(&mut ed);
    let at = row_name(1);
    for (modifiers, expect) in [
        (Modifiers::COMMAND, vec![2]),
        (Modifiers::COMMAND, vec![]),
        (Modifiers::SHIFT, vec![2]),
    ] {
        ed.mods = modifiers;
        ed.click(at);
        assert_eq!(ed.session.onion, expect);
        assert_eq!(ed.st.track, Some(1));
    }
}

#[test]
fn onion_skin_notes_are_not_selected_or_edited_by_clicks_and_drags() {
    let mut ed = Editor::new();
    add_second_track(&mut ed);
    ed.session.onion = vec![2];
    ed.step(Vec::new());
    let own = ed.notes();
    let ghost = ed.cell(0.5, 72);
    // Click: nothing of this track is selected, no note changes
    ed.click(ghost);
    ed.step(Vec::new());
    assert!(ed.st.selected.items().is_empty());
    assert_eq!(ed.notes(), own);
    // Drag across it: the ghost is not moved either
    ed.drag_in(ghost, ghost + Vec2::new(40.0, -20.0), 4);
    let moved = match &ed.session.tracks[1].clips[0].content {
        ClipContent::Midi { notes } => notes.clone(),
        _ => Vec::new(),
    };
    assert_eq!(moved, vec![MidiNote::new(72, 0.0, 1.0, 100)]);
    assert_eq!(ed.notes(), own);
    assert!(ed.st.selected.items().is_empty());
}

/// The note color toggle: the second item left of the grid buttons and the snap magnet.
fn color_toggle() -> Pos2 {
    let right = WIN_W - 8.0;
    let used = 6.0 * (34.0 + 2.0) + 6.0 + (22.0 + 2.0);
    Pos2::new(right - used - 11.0, TOOLBAR_H / 2.0)
}

#[test]
fn the_note_color_toggle_switches_between_velocity_and_track_colors_without_touching_the_song() {
    let mut ed = Editor::new();
    // Velocity colors are the default
    assert_eq!(ed.st.note_colors, NoteColors::Velocity);
    let song = serde_json::to_string(&ed.session).unwrap();
    ed.click(color_toggle());
    assert_eq!(ed.st.note_colors, NoteColors::Track);
    ed.click(color_toggle());
    assert_eq!(ed.st.note_colors, NoteColors::Velocity);
    ed.click(color_toggle());
    assert_eq!(ed.st.note_colors, NoteColors::Track);
    // Not an edit: no note moved, no song change
    assert_eq!(ed.notes(), vec![MidiNote::new(60, 0.0, 1.0, 100)]);
    assert_eq!(serde_json::to_string(&ed.session).unwrap(), song);
}

#[test]
fn the_note_color_setting_is_kept_in_the_prefs() {
    use crate::model::prefs::Prefs;
    assert_eq!(Prefs::default().note_colors, NoteColors::Velocity);
    let prefs = Prefs { note_colors: NoteColors::Track, ..Prefs::default() };
    let back: Prefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert_eq!(back.note_colors, NoteColors::Track);
    // A prefs file from before, or with a name this build does not know, reads as the default
    let old: Prefs = serde_json::from_str("{}").unwrap();
    assert_eq!(old.note_colors, NoteColors::Velocity);
    for name in ["Rainbow", "Pitch"] {
        let odd: Prefs = serde_json::from_str(&format!(r#"{{"note_colors":"{name}"}}"#)).unwrap();
        assert_eq!(odd.note_colors, NoteColors::Velocity, "{name}");
    }
}

#[test]
fn the_grid_button_sets_the_grid_and_the_pen_length_and_the_pen_places_that_long_a_note() {
    let mut ed = Editor::new();
    // 1/16 to start with: the pen is that long
    assert_eq!(ed.session.quantize.grid(), 0.25);
    assert_eq!(ed.st.pen.length, 0.25);
    ed.click(grid_button(BUTTON_1_8));
    assert_eq!(ed.session.quantize.grid(), 0.5);
    assert_eq!(ed.st.pen.length, 0.5);
    assert_eq!(pen::to_ticks(ed.st.pen.length), 240);
    // The next note the pen puts down is 1/8 long (not a double click with the button)
    for _ in 0..60 {
        ed.step(Vec::new());
    }
    ed.st.tool = Tool::Pen;
    ed.click(ed.cell(2.0, 64));
    let placed = ed.notes().into_iter().find(|n| n.pitch == 64).expect("a note was placed");
    assert!((placed.length - 0.5).abs() < 1e-9, "length {}", placed.length);
}

#[test]
fn the_grid_button_takes_back_a_hand_set_length_even_when_already_chosen() {
    let mut ed = Editor::new();
    ed.st.pen.length = 0.75;
    // No grid touched: the hand-set length stays through frames
    ed.step(Vec::new());
    ed.step(Vec::new());
    assert_eq!(ed.st.pen.length, 0.75);
    ed.click(grid_button(BUTTON_1_8));
    assert_eq!(ed.st.pen.length, 0.5);
    // Set by hand again, then the same grid is clicked once more
    ed.st.pen.length = 0.75;
    ed.click(grid_button(BUTTON_1_8));
    assert_eq!(ed.session.quantize.grid(), 0.5);
    assert_eq!(ed.st.pen.length, 0.5);
}

#[test]
fn the_quantize_program_menu_moves_the_pen_length_with_the_program() {
    let mut ed = Editor::new();
    ed.session.quantize.programs = [0.25, 0.5, 1.0, 2.0, 4.0, 0.125, 0.75];
    ed.st.pen.length = 0.3;
    // Open the menu (the letter button sits left of the snap magnet and the note color toggle), then pick C
    let letter = Pos2::new(WIN_W - 8.0 - 6.0 * 36.0 - 6.0 - 22.0 - 2.0 - 22.0 - 2.0 - 10.0 - 2.0, TOOLBAR_H / 2.0);
    ed.click(letter);
    ed.step(Vec::new());
    ed.step(Vec::new());
    // Rows A..G are listed under the button; try each row position until C is chosen
    let mut at = Pos2::new(letter.x, letter.y + 14.0);
    let mut tried = Vec::new();
    for _ in 0..40 {
        ed.click(at);
        if ed.session.quantize.current != 0 {
            break;
        }
        tried.push(at.y);
        at.y += 2.0;
        // A closed menu is opened again
        ed.click(letter);
        ed.step(Vec::new());
    }
    let current = ed.session.quantize.current;
    assert_ne!(current, 0, "a program was chosen from the menu");
    assert_eq!(ed.st.pen.length, ed.session.quantize.programs[current]);
}

#[test]
fn grid_helpers_cover_every_entry_and_keep_hand_set_lengths_otherwise() {
    let mut st = EditorState::default();
    let mut q = Quantize::default();
    // Shortcut 1-6 path
    st.pen.length = 0.75;
    st.set_grid(&mut q, 1.0);
    assert_eq!((q.grid(), st.pen.length), (1.0, 1.0));
    // Program path: every program A-G brings its own grid
    for i in 0..crate::model::quantize::PROGRAMS {
        st.pen.length = 0.75;
        st.select_quantize_program(&mut q, i);
        assert_eq!(st.pen.length, q.grid());
    }
    // Restored song: only a real change of the grid moves the pen
    st.pen.length = 0.75;
    st.follow_restored_grid(0.25, 0.25 + 1e-12);
    assert_eq!(st.pen.length, 0.75);
    st.follow_restored_grid(0.25, 0.5);
    assert_eq!(st.pen.length, 0.5);
}

#[test]
fn dragging_the_top_border_resizes_the_lane_and_changes_no_notes() {
    let mut ed = Editor::new();
    let notes = ed.notes();
    let saved = serde_json::to_string(&ed.session).unwrap();
    let top = ed.lanes_top();
    assert_eq!(top, WIN_H - VEL_H);
    ed.drag(Pos2::new(400.0, top), Pos2::new(400.0, top - 20.0));
    assert_eq!(ed.st.lane_heights, vec![VEL_H + 20.0]);
    assert_eq!(ed.lanes_top(), top - 20.0);
    assert!(ed.st.lane_drag.is_none());
    assert_eq!(ed.notes(), notes);
    assert_eq!(serde_json::to_string(&ed.session).unwrap(), saved);
    assert!(ed.actions.is_empty());
}

#[test]
fn a_press_on_the_note_area_next_to_the_border_places_no_note() {
    let mut ed = Editor::new();
    ed.st.tool = Tool::Pen;
    let count = ed.notes().len();
    // Just above the first lane: the note area's edge, where the border's reach is
    let at = Pos2::new(300.0, ed.lanes_top() - 2.0);
    ed.drag(at, Pos2::new(300.0, at.y + 10.0));
    assert_eq!(ed.notes().len(), count);
    assert_eq!(ed.st.lane_heights, vec![VEL_H - 10.0]);
}

#[test]
fn a_velocity_drag_that_crosses_the_border_leaves_the_border_alone() {
    let mut ed = Editor::new();
    let top = ed.lanes_top();
    let start = Pos2::new(LIST_W + KEYS_W, top + 30.0);
    let end = Pos2::new(LIST_W + KEYS_W, top - 40.0);
    // In steps, so the pointer rests inside the border's reach on the way up
    ed.drag_in(start, end, 12);
    assert_eq!(ed.st.lane_heights, vec![VEL_H]);
    assert_eq!(ed.notes()[0].velocity, 127);
}

#[test]
fn the_border_between_two_lanes_trades_height_and_double_click_restores_it() {
    let mut ed = Editor::new();
    ed.st.lanes.push(LaneView::Control(Lane::Bend));
    ed.step(Vec::new());
    ed.step(Vec::new());
    assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
    let lanes_top = ed.lanes_top();
    let between = lanes_top + VEL_H;
    ed.drag(Pos2::new(400.0, between), Pos2::new(400.0, between + 10.0));
    assert_eq!(ed.st.lane_heights, vec![VEL_H + 10.0, VEL_H - 10.0]);
    assert_eq!(ed.lanes_top(), lanes_top);
    // Two clicks on the border go back to the default heights
    let between = ed.lanes_top() + VEL_H + 10.0;
    ed.click(Pos2::new(400.0, between));
    ed.click(Pos2::new(400.0, between));
    assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
    assert!(ed.actions.is_empty());
}

#[test]
fn a_press_on_the_top_border_does_not_focus_the_lane_below_it() {
    let mut ed = Editor::new();
    ed.st.lanes = vec![LaneView::Control(Lane::Bend), LaneView::Velocity];
    ed.step(Vec::new());
    ed.step(Vec::new());
    let top = ed.lanes_top();
    // Control: a press inside the bend lane focuses it
    ed.click(Pos2::new(400.0, top + 20.0));
    assert!(ed.st.ctl.focused);
    // On the border, the focus stays where it was
    ed.st.ctl.focused = false;
    ed.click(Pos2::new(400.0, top));
    assert!(!ed.st.ctl.focused);
    assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
}

#[test]
fn the_select_tool_places_no_note_on_a_click_or_a_drag_over_empty_space() {
    let mut ed = Editor::new();
    assert_eq!(ed.st.tool, Tool::Arrow);
    ed.click(ed.cell(2.0, 64));
    ed.drag(ed.cell(2.0, 66), ed.cell(3.0, 66));
    assert_eq!(ed.notes(), vec![MidiNote::new(60, 0.0, 1.0, 100)]);
    // The click on empty space moved the song cursor
    assert!(ed.actions.iter().any(|a| matches!(a, UiAction::Locate(_))));
}

#[test]
fn the_select_tool_selects_with_a_rectangle_dragged_over_empty_space() {
    let mut ed = Editor::new();
    ed.drag_in(ed.cell(0.0, 63) - Vec2::new(0.0, 0.0), ed.cell(2.0, 58), 4);
    assert_eq!(ed.notes().len(), 1);
    assert!(ed.st.selected.contains(&0));
    assert!(ed.st.area.is_some());
    // A click on empty space lets go of it again
    ed.click(ed.cell(3.0, 70));
    assert!(!ed.st.selected.contains(&0));
    assert!(ed.st.area.is_none());
}

#[test]
fn the_select_tool_moves_a_note_by_its_body_and_resizes_it_by_its_end() {
    let mut ed = Editor::new();
    ed.drag_in(ed.cell(0.5, 60), ed.cell(2.5, 62), 4);
    let n = ed.notes();
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].pitch, n[0].start, n[0].length), (62, 2.0, 1.0));
    // The right end, a beat further out
    let end = ed.cell(3.0, 62) - Vec2::new(2.0, 0.0);
    ed.drag_in(end, end + Vec2::new(ed.st.px_per_beat, 0.0), 4);
    let n = ed.notes();
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].pitch, n[0].start, n[0].length), (62, 2.0, 2.0));
}

#[test]
fn the_pen_places_a_note_on_a_click_and_deletes_one_on_a_double_click() {
    let mut ed = Editor::new();
    ed.st.tool = Tool::Pen;
    ed.click(ed.cell(2.0, 64));
    let n = ed.notes();
    assert_eq!(n.len(), 2);
    assert_eq!((n[1].pitch, n[1].start), (64, 2.0));
    // Long enough after the placing click not to be part of a double click with it
    for _ in 0..60 {
        ed.step(Vec::new());
    }
    ed.double_click(ed.cell(2.2, 64));
    let n = ed.notes();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].pitch, 60);
}

#[test]
fn a_right_double_click_switches_between_select_and_pen() {
    let mut ed = Editor::new();
    assert_eq!(ed.st.tool, Tool::Arrow);
    let at = ed.cell(2.0, 64);
    ed.right_click(at);
    ed.right_click(at);
    assert_eq!(ed.st.tool, Tool::Pen);
    ed.right_click(at);
    ed.right_click(at);
    assert_eq!(ed.st.tool, Tool::Arrow);
}

// ---- Cancelling what is held (Esc, or the right button) ----

/// Presses at `from` and moves in a few frames to `to`, the button still down.
fn hold(ed: &mut Editor, from: Pos2, to: Pos2) {
    ed.step(vec![pointer_at(from), button(from, true)]);
    for k in 1..=4 {
        ed.step(vec![pointer_at(from + (to - from) * (k as f32 / 4.0))]);
    }
}

/// The notes as they are while the button is down (they reach the song on the release).
fn held(ed: &Editor) -> Vec<MidiNote> {
    ed.st.work.as_ref().map(|w| w.notes.clone()).expect("a button is down")
}

/// Esc, as the app passes it on, and then the release at `at`.
fn cancel_and_release(ed: &mut Editor, at: Pos2) {
    ed.st.pending.push(EditCmd::CancelDrag);
    ed.step(Vec::new());
    ed.step(vec![button(at, false)]);
    ed.step(Vec::new());
}

#[test]
fn cancelling_a_move_puts_the_note_back_where_it_was() {
    let mut ed = Editor::new();
    let (from, to) = (ed.cell(0.5, 60), ed.cell(2.5, 62));
    hold(&mut ed, from, to);
    assert_eq!((held(&ed)[0].pitch, held(&ed)[0].start), (62, 2.0));
    cancel_and_release(&mut ed, to);
    let n = ed.notes();
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].pitch, n[0].start, n[0].length), (60, 0.0, 1.0));
}

#[test]
fn cancelling_a_resize_gives_the_note_its_length_back() {
    let mut ed = Editor::new();
    let end = ed.cell(1.0, 60) - Vec2::new(2.0, 0.0);
    let to = end + Vec2::new(ed.st.px_per_beat * 2.0, 0.0);
    hold(&mut ed, end, to);
    assert_eq!(held(&ed)[0].length, 3.0);
    cancel_and_release(&mut ed, to);
    assert_eq!((ed.notes()[0].start, ed.notes()[0].length), (0.0, 1.0));
}

#[test]
fn cancelling_a_ctrl_drag_removes_the_copy_and_selects_the_original_again() {
    let mut ed = Editor::new();
    let (from, to) = (ed.cell(0.5, 60), ed.cell(2.5, 62));
    // Ctrl copies what is selected already
    ed.click(from);
    for _ in 0..40 {
        ed.step(Vec::new());
    }
    ed.mods = Modifiers::COMMAND;
    hold(&mut ed, from, to);
    assert_eq!(held(&ed).len(), 2);
    cancel_and_release(&mut ed, to);
    let n = ed.notes();
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].pitch, n[0].start), (60, 0.0));
    assert_eq!(ed.st.selected.items(), &[0]);
}

#[test]
fn cancelling_a_note_the_pen_holds_takes_it_away() {
    let mut ed = Editor::new();
    ed.st.tool = Tool::Pen;
    let (from, to) = (ed.cell(2.0, 64), ed.cell(3.0, 65));
    hold(&mut ed, from, to);
    assert_eq!(held(&ed).len(), 2);
    cancel_and_release(&mut ed, to);
    assert_eq!(ed.notes().len(), 1);
}

#[test]
fn cancelling_a_range_dragged_on_the_ruler_stops_it_following_the_pointer() {
    let mut ed = Editor::new();
    let on_ruler = |ed: &Editor, beat: f64| Pos2::new(ed.cell(beat, 60).x, TOOLBAR_H + RULER_H / 2.0);
    let (from, to) = (on_ruler(&ed, 1.0), on_ruler(&ed, 3.0));
    hold(&mut ed, from, to);
    assert_eq!(ed.st.area.map(|a| (a.start, a.end)), Some((1.0, 3.0)));
    ed.st.pending.push(EditCmd::CancelDrag);
    ed.step(Vec::new());
    // The button is still down: the pointer goes on, the range does not
    let further = on_ruler(&ed, 4.0);
    ed.step(vec![pointer_at(further)]);
    ed.step(vec![button(further, false)]);
    assert_eq!(ed.st.area.map(|a| (a.start, a.end)), Some((1.0, 3.0)));
}

#[test]
fn pitch_class_names_are_sharps_without_an_octave() {
    let cases = [(60, "C"), (61, "C#"), (63, "D#"), (66, "F#"), (70, "A#"), (71, "B"), (72, "C"), (0, "C"), (127, "G")];
    for (pitch, name) in cases {
        assert_eq!(pitch_class_name(pitch), name, "pitch {pitch}");
    }
    // The names with an octave are unchanged
    assert_eq!((note_name(0), note_name(60), note_name(127)), ("C-2".into(), "C3".into(), "G8".into()));
}

#[test]
fn note_names_are_dark_on_light_notes_and_light_on_dark_ones() {
    let is_dark = |fill: Color32| name_color(fill).r() < 128;
    assert!((1..=127u8).all(|v| is_dark(crate::theme::velocity_color(v))));
    assert!(is_dark(Color32::WHITE));
    assert!(!is_dark(Color32::BLACK));
    // A soft note in the track's color, or one left outside its part
    assert!(!is_dark(Color32::from_rgb(100, 72, 52)));
}

// ---- The toolbar's volume and pen velocity ----

/// The editor in a panel wide enough for the toolbar's mini faders.
fn wide_editor() -> Editor {
    let mut ed = Editor::new();
    ed.width = 1200.0;
    for _ in 0..3 {
        ed.step(Vec::new());
    }
    ed
}

/// The middle of a mini fader of the toolbar.
fn fader(ed: &Editor, id: &str) -> Pos2 {
    ed.ctx.read_response(Id::new(id)).expect("the fader is shown").rect.center()
}

fn wheel(ed: &mut Editor, at: Pos2, way: f32) {
    let notch = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, way),
        modifiers: Modifiers::NONE,
    };
    ed.step(vec![pointer_at(at)]);
    ed.step(vec![notch]);
}

#[test]
fn wheel_axes_match_the_song_view() {
    let mut ed = wide_editor();
    let pos = ed.cell(2.0, 64);
    crate::ui::zoom::check_wheel_axes(pos, |events| {
        ed.step(events);
        ed.st.zoom()
    });
}

#[test]
fn the_velocity_fader_sets_what_the_pen_puts_down_within_what_a_note_can_have() {
    let mut ed = wide_editor();
    let at = fader(&ed, "pr_velocity");
    let song = serde_json::to_string(&ed.session).unwrap();
    ed.drag_in(at, at - Vec2::new(15.0, 0.0), 5);
    let softer = ed.st.pen.velocity;
    assert!((50..100).contains(&softer), "{softer}");
    // A setting of the pen, not an edit of the song
    assert_eq!(serde_json::to_string(&ed.session).unwrap(), song);
    ed.st.tool = Tool::Pen;
    let cell = ed.cell(2.0, 64);
    ed.click(cell);
    assert_eq!(ed.notes().last().map(|n| (n.pitch, n.velocity)), Some((64, softer)));
    // The ends of the scale: 0 would be a note off, so 1 is the lowest
    ed.drag_in(at, at - Vec2::new(300.0, 0.0), 5);
    assert_eq!(ed.st.pen.velocity, 1);
    ed.drag_in(at, at + Vec2::new(300.0, 0.0), 5);
    assert_eq!(ed.st.pen.velocity, 127);
}

#[test]
fn the_velocity_fader_takes_fine_drags_the_wheel_and_a_double_click() {
    let mut ed = wide_editor();
    let at = fader(&ed, "pr_velocity");
    // Shift: moves of one point add up, though each is less than one step of velocity
    ed.mods = Modifiers::SHIFT;
    ed.drag_in(at, at - Vec2::new(24.0, 0.0), 24);
    ed.mods = Modifiers::NONE;
    let fine = ed.st.pen.velocity;
    assert!((85..=92).contains(&fine), "{fine}");
    wheel(&mut ed, at, 1.0);
    assert_eq!(ed.st.pen.velocity, fine + 1);
    wheel(&mut ed, at, -1.0);
    assert_eq!(ed.st.pen.velocity, fine);
    // (the notch is smoothed over later frames; only the raw one counts)
    ed.double_click(at);
    assert_eq!(ed.st.pen.velocity, 100);
}

#[test]
fn the_volume_fader_works_the_tracks_mixer_channel() {
    use crate::model::automation::{fader_db_to_norm, fader_norm_to_db};
    let mut ed = wide_editor();
    add_second_track(&mut ed);
    let at = fader(&ed, "pr_volume");
    let db = |ed: &Editor| ed.session.tracks[0].volume_db;
    assert_eq!(db(&ed), 0.0);
    ed.drag_in(at, at - Vec2::new(20.0, 0.0), 4);
    let down = db(&ed);
    assert!(down < -3.0, "{down}");
    // Only the edited track, which is then selected as by the console's fader
    assert_eq!(ed.session.tracks[1].volume_db, 0.0);
    assert!(ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(1))));
    assert_eq!(ed.notes(), vec![MidiNote::new(60, 0.0, 1.0, 100)]);
    // The wheel: half a dB
    wheel(&mut ed, at, 1.0);
    assert!((db(&ed) - (down + 0.5)).abs() < 1e-4);
    // Back to 0 dB: double click, Ctrl + click
    ed.double_click(at);
    assert_eq!(db(&ed), 0.0);
    ed.session.tracks[0].volume_db = -12.0;
    for _ in 0..30 {
        ed.step(Vec::new());
    }
    ed.mods = Modifiers::COMMAND;
    ed.click(at);
    ed.mods = Modifiers::NONE;
    assert_eq!(db(&ed), 0.0);
    // The mixer's taper, a quarter as far with Shift
    let moved = |ed: &mut Editor, shift: bool| {
        ed.session.tracks[0].volume_db = 0.0;
        ed.mods = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        for _ in 0..30 {
            ed.step(Vec::new());
        }
        ed.drag_in(at, at - Vec2::new(20.0, 0.0), 4);
        ed.mods = Modifiers::NONE;
        fader_db_to_norm(0.0) - fader_db_to_norm(ed.session.tracks[0].volume_db)
    };
    let (coarse, fine) = (moved(&mut ed, false), moved(&mut ed, true));
    assert!((fine * 4.0 - coarse).abs() < 0.01, "{coarse} {fine}");
    // Not past the ends of the console's range
    ed.drag_in(at, at + Vec2::new(300.0, 0.0), 4);
    assert_eq!(db(&ed), fader_norm_to_db(1.0));
    ed.drag_in(at, at - Vec2::new(300.0, 0.0), 4);
    assert_eq!(db(&ed), -60.0);
}

#[test]
fn the_volume_fader_is_dead_without_an_instrument_track() {
    let mut ed = wide_editor();
    ed.session.tracks[0].kind = TrackKind::Audio;
    ed.step(Vec::new());
    let at = fader(&ed, "pr_volume");
    ed.drag_in(at, at - Vec2::new(20.0, 0.0), 4);
    wheel(&mut ed, at, -1.0);
    ed.double_click(at);
    assert_eq!(ed.session.tracks[0].volume_db, 0.0);
    assert!(!ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(_))));
}

// ---- Smooth dragging and note-selection filtering in the lanes below ----

/// Position in the single bottom lane at `beat` and normalized height `t` (0 = bottom, 1 = top).
fn lane_at(ed: &Editor, beat: f64, t: f32) -> Pos2 {
    let top = ed.lanes_top();
    let x = LIST_W + KEYS_W + ((beat - ed.st.scroll_beats) as f32) * ed.st.px_per_beat;
    let y = (WIN_H - 3.0) - (VEL_H - 6.0) * t;
    Pos2::new(x, y.max(top + 4.0))
}

fn set_notes(ed: &mut Editor, notes: Vec<MidiNote>) {
    ed.session.tracks[0].clips[0].content = ClipContent::Midi { notes };
    ed.st.work = None;
    ed.st.selected.clear();
    ed.st.refs.clear();
    for _ in 0..2 {
        ed.step(Vec::new());
    }
}

#[test]
fn dragging_smoothly_across_the_velocity_lane_ramps_without_smearing_passed_notes() {
    let mut ed = Editor::new();
    set_notes(
        &mut ed,
        vec![
            MidiNote::new(60, 0.0, 0.25, 100),
            MidiNote::new(62, 0.25, 0.25, 100),
            MidiNote::new(64, 0.5, 0.25, 100),
            MidiNote::new(65, 0.75, 0.25, 100),
            MidiNote::new(67, 1.0, 0.25, 100),
        ],
    );
    // Slow 40-step diagonal sweep across closely spaced 16th notes
    let from = lane_at(&ed, 0.0, 0.15);
    let to = lane_at(&ed, 1.0, 0.95);
    ed.drag_in(from, to, 40);
    let vels: Vec<u8> = ed.notes().iter().map(|n| n.velocity).collect();
    // Strictly increasing ramp matching the pointer path (first note stays near 0.15, not smeared up)
    assert!(vels[0] <= 26, "first note was smeared: {vels:?}");
    assert!(vels[4] >= 115, "last note should reach top: {vels:?}");
    for w in vels.windows(2) {
        assert!(w[0] < w[1], "not strictly increasing: {vels:?}");
    }
}

#[test]
fn velocity_drag_with_selected_notes_changes_only_the_selection_including_chords() {
    let mut ed = Editor::new();
    // Chord at beat 0.0 (C3 + E3), plus notes at 0.5 and 1.0
    set_notes(
        &mut ed,
        vec![
            MidiNote::new(60, 0.0, 0.5, 100), // selected
            MidiNote::new(64, 0.0, 0.5, 100), // unselected chord mate at same beat
            MidiNote::new(65, 0.5, 0.5, 100), // unselected in between
            MidiNote::new(67, 1.0, 0.5, 100), // selected
        ],
    );
    ed.st.select_note_refs(&[
        NoteRef { part: 1, index: 0 },
        NoteRef { part: 1, index: 3 },
    ]);
    ed.step(Vec::new());
    let from = lane_at(&ed, 0.0, 0.2);
    let to = lane_at(&ed, 1.0, 0.9);
    ed.drag_in(from, to, 20);
    let vels: Vec<u8> = ed.notes().iter().map(|n| n.velocity).collect();
    assert!(vels[0] < 40, "selected note 0 should drop: {vels:?}");
    assert_eq!(vels[1], 100, "unselected chord mate must not change: {vels:?}");
    assert_eq!(vels[2], 100, "unselected middle note must not change: {vels:?}");
    assert!(vels[3] > 105, "selected note 3 should rise: {vels:?}");
}

#[test]
fn vertical_velocity_drag_tracks_the_clicked_bar_through_small_horizontal_drift() {
    let mut ed = Editor::new();
    set_notes(&mut ed, vec![MidiNote::new(60, 1.0, 0.5, 64)]);
    // Press 2 px right of the stem, drag straight up with 3 px horizontal wobble
    let from = lane_at(&ed, 1.0, 0.3) + Vec2::new(2.0, 0.0);
    let to = lane_at(&ed, 1.0, 0.95) + Vec2::new(5.0, 0.0);
    ed.drag_in(from, to, 12);
    assert!(ed.notes()[0].velocity >= 115, "got {}", ed.notes()[0].velocity);
}

#[test]
fn control_lane_draws_smoothly_with_the_default_tool_and_redraws_over_existing_curves() {
    let mut ed = Editor::new();
    assert_eq!(ed.st.tool, Tool::Arrow);
    ed.st.lanes = vec![LaneView::Control(Lane::Cc(11))];
    for _ in 0..2 {
        ed.step(Vec::new());
    }
    // Even with coarse 1/1 grid, dragging draws dense smooth points
    ed.session.quantize.set_grid(4.0);
    let from = lane_at(&ed, 0.0, 0.1);
    let to = lane_at(&ed, 2.0, 0.9);
    ed.drag_in(from, to, 24);
    let ctls = ed.session.tracks[0].clips[0].controls.clone();
    assert!(ctls.len() >= 16, "expected dense smooth curve, got {} points", ctls.len());
    assert!(ctls.first().unwrap().value < 25);
    assert!(ctls.last().unwrap().value > 105);

    // Dragging again over the middle smoothly redraws it instead of grabbing one single dot
    let re_from = lane_at(&ed, 0.5, 0.2);
    let re_to = lane_at(&ed, 1.5, 0.2);
    ed.drag_in(re_from, re_to, 12);
    let mid: Vec<i32> = ed.session.tracks[0].clips[0]
        .controls
        .iter()
        .filter(|c| c.beat >= 0.6 && c.beat <= 1.4)
        .map(|c| c.value)
        .collect();
    assert!(!mid.is_empty());
    assert!(mid.iter().all(|&v| (15..=38).contains(&v)), "middle should be redrawn flat: {mid:?}");
}

fn selected_cc_and_bend(top: Lane, bottom: Lane) -> Editor {
    let mut ed = Editor::new();
    ed.st.lanes = vec![LaneView::Control(top), LaneView::Control(bottom)];
    ed.session.tracks[0].clips[0].controls = vec![
        Control { lane: Lane::Cc(1), beat: 1.0, value: 64 },
        Control { lane: Lane::Bend, beat: 2.0, value: -4096 },
    ];
    ed.st.ctl.focused = true;
    ed.st.pending.push(EditCmd::SelectAll);
    ed.step(Vec::new());
    assert_eq!(ed.st.ctl.selected.len(), 2);
    ed
}

#[test]
fn moving_cc_and_bend_horizontally_preserves_both_values() {
    let mut ed = selected_cc_and_bend(Lane::Bend, Lane::Cc(1));
    ed.drag(lane_at(&ed, 1.0, 0.5), lane_at(&ed, 1.5, 0.5));
    assert_eq!(
        ed.session.tracks[0].clips[0].controls,
        vec![
            Control { lane: Lane::Cc(1), beat: 1.5, value: 64 },
            Control { lane: Lane::Bend, beat: 2.5, value: -4096 },
        ]
    );
}

#[test]
fn moving_bend_vertically_keeps_selected_cc_in_range() {
    let mut ed = selected_cc_and_bend(Lane::Cc(1), Lane::Bend);
    ed.drag(lane_at(&ed, 2.0, 0.25), lane_at(&ed, 2.0, 0.75));
    let ctls = &ed.session.tracks[0].clips[0].controls;
    assert_eq!(ctls.len(), 2);
    assert!(ctls[1].value > -4096);
    assert!((0..=127).contains(&ctls[0].value), "CC out of range: {ctls:?}");
}

#[test]
fn control_lane_with_selected_notes_applies_only_within_selected_note_spans() {
    let mut ed = Editor::new();
    set_notes(
        &mut ed,
        vec![
            MidiNote::new(60, 0.0, 1.0, 100), // unselected
            MidiNote::new(64, 1.0, 1.0, 100), // selected: [1.0, 2.0]
            MidiNote::new(67, 2.5, 1.0, 100), // unselected
        ],
    );
    ed.session.tracks[0].clips[0].controls = vec![
        Control { lane: Lane::Cc(1), beat: 0.5, value: 10 },
        Control { lane: Lane::Cc(1), beat: 1.5, value: 10 },
        Control { lane: Lane::Cc(1), beat: 3.0, value: 10 },
    ];
    ed.st.lanes = vec![LaneView::Control(Lane::Cc(1))];
    ed.st.select_note_refs(&[NoteRef { part: 1, index: 1 }]);
    for _ in 0..2 {
        ed.step(Vec::new());
    }
    let from = lane_at(&ed, 0.0, 0.9);
    let to = lane_at(&ed, 3.5, 0.9);
    ed.drag_in(from, to, 24);
    let ctls = &ed.session.tracks[0].clips[0].controls;
    // Points outside [1.0, 2.0] stay completely untouched at 10
    assert_eq!(ctls.iter().find(|c| (c.beat - 0.5).abs() < 1e-6).map(|c| c.value), Some(10));
    assert_eq!(ctls.iter().find(|c| (c.beat - 3.0).abs() < 1e-6).map(|c| c.value), Some(10));
    // Points inside [1.0, 2.0] moved up near 0.9 (~114)
    let inside: Vec<i32> = ctls
        .iter()
        .filter(|c| c.beat >= 1.0 - 1e-6 && c.beat <= 2.0 + 1e-6)
        .map(|c| c.value)
        .collect();
    assert!(!inside.is_empty());
    assert!(inside.iter().all(|&v| v > 100), "inside selected note should update: {inside:?}");
}

#[test]
fn cancelling_a_lane_drag_restores_velocities_and_controls() {
    let mut ed = Editor::new();
    let from = lane_at(&ed, 0.0, 0.2);
    let to = lane_at(&ed, 0.0, 0.95);
    hold(&mut ed, from, to);
    assert!(ed.st.is_dragging());
    assert!(held(&ed)[0].velocity >= 115);
    cancel_and_release(&mut ed, to);
    assert_eq!(ed.notes()[0].velocity, 100);

    ed.st.lanes = vec![LaneView::Control(Lane::Bend)];
    for _ in 0..2 {
        ed.step(Vec::new());
    }
    let cfrom = lane_at(&ed, 0.0, 0.8);
    let cto = lane_at(&ed, 1.0, 0.9);
    hold(&mut ed, cfrom, cto);
    assert!(ed.st.is_dragging());
    cancel_and_release(&mut ed, cto);
    assert!(ed.session.tracks[0].clips[0].controls.is_empty());
}
