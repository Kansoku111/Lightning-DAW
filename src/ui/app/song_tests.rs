//! Song lifecycle without user preferences, hardware, plugins or a file picker.
use super::*;

fn armed_song() -> LightningDawApp {
    let mut app = LightningDawApp::initial_state(
        Prefs::default(),
        PluginCache::default(),
        PluginDefaults::new(None),
        true,
    );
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
