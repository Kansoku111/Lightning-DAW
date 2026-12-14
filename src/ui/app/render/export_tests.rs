//! Drive the actual export queue without devices, file pickers or plug-ins.
use super::*;
use crate::export::audio::Format;
use crate::model::controls::{Control, Lane};
use crate::model::session::{MidiNote, SendSlot};
use crate::ui::app::song_tests::empty_app;
use std::path::Path;

fn sample() -> LightningDawApp {
    let mut app = empty_app();
    let s = &mut app.session;
    s.name = "風 & <空>".into();
    s.bpm = 120.;
    s.loop_start = 1.;
    s.loop_end = 3.;
    s.add_marker(1.5, "A & B");
    s.lyrics.push(crate::model::lyrics::Lyric { id: 1, beat: 2., text: "歌".into() });
    for i in 0..2 {
        let mut t = s.create_track(format!("鍵盤 {i}"), TrackKind::Instrument);
        let mut c = Clip::new(
            s.alloc_clip_id(),
            "part",
            ClipContent::Midi {
                notes: vec![MidiNote::new(60 + i, 0., 2., 100), MidiNote::new(60 + i, 2., 2., 120)],
            },
        );
        c.length = 4.;
        c.controls = vec![
            Control { beat: 0., lane: Lane::Cc(11), value: 63 },
            Control { beat: 1.5, lane: Lane::Bend, value: -1024 },
        ];
        t.clips.push(c);
        s.tracks.push(t);
    }
    let bus = s.create_track("FX", TrackKind::FxBus);
    let path = PathBuf::from("voice.wav");
    let samples: Vec<_> = (0..96000).map(|n| (n as f32 * 0.06).sin() * 0.5).collect();
    app.engine
        .audio_pool
        .insert(path.clone(), AudioData::from_channels(48000, samples.clone(), samples));
    for _ in 0..2 {
        let mut t = s.create_track("歌声", TrackKind::Audio);
        let mut c = Clip::new(
            s.alloc_clip_id(),
            "\"Vo\"",
            ClipContent::Audio { path: path.clone(), offset_sec: 0.125 },
        );
        c.length = 3.5;
        c.gain_db = -3.;
        c.fade_in = 0.125;
        t.clips.push(c);
        t.sends.push(SendSlot {
            target_bus_id: bus.id,
            level_db: -24.,
            enabled: true,
            pre_fader: false,
        });
        s.tracks.push(t);
    }
    s.tracks.push(bus);
    app
}

fn run(
    app: &mut LightningDawApp,
    dir: &Path,
    kind: ExportKind,
    configure: impl FnOnce(&mut ExportDialog),
) {
    app.open_export(kind);
    let mut d = app.export.take().unwrap();
    d.settings.folder = dir.to_path_buf();
    d.settings.name = "試験".into();
    d.settings.loop_range = true;
    configure(&mut d);
    app.export(d);
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    while app.render_job.is_some() {
        let _ = ctx.run(Default::default(), |ctx| app.draw_render_windows(ctx));
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(app.status_message, "書き出しました");
}

#[test]
fn export_dialog_selects_formats_and_range_in_one_click() {
    use egui_kittest::{kittest::Queryable, Harness};
    let mut app = sample();
    app.open_export(ExportKind::Mix);
    let mut d = app.export.take().unwrap();
    d.encoder = true;
    let mut h = Harness::builder().build_state(
        |ctx, state: &mut (Option<ExportDialog>, bool)| {
            state.1 |= draw_export(ctx, &mut state.0, [true, true]);
        },
        (Some(d), false),
    );
    h.run_steps(5);
    for label in ["MP3", "WAV", "ループ範囲", "書き出し"] {
        h.get_by_label(label).click();
        h.run_steps(4);
    }
    let (dialog, go) = h.state();
    let d = dialog.as_ref().unwrap();
    assert!(*go && d.settings.loop_range && !d.tail());
    assert_eq!(d.settings.audio.formats, [Format::Mp3(320)]);
}

#[test]
fn export_does_not_publish_failed_or_cancelled_files() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let stopped = output(tmp.path(), "partial", "mid", &cancel, |file| {
        file.write_all(b"MThd").unwrap();
        cancel.store(true, Ordering::Relaxed);
        Ok(())
    });
    assert!(stopped.is_ok());
    cancel.store(false, Ordering::Relaxed);
    let song = sample().session;
    let sources = project::Sources::collect(&song, &Default::default());
    let error = output(tmp.path(), "missing", "dawproject", &cancel, |file| {
        project::write(file, &song, sources, &cancel)
    })
    .unwrap_err();
    assert!(error.contains("voice.wav"));
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
}

#[test]
fn export_midi_excerpt_and_selection() {
    use midly::{MetaMessage, MidiMessage, Smf, TrackEventKind::*};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = sample();
    run(&mut app, tmp.path(), ExportKind::Midi, |_| {});
    let bytes = std::fs::read(tmp.path().join("試験.mid")).unwrap();
    let smf = Smf::parse(&bytes).unwrap();
    assert_eq!(smf.header.format, midly::Format::Parallel);
    assert_eq!(smf.tracks.len(), 3);
    assert!(smf.tracks[0]
        .iter()
        .any(|e| matches!(e.kind, Meta(MetaMessage::Lyric(b)) if b == "歌".as_bytes())));
    for tr in &smf.tracks {
        assert_eq!(tr.iter().map(|e| e.delta.as_int()).sum::<u32>(), 1920);
    }
    let events: Vec<_> = smf.tracks[1]
        .iter()
        .filter_map(|e| if let Midi { message, .. } = e.kind { Some(message) } else { None })
        .collect();
    assert!(matches!(events[0], MidiMessage::Controller { value, .. } if value.as_int() == 63));
    assert!(matches!(events[2], MidiMessage::PitchBend { bend } if bend.as_int() == -1024));
    assert!(matches!(events[3], MidiMessage::NoteOff { .. }));
    assert!(matches!(events[4], MidiMessage::NoteOn { .. }));
    app.arrange.events.set_all(vec![app.session.tracks[1].clips[0].id]);
    run(&mut app, tmp.path(), ExportKind::Midi, |d| {
        d.settings.single_track = true;
        d.selection_only = true;
    });
    let bytes = std::fs::read(tmp.path().join("試験 (2).mid")).unwrap();
    let smf = Smf::parse(&bytes).unwrap();
    assert_eq!(smf.header.format, midly::Format::SingleTrack);
    assert_eq!(smf.tracks.len(), 1);
    let keys: Vec<_> = smf.tracks[0]
        .iter()
        .filter_map(|e| match e.kind {
            Midi { message: MidiMessage::NoteOn { key, .. }, .. } => Some(key.as_int()),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [61, 61]);
}

#[test]
fn export_project_embeds_shared_media_once() {
    use std::io::Read;
    let tmp = tempfile::tempdir().unwrap();
    run(&mut sample(), tmp.path(), ExportKind::Project, |_| {});
    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(tmp.path().join("試験.dawproject")).unwrap())
            .unwrap();
    assert_eq!(zip.len(), 3);
    let mut xml = String::new();
    zip.by_name("project.xml").unwrap().read_to_string(&mut xml).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(doc.descendants().filter(|n| n.has_tag_name("Note")).count(), 4);
    assert_eq!(doc.descendants().filter(|n| n.attribute("playStart") == Some("0.125")).count(), 2);
    assert_eq!(doc.descendants().filter(|n| n.attribute("path") == Some("audio/1.wav")).count(), 2);
    let mut head = [0; 4];
    zip.by_name("audio/1.wav").unwrap().read_exact(&mut head).unwrap();
    assert_eq!(&head, b"RIFF");
    xml.clear();
    zip.by_name("metadata.xml").unwrap().read_to_string(&mut xml).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(
        doc.descendants().find(|n| n.has_tag_name("Title")).unwrap().text(),
        Some("風 & <空>")
    );
}

#[test]
fn export_stems_same_name_mono_and_normalized() {
    let tmp = tempfile::tempdir().unwrap();
    run(&mut sample(), tmp.path(), ExportKind::Stems, |d| {
        for t in &mut d.tracks {
            t.on = t.name == "歌声";
        }
        d.settings.audio.mono = true;
        d.settings.audio.normalize = true;
    });
    for name in ["試験 歌声.wav", "試験 歌声 (2).wav"] {
        let file = tmp.path().join(name);
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 48000 * 3 + 44);
        let data = crate::audio::media::decode_audio_file(&file).unwrap();
        let peak = data.left.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.89125).abs() < 0.0001, "peak {peak}");
    }
}

#[test]
#[ignore = "requires FFmpeg with libmp3lame, libvorbis, libopus and AAC"]
fn export_all_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::env::var_os("LIGHTNING_DAW_EXPORT_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_path_buf());
    let mut app = sample();
    run(&mut app, &dir, ExportKind::Mix, |d| {
        d.settings.audio.formats.extend([
            Format::Mp3(320),
            Format::Flac24,
            Format::Aac(256),
            Format::Vorbis(6),
            Format::Opus(160),
        ]);
    });
    run(&mut app, &dir, ExportKind::Midi, |_| {});
    run(&mut app, &dir, ExportKind::Project, |_| {});
    for ext in ["wav", "mp3", "flac", "m4a", "ogg", "opus", "mid", "dawproject"] {
        assert!(dir.join(format!("試験.{ext}")).metadata().unwrap().len() > 100);
    }
}
