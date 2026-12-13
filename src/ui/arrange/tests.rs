//! The arrangement driven through egui frames: what the mouse does to events, ranges and the ruler.

use super::*;
use crate::model::session::{ClipContent, MidiNote, Track};
use egui::{Event, Frame, Modifiers, PointerButton};

const WIN_W: f32 = 1000.0;
const WIN_H: f32 = 600.0;
/// Left edge of the timeline and top of the first track (no marker or lyric lane)
const LANES_LEFT: f32 = TRACK_HEAD_W + CARD_GAP;
const LANES_TOP: f32 = RULER_H;

/// A song with two instrument tracks: "Lead" (1) with part 1 on beats 4..8, "Bass" (2)
/// with part 2 on beats 8..12.
struct Arrange {
    ctx: egui::Context,
    session: Session,
    st: ArrangeState,
    pool: AudioPool,
    tracks: Selection<TrackId>,
    tool: Tool,
    time: f64,
    actions: Vec<UiAction>,
    /// Keys held during the coming frames
    mods: Modifiers,
}

fn part(id: ClipId, start: f64) -> Clip {
    let notes = vec![MidiNote::new(60, 0.0, 1.0, 100), MidiNote::new(64, 2.0, 1.0, 100)];
    let mut part = Clip::new(id, "Part", ClipContent::Midi { notes });
    part.start = start;
    part.length = 4.0;
    part
}

impl Arrange {
    fn new() -> Self {
        let mut session = Session::new_song();
        for (id, name, start) in [(1, "Lead", 4.0), (2, "Bass", 8.0)] {
            let mut track = Track::new(id, name, TrackKind::Instrument);
            track.clips.push(part(id, start));
            session.tracks.push(track);
        }
        let mut arrange = Arrange {
            ctx: egui::Context::default(),
            session,
            st: ArrangeState::default(),
            pool: AudioPool::default(),
            tracks: Selection::default(),
            tool: Tool::Arrow,
            time: 0.0,
            actions: Vec::new(),
            mods: Modifiers::NONE,
        };
        // The first frames only learn where the widgets are
        for _ in 0..3 {
            arrange.step(Vec::new());
        }
        arrange
    }

    fn step(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(WIN_W, WIN_H))),
            time: Some(self.time),
            events,
            modifiers: self.mods,
            ..Default::default()
        };
        let (session, st, actions) = (&mut self.session, &mut self.st, &mut self.actions);
        let (pool, tracks, tool) = (&self.pool, &self.tracks, self.tool);
        let _ = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let cx = ArrangeCtx {
                    tool,
                    pool,
                    playhead: 0.0,
                    playing: false,
                    tracks,
                    dragging_plugin: &mut None,
                    file_hover: false,
                    allow_drop: false,
                    recording_from: None,
                    open_editor_ids: &HashSet::new(),
                    parameters: &|_| Vec::new(),
                };
                draw_arrange(ui, session, st, cx, actions);
            });
        });
    }

    fn button(&self, at: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: self.mods }
    }

    /// Presses at `from`, moves in a few frames to `to`, and releases there.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.step(vec![Event::PointerMoved(from), self.button(from, true)]);
        for k in 1..=4 {
            self.step(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
        }
        self.step(vec![Event::PointerMoved(to), self.button(to, false)]);
        self.step(Vec::new());
    }

    fn click(&mut self, at: Pos2) {
        self.step(vec![Event::PointerMoved(at), self.button(at, true)]);
        self.step(vec![self.button(at, false)]);
        self.step(Vec::new());
    }

    fn double_click(&mut self, at: Pos2) {
        self.step(vec![Event::PointerMoved(at), self.button(at, true)]);
        self.step(vec![self.button(at, false)]);
        self.step(vec![self.button(at, true)]);
        self.step(vec![self.button(at, false)]);
        self.step(Vec::new());
    }

    /// Picks a tool; its widgets are there from the next frame on.
    fn pick(&mut self, tool: Tool) {
        self.tool = tool;
        for _ in 0..2 {
            self.step(Vec::new());
        }
    }

    /// The part with this id: (track it is on, start, length).
    fn part(&self, id: ClipId) -> (TrackId, f64, f64) {
        let (t, c) = self.session.find_clip(id).expect("the part is in the song");
        (t.id, c.start, c.length)
    }

    fn parts(&self) -> usize {
        self.session.tracks.iter().map(|t| t.clips.len()).sum()
    }
}

/// The middle of track row `row` at `beat` (22 px a beat, nothing scrolled).
fn at(beat: f32, row: usize) -> Pos2 {
    Pos2::new(LANES_LEFT + beat * 22.0, LANES_TOP + row as f32 * DEFAULT_ROW_H + DEFAULT_ROW_H / 2.0)
}

#[test]
fn dragging_an_event_by_its_body_moves_it_on_the_grid() {
    let mut a = Arrange::new();
    a.drag(at(5.5, 0), at(7.7, 0));
    assert_eq!(a.part(1), (1, 6.0, 4.0));
    assert_eq!(a.st.events.items(), &[1]);
    // The notes keep their place in the part
    let (_, c) = a.session.find_clip(1).unwrap();
    let ClipContent::Midi { notes } = &c.content else { panic!("a MIDI part") };
    assert_eq!(notes[1].start, 2.0);
}

#[test]
fn shift_moves_an_event_off_the_grid() {
    let mut a = Arrange::new();
    a.mods = Modifiers::SHIFT;
    a.drag(at(5.5, 0), at(6.0, 0));
    let (_, start, _) = a.part(1);
    assert!((start - 4.5).abs() < 0.01, "{start}");
}

#[test]
fn dragging_an_event_to_another_track_of_its_kind_puts_it_there() {
    let mut a = Arrange::new();
    a.drag(at(5.5, 0), at(5.5, 1));
    assert_eq!(a.part(1), (2, 4.0, 4.0));
}

#[test]
fn dragging_the_right_edge_changes_the_length() {
    let mut a = Arrange::new();
    let edge = Pos2::new(LANES_LEFT + 8.0 * 22.0 - 3.0, at(0.0, 0).y);
    a.drag(edge, edge + Vec2::new(2.0 * 22.0, 0.0));
    assert_eq!(a.part(1), (1, 4.0, 6.0));
}

#[test]
fn dragging_the_left_edge_trims_the_start_and_the_notes_stay_in_the_song() {
    let mut a = Arrange::new();
    let edge = Pos2::new(LANES_LEFT + 4.0 * 22.0 + 3.0, at(0.0, 0).y);
    a.drag(edge, edge + Vec2::new(22.0, 0.0));
    assert_eq!(a.part(1), (1, 5.0, 3.0));
    let (_, c) = a.session.find_clip(1).unwrap();
    let ClipContent::Midi { notes } = &c.content else { panic!("a MIDI part") };
    // Counted from the part's new start: one beat earlier
    assert_eq!(notes[1].start, 1.0);
}

#[test]
fn a_click_on_an_event_selects_it_and_a_click_on_the_lane_selects_nothing() {
    let mut a = Arrange::new();
    a.click(at(5.0, 0));
    assert_eq!(a.st.events.items(), &[1]);
    assert!(a.actions.iter().any(|x| matches!(x, UiAction::ClickTrack(1))));
    a.click(at(1.0, 1));
    assert!(a.st.events.is_empty());
    assert!(a.actions.iter().any(|x| matches!(x, UiAction::ClickTrack(2))));
}

#[test]
fn ctrl_click_adds_an_event_to_the_selection_and_takes_it_out_again() {
    let mut a = Arrange::new();
    a.click(at(5.0, 0));
    a.mods = Modifiers::COMMAND;
    a.click(at(9.0, 1));
    assert_eq!(a.st.events.items(), &[1, 2]);
    a.click(at(9.0, 1));
    assert_eq!(a.st.events.items(), &[1]);
}

#[test]
fn a_double_click_on_a_part_opens_the_editor() {
    let mut a = Arrange::new();
    a.double_click(at(5.0, 0));
    assert!(a.actions.iter().any(|x| matches!(x, UiAction::OpenClipEditor(1))));
}

#[test]
fn a_rectangle_dragged_over_the_lanes_selects_the_events_it_touches() {
    let mut a = Arrange::new();
    a.drag(at(1.0, 0), at(9.0, 1));
    assert_eq!(a.st.events.items(), &[1, 2]);
    assert_eq!(a.part(1), (1, 4.0, 4.0));
    assert_eq!(a.part(2), (2, 8.0, 4.0));
}

#[test]
fn ctrl_drag_selects_a_range_of_time_on_the_tracks_it_crosses() {
    let mut a = Arrange::new();
    a.mods = Modifiers::COMMAND;
    a.drag(at(1.0, 0), at(6.0, 1));
    let mut ranges: Vec<(TrackId, f64, f64)> = a.st.ranges.iter().map(|r| (r.track, r.start, r.end)).collect();
    ranges.sort_by_key(|r| r.0);
    assert_eq!(ranges, vec![(1, 1.0, 6.0), (2, 1.0, 6.0)]);
    assert!(a.st.events.is_empty());
}

#[test]
fn dragging_inside_a_range_moves_what_the_range_holds() {
    let mut a = Arrange::new();
    a.mods = Modifiers::COMMAND;
    a.drag(at(4.0, 0), at(6.0, 0));
    a.mods = Modifiers::NONE;
    // Beats 4..6 of the part are cut out and go two beats right, over its rest
    a.drag(at(5.0, 0), at(11.0, 0));
    assert!(a.st.ranges.is_empty());
    let lead = &a.session.tracks[0].clips;
    let mut spans: Vec<(f64, f64)> = lead.iter().map(|c| (c.start, c.length)).collect();
    spans.sort_by(|x, y| x.0.total_cmp(&y.0));
    assert_eq!(spans, vec![(6.0, 2.0), (10.0, 2.0)]);
}

#[test]
fn the_pen_draws_a_part_on_an_empty_place_of_an_instrument_track() {
    let mut a = Arrange::new();
    a.pick(Tool::Pen);
    a.drag(at(12.2, 0), at(15.8, 0));
    let drawn = a.actions.iter().find_map(|x| match x {
        UiAction::DrawMidiClip { track_id, start, length } => Some((*track_id, *start, *length)),
        _ => None,
    });
    assert_eq!(drawn, Some((1, 12.0, 4.0)));
}

#[test]
fn the_split_tool_cuts_the_event_on_the_grid() {
    let mut a = Arrange::new();
    a.pick(Tool::Split);
    a.click(at(6.2, 0));
    let mut spans: Vec<(f64, f64)> = a.session.tracks[0].clips.iter().map(|c| (c.start, c.length)).collect();
    spans.sort_by(|x, y| x.0.total_cmp(&y.0));
    assert_eq!(spans, vec![(4.0, 2.0), (6.0, 2.0)]);
}

#[test]
fn the_eraser_asks_to_delete_the_event_it_touched() {
    let mut a = Arrange::new();
    a.pick(Tool::Eraser);
    a.click(at(9.0, 1));
    assert!(a.actions.iter().any(|x| matches!(x, UiAction::DeleteEvents(ids) if ids == &[2])));
    // The app deletes; the arrangement only asks
    assert_eq!(a.parts(), 2);
}

#[test]
fn a_press_on_the_ruler_locates_and_a_drag_on_its_top_band_sets_the_loop() {
    let mut a = Arrange::new();
    let low = Pos2::new(LANES_LEFT + 6.0 * 22.0, RULER_H - 4.0);
    a.click(low);
    assert!(a.actions.iter().any(|x| matches!(x, UiAction::Locate(b) if *b == 6.0)));

    let band = |beat: f32| Pos2::new(LANES_LEFT + beat * 22.0, 3.0);
    a.drag(band(2.0), band(10.0));
    assert_eq!((a.session.loop_start, a.session.loop_end), (2.0, 10.0));
    assert!(a.session.loop_enabled);
}

#[test]
fn wheel_axes_match_the_song_view() {
    let mut ed = Arrange::new();
    for id in 3..24 {
        ed.session.tracks.push(Track::new(id, "Track", TrackKind::Audio));
    }
    let pos = at(4.0, 1);
    crate::ui::zoom::check_wheel_axes(pos, |events| {
        ed.step(events);
        ed.st.zoom()
    });
}

#[test]
fn the_wheel_scrolls_and_the_scroll_stays_inside_the_song() {
    let mut a = Arrange::new();
    let wheel = |delta: Vec2| Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: Modifiers::NONE };
    a.step(vec![Event::PointerMoved(at(4.0, 0)), wheel(Vec2::new(-220.0, 0.0))]);
    for _ in 0..30 {
        a.step(Vec::new());
    }
    assert!(a.st.scroll_beats > 5.0, "{}", a.st.scroll_beats);
    a.step(vec![wheel(Vec2::new(100000.0, 0.0))]);
    for _ in 0..60 {
        a.step(Vec::new());
    }
    assert_eq!(a.st.scroll_beats, 0.0);
}

// ---- Right-click menus, through the names of their entries ----

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

/// The song of `Arrange` in a harness that finds widgets by their text.
struct Song {
    session: Session,
    st: ArrangeState,
    pool: AudioPool,
    tracks: Selection<TrackId>,
    tool: Tool,
    actions: Vec<UiAction>,
}

fn song_harness(tool: Tool) -> Harness<'static, Song> {
    let a = Arrange::new();
    let song = Song { session: a.session, st: a.st, pool: a.pool, tracks: a.tracks, tool, actions: Vec::new() };
    let mut h = Harness::builder().with_size(Vec2::new(WIN_W, WIN_H)).build_state(
        |ctx, s: &mut Song| {
            egui::CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let cx = ArrangeCtx {
                    tool: s.tool,
                    pool: &s.pool,
                    playhead: 0.0,
                    playing: false,
                    tracks: &s.tracks,
                    dragging_plugin: &mut None,
                    file_hover: false,
                    allow_drop: false,
                    recording_from: None,
                    open_editor_ids: &HashSet::new(),
                    parameters: &|_| Vec::new(),
                };
                draw_arrange(ui, &mut s.session, &mut s.st, cx, &mut s.actions);
            });
        },
        song,
    );
    h.run_steps(3);
    h
}

fn right_click(h: &mut Harness<'static, Song>, at: Pos2) {
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.input_mut().events.extend([Event::PointerMoved(at), press(true)]);
    h.step();
    h.input_mut().events.push(press(false));
    h.run_steps(3);
}

#[test]
fn the_lane_menu_makes_the_part_in_the_bar_that_was_right_clicked() {
    let mut h = song_harness(Tool::Arrow);
    right_click(&mut h, at(13.3, 0));
    h.get_by_label("インストゥルメントパートを作成").click();
    h.run_steps(3);
    let made = h.state().actions.iter().find_map(|x| match x {
        UiAction::CreateMidiClip { track_id, beat } => Some((*track_id, *beat)),
        _ => None,
    });
    assert_eq!(made, Some((1, 12.0)));
}

#[test]
fn the_bend_tool_shows_its_menu_only_on_an_audio_event() {
    let mut h = song_harness(Tool::Bend);
    let path = PathBuf::from("take.wav");
    let mut vocal = Track::new(3, "Vocal", TrackKind::Audio);
    let mut take = Clip::new(3, "Take", ClipContent::Audio { path: path.clone(), offset_sec: 0.0 });
    take.start = 2.0;
    take.length = 4.0;
    vocal.clips.push(take);
    h.state_mut().session.tracks.push(vocal);
    h.run_steps(3);

    right_click(&mut h, at(3.0, 2));
    assert!(h.query_by_label("すべてのマーカーを削除").is_some());
    assert_eq!(h.state().st.bend_menu, Some((path, None)));

    // On a MIDI part there is nothing to bend: no menu, and not the one of the take
    right_click(&mut h, at(5.0, 0));
    assert!(h.query_by_label("すべてのマーカーを削除").is_none());
    assert_eq!(h.state().st.bend_menu, None);
}
