//! Song lifecycle without user preferences, hardware, plugins or a file picker.
use super::*;

pub(super) fn empty_app() -> LightningDawApp {
    LightningDawApp::initial_state(
        Prefs::default(),
        PluginCache::default(),
        PluginDefaults::new(None),
        true,
        bounded(1).0,
    )
}

fn armed_song() -> LightningDawApp {
    let mut app = empty_app();
    let mut track = app.session.create_track("Vocal", TrackKind::Audio);
    track.arm = true;
    app.session.tracks.push(track);
    app.reset_history();
    app.mark_saved();
    app
}

fn recording() -> LightningDawApp {
    let mut app = armed_song();
    app.engine.simulate_input();
    app.toggle_record();
    app.recorder.as_mut().unwrap().feed(crate::audio::RecMsg::Audio {
        track: app.session.tracks[0].id,
        pass: 0,
        beat: 0.0,
        frame: 0,
        samples: vec![0.1; 512],
    });
    app
}

#[test]
fn quick_record_restart_keeps_the_uncommitted_take() {
    let mut app = recording();
    app.toggle_record(); // Stop, then press record again before the UI has drained the take.
    app.toggle_record();
    let (audio, _) = app.recorder.take().unwrap().finish(1.0);
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0].left.len(), 256);
}

#[test]
fn quit_waits_for_recorded_take() {
    let mut app = recording();
    app.leave_song(Leave::Quit);
    assert!(!app.quit_requested && !app.quit_confirmed);
    assert!(app.song_window.is_none());
}

#[test]
fn window_close_waits_for_stopped_take() {
    let mut app = recording();
    app.engine.end_recording(); // Stopped, but poll_recording has not added the take yet.
    assert!(!app.engine.transport_recording());
    let ctx = egui::Context::default();
    let out = ctx.run(Default::default(), |ctx| app.window_close_requested(ctx));
    assert!(out.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose)));
    assert!(app.song_window.is_none());
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn part_song() -> Session {
    let mut song = Session::new_song();
    for name in ["Lead", "Bass", "Keys"] {
        let track = song.create_track(name, TrackKind::Instrument);
        song.tracks.push(track);
    }
    let mut part = Clip::new(song.alloc_clip_id(), "Part", ClipContent::Midi { notes: vec![] });
    part.length = 4.0;
    song.tracks[0].clips.push(part);
    song
}

fn first_song() -> LightningDawApp {
    let mut app = empty_app();
    app.session = part_song();
    app.select_track(1);
    app.mark_saved();
    app
}

// Open a different file with the same track and part IDs, as after Ctrl+O.
fn open_next_song(app: &mut LightningDawApp, case: &str, hidden: &[TrackId]) {
    let root = std::env::temp_dir().join(format!("ldaw_switch_{case}_{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("Next.ldaw");
    let _temp = Temp(root);
    let mut next = part_song();
    next.hidden_tracks.extend_from_slice(hidden);
    next.save_to_file(path.clone()).unwrap();
    app.handle_actions(vec![UiAction::OpenSongFile(path.clone())]);
    app.sync_track_selection();
    assert_eq!(app.session.file_path, Some(path));
}

#[test]
fn opening_song_midi_goes_to_the_soloed_instrument_without_a_track_click() {
    let mut app = first_song();
    let mut song = Session::new_song();
    let mut audio = song.create_track("Vocal", TrackKind::Audio);
    audio.solo = true;
    audio.arm = true;
    audio.monitor = true;
    song.tracks.push(audio);
    let mut piano = song.create_track("Piano", TrackKind::Instrument);
    piano.solo = true;
    piano.arm = false;
    piano.monitor = false;
    let target = piano.id;
    song.tracks.push(piano);
    let keys = song.create_track("Keys", TrackKind::Instrument);
    song.tracks.push(keys);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Mixed.ldaw");
    song.save_to_file(path.clone()).unwrap();

    app.handle_actions(vec![UiAction::OpenSongFile(path.clone())]);
    app.sync_track_selection();
    app.follow_selection_arm();
    app.engine.sync_session(&app.session);
    assert_eq!(app.session.file_path, Some(path));
    app.handle_actions(vec![UiAction::SendTestMidiNote]);
    app.engine.render_test_block();
    let received: Vec<_> = app.engine.drain_retro().iter().map(|e| e.track).collect();
    assert_eq!(received, [target]);
    assert_eq!(app.selected_track_id, target);
    let audio = &app.session.tracks[0];
    assert!(audio.arm && audio.monitor && audio.solo);
    assert!(!app.song_changed());

    // Selecting a different instrument must release the initial listener.
    app.select_track(app.session.tracks[2].id);
    app.follow_selection_arm();
    let piano = app.session.find_track(target).unwrap();
    assert!(!piano.arm && !piano.monitor);
}

#[test]
fn initial_midi_target_prefers_saved_listener_but_skips_unavailable_tracks() {
    let mut app = first_song();
    app.session.tracks[0].arm = false;
    app.session.tracks[0].monitor = false;
    assert_eq!(app.initial_midi_target(), Some(2));
    app.session.hidden_tracks.push(2);
    assert_eq!(app.initial_midi_target(), Some(3));
    app.session.tracks[2].mute = true;
    assert_eq!(app.initial_midi_target(), Some(1));
    app.session.tracks[0].midi_input_enabled = false;
    assert_eq!(app.initial_midi_target(), None);
}

#[test]
fn opening_song_does_not_delete_previous_track_selection() {
    let mut app = first_song();
    app.modifiers.command = true;
    app.handle_actions(vec![UiAction::ClickTrack(2), UiAction::ClickTrack(3)]);
    app.modifiers.command = false;
    assert_eq!(app.track_sel.items(), &[1, 2, 3]);
    open_next_song(&mut app, "tracks", &[2]);
    // Right-click the first header, then choose Delete Track.
    app.handle_actions(vec![UiAction::SelectTrack(1), UiAction::DeleteTrack(1)]);
    assert!(app.session.find_track(1).is_none());
    assert!(app.session.find_track(2).is_some()); // Hidden in this song.
    assert!(app.session.find_track(3).is_some());
}

#[test]
fn opening_song_selects_first_visible_track() {
    let mut app = first_song();
    open_next_song(&mut app, "hidden", &[1]);
    assert_eq!(app.selected_track_id, 2);
    assert_eq!(app.track_sel.items(), &[2]);
}

#[test]
fn opening_song_drops_previous_arrange_range() {
    let mut app = first_song();
    app.arrange.events.only(1);
    app.run(crate::ui::command::Cmd::CreateRanges, Some(EditArea::Arrange), &mut Vec::new());
    assert_eq!(app.arrange.ranges.len(), 1);
    open_next_song(&mut app, "range", &[]);
    app.handle_actions(vec![UiAction::Edit(EditCmd::Delete, Some(EditArea::Arrange))]);
    assert!(app.session.find_clip(1).is_some());
    assert!(app.arrange.ranges.is_empty());
}

#[test]
fn new_song_drops_queued_edits_but_keeps_copied_parts() {
    let mut app = first_song();
    app.arrange.events.only(1);
    app.apply_edit(EditCmd::Copy, EditArea::Arrange);
    app.handle_actions(vec![UiAction::OpenClipEditor(1)]);
    app.apply_edit(EditCmd::Paste, EditArea::Editor);
    assert_eq!(app.editor.pending.len(), 1);
    assert!(app.new_song());
    assert!(app.editor.pending.is_empty());
    assert!(app.arrange.events.is_empty());
    app.handle_actions(vec![UiAction::AddTrack(TrackKind::Instrument)]);
    app.apply_edit(EditCmd::Paste, EditArea::Arrange);
    assert_eq!(app.session.tracks[0].clips.len(), 1);
}

#[test]
fn switching_song_drops_retrospective_midi_for_reused_track_ids() {
    let mut app = first_song();
    app.retro.push(RetroEvent {
        track: 1,
        run: 0,
        playing: false,
        beat: 0.0,
        seconds: 0.0,
        event: MidiEvent::NoteOn { channel: 0, note: 60, velocity: 0.8 },
    });
    assert!(app.new_song());
    app.handle_actions(vec![UiAction::AddTrack(TrackKind::Audio)]);
    app.recall_retrospective();
    assert!(app.session.tracks[0].clips.is_empty());
    assert!(app.retro.is_empty());
}

#[test]
fn deleting_a_track_skips_hidden_tracks_when_selecting_a_replacement() {
    let mut app = first_song();
    app.change_visibility(vec![1]);
    app.handle_actions(vec![UiAction::DeleteTrack(2)]);
    app.sync_track_selection();
    assert_eq!(app.selected_track_id, 3);
    app.handle_actions(vec![UiAction::DeleteTrack(3)]);
    app.sync_track_selection();
    assert_eq!(app.selected_track_id, 0);
}

#[test]
fn undoing_a_track_skips_hidden_tracks_when_selecting_a_replacement() {
    let mut app = first_song();
    app.change_visibility(vec![1]);
    app.handle_actions(vec![UiAction::AddTrack(TrackKind::Audio)]);
    app.sync_track_selection();
    app.undo();
    app.sync_track_selection();
    assert_eq!(app.selected_track_id, 2);
}

fn step_song() -> LightningDawApp {
    let mut app = first_song();
    app.handle_actions(vec![UiAction::OpenClipEditor(1)]);
    app.editor.step = Some(crate::model::step_input::StepInput::new(1.0));
    app.editor.pen.length = 0.5;
    app
}

fn down(note: u8) -> MidiEvent {
    MidiEvent::NoteOn { channel: 0, note, velocity: 0.8 }
}

fn up(note: u8) -> MidiEvent {
    MidiEvent::NoteOff { channel: 0, note, velocity: 0.0 }
}

fn editor_frame(app: &mut LightningDawApp) -> Vec<(u8, f64)> {
    let _ = egui::Context::default().run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| app.draw_editor_view(ui, 0.0, &mut Vec::new()));
    });
    let notes = crate::model::track_notes::gather(&app.session.tracks[0].clips).notes;
    notes.iter().map(|n| (n.pitch, n.start)).collect()
}

#[test]
fn opening_song_clears_pending_step_input_and_mode() {
    let mut app = step_song();
    app.send_midi(vec![down(60), up(60)]);
    app.toggle_view(LowerView::Editor); // Hide before the next editor frame.
    open_next_song(&mut app, "step", &[]);
    app.handle_actions(vec![UiAction::OpenClipEditor(1)]);
    assert!(editor_frame(&mut app).is_empty());
    assert!(app.editor.step.is_none());
}

#[test]
fn step_input_pauses_for_f2_and_console() {
    for view in [LowerView::Editor, LowerView::Console] {
        let mut app = step_song();
        assert!(app.editor.step_key(0x27)); // Rest before hiding the roll.
        assert!(editor_frame(&mut app).is_empty());
        app.toggle_view(view);
        assert!(!app.editor_shown());
        let sent = app.engine.midi_tx.len();
        app.send_midi(vec![down(60), up(60)]);
        assert_eq!(app.engine.midi_tx.len(), sent + 2); // Live playing is unaffected.
        app.toggle_view(LowerView::Editor);
        assert!(editor_frame(&mut app).is_empty());
        assert_eq!(app.editor.step.as_ref().unwrap().at, 1.5);
        app.send_midi(vec![down(64), up(64)]);
        assert_eq!(editor_frame(&mut app), [(64, 1.5)]);
        assert_eq!(app.editor.step.as_ref().unwrap().at, 2.0);
    }
}

#[test]
fn step_input_finishes_only_the_chord_already_entered() {
    let mut app = step_song();
    app.send_midi(vec![down(60), down(64)]);
    assert!(app.editor.step_key(0x27)); // Tie the chord one step longer.
    assert_eq!(editor_frame(&mut app), [(60, 1.0), (64, 1.0)]);
    app.send_midi(vec![down(67)]); // Still waiting for the next frame.
    app.toggle_view(LowerView::Editor);
    app.route_step_input(&[]); // One hidden frame, no key releases yet.
    assert_eq!(app.editor.step.as_ref().unwrap().at, 2.0);
    app.send_midi(vec![up(60), up(64), up(67)]);
    app.toggle_view(LowerView::Editor);
    app.send_midi(vec![down(72), up(72)]);
    assert_eq!(editor_frame(&mut app), [(60, 1.0), (64, 1.0), (72, 2.0)]);
    assert_eq!(app.editor.step.as_ref().unwrap().at, 2.5);
}

#[test]
fn step_input_pauses_in_hidden_detached_window() {
    let mut app = step_song();
    app.toggle_detached(LowerView::Editor);
    app.send_midi(vec![down(60), up(60)]); // F12 before these reach the roll.
    app.toggle_floating();
    assert!(!app.editor_shown());
    assert!(editor_frame(&mut app).is_empty()); // Hidden windows still draw.
    app.send_midi(vec![down(64), up(64)]);
    assert!(editor_frame(&mut app).is_empty());
    app.toggle_floating();
    app.send_midi(vec![down(67), up(67)]);
    assert_eq!(editor_frame(&mut app), [(67, 1.0)]);
}

#[test]
fn step_input_pauses_while_editing_a_pattern() {
    let mut app = step_song();
    app.create_pattern(1, 4.0);
    assert!(app.editor_shown());
    assert!(!app.step_input_active()); // Left/right must not queue step commands.
    app.send_midi(vec![down(60), up(60)]);
    app.handle_actions(vec![UiAction::OpenClipEditor(1)]);
    assert!(editor_frame(&mut app).is_empty());
    assert_eq!(app.editor.step.as_ref().unwrap().at, 1.0);
}

#[test]
fn quit_confirmation_cannot_skip_a_take_and_returns_after_commit() {
    let root = std::env::temp_dir().join(format!("ldaw_stop_quit_{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _temp = Temp(root.clone());
    let mut app = recording();
    let path = root.join("Song.ldaw");
    app.session.file_path = Some(path.clone());
    // A confirmation window left open when recording began.
    app.song_window = Some(SongWindow::Close(Leave::Quit));
    let save = |app: &mut LightningDawApp| {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = egui::Context::default().run(input, |ctx| app.draw_song_windows(ctx));
    };
    save(&mut app);
    assert!(!app.quit_requested && !path.exists());
    app.toggle_record();
    app.poll_recording();
    app.leave_song(Leave::Quit);
    assert!(matches!(app.song_window, Some(SongWindow::Close(Leave::Quit))));
    save(&mut app);
    assert!(app.quit_requested && app.quit_confirmed);
    let saved = Session::load_from_file(path).unwrap();
    assert!(saved.pool()[0].0.is_file());
}

#[test]
fn first_save_preserves_recording_undo_and_redo() {
    let root = std::env::temp_dir().join(format!("ldaw_undo_save_{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _temp = Temp(root.clone());
    let unsaved = root.join("Unsaved");
    let path = root.join("Song/Song.ldaw");
    let take = unsaved.join("Recordings/Vocal.wav");
    crate::audio::media::write_wav_f32(&take, 48000, &[0.1; 512], &[0.1; 512]).unwrap();
    let mut app = armed_song();
    let mut clip = Clip::new(0, "Vocal", ClipContent::Audio { path: take, offset_sec: 0.0 });
    clip.length = 1.0;
    let track = app.session.tracks[0].id;
    app.session.add_takes(track, vec![clip], true);
    app.commit_history();
    app.session.tracks[0].clips[0].start = 4.0;
    app.undo();
    app.capture_all_plugin_states(); // Before the save dialog.
    // A directory cannot be overwritten as a song. Keep the original media links on failure.
    let bad = root.join("Failed/Song.ldaw");
    std::fs::create_dir_all(&bad).unwrap();
    assert!(!app.save_as_path(bad, &unsaved));
    assert_eq!(app.session.pool()[0].0, unsaved.join("Recordings/Vocal.wav"));
    assert!(app.session.file_path.is_none());
    assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (1, 1));
    assert_eq!(app.redo_stack[0].pool()[0].0, app.session.pool()[0].0);
    assert!(app.save_as_path(path.clone(), &unsaved));
    assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (1, 1));
    let copy = root.join("Song/Recordings/Vocal.wav");
    assert!(copy.is_file());
    app.redo();
    assert_eq!(app.session.tracks[0].clips[0].start, 4.0);
    assert_eq!(app.session.pool()[0].0, copy);
    app.undo();
    assert_eq!(app.session.tracks[0].clips[0].start, 0.0);
    assert!(app.save_current());
    assert_eq!(Session::load_from_file(path).unwrap().pool()[0].0, copy);
}

#[test]
fn update_requires_a_clean_exit_and_never_replaces_a_normal_quit() {
    let mut app = armed_song();
    let (send, receive) = bounded(1);
    app.send_update = send;
    app.updates = crate::ui::updates::Updates::example(true);
    app.session.name = "Edited".into();
    app.leave_song(Leave::Update);
    assert!(matches!(app.song_window, Some(SongWindow::Close(Leave::Update))));
    assert!(!app.quit_requested && receive.is_empty());
    app.song_window = None; // Cancel. A subsequent normal exit must not apply the download.
    app.mark_saved();
    app.leave_song(Leave::Quit);
    assert!(app.quit_confirmed && receive.is_empty());

    let mut app = recording();
    let songs = tempfile::tempdir().unwrap();
    app.session.file_path = Some(songs.path().join("Song.ldaw"));
    app.updates = crate::ui::updates::Updates::example(true);
    let (send, receive) = bounded(1);
    app.send_update = send;
    app.leave_song(Leave::Update);
    assert!(!app.quit_requested && receive.is_empty());
    app.engine.end_recording();
    app.poll_recording();
    app.mark_saved();
    app.leave_song(Leave::Update);
    assert!(app.quit_confirmed && app.quit_requested);
    let staged = receive.try_recv().unwrap();
    assert_eq!(std::fs::read(staged.path()).unwrap(), crate::update::tests::SAMPLE);
}
