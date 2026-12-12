//! The song as a whole: tracks added in numbers, song setup, closing, versions
//! and bringing tracks in from another song.

use super::LightningDawApp;
use crate::model::markers::parse_position;
use crate::model::session::{AudioConfig, InsertId, Session, TrackId, TrackKind};
use crate::model::song::{next_version, version_path, NewTracks};
use crate::model::studio_one;
use crate::ui::format_bbt;
use crate::ui::prompt::{Prompt, PromptKind};
use crate::ui::song_windows::{
    draw_song_window, new_tracks_defaults, Leave, SongImport, SongRequest, SongSetup, SongWindow,
};
use std::collections::HashSet;
use std::path::PathBuf;

/// What of a song counts as a change: not the audio device, and not which
/// instrument is listening to the keyboard.
fn fingerprint(session: &Session) -> String {
    let mut s = session.clone();
    s.audio_config = AudioConfig::default();
    // These counters only move forward, even when an insertion is undone.
    s.next_track_id = 0;
    s.next_insert_id = 0;
    // Compared on its own (`melodyne_unsaved`)
    s.melodyne_data = None;
    for t in &mut s.tracks {
        if t.kind == TrackKind::Instrument {
            t.arm = false;
            t.monitor = false;
        }
    }
    serde_json::to_string(&s).unwrap_or_default()
}

/// The file kinds Open and Import Song Data take.
pub(super) const SONG_FILES: [&str; 2] = ["ldaw", "song"];

impl LightningDawApp {
    /// A Lightning song, or a Studio One song turned into one. For the latter
    /// also what did not come along (it has no file of its own yet).
    pub(super) fn read_song_file(&self, path: PathBuf) -> Result<(Session, Option<String>), String> {
        if !studio_one::is_studio_one_song(&path) {
            return Session::load_from_file(path).map(|s| (s, None));
        }
        let imported = studio_one::read_song(&path, &self.plugin_cache.plugins)?;
        let note = imported.shortfall();
        Ok((imported.session, Some(note)))
    }

    /// The song now counts as unchanged.
    pub(super) fn mark_saved(&mut self) {
        self.capture_all_plugin_states();
        self.saved = fingerprint(&self.session);
        self.melodyne.saved = self.session.melodyne_data.clone();
    }

    /// Closing, a new song, opening another or quitting: asks about unsaved
    /// changes first.
    pub(super) fn leave_song(&mut self, next: Leave) {
        if self.song_switch_blocked() {
            return;
        }
        if self.song_changed() {
            self.song_window = Some(SongWindow::Close(next));
        } else {
            self.finish_leave(next);
        }
    }

    pub(super) fn song_changed(&mut self) -> bool {
        self.capture_all_plugin_states();
        fingerprint(&self.session) != self.saved || self.melodyne_unsaved()
    }

    fn finish_leave(&mut self, next: Leave) {
        match next {
            Leave::Close => {
                if self.new_song() {
                    self.status_message = "ソングを閉じました".to_string();
                }
            }
            Leave::New => {
                self.new_song();
            }
            Leave::Open(path) => self.load_session(path, true),
            Leave::Quit | Leave::Update => {
                if matches!(next, Leave::Update) {
                    if self.render_job.is_some() {
                        self.status_message = "書き出し中は更新できません".into();
                        return;
                    }
                    let Some(file) = self.updates.stage() else { return };
                    if self.send_update.try_send(file).is_err() {
                        return;
                    }
                    // Remember the local song library before changing builds.
                    if !self.ui_only {
                        self.prefs.save();
                    }
                }
                self.quit_confirmed = true;
                self.quit_requested = true;
            }
        }
    }

    /// Ctrl+Shift+Alt+S: a copy of the song as it is now, kept beside it. The
    /// open song stays the one being worked on.
    pub(super) fn ask_new_version(&mut self) {
        if self.session.file_path.is_none() && !self.save_current() {
            return;
        }
        if let Some(song) = &self.session.file_path {
            self.prompt = Some(Prompt::new(PromptKind::NewVersion, next_version(song)));
        }
    }

    pub(super) fn save_version(&mut self, version: &str) {
        let Some(song) = self.session.file_path.clone() else {
            return;
        };
        if version.trim().is_empty() {
            return;
        }
        self.capture_all_plugin_states();
        let path = version_path(&song, version);
        let mut copy = self.session.clone();
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| copy.save_to_file(path.clone()));
        self.status_message = match saved {
            Ok(()) => format!("バージョンを保存しました: {}", path.display()),
            Err(e) => format!("保存エラー: {}", e),
        };
    }

    /// Ctrl+Shift+I: picks a song; the window then asks what to bring in.
    pub(super) fn pick_song_to_import(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter("Song", &SONG_FILES)
            .set_directory(self.prefs.songs_folder())
            .pick_file();
        if let Some(path) = picked {
            self.open_import(path);
        }
    }

    fn open_import(&mut self, path: PathBuf) {
        match self.read_song_file(path) {
            Ok((mut song, _)) => {
                // Tracks come with the events of the song, not of a pad left open
                song.show_pad(None);
                self.song_window = Some(SongWindow::Import(Box::new(SongImport::new(song))));
            }
            Err(e) => self.status_message = format!("読込エラー: {}", e),
        }
    }

    fn import_from_song(&mut self, import: SongImport) {
        let picked: Vec<TrackId> = import
            .tracks
            .iter()
            .filter(|(_, on)| *on)
            .map(|(id, _)| *id)
            .collect();
        let before: HashSet<InsertId> = self.session.all_slots().map(|s| s.id).collect();
        let syncroom_running = self
            .session
            .all_slots()
            .any(|s| !s.deactivated && s.plugin.is_syncroom());
        let after = self.selected_for_insert();
        let made = self
            .session
            .import_tracks(&import.song, &picked, &import.options, after);
        if syncroom_running {
            // It runs once per process: a second one comes in switched off
            self.session
                .all_slots_mut()
                .filter(|s| !before.contains(&s.id) && s.plugin.is_syncroom())
                .for_each(|s| s.deactivated = true);
        }
        self.show_new_tracks(&made);
        self.instantiate_all_session_plugins();
        self.status_message = format!(
            "{} から {} トラックを読み込みました",
            import.song.display_name(),
            made.len()
        );
    }

    /// Puts a scratch pad, or the song, on the timeline. Looking elsewhere is not
    /// an edit: every undo step looks there too.
    pub(super) fn show_pad(&mut self, pad: Option<u32>) {
        if pad == self.session.shown_pad {
            return;
        }
        if self.recorder.is_some() {
            self.status_message = "録音中は切り替えられません".to_string();
            return;
        }
        self.capture_all_plugin_states();
        self.session.show_pad(pad);
        for step in self.undo_stack.iter_mut().chain(self.redo_stack.iter_mut()) {
            step.show_pad(pad);
        }
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
        if pad.is_some() {
            self.last_pad = pad;
        }
        self.arrange.events.clear();
        self.arrange.ranges.clear();
        self.editor.close();
        self.event_fx = None;
        self.match_plugins_to_song();
    }

    pub(super) fn delete_pad(&mut self, id: u32) {
        if self.session.shown_pad == Some(id) {
            self.show_pad(None);
        }
        if self.session.shown_pad != Some(id) {
            self.session.delete_pad(id);
        }
    }

    /// V: the loop range of every track goes to the end of a scratch pad.
    pub(super) fn copy_loop_to_pad(&mut self) {
        if self.session.shown_pad.is_some() {
            self.status_message = "ソングを表示してから使います".to_string();
            return;
        }
        // Event effects are copied with what they are set to now
        self.capture_all_plugin_states();
        let (start, end) = (self.session.loop_start, self.session.loop_end);
        let Some((id, count)) = self.session.copy_to_pad(start, end, self.last_pad) else {
            self.status_message = "ループ範囲にイベントがありません".to_string();
            return;
        };
        self.last_pad = Some(id);
        let name = self
            .session
            .scratch_pads
            .iter()
            .find(|p| p.id == id)
            .map_or("", |p| p.name.as_str());
        self.status_message = format!("{name} に {count} イベントをコピーしました");
        self.history_dirty = true;
    }

    /// Alt+Return: the selected lyric moves to the cursor and the next one is
    /// selected, so a whole text can be put in place while the song plays.
    pub(super) fn align_lyric(&mut self) {
        let at = self.engine.transport_position();
        let selected = self
            .arrange
            .selected_lyric
            .filter(|id| self.session.lyrics.iter().any(|l| l.id == *id));
        let Some(id) = selected else {
            // Nothing picked: start with the lyric at the cursor
            self.arrange.selected_lyric = self
                .session
                .lyric_at(at)
                .or_else(|| self.session.lyrics.first().map(|l| l.id));
            if self.arrange.selected_lyric.is_none() {
                self.status_message = "歌詞がありません".to_string();
            }
            self.session.show_lyrics = true;
            return;
        };
        self.arrange.selected_lyric = self.session.align_lyric(id, at);
        self.session.show_lyrics = true;
        self.history_dirty = true;
    }

    pub(super) fn paste_lyrics(&mut self, beat: f64) {
        self.song_window = Some(SongWindow::Lyrics {
            text: String::new(),
            beat,
            fresh: true,
        });
    }

    pub(super) fn open_add_tracks(&mut self) {
        self.song_window = Some(SongWindow::AddTracks {
            new: new_tracks_defaults(),
            fresh: true,
        });
    }

    /// New tracks go below the selected one (at the end when Main is selected).
    fn selected_for_insert(&self) -> Option<TrackId> {
        Some(self.selected_track_id).filter(|id| *id != self.session.master.id)
    }

    fn add_new_tracks(&mut self, new: NewTracks) {
        let after = self.selected_for_insert();
        let made = self.session.add_tracks(&new, after);
        self.show_new_tracks(&made);
        self.status_message = format!("{} トラックを追加しました", made.len());
    }

    /// New tracks become the selection and scroll into view.
    fn show_new_tracks(&mut self, made: &[TrackId]) {
        if let Some(&first) = made.first() {
            self.select_track(first);
            self.track_sel.add_all(made.iter().copied());
            self.arrange.reveal_track = Some(first);
        }
        self.engine.sync_session(&self.session);
    }

    pub(super) fn open_song_setup(&mut self) {
        let position = |beat: Option<f64>| beat.map(format_bbt).unwrap_or_default();
        self.song_window = Some(SongWindow::Setup(SongSetup {
            title: self.session.name.clone(),
            bpm: self.session.bpm,
            start: position(self.session.song_start),
            end: position(self.session.song_end),
        }));
    }

    fn apply_song_setup(&mut self, setup: SongSetup) {
        let title = setup.title.trim();
        if !title.is_empty() {
            self.session.name = title.to_string();
        }
        self.session.bpm = setup.bpm;
        let start = typed_marker(&setup.start, self.session.song_start, setup.bpm);
        let end = typed_marker(&setup.end, self.session.song_end, setup.bpm);
        match (start, end) {
            (Ok(start), Ok(end)) if !matches!((start, end), (Some(a), Some(b)) if b <= a) => {
                self.session.song_start = start;
                self.session.song_end = end;
            }
            (Ok(_), Ok(_)) => self.status_message = "終了は開始より後にしてください".to_string(),
            _ => self.status_message = "位置が読めません".to_string(),
        }
        self.engine.sync_session(&self.session);
    }

    pub(super) fn draw_song_windows(&mut self, ctx: &egui::Context) {
        if self.song_window.is_none() {
            return;
        }
        let buses: Vec<(TrackId, String)> = self
            .session
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::FxBus)
            .map(|t| (t.id, t.name.clone()))
            .collect();
        let name = self.session.display_name();
        let Some(request) = draw_song_window(ctx, &mut self.song_window, &name, &buses) else {
            return;
        };
        match request {
            SongRequest::AddTracks(new) => self.add_new_tracks(new),
            SongRequest::Setup(setup) => self.apply_song_setup(setup),
            SongRequest::Import(import) => self.import_from_song(*import),
            SongRequest::Lyrics { text, beat } => {
                let made = self.session.add_lines(beat, &text);
                self.arrange.selected_lyric = made.first().copied();
                self.session.show_lyrics = true;
            }
            SongRequest::Close { save, next } => {
                // Recording can start while the confirmation window is open.
                if !self.song_switch_blocked() && (!save || self.save_current()) {
                    self.finish_leave(next);
                }
                return;
            }
        }
        self.history_dirty = true;
    }
}

/// A start or end marker as typed: empty removes it, an unchanged text keeps the
/// exact position (the text only shows sixteenths).
fn typed_marker(text: &str, old: Option<f64>, bpm: f32) -> Result<Option<f64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if old.is_some_and(|beat| format_bbt(beat) == text) {
        return Ok(old);
    }
    parse_position(text, bpm).map(Some).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_markers() {
        // Off the grid: shown as 2.1.1, and left alone when not retyped
        assert_eq!(typed_marker("2.1.1", Some(4.1), 120.0), Ok(Some(4.1)));
        assert_eq!(typed_marker("3", Some(4.1), 120.0), Ok(Some(8.0)));
        assert_eq!(typed_marker("  ", Some(4.0), 120.0), Ok(None));
        assert_eq!(typed_marker("0", None, 120.0), Err(()));
    }

    #[test]
    fn listening_instrument_is_not_a_change() {
        let mut s = Session::new_song();
        let t = s.create_track("Inst", TrackKind::Instrument);
        let id = t.id;
        s.tracks.push(t);
        let saved = fingerprint(&s);
        s.find_track_mut(id).unwrap().arm = true;
        s.audio_config.buffer_size += 1;
        s.next_track_id += 1;
        s.next_insert_id += 1;
        assert_eq!(fingerprint(&s), saved);
        s.bpm += 1.0;
        assert_ne!(fingerprint(&s), saved);
    }
}
