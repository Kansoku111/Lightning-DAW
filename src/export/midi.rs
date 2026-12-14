//! Standard MIDI File export. Absolute positions are rounded once, before
//! sorting; accumulating rounded durations would drift over a long song.
use super::CheckedWriter;
use crate::model::controls::Lane;
use crate::model::session::{Session, Track};
use midly::{
    Format, Header, MetaMessage, MidiMessage, PitchBend, Smf, Timing, TrackEvent, TrackEventKind,
};
use std::io::Write;
use std::sync::atomic::AtomicBool;

const PPQ: u16 = 960;
const MAX_DELTA: u32 = 0x0fff_ffff;

type Event<'a> = (u32, TrackEventKind<'a>);

fn tick(beat: f64) -> u32 {
    (beat * f64::from(PPQ)).round() as u32
}

fn track(mut events: Vec<Event<'_>>, end: u32) -> Vec<TrackEvent<'_>> {
    // When two notes touch, release the old key before striking it again.
    events.sort_by_key(|(time, event)| {
        (
            *time,
            match event {
                TrackEventKind::Meta(_) => 0,
                TrackEventKind::Midi { message: MidiMessage::NoteOff { .. }, .. } => 1,
                TrackEventKind::Midi { message: MidiMessage::NoteOn { .. }, .. } => 3,
                _ => 2,
            },
        )
    });
    events.push((end, TrackEventKind::Meta(MetaMessage::EndOfTrack)));
    let mut prev = 0;
    events
        .into_iter()
        .map(|(time, kind)| {
            let delta = (time - prev).into();
            prev = time;
            TrackEvent { delta, kind }
        })
        .collect()
}

fn control(lane: Lane, value: i32) -> MidiMessage {
    match lane {
        Lane::Cc(cc) => MidiMessage::Controller {
            controller: cc.min(127).into(),
            value: (value.clamp(0, 127) as u8).into(),
        },
        Lane::Bend => {
            MidiMessage::PitchBend { bend: PitchBend::from_int(value.clamp(-8192, 8191) as i16) }
        }
    }
}

fn parts(t: &Track, channel: u8, start: f64, end: f64, last: u32) -> Vec<Event<'static>> {
    let midi = |message| TrackEventKind::Midi { channel: channel.into(), message };
    let mut events = Vec::new();
    let mut chase: Vec<(Lane, f64, i32)> = Vec::new();
    for c in t.clips.iter().filter(|c| c.is_midi() && !c.muted && c.start < end) {
        for ctrl in c.played_controls() {
            let beat = c.start + ctrl.beat;
            if beat <= start {
                // Carry the last value into an excerpt, even if clips are not in time order.
                match chase.iter_mut().find(|p| p.0 == ctrl.lane) {
                    Some(p) if p.1 <= beat => *p = (ctrl.lane, beat, ctrl.value),
                    None => chase.push((ctrl.lane, beat, ctrl.value)),
                    _ => (),
                }
            } else if beat < end {
                events.push((tick(beat - start), midi(control(ctrl.lane, ctrl.value))));
            }
        }
        if c.end() <= start {
            continue;
        }
        for n in c.played_notes().iter() {
            let from = c.start + n.start;
            let to = (from + n.length).min(end);
            if to <= from.max(start) {
                continue;
            }
            let on = tick(from - start).min(last - 1);
            let off = tick(to - start).max(on + 1).min(last);
            let key = n.pitch.min(127).into();
            events.push((
                on,
                midi(MidiMessage::NoteOn { key, vel: n.velocity.clamp(1, 127).into() }),
            ));
            events.push((off, midi(MidiMessage::NoteOff { key, vel: 0.into() })));
        }
    }
    // A control exactly at the left boundary overrides any earlier value.
    // Values from before the excerpt alone must not produce an empty track.
    if !events.is_empty() || chase.iter().any(|(_, beat, _)| *beat == start) {
        for (lane, _, value) in chase {
            events.push((0, midi(control(lane, value))));
        }
    }
    events
}

/// The caller filters tracks and events before handing the snapshot to the writer.
pub fn write(
    out: impl Write,
    song: &Session,
    (start, end): (f64, f64),
    single: bool,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let last = tick(end - start).max(1);
    if last > MAX_DELTA || song.tracks.len() >= u16::MAX as usize {
        return Err("MIDI の範囲またはトラック数が上限を超えています".into());
    }
    let format = if single { Format::SingleTrack } else { Format::Parallel };
    let mut smf = Smf::new(Header::new(format, Timing::Metrical(PPQ.into())));
    let tempo = (60_000_000.0 / song.bpm).round().clamp(1., 16_777_215.) as u32;
    let title = song.display_name();
    let meta = TrackEventKind::Meta;
    let mut global = vec![
        (0, meta(MetaMessage::TrackName(title.as_bytes()))),
        (0, meta(MetaMessage::Tempo(tempo.into()))),
        (0, meta(MetaMessage::TimeSignature(4, 2, 24, 8))),
    ];
    let labels: Vec<_> = (0..song.markers.len()).map(|i| song.marker_label(i)).collect();
    for (m, text) in song.markers.iter().zip(&labels) {
        if (start..=end).contains(&m.beat) {
            global.push((tick(m.beat - start), meta(MetaMessage::Marker(text.as_bytes()))));
        }
    }
    for l in &song.lyrics {
        if (start..end).contains(&l.beat) {
            global.push((tick(l.beat - start), meta(MetaMessage::Lyric(l.text.as_bytes()))));
        }
    }
    let mut count = 0;
    for t in &song.tracks {
        let channel = t.midi_channel.unwrap_or((count % 16) as u8).min(15);
        let mut events = parts(t, channel, start, end, last);
        if events.is_empty() {
            continue;
        }
        count += 1;
        if single {
            global.extend(events);
        } else {
            events.push((0, meta(MetaMessage::TrackName(t.name.as_bytes()))));
            smf.tracks.push(track(events, last));
        }
    }
    if count == 0 {
        return Err("この範囲に MIDI データがありません".into());
    }
    smf.tracks.insert(0, track(global, last));
    smf.write_std(CheckedWriter(out, cancel)).map_err(|e| e.to_string())
}
