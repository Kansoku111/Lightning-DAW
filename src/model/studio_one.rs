//! Opening a Studio One song (`.song`): its tracks, parts and audio events, the
//! console (volume, pan, mute, inserts, sends, buses and FX channels) and the
//! plugins with the settings they had there.
//!
//! A `.song` is a zip: `Song/song.xml` has the tracks and events, `Devices/*.xml`
//! the console and the instrument rack, `Presets/` each plugin's settings and
//! `Performances/*.musicx` (binary JSON, UBJSON) the notes of the parts.

use crate::model::plugin::{PluginDescriptor, PluginFormat};
use crate::model::session::{
    Clip, ClipContent, InsertSlot, MidiNote, SendSlot, Session, Track, TrackId, TrackKind,
    TrackOutputRoute,
};
use crate::vst3_host::{instance::pack_state, presets, vst2};
use roxmltree::{Document, Node};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

/// A song read from Studio One, and what could not come with it.
pub struct Imported {
    pub session: Session,
    /// Plugins this computer does not have (Studio One's own ones among them)
    pub missing: Vec<String>,
    /// Plugins that came without their settings
    pub without_settings: Vec<String>,
}

impl Imported {
    /// What did not come along, for the status line ("" when everything did).
    pub fn shortfall(&self) -> String {
        let mut parts = Vec::new();
        if !self.missing.is_empty() {
            parts.push(format!("ないプラグイン: {}", self.missing.join(", ")));
        }
        if !self.without_settings.is_empty() {
            parts.push(format!("設定なし: {}", self.without_settings.join(", ")));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("（{}）", parts.join(" / "))
        }
    }
}

/// The songs Studio One opened last (its own "recent files"), newest first;
/// only those still there.
pub fn recent_songs() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(PathBuf::from(appdata).join("PreSonus")) else {
        return Vec::new();
    };
    let mut versions: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("Studio One"))
        })
        .collect();
    versions.sort();
    versions
        .iter()
        .rev()
        .find_map(|v| std::fs::read_to_string(v.join("RecentDocuments.settings")).ok())
        .map(|text| parse_recent(&text))
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.is_file())
        .collect()
}

fn parse_recent(settings: &str) -> Vec<PathBuf> {
    settings
        .split("url=\"file:///")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(|url| PathBuf::from(percent_decode(url).replace('/', "\\")))
        .filter(|p| is_studio_one_song(p))
        .collect()
}

pub fn is_studio_one_song(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("song"))
}

pub fn read_song(path: &Path, plugins: &[PluginDescriptor]) -> Result<Imported, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = Package::open(file)?;
    let song = zip.xml("Song/song.xml")?;
    let pool = zip.xml("Song/mediapool.xml").unwrap_or_default();
    let mixer = zip.xml("Devices/audiomixer.xml")?;
    let rack = zip.xml("Devices/audiosynthfolder.xml").unwrap_or_default();
    let music = zip.xml("Devices/musictrackdevice.xml").unwrap_or_default();
    let song = Document::parse(&song).map_err(|e| e.to_string())?;
    let mixer = Document::parse(&mixer).map_err(|e| e.to_string())?;
    let pool = parse_or_empty(&pool);
    let (rack, music) = (parse_or_empty(&rack), parse_or_empty(&music));

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Studio One".to_string());
    let mut b = Builder {
        session: Session::new_song(),
        zip,
        plugins,
        song_dir: path.parent().map(Path::to_path_buf).unwrap_or_default(),
        missing: Vec::new(),
        without_settings: Vec::new(),
    };
    b.session.name = stem;

    let tempo = TempoMap::read(song.root());
    b.session.bpm = (60.0 / tempo.first_sec_per_beat()) as f32;
    // Scratch pads sit far after the song on the same timeline
    let song_end = tempo.song_limit(song.root());

    let channels = Channel::read_all(mixer.root());
    let synths = Synth::read_all(rack.root_element());
    let feeds = MusicFeed::read_all(music.root());
    let clips = Pool::read(pool.root());

    // Buses and FX channels first, so that routes can name them
    let mut buses: HashMap<String, TrackId> = HashMap::new();
    let mut bus_tracks = Vec::new();
    for ch in channels.iter().filter(|c| c.is_bus()) {
        let mut track = b.session.create_track(ch.label.clone(), TrackKind::FxBus);
        buses.insert(ch.uid.clone(), track.id);
        track.color = ch.color.unwrap_or(track.color);
        bus_tracks.push((track, ch));
    }
    let main_uid = channels
        .iter()
        .find(|c| c.tag == "AudioOutputChannel")
        .map(|c| c.uid.clone());
    let route = |dest: &Option<String>| match dest.as_ref().and_then(|d| buses.get(d)) {
        Some(id) => TrackOutputRoute::Bus(*id),
        None => TrackOutputRoute::Master,
    };
    let sends_of = |ch: &Channel| -> Vec<SendSlot> {
        ch.sends
            .iter()
            .filter_map(|s| {
                Some(SendSlot {
                    target_bus_id: *buses.get(&s.dest)?,
                    level_db: to_db(s.level),
                    enabled: !s.bypass,
                    pre_fader: s.pre_fader,
                })
            })
            .collect()
    };

    let channel = |uid: &Option<String>| uid.as_ref().and_then(|u| channels.iter().find(|c| c.uid == *u));
    // A Studio One instrument can be played by more than one track; each track
    // here has an instrument of its own, so the later ones get copies.
    let mut tracks: Vec<Track> = Vec::new();
    let mut played: Vec<&str> = Vec::new();
    for node in song
        .root()
        .descendants()
        .filter(|n| n.has_tag_name("MediaTrack"))
    {
        let name = node.attribute("name").unwrap_or("Track").to_string();
        let color = node.attribute("color").and_then(argb);
        let channel_id = uid_of(node, "channelID");
        let mut track = match node.attribute("mediaType") {
            Some("Audio") => {
                let mut t = b.session.create_track(name, TrackKind::Audio);
                if let Some(ch) = channel(&channel_id) {
                    b.apply_channel(&mut t, ch);
                    t.output = route(&ch.dest);
                    t.sends = sends_of(ch);
                }
                for ev in events(node, "AudioEvent") {
                    if let Some(clip) = b.audio_event(ev, &clips, &tempo, song_end) {
                        t.clips.push(clip);
                    }
                }
                t
            }
            Some("Music") => {
                let mut t = b.session.create_track(name, TrackKind::Instrument);
                let feed = channel_id.as_ref().and_then(|u| feeds.get(u));
                let synth = feed
                    .and_then(|f| f.synth.as_ref())
                    .and_then(|u| synths.iter().find(|s| s.uid == *u));
                if let Some(synth) = synth {
                    t.instrument = b.slot(&synth.plugin);
                    played.push(&synth.uid);
                }
                let out = feed
                    .and_then(|f| channel(&f.output))
                    .or_else(|| channel(&synth?.outputs.first().cloned()));
                if let Some(ch) = out {
                    b.apply_channel(&mut t, ch);
                    t.output = route(&ch.dest);
                    t.sends = sends_of(ch);
                }
                if feed.is_some_and(|f| f.mute) {
                    t.mute = true;
                }
                let transpose = feed.map_or(0, |f| f.transpose);
                for ev in events(node, "MusicPart") {
                    if let Some(clip) = b.music_part(ev, &clips, transpose, song_end) {
                        t.clips.push(clip);
                    }
                }
                t
            }
            _ => continue,
        };
        if let Some(color) = color {
            track.color = color;
        }
        if node.attribute("mute") == Some("1") {
            track.mute = true;
        }
        tracks.push(track);
    }
    // Instruments in the rack that no track plays (one that makes sound on its
    // own, say): onto the empty track of the same name, else a track of their own
    for synth in synths.iter().filter(|s| !played.contains(&s.uid.as_str())) {
        let out = channel(&synth.outputs.first().cloned());
        let label = out.map_or(synth.plugin.name.as_str(), |c| c.label.as_str());
        let empty = tracks.iter().position(|t| {
            t.kind == TrackKind::Instrument
                && t.instrument.is_none()
                && (t.name == label || t.name == synth.plugin.name)
        });
        let at = match empty {
            Some(at) => at,
            None => {
                let mut t = b.session.create_track(label, TrackKind::Instrument);
                if let Some(color) = out.and_then(|c| c.color) {
                    t.color = color;
                }
                tracks.push(t);
                tracks.len() - 1
            }
        };
        let mut t = std::mem::replace(&mut tracks[at], Track::new(0, "", TrackKind::Audio));
        t.instrument = b.slot(&synth.plugin);
        if let Some(ch) = out {
            b.apply_channel(&mut t, ch);
            t.output = route(&ch.dest);
            t.sends = sends_of(ch);
        }
        tracks[at] = t;
    }
    for (mut track, ch) in bus_tracks {
        b.apply_channel(&mut track, ch);
        track.output = match ch.dest.as_ref().and_then(|d| buses.get(d)) {
            Some(id) if *id != track.id => TrackOutputRoute::Bus(*id),
            _ => TrackOutputRoute::Master,
        };
        track.sends = sends_of(ch)
            .into_iter()
            .filter(|s| s.target_bus_id != track.id)
            .collect();
        tracks.push(track);
    }
    b.session.tracks = tracks;
    if let Some(main) = channel(&main_uid) {
        let mut master = b.session.master.clone();
        b.apply_channel(&mut master, main);
        master.output = TrackOutputRoute::None;
        b.session.master = master;
    }

    b.read_markers(song.root());
    b.session.loop_end = b.session.loop_end.max(4.0);
    b.one_syncroom();
    Ok(Imported {
        session: b.session,
        missing: b.missing,
        without_settings: b.without_settings,
    })
}

fn parse_or_empty(text: &str) -> Document<'_> {
    Document::parse(text).unwrap_or_else(|_| Document::parse("<Empty/>").unwrap())
}

/// The files of the `.song`, by the names Studio One gave them (stored as UTF-8
/// without saying so, so they are looked up by their bytes).
struct Package {
    zip: zip::ZipArchive<std::fs::File>,
    names: HashMap<String, usize>,
}

impl Package {
    fn open(file: std::fs::File) -> Result<Self, String> {
        let mut zip = zip::ZipArchive::new(file).map_err(|_| "Studio One のソングではありません".to_string())?;
        let mut names = HashMap::new();
        for i in 0..zip.len() {
            if let Ok(f) = zip.by_index_raw(i) {
                names.insert(String::from_utf8_lossy(f.name_raw()).replace('\\', "/"), i);
            }
        }
        Ok(Self { zip, names })
    }

    fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let index = *self.names.get(name.trim_start_matches('/'))?;
        let mut f = self.zip.by_index(index).ok()?;
        let mut out = Vec::new();
        f.read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// An XML file, with `x:id` (a prefix it never declares) made a plain name.
    fn xml(&mut self, name: &str) -> Result<String, String> {
        let bytes = self.bytes(name).ok_or_else(|| format!("{name} がありません"))?;
        let text = String::from_utf8_lossy(&bytes);
        Ok(text.trim_start_matches('\u{feff}').replace("x:id=", "xid="))
    }
}

struct Builder<'a> {
    session: Session,
    zip: Package,
    plugins: &'a [PluginDescriptor],
    song_dir: PathBuf,
    missing: Vec<String>,
    without_settings: Vec<String>,
}

impl Builder<'_> {
    fn apply_channel(&mut self, track: &mut Track, ch: &Channel) {
        track.volume_db = to_db(ch.gain);
        track.pan = ((ch.pan - 0.5) * 2.0).clamp(-1.0, 1.0) as f32;
        track.mute = ch.mute;
        track.solo = ch.solo;
        track.inserts = ch.inserts.iter().filter_map(|p| self.slot(p)).collect();
    }

    /// The plugin here that is the one Studio One used, with its settings.
    fn slot(&mut self, p: &S1Plugin) -> Option<InsertSlot> {
        let Some((plugin, found)) = self.find_plugin(p) else {
            note(&mut self.missing, &p.name);
            return None;
        };
        let file = p.preset_path.as_deref().and_then(|path| self.zip.bytes(path));
        let state = file.and_then(|file| match (found, p.preset_type.as_str()) {
            (Found::Same, "vstpreset") => {
                let preset = presets::parse(&file)?;
                Some(pack_state(&preset.component, preset.controller.as_deref()))
            }
            (Found::Same, "fxb" | "fxp") => vst2::state_from_fx_file(&file),
            (Found::Vst3OfVst2, _) => Some(file),
            (Found::JuceVst3, _) => vst2::fx_file_chunk(&file).map(<[u8]>::to_vec),
            _ => None,
        });
        if state.is_none() {
            note(&mut self.without_settings, &p.name);
        }
        let id = self.session.next_insert_id;
        self.session.next_insert_id += 1;
        Some(InsertSlot {
            id,
            plugin,
            enabled: !p.bypass,
            state_hex: state.map(|s| crate::vst3_host::instance::to_hex(&s)),
            deactivated: false,
        })
    }

    /// By the class id Studio One kept; failing that by name (then the settings,
    /// written for another format, cannot come along).
    fn find_plugin(&self, p: &S1Plugin) -> Option<(PluginDescriptor, Found)> {
        let guid = guid_bytes(&p.class_id)?;
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let com: Vec<u8> = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]
            .iter()
            .map(|&i| guid[i])
            .collect();
        let vst3_id = hex(&com);
        // VST2 plugins appear in Studio One as "VST" + their 4-byte id + name
        let vst2_id = (&guid[..3] == b"VST").then(|| hex(&guid[3..7]));
        let of = |format: PluginFormat, id: &str| {
            self.plugins
                .iter()
                .find(|d| d.format == format && d.cid_hex.eq_ignore_ascii_case(id))
                .cloned()
        };
        if !p.is_vst2 {
            if let Some(d) = of(PluginFormat::Vst3, &vst3_id) {
                return Some((d, Found::Same));
            }
        } else if let Some(vst2_id) = vst2_id {
            if let Some(d) = of(PluginFormat::Vst2, &vst2_id) {
                return Some((d, Found::Same));
            }
            if let Some(d) = of(PluginFormat::Vst3, &vst3_id) {
                return Some((d, Found::Vst3OfVst2));
            }
            // JUCE names a VST3 by its maker's and the plugin's codes; the
            // plugin's code is its VST2 id
            let juce = self.plugins.iter().find(|d| {
                let id = d.cid_hex.to_ascii_lowercase();
                d.format == PluginFormat::Vst3
                    && id.len() == 32
                    && id.starts_with(JUCE_VST3_PREFIX)
                    && id.ends_with(&vst2_id)
            });
            if let Some(d) = juce {
                return Some((d.clone(), Found::JuceVst3));
            }
        }
        let name = p.name.to_lowercase();
        self.plugins
            .iter()
            .find(|d| d.name.to_lowercase() == name)
            .cloned()
            .map(|d| (d, Found::ByName))
    }

    fn audio_event(
        &mut self,
        ev: Node,
        pool: &Pool,
        tempo: &TempoMap,
        song_end: f64,
    ) -> Option<Clip> {
        let file = pool.audio.get(&uid_attr(ev, "clipID")?)?;
        let path = self.audio_path(file);
        let seconds = ev.attribute("timeFormat") != Some("2");
        let at = |name: &str| num(ev, name).unwrap_or(0.0);
        let (start, end) = if seconds {
            let s = at("start");
            (tempo.beat_at(s), tempo.beat_at(s + at("length")))
        } else {
            (at("start"), at("start") + at("length"))
        };
        if start >= song_end || end <= start {
            return None;
        }
        let offset_sec = if seconds {
            at("offset")
        } else {
            at("offset") * tempo.first_sec_per_beat()
        };
        let name = ev.attribute("name").unwrap_or("Audio");
        let mut clip = Clip::new(
            self.session.alloc_clip_id(),
            name,
            ClipContent::Audio { path, offset_sec },
        );
        (clip.start, clip.length) = (start, end - start);
        clip.muted = ev.attribute("mute") == Some("1");
        if let Some(curve) = child_xid(ev, "volumeCurve") {
            if let Some(level) = num(curve, "level") {
                clip.gain_db = to_db(level);
            }
            let beats = |sec: f64| if seconds { sec / tempo.first_sec_per_beat() } else { sec };
            clip.fade_in = beats(num(curve, "fadeIn.length").unwrap_or(0.0)).min(clip.length);
            clip.fade_out = beats(num(curve, "fadeOut.length").unwrap_or(0.0)).min(clip.length);
        }
        Some(clip)
    }

    /// Audio files keep living where Studio One had them; one moved along with
    /// the song folder is looked for in its Media folder.
    fn audio_path(&self, url: &str) -> PathBuf {
        let path = match url.strip_prefix("media:///") {
            Some(rel) => self.song_dir.join(percent_decode(rel)),
            None => PathBuf::from(percent_decode(url.strip_prefix("file:///").unwrap_or(url))),
        };
        if path.exists() {
            return path;
        }
        let moved = path.file_name().map(|n| self.song_dir.join("Media").join(n));
        moved.filter(|p| p.exists()).unwrap_or(path)
    }

    fn music_part(&mut self, ev: Node, pool: &Pool, transpose: i32, song_end: f64) -> Option<Clip> {
        let file = pool.music.get(&uid_attr(ev, "clipID")?)?;
        let start = num(ev, "start").unwrap_or(0.0);
        let length = num(ev, "length").unwrap_or(0.0);
        if start >= song_end || length <= 0.0 {
            return None;
        }
        let offset = num(ev, "offset").unwrap_or(0.0);
        let transpose = transpose + num(ev, "transpose").unwrap_or(0.0) as i32;
        let data = file
            .strip_prefix("media:///")
            .and_then(|rel| self.zip.bytes(&percent_decode(rel)))
            .and_then(|b| ubjson(&b));
        let mut notes = Vec::new();
        let events = data.as_ref().and_then(|d| d.get("events")?.as_array());
        for n in events.into_iter().flatten() {
            let get = |k: &str| n.get(k).and_then(Value::as_f64);
            if get("mute").unwrap_or(0.0) != 0.0 {
                continue;
            }
            let (Some(pitch), Some(len)) = (get("pitch"), get("length")) else {
                continue;
            };
            let at = get("start").unwrap_or(0.0) - offset;
            if at < -1e-9 || at >= length {
                continue;
            }
            let pitch = (pitch as i32 + transpose).clamp(0, 127) as u8;
            let velocity = (get("velocity").unwrap_or(0.8) * 127.0).round().clamp(1.0, 127.0) as u8;
            notes.push(MidiNote::new(pitch, at.max(0.0), len.max(1e-3), velocity));
        }
        notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        let name = ev.attribute("name").unwrap_or("");
        let mut clip = Clip::new(self.session.alloc_clip_id(), name, ClipContent::Midi { notes });
        (clip.start, clip.length) = (start, length);
        clip.muted = ev.attribute("mute") == Some("1");
        Some(clip)
    }

    /// Start and end markers and the named ones (positions are in beats).
    fn read_markers(&mut self, root: Node) {
        for m in root.descendants().filter(|n| n.has_tag_name("MarkerEvent")) {
            let beat = num(m, "start").unwrap_or(0.0);
            match m.attribute("markerType") {
                Some("2") => self.session.song_start = Some(beat),
                Some("3") => self.session.song_end = Some(beat),
                _ => {
                    self.session.add_marker(beat, m.attribute("name").unwrap_or(""));
                }
            }
        }
        if let (Some(s), Some(e)) = (self.session.song_start, self.session.song_end) {
            if e <= s {
                self.session.song_end = None;
            }
        }
    }

    /// SYNCROOM runs once per process: further ones come in switched off.
    fn one_syncroom(&mut self) {
        let mut seen = false;
        for slot in self.session.all_slots_mut() {
            if slot.plugin.is_syncroom() {
                slot.deactivated = seen;
                seen = true;
            }
        }
    }
}

/// How the plugin here was found for the one Studio One used.
#[derive(Clone, Copy)]
enum Found {
    /// The same plugin, in the same format
    Same,
    /// The VST3 version of a VST2 plugin under the same id: it reads VST2 banks
    Vst3OfVst2,
    /// The VST3 version of a JUCE VST2 plugin: its state is the VST2 chunk
    JuceVst3,
    /// Only the name is the same: the settings cannot come along
    ByName,
}

/// The class id JUCE gives VST3 plugins ({ABCDEF01-9182-FAEB-…}), in the byte
/// order the plugin list keeps.
const JUCE_VST3_PREFIX: &str = "01efcdab8291ebfa";

fn note(list: &mut Vec<String>, name: &str) {
    if !list.iter().any(|n| n == name) {
        list.push(name.to_string());
    }
}

/// A fader or send level as Studio One keeps it (linear gain) in dB.
fn to_db(gain: f64) -> f32 {
    if gain <= 1e-6 {
        -144.0
    } else {
        (20.0 * gain.log10()) as f32
    }
}

fn num(n: Node, attr: &str) -> Option<f64> {
    n.attribute(attr)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn child_xid<'a, 'i>(n: Node<'a, 'i>, id: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.attribute("xid") == Some(id))
}

/// `<UID xid="…" uid="{…}"/>` under `n`.
fn uid_of(n: Node, id: &str) -> Option<String> {
    child_xid(n, id)?.attribute("uid").map(norm_uid)
}

fn uid_attr(n: Node, attr: &str) -> Option<String> {
    n.attribute(attr).map(norm_uid)
}

fn norm_uid(s: &str) -> String {
    s.trim_matches(|c| c == '{' || c == '}').to_ascii_uppercase()
}

/// The channel an `objectID` ("{uid}/Input") leads into.
fn connection_target(n: Node, id: &str) -> Option<(String, String)> {
    let object = child_xid(n, id)?.attribute("objectID")?;
    let (uid, port) = object.split_once('/').unwrap_or((object, ""));
    Some((norm_uid(uid), port.to_string()))
}

fn events<'a, 'i>(track: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    child_xid(track, "Events")
        .into_iter()
        .flat_map(|list| list.children())
        .filter(move |n| n.has_tag_name(tag))
}

/// "AARRGGBB"; a colour with no alpha is none.
fn argb(text: &str) -> Option<[u8; 3]> {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let v = u32::from_str_radix(hex.get(hex.len().checked_sub(8)?..)?, 16).ok()?;
    (v >> 24 != 0).then_some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// The 16 bytes of "{AABBCCDD-EEFF-…}" in the order they are written.
fn guid_bytes(guid: &str) -> Option<[u8; 16]> {
    let hex: String = guid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| std::str::from_utf8(bytes.get(at..at + 2)?).ok();
        match (bytes[i], hex(i + 1).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Studio One's tempo map: seconds per beat from each segment's start.
struct TempoMap {
    /// (start beat, start second, seconds per beat)
    segments: Vec<(f64, f64, f64)>,
}

impl TempoMap {
    fn read(root: Node) -> Self {
        let mut segments: Vec<(f64, f64, f64)> = Vec::new();
        for s in root.descendants().filter(|n| n.has_tag_name("TempoMapSegment")) {
            let Some(spb) = num(s, "tempo").filter(|t| *t > 0.0) else {
                continue;
            };
            let beat = num(s, "start").unwrap_or(0.0);
            let sec = num(s, "startSeconds").unwrap_or_else(|| match segments.last() {
                Some(&(b0, s0, t0)) => s0 + (beat - b0) * t0,
                None => 0.0,
            });
            segments.push((beat, sec, spb));
        }
        if segments.is_empty() {
            segments.push((0.0, 0.0, 0.5));
        }
        segments.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self { segments }
    }

    fn first_sec_per_beat(&self) -> f64 {
        self.segments[0].2
    }

    fn beat_at(&self, sec: f64) -> f64 {
        let seg = self
            .segments
            .iter()
            .rev()
            .find(|s| s.1 <= sec)
            .unwrap_or(&self.segments[0]);
        seg.0 + (sec - seg.1) / seg.2
    }

    /// Where the song stops and the scratch pads (later time zones) begin.
    fn song_limit(&self, root: Node) -> f64 {
        root.descendants()
            .filter(|n| n.has_tag_name("TimeZone"))
            .filter_map(|z| num(z, "start"))
            .filter(|s| *s > 0.0)
            .map(|s| self.beat_at(s))
            .fold(f64::INFINITY, f64::min)
    }
}

/// A plugin in a Studio One insert slot or instrument rack.
struct S1Plugin {
    name: String,
    class_id: String,
    is_vst2: bool,
    preset_type: String,
    preset_path: Option<String>,
    bypass: bool,
}

impl S1Plugin {
    fn read(n: Node) -> Option<Self> {
        let class_id = uid_of(n, "deviceClassID")?;
        let ghost = child_xid(n, "ghostData");
        let info = ghost.and_then(|g| child_xid(g, "classInfo"));
        let name = info
            .and_then(|i| i.attribute("name"))
            .or_else(|| child_xid(n, "deviceData")?.attribute("name"))
            .unwrap_or("?")
            .to_string();
        let preset_type = ghost
            .and_then(|g| g.attribute("presetType"))
            .unwrap_or("")
            .to_string();
        let sub = info.and_then(|i| i.attribute("subCategory")).unwrap_or("");
        Some(Self {
            name,
            class_id,
            is_vst2: sub.starts_with("VST2") || preset_type == "fxb" || preset_type == "fxp",
            preset_type,
            preset_path: child_xid(n, "presetPath")
                .and_then(|p| p.attribute("text"))
                .map(str::to_string),
            bypass: n.attribute("bypass") == Some("1"),
        })
    }
}

struct S1Send {
    dest: String,
    level: f64,
    bypass: bool,
    pre_fader: bool,
}

/// A console channel: track, instrument output, bus, FX channel or output.
struct Channel {
    tag: String,
    uid: String,
    label: String,
    gain: f64,
    pan: f64,
    mute: bool,
    solo: bool,
    color: Option<[u8; 3]>,
    /// The channel the output goes into
    dest: Option<String>,
    inserts: Vec<S1Plugin>,
    sends: Vec<S1Send>,
}

impl Channel {
    fn read_all(root: Node) -> Vec<Self> {
        root.descendants()
            .filter(|n| n.parent().is_some_and(|p| p.has_tag_name("ChannelGroup")))
            .filter(|n| n.tag_name().name().ends_with("Channel"))
            .filter_map(Self::read)
            .collect()
    }

    fn read(n: Node) -> Option<Self> {
        let racks = ["Inserts", "PostFaderInserts"];
        let inserts = racks
            .iter()
            .filter_map(|r| child_xid(n, r))
            .flat_map(|r| r.children().filter_map(S1Plugin::read))
            .collect();
        let sends = child_xid(n, "Sends")
            .into_iter()
            .flat_map(|s| s.children())
            .filter(|s| s.attribute("name").is_some_and(|n| n.starts_with("Send")))
            .filter_map(|s| {
                let (dest, port) = connection_target(s, "destination")?;
                (port == "Input").then(|| S1Send {
                    dest,
                    level: num(s, "level").unwrap_or(1.0),
                    bypass: s.attribute("bypass") == Some("1"),
                    pre_fader: s.attribute("prefader") == Some("1"),
                })
            })
            .collect();
        Some(Self {
            tag: n.tag_name().name().to_string(),
            uid: uid_of(n, "uniqueID")?,
            label: n
                .attribute("label")
                .or(n.attribute("name"))
                .unwrap_or("")
                .to_string(),
            gain: num(n, "gain").unwrap_or(1.0),
            pan: child_xid(n, "Panner")
                .and_then(|p| num(p, "panX1"))
                .or(num(n, "pan"))
                .unwrap_or(0.5),
            mute: n.attribute("mute") == Some("1"),
            solo: n.attribute("solo") == Some("1"),
            color: n.attribute("color").and_then(argb),
            dest: connection_target(n, "destination")
                .filter(|(_, port)| port == "Input")
                .map(|(uid, _)| uid),
            inserts,
            sends,
        })
    }

    fn is_bus(&self) -> bool {
        matches!(self.tag.as_str(), "AudioGroupChannel" | "AudioEffectChannel")
    }
}

/// An instrument in the rack, and the console channels its outputs feed.
struct Synth {
    uid: String,
    plugin: S1Plugin,
    outputs: Vec<String>,
}

impl Synth {
    fn read_all(root: Node) -> Vec<Self> {
        root.children()
            .filter(|n| n.is_element())
            .filter_map(|n| {
                Some(Self {
                    uid: uid_of(child_xid(n, "deviceData")?, "uniqueID")?,
                    plugin: S1Plugin::read(n)?,
                    outputs: child_xid(n, "synthChannels")
                        .into_iter()
                        .flat_map(|l| l.children())
                        .filter_map(|u| u.attribute("uid").map(norm_uid))
                        .collect(),
                })
            })
            .collect()
    }
}

/// What an instrument track plays (`synth`) and where it is heard (`output`).
struct MusicFeed {
    synth: Option<String>,
    output: Option<String>,
    transpose: i32,
    mute: bool,
}

impl MusicFeed {
    fn read_all(root: Node) -> HashMap<String, Self> {
        root.descendants()
            .filter(|n| n.has_tag_name("MusicTrackChannel"))
            .filter_map(|n| {
                let feed = Self {
                    synth: connection_target(n, "destination").map(|(uid, _)| uid),
                    output: connection_target(n, "instrumentOut").map(|(uid, _)| uid),
                    transpose: num(n, "transpose").unwrap_or(0.0) as i32,
                    mute: n.attribute("mute") == Some("1"),
                };
                Some((uid_of(n, "uniqueID")?, feed))
            })
            .collect()
    }
}

/// The media pool: where each clip's audio file or notes are.
#[derive(Default)]
struct Pool {
    audio: HashMap<String, String>,
    music: HashMap<String, String>,
}

impl Pool {
    fn read(root: Node) -> Self {
        let mut pool = Self::default();
        for n in root.descendants() {
            let Some(id) = uid_attr(n, "mediaID") else {
                continue;
            };
            let (list, url) = match n.tag_name().name() {
                "AudioClip" => (&mut pool.audio, child_xid(n, "path")),
                "MusicClip" => (&mut pool.music, child_xid(n, "dataPath")),
                _ => continue,
            };
            if let Some(url) = url.and_then(|u| u.attribute("url")) {
                list.insert(id, url.to_string());
            }
        }
        pool
    }
}

/// Universal Binary JSON, as Studio One writes `.musicx`.
fn ubjson(bytes: &[u8]) -> Option<Value> {
    fn value(b: &[u8], at: &mut usize, marker: u8) -> Option<Value> {
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(*at..*at + n)?;
            *at += n;
            Some(s)
        };
        Some(match marker {
            b'Z' | b'N' => Value::Null,
            b'T' => Value::Bool(true),
            b'F' => Value::Bool(false),
            b'i' => (take(1)?[0] as i8).into(),
            b'U' => take(1)?[0].into(),
            b'I' => i16::from_be_bytes(take(2)?.try_into().ok()?).into(),
            b'l' => i32::from_be_bytes(take(4)?.try_into().ok()?).into(),
            b'L' => i64::from_be_bytes(take(8)?.try_into().ok()?).into(),
            b'd' => (f32::from_be_bytes(take(4)?.try_into().ok()?) as f64).into(),
            b'D' => f64::from_be_bytes(take(8)?.try_into().ok()?).into(),
            b'C' => Value::String((take(1)?[0] as char).to_string()),
            b'S' | b'H' => {
                let n = length(b, at)?;
                let s = b.get(*at..*at + n)?;
                *at += n;
                Value::String(String::from_utf8_lossy(s).into_owned())
            }
            b'[' => {
                let mut out = Vec::new();
                loop {
                    let m = *b.get(*at)?;
                    *at += 1;
                    if m == b']' {
                        break;
                    }
                    out.push(value(b, at, m)?);
                }
                Value::Array(out)
            }
            b'{' => {
                let mut out = serde_json::Map::new();
                loop {
                    if *b.get(*at)? == b'}' {
                        *at += 1;
                        break;
                    }
                    let n = length(b, at)?;
                    let key = String::from_utf8_lossy(b.get(*at..*at + n)?).into_owned();
                    *at += n;
                    let m = *b.get(*at)?;
                    *at += 1;
                    out.insert(key, value(b, at, m)?);
                }
                Value::Object(out)
            }
            _ => return None,
        })
    }
    fn length(b: &[u8], at: &mut usize) -> Option<usize> {
        let m = *b.get(*at)?;
        *at += 1;
        value(b, at, m)?.as_u64().map(|n| n as usize)
    }
    let mut at = 1;
    value(bytes, &mut at, *bytes.first()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ubjson() {
        let mut b = b"{i\x0atimeFormatU\x02i\x06events[{i\x05pitchi\x3ci\x06lengthD".to_vec();
        b.extend(1.5f64.to_be_bytes());
        b.extend(b"}]}");
        let v = ubjson(&b).unwrap();
        assert_eq!(v["timeFormat"], 2);
        assert_eq!(v["events"][0]["pitch"], 60);
        assert_eq!(v["events"][0]["length"], 1.5);
        assert!(ubjson(&b[..b.len() - 3]).is_none());
    }

    #[test]
    fn ids_and_colours() {
        let g = guid_bytes("{ABCDEF01-9182-FAEB-786C-6E4178414432}").unwrap();
        assert_eq!(g[0], 0xAB);
        assert_eq!(g[15], 0x32);
        assert_eq!(argb("FFB2FF2A"), Some([0xB2, 0xFF, 0x2A]));
        assert_eq!(argb("\u{fff9}00000000"), None);
        assert_eq!(percent_decode("a%20b%E3%81%82"), "a bあ");
        assert!((to_db(1.0)).abs() < 1e-6);
        assert!((to_db(0.5) + 6.0206).abs() < 1e-3);
    }

    #[test]
    fn recent_songs_list() {
        let settings = r#"<Settings><Section path="RecentDocuments"><Attributes>
            <Url type="1" url="file:///C:/Songs/A%20b/A b.song"/>
            <Url type="1" url="file:///C:/Audio/take.wav"/>
            <Url type="1" url="file:///F:/x/y.SONG"/></Attributes></Section></Settings>"#;
        assert_eq!(
            parse_recent(settings),
            [PathBuf::from(r"C:\Songs\A b\A b.song"), PathBuf::from(r"F:\x\y.SONG")]
        );
    }

    /// Real-machine check: what the menu lists from Studio One.
    #[test]
    #[ignore]
    fn lists_studio_ones_recent_songs() {
        let songs = recent_songs();
        for s in &songs {
            eprintln!("{}", s.display());
        }
        assert!(!songs.is_empty());
    }

    #[test]
    fn tempo_map_turns_seconds_into_beats() {
        let xml = r#"<Song><TempoMapSegment start="0" end="8" tempo="0.5"/>
            <TempoMapSegment start="8" end="100" tempo="0.25"/>
            <TimeZone start="0"/><TimeZone start="360000"/></Song>"#;
        let doc = Document::parse(xml).unwrap();
        let map = TempoMap::read(doc.root());
        assert_eq!(map.beat_at(2.0), 4.0);
        // 8 beats at 120 bpm take 4 s; then 240 bpm
        assert_eq!(map.beat_at(5.0), 12.0);
        assert!(map.song_limit(doc.root()) > 1000.0);
    }

    /// Real-machine check: each plugin of a song takes the settings it brings
    /// (what it gives back afterwards is compared with what went in).
    #[test]
    #[ignore]
    fn plugins_take_their_settings() {
        use crate::vst3_host::instance::{from_hex, unpack_state};
        let path = std::env::var("S1_SONG").expect("S1_SONG");
        let cache = crate::model::plugin::PluginCache::load_from_disk();
        let got = read_song(Path::new(&path), &cache.plugins).unwrap();
        let skip = |n: &str| {
            let n = n.to_lowercase();
            let listed = std::env::var("S1_SKIP").unwrap_or_default();
            n.contains("syncroom")
                || n.contains("bridge")
                || listed.split(',').any(|s| !s.is_empty() && n.contains(&s.to_lowercase()))
        };
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        }
        let only = std::env::var("S1_ONLY").ok();
        let mut seen = std::collections::HashSet::new();
        for slot in got.session.all_slots() {
            if only.as_ref().is_some_and(|o| !slot.plugin.name.contains(o.as_str())) {
                continue;
            }
            if skip(&slot.plugin.name) || !seen.insert(slot.state_hex.clone()) {
                continue;
            }
            let Some(hex) = &slot.state_hex else { continue };
            let t = std::time::Instant::now();
            let mut inst = match crate::vst3_host::PluginInstance::load(slot.plugin.clone(), 48000, 512) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("{}: load failed {e}", slot.plugin.name);
                    continue;
                }
            };
            let before = inst.save_state_hex().unwrap_or_default();
            inst.load_state_hex(hex);
            let after = inst.save_state_hex().unwrap_or_default();
            let comp = |h: &str| from_hex(h).map(|b| unpack_state(&b).0.to_vec()).unwrap_or_default();
            let (want, b, a) = (comp(hex), comp(&before), comp(&after));
            eprintln!(
                "{:<28} {:?} sent {:>7} default {:>7} now {:>7} same-as-sent {} changed {} ({} ms)",
                slot.plugin.name,
                slot.plugin.format,
                want.len(),
                b.len(),
                a.len(),
                a == want,
                a != b,
                t.elapsed().as_millis()
            );
        }
    }

    /// Real-machine check: the song the importer was written for.
    #[test]
    #[ignore]
    fn reads_a_real_song() {
        let path = std::env::var("S1_SONG").expect("S1_SONG");
        let cache = crate::model::plugin::PluginCache::load_from_disk();
        let got = read_song(Path::new(&path), &cache.plugins).unwrap();
        let s = &got.session;
        eprintln!("bpm {} start {:?} end {:?}", s.bpm, s.song_start, s.song_end);
        for t in s.tracks.iter().chain(std::iter::once(&s.master)) {
            let slots: Vec<String> = t
                .plugin_slots()
                .map(|i| format!("{}{}", i.plugin.name, if i.state_hex.is_some() { "*" } else { "" }))
                .collect();
            eprintln!(
                "{:?} {} vol {:.1} pan {:.2} out {:?} sends {} clips {} notes {} | {}",
                t.kind,
                t.name,
                t.volume_db,
                t.pan,
                t.output,
                t.sends.len(),
                t.clips.len(),
                t.clips
                    .iter()
                    .map(|c| match &c.content {
                        ClipContent::Midi { notes } => notes.len(),
                        _ => 0,
                    })
                    .sum::<usize>(),
                slots.join(", ")
            );
        }
        eprintln!("missing {:?}", got.missing);
        eprintln!("without settings {:?}", got.without_settings);
    }
}
