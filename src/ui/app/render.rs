//! Exporting and bouncing: renders that run a slice per frame, with the audio
//! device stopped until they are through.

use super::LightningDawApp;
use crate::audio::bounce::save_new_audio;
use crate::audio::engine::OfflineRender;
use crate::audio::media::AudioData;
use crate::export::{audio, midi, output, project};
use crate::model::automation::ParamTarget;
use crate::model::session::{Clip, ClipContent, ClipId, Session, TrackId, TrackKind};
use crate::ui::export::{
    draw_export, draw_progress, ExportDialog, ExportKind, ExportSettings, TrackChoice,
};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long instruments and effects may ring on after a bounced part
const TAIL_SEC: f64 = 3.0;
/// Below this a tail counts as silent (-80 dB)
const SILENCE: f32 = 1e-4;

/// Where the rendered audio goes.
enum Then {
    File(PathBuf, audio::Options),
    /// One new event takes the place of these
    Replace { track: TrackId, ids: Vec<ClipId> },
    /// A new audio track below `source`, and the events it came from are muted.
    /// `copy_mix`: it takes over fader, pan, sends and output.
    NewTrack {
        source: TrackId,
        ids: Vec<ClipId>,
        copy_mix: bool,
    },
}

struct Item {
    song: Session,
    start: f64,
    end: f64,
    tail: f64,
    name: String,
    then: Then,
}

/// Encoding and archiving can take several seconds. Keep at most one rendered
/// stem in the writer and wait for it before rendering the next one.
struct Writer {
    name: String,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<bool, String>>>,
}

impl Writer {
    fn start(
        name: String,
        work: impl FnOnce(&AtomicBool) -> Result<bool, String> + Send + 'static,
    ) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let handle = std::thread::spawn(move || work(&flag));
        Self { name, cancel, handle: Some(handle) }
    }

    fn poll(&mut self) -> Option<Result<bool, String>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        Some(self.handle.take()?.join().unwrap_or_else(|_| Err("保存処理が停止しました".into())))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.cancel.store(true, Ordering::Relaxed);
            let _ = handle.join();
        }
    }
}

#[derive(Default)]
pub(super) struct RenderJob {
    writer: Option<Writer>,
    queue: VecDeque<Item>,
    current: Option<(Item, OfflineRender)>,
    total: usize,
    /// The audio device was running and comes back afterwards
    restart: bool,
    made: Vec<ClipId>,
    errors: Vec<String>,
    clipped: bool,
}

impl LightningDawApp {
    /// Folder for new audio: next to the song file, or under Documents while the
    /// song is unsaved.
    pub(super) fn song_folder(&self, name: &str) -> PathBuf {
        if let Some(dir) = self.session.file_path.as_ref().and_then(|p| p.parent()) {
            return dir.join(name);
        }
        crate::model::songs_folder::unsaved_folder().join(name)
    }

    pub(super) fn open_export(&mut self, kind: ExportKind) {
        use ExportKind::*;
        let settings =
            self.export_memory[kind as usize].clone().unwrap_or_else(|| ExportSettings {
                folder: self.song_folder(match kind {
                    Mix => "Mixdown",
                    Stems => "Stems",
                    Midi | Project => "Exports",
                }),
                name: if kind == Mix { "Mixdown".into() } else { self.session.display_name() },
                ..Default::default()
            });
        let tracks = self
            .session
            .tracks
            .iter()
            .filter(|t| match kind {
                Stems => t.has_timeline(),
                Midi => t.clips.iter().any(Clip::is_midi),
                _ => false,
            })
            .map(|t| TrackChoice { track: t.id, name: t.name.clone(), on: !t.mute })
            .collect();
        let mut selected = HashSet::new();
        if kind == Midi && !self.arrange.events.is_empty() {
            let ids: HashSet<_> = self.arrange.events.iter().copied().collect();
            for c in self.session.tracks.iter().flat_map(|t| &t.clips) {
                if c.is_midi() && !c.muted && ids.contains(&c.id) {
                    selected.insert(c.id);
                }
            }
        }
        self.export = Some(ExportDialog {
            kind,
            settings,
            tracks,
            selected,
            selection_only: false,
            source_rate: self.engine.actual_sample_rate,
            encoder: matches!(kind, Mix | Stems) && audio::ffmpeg().is_some(),
            automatic_end: self.session.song_end.is_none(),
        });
    }

    fn export(&mut self, dialog: ExportDialog) {
        if self.recorder.is_some() || self.render_job.is_some() {
            self.status_message = "録音・書き出し中は開始できません".into();
            return;
        }
        let s = &dialog.settings;
        self.export_memory[dialog.kind as usize] = Some(s.clone());
        let name = s.name.trim().to_owned();
        let folder = s.folder.clone();
        if dialog.kind == ExportKind::Project {
            let song = self.session.clone();
            let sources = project::Sources::collect(&song, &self.engine.audio_pool);
            self.render_job = Some(RenderJob {
                writer: Some(Writer::start(name.clone(), move |cancel| {
                    output(&folder, &name, "dawproject", cancel, |out| {
                        project::write(out, &song, sources, cancel)
                    })?;
                    Ok(false)
                })),
                ..Default::default()
            });
            return;
        }
        let Some((start, end)) = self.session.export_range(s.loop_range) else {
            return;
        };
        if dialog.kind == ExportKind::Midi {
            let single = s.single_track;
            let mut song = self.session.clone();
            if dialog.selection_only {
                for t in &mut song.tracks {
                    t.clips.retain(|c| dialog.selected.contains(&c.id));
                }
            } else {
                song.tracks.retain(|t| {
                    dialog.tracks.iter().any(|choice| choice.on && choice.track == t.id)
                });
            }
            self.render_job = Some(RenderJob {
                writer: Some(Writer::start(name.clone(), move |cancel| {
                    output(&folder, &name, "mid", cancel, |out| {
                        midi::write(out, &song, (start, end), single, cancel)
                    })?;
                    Ok(false)
                })),
                ..Default::default()
            });
            return;
        }
        let tail = if dialog.tail() { TAIL_SEC } else { 0.0 };
        let item = |song, name| Item {
            song,
            start,
            end,
            tail,
            name,
            then: Then::File(folder.clone(), s.audio.clone()),
        };
        let items = if dialog.kind == ExportKind::Mix {
            vec![item(self.session.clone(), name)]
        } else {
            dialog
                .tracks
                .iter()
                .filter(|t| t.on)
                .map(|t| item(self.session.stem(t.track), format!("{} {}", name, t.name)))
                .collect()
        };
        self.start_render(items);
    }

    /// The selected events by track, in track order, with the range they cover.
    fn selected_by_track(&self, ids: &[ClipId]) -> Vec<(TrackId, Vec<ClipId>, f64, f64)> {
        self.session
            .tracks
            .iter()
            .filter_map(|t| {
                let on: Vec<&Clip> = t.clips.iter().filter(|c| ids.contains(&c.id)).collect();
                let start = on.iter().map(|c| c.start).reduce(f64::min)?;
                let end = on.iter().map(|c| c.end()).fold(start, f64::max);
                Some((t.id, on.iter().map(|c| c.id).collect(), start, end))
            })
            .collect()
    }

    /// Bounce Selection: audio events become one new event on their track (the
    /// track's fader and inserts stay out of it); instrument parts become audio on
    /// a new track, with them.
    pub(super) fn bounce_selection(&mut self) {
        self.cut_out_ranges();
        let ids = self.arrange.events.items().to_vec();
        let items: Vec<Item> = self
            .selected_by_track(&ids)
            .into_iter()
            .filter_map(|(track, ids, start, end)| {
                let t = self.session.find_track(track)?;
                let instrument = t.kind == TrackKind::Instrument;
                let first = t.clips.iter().find(|c| ids.contains(&c.id))?;
                Some(Item {
                    song: self.session.isolated(track, &ids, instrument, instrument),
                    start,
                    end,
                    tail: if instrument { TAIL_SEC } else { 0.0 },
                    name: format!("{} bounce", if instrument { &t.name } else { &first.name }),
                    then: if instrument {
                        Then::NewTrack {
                            source: track,
                            ids,
                            copy_mix: false,
                        }
                    } else {
                        Then::Replace { track, ids }
                    },
                })
            })
            .collect();
        if items.is_empty() {
            self.status_message = "バウンスするイベントを選んでください".to_string();
        }
        self.start_render(items);
    }

    /// Bounce to New Track: the selected events (or everything on the selected
    /// tracks) with the inserts, on a new audio track.
    pub(super) fn bounce_to_new_track(&mut self) {
        self.cut_out_ranges();
        let mut ids = self.arrange.events.items().to_vec();
        if ids.is_empty() {
            let tracks = self.track_sel.items().to_vec();
            ids = self.all_events(|t, _| tracks.contains(&t));
        }
        let items: Vec<Item> = self
            .selected_by_track(&ids)
            .into_iter()
            .filter_map(|(track, ids, start, end)| {
                let name = format!("{} bounce", self.session.find_track(track)?.name);
                Some(Item {
                    song: self.session.isolated(track, &ids, false, true),
                    start,
                    end,
                    tail: TAIL_SEC,
                    name,
                    then: Then::NewTrack {
                        source: track,
                        ids,
                        copy_mix: true,
                    },
                })
            })
            .collect();
        if items.is_empty() {
            self.status_message = "バウンスするイベントがありません".to_string();
        }
        self.start_render(items);
    }

    fn start_render(&mut self, items: Vec<Item>) {
        if items.is_empty() {
            return;
        }
        if self.recorder.is_some() || self.render_job.is_some() {
            self.status_message = "録音・書き出し中は開始できません".to_string();
            return;
        }
        let restart = self.engine.is_running();
        self.stop_listening();
        self.engine.transport_stop();
        self.engine.stop();
        self.render_job = Some(RenderJob {
            total: items.len(),
            queue: items.into(),
            restart,
            ..Default::default()
        });
    }

    /// The export window and the progress of a render.
    pub(super) fn draw_render_windows(&mut self, ctx: &egui::Context) {
        if self.export.is_some() {
            let ready = [false, true].map(|l| self.session.export_range(l).is_some());
            if draw_export(ctx, &mut self.export, ready) {
                if let Some(dialog) = self.export.take() {
                    self.export(dialog);
                }
            }
        }
        let Some(job) = &mut self.render_job else {
            return;
        };
        if let Some(writer) = &mut job.writer {
            if let Some(result) = writer.poll() {
                match result {
                    Ok(clipped) => job.clipped |= clipped,
                    Err(e) => job.errors.push(format!("{}: {e}", writer.name)),
                }
                job.writer = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
                if draw_progress(ctx, &writer.name, None) {
                    self.end_render(true);
                }
                return;
            }
        }
        ctx.request_repaint();
        if job.current.is_none() {
            let Some(item) = job.queue.pop_front() else {
                self.end_render(false);
                return;
            };
            let render = self.engine.offline_render(&item.song, item.start, item.end, item.tail);
            job.current = Some((item, render));
        }
        let Some((item, render)) = &mut job.current else {
            return;
        };
        let number = job.total - job.queue.len();
        let done = (number as f32 - 1.0 + render.progress()) / job.total as f32;
        if draw_progress(ctx, &item.name, Some(done)) {
            self.end_render(true);
            return;
        }
        if render.step(Duration::from_millis(30)) {
            if let Some((item, render)) = job.current.take() {
                self.place_render(item, render.finish());
            }
        }
    }

    fn place_render(&mut self, item: Item, mut data: AudioData) {
        let bpm = self.session.bpm.max(1.0) as f64;
        if item.tail > 0.0 {
            let range = ((item.end - item.start) * 60.0 / bpm * data.sample_rate as f64).round();
            data = trim_tail(data, range as usize);
        }
        if let Then::File(folder, options) = item.then {
            let Some(job) = &mut self.render_job else {
                return;
            };
            job.writer = Some(Writer::start(item.name.clone(), move |cancel| {
                audio::save(&folder, &item.name, data, &options, cancel)
            }));
            return;
        }
        let length = data.duration_sec() * bpm / 60.0;
        let dir = self.song_folder("Bounces");
        let path = match save_new_audio(data, &dir, &item.name, &mut self.engine.audio_pool) {
            Ok(path) => path,
            Err(e) => {
                if let Some(job) = &mut self.render_job {
                    job.errors.push(format!("{}: {}", item.name, e));
                }
                return;
            }
        };
        let content = ClipContent::Audio {
            path,
            offset_sec: 0.0,
        };
        let id = self.session.alloc_clip_id();
        let mut clip = Clip::new(id, item.name.clone(), content);
        (clip.start, clip.length) = (item.start, length);
        match item.then {
            Then::Replace { track, ids } => {
                for &old in &ids {
                    self.session.take_clip(old);
                    if self.editor.clip == Some(old) {
                        self.editor.clip = None;
                    }
                }
                if let Some(t) = self.session.find_track_mut(track) {
                    t.clips.push(clip);
                }
            }
            Then::NewTrack {
                source,
                ids,
                copy_mix,
            } => {
                for &old in &ids {
                    if let Some(c) = self.session.find_clip_mut(old) {
                        c.muted = true;
                    }
                }
                let mut track = self.session.create_track(item.name, TrackKind::Audio);
                let below = self.session.tracks.iter().position(|t| t.id == source);
                if let Some(from) = below.map(|i| &self.session.tracks[i]) {
                    track.color = from.color;
                    if copy_mix {
                        track.volume_db = from.volume_db;
                        track.pan = from.pan;
                        // The new track has no plugins to automate
                        track.auto_mode = from.auto_mode;
                        track.automation = from
                            .automation
                            .iter()
                            .filter(|e| !matches!(e.target, ParamTarget::Plugin { .. }))
                            .cloned()
                            .collect();
                        track.sends = from.sends.clone();
                        track.output = from.output.clone();
                    }
                }
                track.clips.push(clip);
                let at = below.map_or(self.session.tracks.len(), |i| i + 1);
                self.session.tracks.insert(at, track);
            }
            Then::File(..) => {}
        }
        if let Some(job) = &mut self.render_job {
            job.made.push(id);
        }
    }

    /// Closes the job (what was already made stays) and starts the device again.
    pub(super) fn end_render(&mut self, cancelled: bool) {
        let Some(job) = self.render_job.take() else {
            return;
        };
        drop(job.writer);
        drop(job.current);
        if !job.made.is_empty() {
            self.arrange.events.set_all(job.made);
            self.history_dirty = true;
        }
        if job.total > 0 {
            self.engine.sync_session(&self.session);
        }
        self.status_message = if !job.errors.is_empty() {
            format!("書き出せませんでした: {}", job.errors.join(", "))
        } else if cancelled {
            "中止しました".to_string()
        } else if job.clipped {
            "書き出しました（0 dB を超えた所は割れています）".to_string()
        } else {
            "書き出しました".to_string()
        };
        if job.restart {
            if let Err(e) = self.engine.start(&self.session.audio_config) {
                self.status_message = format!("Audio 再起動エラー: {}", e);
            }
        }
    }
}

/// Cuts the silence after `keep` frames.
fn trim_tail(data: AudioData, keep: usize) -> AudioData {
    let last = data
        .left
        .iter()
        .zip(&data.right)
        .rposition(|(l, r)| l.abs() > SILENCE || r.abs() > SILENCE)
        .map_or(0, |i| i + 1);
    let end = last.max(keep).min(data.frames());
    let (mut left, mut right) = (data.left, data.right);
    left.truncate(end);
    right.truncate(end);
    AudioData::from_channels(data.sample_rate, left, right)
}

#[cfg(test)]
mod export_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tails_end_where_they_go_silent() {
        let data = || AudioData::from_channels(100, vec![1.0, 0.0, 0.5, 0.0, 0.0], vec![0.0; 5]);
        assert_eq!(trim_tail(data(), 1).frames(), 3);
        // Never shorter than what was asked for, nor longer than there is
        assert_eq!(trim_tail(data(), 4).frames(), 4);
        assert_eq!(trim_tail(data(), 9).frames(), 5);
    }
}
