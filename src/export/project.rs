//! DAWproject 1.0: editable clips, mixer and automation, not a flattened mix.
//! https://github.com/bitwig/dawproject/blob/main/Project.xsd
use super::CheckedWriter;
use crate::audio::media::{decode_audio_file, write_pcm_wav, AudioData, AudioPool, WavFormat};
use crate::model::automation::{fader_norm_to_db, AutoMode, ParamTarget};
use crate::model::controls::Lane;
use crate::model::session::{
    db_to_linear, Clip, ClipContent, Session, Track, TrackKind, TrackOutputRoute,
};
use std::collections::HashMap;
use std::io::{self, Seek, Write};
use std::path::PathBuf;
use std::sync::{atomic::AtomicBool, Arc};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

struct Source {
    index: usize,
    data: Option<Arc<AudioData>>,
}

/// A cheap snapshot of the playback buffers, including any time-stretched audio.
pub struct Sources(HashMap<PathBuf, Source>);

impl Sources {
    pub fn collect(song: &Session, pool: &AudioPool) -> Self {
        let mut files = HashMap::new();
        for c in song.tracks.iter().flat_map(|t| &t.clips) {
            if let ClipContent::Audio { path, .. } = &c.content {
                let index = files.len() + 1;
                files.entry(path.clone()).or_insert_with(|| Source { index, data: pool.get(path) });
            }
        }
        Self(files)
    }
}

fn xml(s: &str) -> String {
    let text: String = s
        .chars()
        .filter(|&c| {
            matches!(c, '\n' | '\t' | '\r') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
        })
        .collect();
    quick_xml::escape::escape(text).into_owned()
}

fn channel(out: &mut impl Write, song: &Session, t: &Track) -> io::Result<()> {
    let id = t.id;
    let [r, g, b] = t.color;
    let (content, role) = match t.kind {
        TrackKind::Audio => ("audio", "regular"),
        TrackKind::Instrument => ("notes", "regular"),
        TrackKind::FxBus => ("audio", "effect"),
        TrackKind::Master => ("audio notes", "master"),
    };
    write!(
        out,
        r##"<Track id="t{id}" name="{}" color="#{r:02x}{g:02x}{b:02x}" contentType="{content}" loaded="true">"##,
        xml(&t.name)
    )?;
    write!(out, r#"<Channel id="ch{id}" audioChannels="2" role="{role}" solo="{}""#, t.solo)?;
    let dest = match t.output {
        TrackOutputRoute::Master => Some(song.master.id),
        TrackOutputRoute::Bus(bus) => song.find_track(bus).map(|t| t.id),
        TrackOutputRoute::None => None,
    };
    if let Some(dst) = dest {
        write!(out, r#" destination="ch{dst}""#)?;
    }
    write!(
        out,
        r#"><Mute value="{}"/><Pan id="pan{id}" min="0" max="1" unit="normalized" value="{}"/>"#,
        t.mute,
        (t.pan + 1.) * 0.5
    )?;
    if !t.sends.is_empty() {
        write!(out, "<Sends>")?;
        for send in &t.sends {
            if song.find_track(send.target_bus_id).is_none() {
                continue;
            }
            let kind = if send.pre_fader { "pre" } else { "post" };
            write!(
                out,
                r#"<Send destination="ch{}" type="{kind}"><Enable value="{}"/><Volume unit="linear" value="{}"/></Send>"#,
                send.target_bus_id,
                send.enabled,
                db_to_linear(send.level_db)
            )?;
        }
        write!(out, "</Sends>")?;
    }
    writeln!(
        out,
        r#"<Volume id="vol{id}" min="0" max="4" unit="linear" value="{}"/></Channel></Track>"#,
        db_to_linear(t.volume_db)
    )
}

fn notes(out: &mut impl Write, c: &Clip, channel: u8) -> io::Result<()> {
    let mut lanes: Vec<(Lane, Vec<_>)> = Vec::new();
    for ctrl in c.played_controls() {
        match lanes.iter_mut().find(|(lane, _)| *lane == ctrl.lane) {
            Some((_, points)) => points.push(ctrl),
            None => lanes.push((ctrl.lane, vec![ctrl])),
        }
    }
    let controls = !lanes.is_empty();
    if controls {
        write!(out, "<Lanes>")?;
    }
    write!(out, "<Notes>")?;
    for n in c.played_notes().iter().filter(|n| n.length > 0.) {
        write!(
            out,
            r#"<Note time="{}" duration="{}" channel="{channel}" key="{}" vel="{}"/>"#,
            n.start,
            n.length,
            n.pitch,
            n.velocity as f32 / 127.
        )?;
    }
    write!(out, "</Notes>")?;
    for (lane, points) in lanes {
        write!(out, r#"<Points unit="normalized"><Target channel="{channel}" "#)?;
        match lane {
            Lane::Bend => write!(out, r#"expression="pitchBend"/>"#)?,
            Lane::Cc(n) => write!(out, r#"expression="channelController" controller="{n}"/>"#)?,
        }
        for p in points {
            write!(
                out,
                r#"<RealPoint time="{}" value="{}" interpolation="hold"/>"#,
                p.beat,
                lane.normalized(p.value)
            )?;
        }
        write!(out, "</Points>")?;
    }
    if controls {
        write!(out, "</Lanes>")?;
    }
    Ok(())
}

fn timeline(out: &mut impl Write, t: &Track, sources: &Sources) -> io::Result<()> {
    write!(out, r#"<Lanes track="t{}">"#, t.id)?;
    if t.has_timeline() {
        write!(out, "<Clips>")?;
        let mut clips: Vec<_> = t.clips.iter().filter(|c| c.length > 0.).collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        for c in clips {
            write!(
                out,
                r#"<Clip name="{}" time="{}" duration="{}" enable="{}""#,
                xml(&c.name),
                c.start,
                c.length,
                !c.muted
            )?;
            match &c.content {
                ClipContent::Midi { .. } => {
                    write!(out, r#" playStart="0">"#)?;
                    notes(out, c, t.midi_channel.unwrap_or(0).min(15))?;
                }
                ClipContent::Audio { path, offset_sec } => {
                    let file = &sources.0[path];
                    let data = file.data.as_ref().expect("embedded audio");
                    write!(
                        out,
                        r#" contentTimeUnit="seconds" playStart="{offset_sec}" fadeTimeUnit="beats" fadeInTime="{}" fadeOutTime="{}">"#,
                        c.fade_in, c.fade_out
                    )?;
                    if c.gain_db != 0. {
                        write!(out, "<Lanes>")?;
                    }
                    write!(
                        out,
                        r#"<Audio channels="2" duration="{}" sampleRate="{}"><File path="audio/{}.wav"/></Audio>"#,
                        data.duration_sec(),
                        data.sample_rate,
                        file.index
                    )?;
                    if c.gain_db != 0. {
                        write!(
                            out,
                            r#"<Points unit="linear"><Target expression="gain"/><RealPoint time="0" value="{}"/></Points></Lanes>"#,
                            db_to_linear(c.gain_db)
                        )?;
                    }
                }
            }
            writeln!(out, "</Clip>")?;
        }
        write!(out, "</Clips>")?;
    }
    if t.auto_mode != AutoMode::Off {
        for env in &t.automation {
            let (target, unit) = match env.target {
                ParamTarget::Volume => ("vol", "linear"),
                ParamTarget::Pan => ("pan", "normalized"),
                ParamTarget::Plugin { .. } => continue,
            };
            write!(out, r#"<Points unit="{unit}"><Target parameter="{target}{}"/>"#, t.id)?;
            for p in &env.points {
                let value = if env.target == ParamTarget::Volume {
                    db_to_linear(fader_norm_to_db(p.value))
                } else {
                    p.value
                };
                write!(
                    out,
                    r#"<RealPoint time="{}" value="{value}" interpolation="linear"/>"#,
                    p.beat
                )?;
            }
            write!(out, "</Points>")?;
        }
    }
    writeln!(out, "</Lanes>")
}

const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;

fn project_xml(out: &mut impl Write, song: &Session, sources: &Sources) -> io::Result<()> {
    writeln!(
        out,
        r#"{HEADER}<Project version="1.0"><Application name="Lightning DAW" version="{}"/>"#,
        crate::update::CURRENT
    )?;
    writeln!(
        out,
        r#"<Transport><Tempo unit="bpm" value="{}"/><TimeSignature numerator="4" denominator="4"/></Transport><Structure>"#,
        song.bpm
    )?;
    let tracks = song.tracks.iter().chain([&song.master]);
    for t in tracks.clone() {
        channel(out, song, t)?;
    }
    writeln!(out, r#"</Structure><Arrangement><Lanes timeUnit="beats">"#)?;
    for t in tracks {
        timeline(out, t, sources)?;
    }
    write!(out, r#"</Lanes><Markers timeUnit="beats">"#)?;
    for (i, m) in song.markers.iter().enumerate() {
        write!(out, r#"<Marker time="{}" name="{}"/>"#, m.beat, xml(&song.marker_label(i)))?;
    }
    write!(out, "</Markers></Arrangement></Project>")
}

pub fn write(
    out: impl Write + Seek,
    song: &Session,
    mut sources: Sources,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut zip = ZipWriter::new(out);
    let run = || -> zip::result::ZipResult<()> {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (path, src) in &mut sources.0 {
            if src.data.is_none() {
                // Muted events may never have been loaded by the engine.
                src.data = Some(Arc::new(
                    decode_audio_file(path)
                        .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?,
                ));
            }
            let data = src.data.as_ref().unwrap();
            zip.start_file(
                format!("audio/{}.wav", src.index),
                options.large_file(data.frames() > 500_000_000),
            )?;
            write_pcm_wav(
                CheckedWriter(&mut zip, cancel),
                data.sample_rate,
                &data.left,
                Some(&data.right),
                WavFormat::Float32,
            )?;
        }
        zip.start_file("metadata.xml", options)?;
        write!(zip, "{HEADER}<MetaData><Title>{}</Title></MetaData>", xml(&song.display_name()))?;
        zip.start_file("project.xml", options.compression_method(CompressionMethod::Deflated))?;
        let mut xml = io::BufWriter::new(CheckedWriter(&mut zip, cancel));
        project_xml(&mut xml, song, &sources)?;
        xml.flush()?;
        drop(xml);
        zip.finish()?;
        Ok(())
    };
    run().map_err(|e| e.to_string())
}
