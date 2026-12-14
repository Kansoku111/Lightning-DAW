//! Headless UI snapshots: the real drawing code, the app's skin and fonts, rendered to PNG
//! through egui_kittest's wgpu renderer. No window, no audio device, no running app.
//!
//! The tests are `#[ignore]` (they need a GPU adapter), so a plain `cargo test` skips them:
//!
//! ```text
//! cargo test snapshots -- --ignored --test-threads=1
//! ```
//!
//! PNGs go to `LIGHTNING_DAW_SNAPSHOT_DIR`, or `target/ui-snapshots` when it is not set.
//! Add a new picture by building a state, calling `Shot::render` and `save`.

use crate::audio::media::AudioPool;
use crate::audio::{AudioEngine, MeterLevels};
use crate::model::lyrics::Lyric;
use crate::model::markers::Marker;
use crate::model::range::TimeRange;
use crate::model::takes::Layer;
use crate::model::session::{
    Clip, ClipContent, InsertId, MidiNote, Session, Track, TrackId, TrackKind,
};
use crate::model::track_notes::NoteRef;
use crate::theme::{set_look, Look, NoteColors, Skin, UiFont};
use crate::ui::arrange::{draw_arrange, ArrangeCtx, ArrangeState};
use crate::ui::console::{draw_console, ConsoleState};
use crate::ui::piano_roll::{draw_piano_roll, EditorState};
use crate::ui::selection::Selection;
use crate::ui::{Tool, UiAction};
use egui::{CentralPanel, Frame, Vec2};
use egui_kittest::Harness;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Where the PNGs are written
fn out_dir() -> PathBuf {
    let dir = std::env::var_os("LIGHTNING_DAW_SNAPSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/ui-snapshots"));
    std::fs::create_dir_all(&dir).expect("create the snapshot directory");
    dir
}

fn save(image: &image::RgbaImage, name: &str) -> PathBuf {
    let path = out_dir().join(name);
    image.save(&path).expect("write the PNG");
    println!("snapshot: {}", path.display());
    path
}

/// The look the app starts with: the Night retro skin and the standard font (Meiryo)
fn app_look() -> Look {
    Look { skin: Skin::Night, font: UiFont::Auto, custom: Skin::Night.base_colors().expect("retro skin") }
}

/// A harness with the app's skin and fonts applied, drawing `app` every frame
fn harness<'a, S: 'a>(
    size: Vec2,
    state: S,
    mut app: impl FnMut(&mut egui::Ui, &mut S) + 'a,
) -> Harness<'a, S> {
    let mut h = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.0)
        .with_max_steps(30)
        .wgpu()
        .build_state(
            move |ctx, state| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| app(ui, state));
            },
            state,
        );
    set_look(&h.ctx, &app_look());
    // Fonts take effect on the next frame, and layout settles over a few more
    h.run_steps(6);
    h
}

fn render<S>(h: &mut Harness<'_, S>) -> image::RgbaImage {
    h.run_steps(4);
    h.render().expect("render (is there a GPU adapter?)")
}

// ---- Piano roll ----

struct RollState {
    session: Session,
    st: EditorState,
    engine: AudioEngine,
    actions: Vec<UiAction>,
}

/// The specs are written with C3 = 48; the app names MIDI 60 "C3" (Studio One style), so the
/// notes are put an octave up to sit around C3..C5 on the keys as the app labels them.
fn notes(spec: &[(u8, f64, f64, u8)]) -> Vec<MidiNote> {
    spec.iter().map(|&(p, s, l, v)| MidiNote::new(p + 12, s, l, v)).collect()
}

fn midi_track(id: TrackId, name: &str, color: [u8; 3], notes: Vec<MidiNote>) -> Track {
    let mut track = Track::new(id, name, TrackKind::Instrument);
    track.color = color;
    let mut part = Clip::new(id, "Part", ClipContent::Midi { notes });
    part.length = 16.0;
    track.clips.push(part);
    track
}

/// A lead with a C major run, accidentals, triads, octave doubles and velocity steps,
/// and a bass track on the onion skin behind it.
fn roll_state() -> RollState {
    // pitch, start, length, velocity
    let lead = notes(&[
        // C major scale up, eighth notes, getting louder
        (48, 0.0, 0.5, 56),
        (50, 0.5, 0.5, 64),
        (52, 1.0, 0.5, 72),
        (53, 1.5, 0.5, 80),
        (55, 2.0, 0.5, 88),
        (57, 2.5, 0.5, 96),
        (59, 3.0, 0.5, 108),
        (60, 3.5, 0.5, 120),
        // Accidentals: F#, Bb, C#, G#
        (66, 4.0, 0.5, 100),
        (58, 4.5, 0.5, 100),
        (61, 5.0, 0.5, 100),
        (68, 5.5, 0.5, 100),
        // Triads: C-E-G, F-A-C, G-B-D
        (60, 6.0, 1.0, 96),
        (64, 6.0, 1.0, 96),
        (67, 6.0, 1.0, 96),
        (53, 7.0, 1.0, 96),
        (57, 7.0, 1.0, 96),
        (60, 7.0, 1.0, 96),
        (55, 8.0, 2.0, 96),
        (59, 8.0, 2.0, 96),
        (62, 8.0, 2.0, 96),
        // The same names in three octaves: C3 C4 C5 and E3 E4 E5
        (48, 10.0, 0.5, 90),
        (60, 10.5, 0.5, 90),
        (72, 11.0, 0.5, 90),
        (52, 11.5, 0.5, 90),
        (64, 12.0, 0.5, 90),
        (76, 12.5, 0.5, 90),
        // One pitch, velocities 20 to 127
        (65, 13.0, 0.5, 20),
        (65, 13.5, 0.5, 50),
        (65, 14.0, 0.5, 80),
        (65, 14.5, 0.5, 105),
        (65, 15.0, 0.5, 127),
    ]);
    let bass = notes(&[
        (48, 0.0, 2.0, 90),
        (53, 2.0, 2.0, 90),
        (55, 4.0, 2.0, 90),
        (48, 6.0, 1.0, 90),
        (53, 7.0, 1.0, 90),
        (55, 8.0, 2.0, 90),
        (45, 10.0, 2.0, 90),
        (50, 12.0, 2.0, 90),
        (43, 14.0, 2.0, 90),
    ]);

    let mut session = Session::new_song();
    session.tracks.push(midi_track(1, "Lead", [236, 146, 64], lead));
    session.tracks.push(midi_track(2, "Bass", [70, 190, 170], bass));
    session.onion = vec![2];
    let engine = AudioEngine::new(&session);

    let mut st = EditorState::default();
    st.track = Some(1);
    st.row_h = 18.0;
    st.px_per_beat = 76.0;
    st.scroll_beats = 0.0;
    st.center_on_pitch(71);
    st.focused = true;
    // Selected: the C-E-G triad's E and G, and the F# of the accidentals
    st.select_note_refs(&[
        NoteRef { part: 1, index: 8 },
        NoteRef { part: 1, index: 13 },
        NoteRef { part: 1, index: 14 },
    ]);
    RollState { session, st, engine, actions: Vec::new() }
}

fn roll_harness<'a>() -> Harness<'a, RollState> {
    harness(Vec2::new(1400.0, 800.0), roll_state(), |ui, s: &mut RollState| {
        draw_piano_roll(ui, &mut s.session, &mut s.st, &s.engine, 0.0, &mut s.actions);
    })
}

#[test]
#[ignore = "needs a GPU adapter; run with --ignored"]
fn piano_roll_snapshots() {
    let mut h = roll_harness();
    let velocity = render(&mut h);
    save(&velocity, "piano_roll_velocity.png");

    h.state_mut().st.note_colors = NoteColors::Track;
    let track = render(&mut h);
    save(&track, "piano_roll_track.png");

    // The names in the notes: sixteenths and thirty-seconds beside soft and loud notes, then
    // with lower rows and zoomed out
    let lead = h.state_mut().session.tracks.iter_mut().find(|t| t.id == 1).expect("the lead");
    let ClipContent::Midi { notes: part } = &mut lead.clips[0].content else { panic!("a MIDI part") };
    part.extend(notes(&[
        (68, 0.0, 0.25, 100),
        (70, 0.25, 0.25, 100),
        (71, 0.5, 0.125, 100),
        (69, 0.75, 0.125, 100),
        (67, 1.0, 1.0, 1),
        (66, 2.0, 1.0, 24),
        (68, 3.0, 1.0, 127),
    ]));
    let names = render(&mut h);
    save(&names, "piano_roll_names.png");

    for (row_h, ppb, name) in [(12.0, 76.0, "default"), (10.0, 40.0, "low"), (7.0, 24.0, "small")] {
        let st = &mut h.state_mut().st;
        st.row_h = row_h;
        st.px_per_beat = ppb;
        st.center_on_pitch(72);
        let image = render(&mut h);
        save(&image, &format!("piano_roll_names_{name}.png"));
    }

    h.state_mut().st.note_colors = NoteColors::Velocity;
    let st = &mut h.state_mut().st;
    st.row_h = 12.0;
    st.px_per_beat = 76.0;
    st.center_on_pitch(72);
    let image = render(&mut h);
    save(&image, "piano_roll_names_default_velocity.png");

    // The toolbar's volume and pen velocity, away from their defaults, in narrower panels
    let s = h.state_mut();
    s.session.tracks.iter_mut().find(|t| t.id == 1).expect("the lead").volume_db = -7.5;
    s.st.pen.velocity = 64;
    for width in [1400.0, 1000.0, 900.0, 760.0] {
        h.set_size(Vec2::new(width, 420.0));
        let image = render(&mut h);
        save(&image, &format!("piano_roll_toolbar_{width}.png"));
    }
    // On a track that is not an instrument the volume is greyed out
    h.state_mut().session.tracks.iter_mut().find(|t| t.id == 1).expect("the lead").kind =
        TrackKind::Audio;
    h.set_size(Vec2::new(1000.0, 420.0));
    let image = render(&mut h);
    save(&image, "piano_roll_toolbar_disabled.png");
}

// ---- Arrangement ----

struct ArrangeDemo {
    session: Session,
    st: ArrangeState,
    pool: AudioPool,
    tracks: Selection<TrackId>,
    dragging: Option<crate::model::plugin::PluginDescriptor>,
    open_editors: HashSet<InsertId>,
    recording_from: Option<f64>,
    actions: Vec<UiAction>,
}

/// Three tracks with parts, one part selected, a time range on the bass, the loop on,
/// a marker (so the marker lane shows) and an audio track without events.
fn arrange_state() -> ArrangeDemo {
    let mut session = Session::new_song();
    let riff = notes(&[(48, 0.0, 0.5, 90), (52, 0.5, 0.5, 90), (55, 1.0, 1.0, 100), (60, 2.0, 2.0, 110)]);
    for (id, name, color, starts) in [
        (1, "Lead", [236, 146, 64], vec![0.0, 8.0]),
        (2, "Bass", [70, 190, 170], vec![4.0]),
    ] {
        let mut track = midi_track(id, name, color, riff.clone());
        track.clips[0].length = 4.0;
        track.clips[0].start = starts[0];
        for (k, &start) in starts.iter().enumerate().skip(1) {
            let mut part = Clip::new(id * 10 + k as u64, "Part", ClipContent::Midi { notes: riff.clone() });
            part.start = start;
            part.length = 8.0;
            track.clips.push(part);
        }
        session.tracks.push(track);
    }
    let mut vocal = Track::new(3, "Vocal", TrackKind::Audio);
    vocal.color = [226, 100, 120];
    session.tracks.push(vocal);
    session.markers.push(Marker { id: 1, beat: 8.0, name: "Verse".into() });
    session.loop_start = 4.0;
    session.loop_end = 12.0;
    session.loop_enabled = true;

    let mut st = ArrangeState::default();
    st.px_per_beat = 40.0;
    st.ranges = vec![TimeRange { track: 2, start: 12.0, end: 16.0 }];
    let mut tracks = Selection::default();
    tracks.only(1);
    ArrangeDemo {
        session,
        st,
        pool: AudioPool::default(),
        tracks,
        dragging: None,
        open_editors: HashSet::new(),
        recording_from: None,
        actions: Vec::new(),
    }
}

/// Everything the arrangement can show at once: taller tracks scrolled a little, a
/// layer open under the bass, the lyric lane, the song's start and end, the play
/// start flag, envelopes, and a recording running on the vocal track.
fn busy_arrange_state() -> ArrangeDemo {
    let mut s = arrange_state();
    let take = s.session.tracks[1].clips[0].clone();
    s.session.tracks[1].layers.push(Layer { id: 1, name: "Take 1".into(), clips: vec![Clip { id: 90, start: 6.0, ..take }] });
    s.session.tracks[2].arm = true;
    s.session.show_lyrics = true;
    for (id, beat, text) in [(1, 4.0, "ひかり"), (2, 9.0, "のなか")] {
        s.session.lyrics.push(Lyric { id, beat, text: text.into() });
    }
    s.session.song_start = Some(2.0);
    s.session.song_end = Some(20.0);
    s.session.play_start = Some(5.0);
    s.session.play_start_enabled = true;
    s.st.ranges.clear();
    s.st.events.set_all(vec![2]);
    s.st.show_layers(2);
    s.st.lane.show = true;
    s.st.row_h = 80.0;
    s.st.scroll_beats = 1.5;
    s.recording_from = Some(3.0);
    s
}

fn draw_arrange_demo(ui: &mut egui::Ui, s: &mut ArrangeDemo, tool: Tool) {
    let cx = ArrangeCtx {
        tool,
        pool: &s.pool,
        playhead: 6.0,
        playing: false,
        tracks: &s.tracks,
        dragging_plugin: &mut s.dragging,
        file_hover: false,
        allow_drop: false,
        recording_from: s.recording_from,
        open_editor_ids: &s.open_editors,
        parameters: &|_| Vec::new(),
    };
    draw_arrange(ui, &mut s.session, &mut s.st, cx, &mut s.actions);
}

#[test]
#[ignore = "needs a GPU adapter; run with --ignored"]
fn arrange_snapshot() {
    let mut h = harness(Vec2::new(1400.0, 500.0), arrange_state(), |ui, s: &mut ArrangeDemo| {
        draw_arrange_demo(ui, s, Tool::Arrow);
    });
    let image = render(&mut h);
    save(&image, "arrange.png");

    // Events selected instead of a range
    let s = h.state_mut();
    s.st.ranges.clear();
    s.st.events.set_all(vec![1, 2]);
    let selected = render(&mut h);
    save(&selected, "arrange_selected.png");

    let mut h = harness(Vec2::new(1400.0, 500.0), busy_arrange_state(), |ui, s: &mut ArrangeDemo| {
        draw_arrange_demo(ui, s, Tool::Arrow);
    });
    let busy = render(&mut h);
    save(&busy, "arrange_busy.png");
}

#[test]
#[ignore = "needs a GPU adapter; run with --ignored"]
fn update_notification_snapshot() {
    for (ready, file) in [(false, "update.png"), (true, "update_ready.png")] {
        let state = (arrange_state(), crate::ui::updates::Updates::example(ready));
        let mut h = harness(Vec2::new(740.0, 284.0), state, |ui, (song, updates)| {
            draw_arrange_demo(ui, song, Tool::Arrow);
            updates.draw(ui.ctx(), false);
        });
        save(&render(&mut h), file);
    }
}

#[test]
#[ignore = "needs a GPU adapter; run with --ignored"]
fn export_snapshot() {
    use crate::export::audio::Format;
    use crate::ui::export::{draw_export, ExportDialog, ExportKind, ExportSettings, TrackChoice};
    for (kind, file, height) in [
        (ExportKind::Mix, "export_audio.png", 374.),
        (ExportKind::Midi, "export_midi.png", 374.),
        (ExportKind::Project, "export_project.png", 374.),
    ] {
        let mut settings = ExportSettings {
            folder: PathBuf::from(r"D:\Songs\Night Drive\Exports"),
            name: "Night Drive".into(),
            ..Default::default()
        };
        settings.audio.formats.push(Format::Mp3(320));
        let dialog = ExportDialog {
            kind, settings, source_rate: 48000, encoder: true, automatic_end: true,
            tracks: ["Piano", "Strings", "Bass"].iter().enumerate().map(|(i, name)| TrackChoice {
                track: i as u64, name: name.to_string(), on: i < 2,
            }).collect(),
            selected: HashSet::from([1]), selection_only: false,
        };
        let mut h = harness(Vec2::new(440., height), Some(dialog), |ui, d| {
            draw_export(ui.ctx(), d, [true, true]);
        });
        save(&render(&mut h), file);
    }
}

// ---- Mixer ----

struct ConsoleDemo {
    session: Session,
    selection: Selection<TrackId>,
    meters: HashMap<TrackId, MeterLevels>,
    holds: HashMap<TrackId, (f32, f32)>,
    open_editors: HashSet<InsertId>,
    dragging: Option<crate::model::plugin::PluginDescriptor>,
    renaming: Option<TrackId>,
    narrow: bool,
    channel_list: bool,
    instruments: bool,
    reveal: Option<TrackId>,
    page: i32,
    actions: Vec<UiAction>,
}

fn console_state() -> ConsoleDemo {
    let mut session = Session::new_song();
    for (id, name, kind, db, pan, color) in [
        (1, "Lead", TrackKind::Instrument, 0.0, 0.0, [236, 146, 64]),
        (2, "Bass", TrackKind::Instrument, -7.5, -0.3, [70, 190, 170]),
        (3, "Pad", TrackKind::Instrument, -3.0, 0.4, [150, 120, 230]),
        (4, "Vocal", TrackKind::Audio, -12.0, 0.0, [226, 100, 120]),
    ] {
        let mut t = Track::new(id, name, kind);
        t.volume_db = db;
        t.pan = pan;
        t.color = color;
        session.tracks.push(t);
    }
    session.master.volume_db = -1.5;
    ConsoleDemo {
        session,
        selection: Selection::default(),
        meters: HashMap::new(),
        holds: HashMap::new(),
        open_editors: HashSet::new(),
        dragging: None,
        renaming: None,
        narrow: false,
        channel_list: false,
        instruments: false,
        reveal: None,
        page: 0,
        actions: Vec::new(),
    }
}

#[test]
#[ignore = "needs a GPU adapter; run with --ignored"]
fn mixer_snapshot() {
    let mut h = harness(Vec2::new(1000.0, 640.0), console_state(), |ui, s: &mut ConsoleDemo| {
        let mut state = ConsoleState {
            tracks: &s.selection,
            meters: &s.meters,
            peak_holds: &s.holds,
            open_editor_ids: &s.open_editors,
            available_plugins: &[],
            dragging_plugin: &mut s.dragging,
            renaming_track: &mut s.renaming,
            narrow_mode: &mut s.narrow,
            show_channel_list: &mut s.channel_list,
            show_instruments: &mut s.instruments,
            reveal: &mut s.reveal,
            page: &mut s.page,
            allow_drop: false,
        };
        draw_console(ui, &mut s.session, &mut state, &mut s.actions);
    });
    let image = render(&mut h);
    save(&image, "mixer.png");
}
