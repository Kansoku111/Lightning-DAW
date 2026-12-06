use crate::model::session::{
    db_to_linear, AudioConfig, AudioInputRoute, InsertId, Session, TrackId, TrackKind,
    TrackOutputRoute,
};
use crate::vst3_host::{MidiEvent, Vst3Instance};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct AudioDeviceLists {
    pub output_devices: Vec<String>,
    pub input_devices: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MeterLevels {
    pub peak_l: f32,
    pub peak_r: f32,
}

#[derive(Clone)]
struct TrackRuntime {
    id: TrackId,
    kind: TrackKind,
    input: AudioInputRoute,
    midi_input_enabled: bool,
    midi_channel: Option<u8>,
    output: TrackOutputRoute,
    input_gain: f32,
    volume: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    monitor: bool,
    arm: bool,
    inserts: Vec<(InsertId, bool)>,
    sends: Vec<(TrackId, f32, bool, bool)>,
}

#[derive(Clone)]
struct MixerSnapshot {
    bpm: f32,
    metronome_enabled: bool,
    metronome_gain: f32,
    any_solo: bool,
    tracks: Vec<TrackRuntime>,
    master: TrackRuntime,
}

impl MixerSnapshot {
    fn from_session(s: &Session) -> Self {
        let any_solo = s.tracks.iter().any(|t| t.solo);
        let map_track = |t: &crate::model::session::Track| TrackRuntime {
            id: t.id,
            kind: t.kind,
            input: t.input,
            midi_input_enabled: t.midi_input_enabled,
            midi_channel: t.midi_channel,
            output: t.output.clone(),
            input_gain: db_to_linear(t.input_gain_db),
            volume: db_to_linear(t.volume_db),
            pan: t.pan,
            mute: t.mute,
            solo: t.solo,
            monitor: t.monitor,
            arm: t.arm,
            inserts: t.inserts.iter().map(|i| (i.id, i.enabled)).collect(),
            sends: t
                .sends
                .iter()
                .map(|sd| {
                    (
                        sd.target_bus_id,
                        db_to_linear(sd.level_db),
                        sd.enabled,
                        sd.pre_fader,
                    )
                })
                .collect(),
        };

        Self {
            bpm: s.bpm.clamp(30.0, 300.0),
            metronome_enabled: s.metronome_enabled,
            metronome_gain: db_to_linear(s.metronome_volume_db),
            any_solo,
            tracks: s.tracks.iter().map(map_track).collect(),
            master: map_track(&s.master),
        }
    }
}

pub type PluginRegistry = Arc<Mutex<HashMap<InsertId, Arc<Mutex<Vst3Instance>>>>>;

#[inline]
fn sanitize_sample(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let l = if p > 0.0 { 1.0 - p } else { 1.0 };
    let r = if p < 0.0 { 1.0 + p } else { 1.0 };
    (l, r)
}

pub struct AudioEngine {
    output_stream: Option<Stream>,
    input_stream: Option<Stream>,
    snapshot: Arc<Mutex<MixerSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    pub plugins: PluginRegistry,
    plugins_version: Arc<AtomicU64>,
    meters: Arc<Mutex<HashMap<TrackId, MeterLevels>>>,
    cpu_load_bits: Arc<AtomicU32>,
    running: Arc<AtomicBool>,
    pub actual_sample_rate: u32,
    pub actual_buffer_size: u32,
    pub active_output_name: String,
    pub active_input_name: String,
    pub midi_tx: Sender<MidiEvent>,
    midi_rx: Receiver<MidiEvent>,
}

impl AudioEngine {
    pub fn new(initial_session: &Session) -> Self {
        let (midi_tx, midi_rx) = bounded(512);
        Self {
            output_stream: None,
            input_stream: None,
            snapshot: Arc::new(Mutex::new(MixerSnapshot::from_session(initial_session))),
            snapshot_version: Arc::new(AtomicU64::new(1)),
            plugins: Arc::new(Mutex::new(HashMap::new())),
            plugins_version: Arc::new(AtomicU64::new(1)),
            meters: Arc::new(Mutex::new(HashMap::new())),
            cpu_load_bits: Arc::new(AtomicU32::new(0)),
            running: Arc::new(AtomicBool::new(false)),
            actual_sample_rate: initial_session.audio_config.sample_rate,
            actual_buffer_size: initial_session.audio_config.buffer_size,
            active_output_name: "Not started".to_string(),
            active_input_name: "None".to_string(),
            midi_tx,
            midi_rx,
        }
    }

    pub fn list_devices() -> AudioDeviceLists {
        let host = cpal::default_host();
        let output_devices = host
            .output_devices()
            .map(|iter| iter.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        let input_devices = host
            .input_devices()
            .map(|iter| iter.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        AudioDeviceLists {
            output_devices,
            input_devices,
        }
    }

    pub fn sync_session(&self, session: &Session) {
        *self.snapshot.lock() = MixerSnapshot::from_session(session);
        self.snapshot_version.fetch_add(1, Ordering::Release);
    }

    pub fn notify_plugins_changed(&self) {
        self.plugins_version.fetch_add(1, Ordering::Release);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn cpu_load_percent(&self) -> f32 {
        f32::from_bits(self.cpu_load_bits.load(Ordering::Relaxed))
    }

    pub fn read_meters(&self) -> HashMap<TrackId, MeterLevels> {
        self.meters.lock().clone()
    }

    pub fn stop(&mut self) {
        self.output_stream = None;
        self.input_stream = None;
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn start(&mut self, cfg: &AudioConfig) -> Result<(), String> {
        self.stop();

        let host = cpal::default_host();

        let out_device = if let Some(ref wanted) = cfg.output_device {
            host.output_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(wanted.as_str())))
                .or_else(|| host.default_output_device())
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| "No audio output device found".to_string())?;

        let out_name = out_device
            .name()
            .unwrap_or_else(|_| "Default Output".to_string());
        let default_out_cfg = out_device
            .default_output_config()
            .map_err(|e| format!("Output config error: {}", e))?;

        let sample_rate = default_out_cfg.sample_rate().0;
        let out_channels = default_out_cfg.channels() as usize;

        let out_stream_cfg = StreamConfig {
            channels: default_out_cfg.channels(),
            sample_rate: default_out_cfg.sample_rate(),
            buffer_size: BufferSize::Default,
        };

        let (in_tx, in_rx) = bounded::<Vec<f32>>(8);

        let mut active_in_name = "None".to_string();
        let in_device = if let Some(ref wanted) = cfg.input_device {
            host.input_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(wanted.as_str())))
        } else {
            host.default_input_device()
        };

        if let Some(in_dev) = in_device {
            if let Ok(in_cfg) = in_dev.default_input_config() {
                let in_ch = in_cfg.channels() as usize;
                let dev_name = in_dev.name().unwrap_or_else(|_| "Default Input".to_string());
                let in_stream_cfg: StreamConfig = in_cfg.clone().into();
                let tx_clone = in_tx.clone();

                let in_stream_res = match in_cfg.sample_format() {
                    SampleFormat::F32 => in_dev.build_input_stream(
                        &in_stream_cfg,
                        move |data: &[f32], _| {
                            let frames = data.len() / in_ch.max(1);
                            let mut stereo = Vec::with_capacity(frames * 2);
                            for f in 0..frames {
                                let l = data[f * in_ch];
                                let r = if in_ch > 1 { data[f * in_ch + 1] } else { l };
                                stereo.push(l);
                                stereo.push(r);
                            }
                            let _ = tx_clone.try_send(stereo);
                        },
                        |_| {},
                        None,
                    ),
                    SampleFormat::I16 => in_dev.build_input_stream(
                        &in_stream_cfg,
                        move |data: &[i16], _| {
                            let frames = data.len() / in_ch.max(1);
                            let mut stereo = Vec::with_capacity(frames * 2);
                            for f in 0..frames {
                                let l = data[f * in_ch] as f32 / 32768.0;
                                let r = if in_ch > 1 {
                                    data[f * in_ch + 1] as f32 / 32768.0
                                } else {
                                    l
                                };
                                stereo.push(l);
                                stereo.push(r);
                            }
                            let _ = tx_clone.try_send(stereo);
                        },
                        |_| {},
                        None,
                    ),
                    _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
                };

                if let Ok(s) = in_stream_res {
                    if s.play().is_ok() {
                        self.input_stream = Some(s);
                        active_in_name = dev_name;
                    }
                }
            }
        }

        let snapshot_ref = Arc::clone(&self.snapshot);
        let snap_ver_ref = Arc::clone(&self.snapshot_version);
        let plugins_ref = Arc::clone(&self.plugins);
        let plug_ver_ref = Arc::clone(&self.plugins_version);
        let meters_ref = Arc::clone(&self.meters);
        let cpu_ref = Arc::clone(&self.cpu_load_bits);
        let midi_rx = self.midi_rx.clone();

        // Version-gated cached snapshot & plugin map: ZERO lock/clone overhead on steady-state blocks
        let mut cached_snap = snapshot_ref.lock().clone();
        let mut last_snap_ver = snap_ver_ref.load(Ordering::Acquire);
        let mut cached_plugins: HashMap<InsertId, Arc<Mutex<Vst3Instance>>> =
            plugins_ref.lock().clone();
        let mut last_plug_ver = plug_ver_ref.load(Ordering::Acquire);
        let mut prev_gains: HashMap<TrackId, (f32, f32)> = HashMap::with_capacity(16);

        let mut sample_pos: i64 = 0;
        let mut metro_phase: f32 = 0.0;
        let mut metro_beat_samples: f64 = 0.0;
        let mut metro_beat_index: u32 = 0;
        let mut input_carry: Vec<f32> = Vec::with_capacity(4096);
        let mut smoothed_cpu: f32 = 0.0;

        let mut work_l: Vec<f32> = Vec::with_capacity(2048);
        let mut work_r: Vec<f32> = Vec::with_capacity(2048);
        let mut master_l: Vec<f32> = Vec::with_capacity(2048);
        let mut master_r: Vec<f32> = Vec::with_capacity(2048);
        let mut bus_bufs: HashMap<TrackId, (Vec<f32>, Vec<f32>)> = HashMap::new();
        let mut midi_batch: Vec<MidiEvent> = Vec::with_capacity(64);
        let mut filtered_midi: Vec<MidiEvent> = Vec::with_capacity(64);
        let mut frame_meters: HashMap<TrackId, MeterLevels> = HashMap::with_capacity(16);

        let mut render_block = move |frames: usize, out_l: &mut [f32], out_r: &mut [f32]| {
            let t0 = Instant::now();

            while let Ok(pkt) = in_rx.try_recv() {
                if input_carry.len() < frames * 8 {
                    input_carry.extend_from_slice(&pkt);
                }
            }

            midi_batch.clear();
            while let Ok(ev) = midi_rx.try_recv() {
                midi_batch.push(ev);
            }

            let cur_snap_ver = snap_ver_ref.load(Ordering::Acquire);
            if cur_snap_ver != last_snap_ver {
                if let Some(guard) = snapshot_ref.try_lock() {
                    cached_snap = guard.clone();
                    last_snap_ver = cur_snap_ver;
                }
            }
            let cur_plug_ver = plug_ver_ref.load(Ordering::Acquire);
            if cur_plug_ver != last_plug_ver {
                if let Some(guard) = plugins_ref.try_lock() {
                    cached_plugins = guard.clone();
                    last_plug_ver = cur_plug_ver;
                }
            }
            let snap = &cached_snap;

            work_l.resize(frames, 0.0);
            work_r.resize(frames, 0.0);
            master_l.resize(frames, 0.0);
            master_r.resize(frames, 0.0);
            master_l.fill(0.0);
            master_r.fill(0.0);
            frame_meters.clear();

            for tr in &snap.tracks {
                if matches!(tr.kind, TrackKind::FxBus | TrackKind::SyncroomBus) {
                    let entry = bus_bufs
                        .entry(tr.id)
                        .or_insert_with(|| (vec![0.0; frames], vec![0.0; frames]));
                    entry.0.resize(frames, 0.0);
                    entry.1.resize(frames, 0.0);
                    entry.0.fill(0.0);
                    entry.1.fill(0.0);
                }
            }

            // Pass 1: Audio & Instrument tracks
            for tr in &snap.tracks {
                if matches!(
                    tr.kind,
                    TrackKind::FxBus | TrackKind::SyncroomBus | TrackKind::Master
                ) {
                    continue;
                }
                work_l.fill(0.0);
                work_r.fill(0.0);

                if tr.kind == TrackKind::Audio && tr.monitor {
                    let avail_frames = input_carry.len() / 2;
                    let n = frames.min(avail_frames);
                    match tr.input {
                        AudioInputRoute::StereoPair(_) => {
                            for i in 0..n {
                                work_l[i] = input_carry[i * 2] * tr.input_gain;
                                work_r[i] = input_carry[i * 2 + 1] * tr.input_gain;
                            }
                        }
                        AudioInputRoute::Mono(ch) => {
                            let ch_off = ch % 2;
                            for i in 0..n {
                                let s = input_carry[i * 2 + ch_off] * tr.input_gain;
                                work_l[i] = s;
                                work_r[i] = s;
                            }
                        }
                        AudioInputRoute::None => {}
                    }
                }

                let send_midi = tr.kind == TrackKind::Instrument
                    && tr.midi_input_enabled
                    && (tr.arm || tr.monitor);

                filtered_midi.clear();
                if send_midi {
                    for &ev in &midi_batch {
                        if tr.midi_channel.map(|ch| ch == ev.channel()).unwrap_or(true) {
                            filtered_midi.push(ev);
                        }
                    }
                }

                for &(ins_id, enabled) in &tr.inserts {
                    if !enabled {
                        continue;
                    }
                    if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                        if let Some(mut inst) = inst_arc.try_lock() {
                            inst.process_stereo(
                                &mut work_l,
                                &mut work_r,
                                if send_midi { &filtered_midi } else { &[] },
                                snap.bpm as f64,
                                sample_pos,
                            );
                        }
                    }
                }

                for &(bus_id, gain, enabled, pre_fader) in &tr.sends {
                    if enabled && pre_fader && gain > 0.0 {
                        if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                            for i in 0..frames {
                                bl[i] += work_l[i] * gain;
                                br[i] += work_r[i] * gain;
                            }
                        }
                    }
                }

                let audible = !tr.mute && (!snap.any_solo || tr.solo);
                let (pl, pr) = pan_gains(tr.pan);
                let target_l = if audible { tr.volume * pl } else { 0.0 };
                let target_r = if audible { tr.volume * pr } else { 0.0 };
                let (start_l, start_r) = prev_gains
                    .insert(tr.id, (target_l, target_r))
                    .unwrap_or((target_l, target_r));
                let inv_n = 1.0 / (frames.max(1) as f32);

                let mut pk_l: f32 = 0.0;
                let mut pk_r: f32 = 0.0;
                for i in 0..frames {
                    let t = (i + 1) as f32 * inv_n;
                    let gl = start_l + (target_l - start_l) * t;
                    let gr = start_r + (target_r - start_r) * t;
                    work_l[i] *= gl;
                    work_r[i] *= gr;
                    pk_l = pk_l.max(work_l[i].abs());
                    pk_r = pk_r.max(work_r[i].abs());
                }
                frame_meters.insert(
                    tr.id,
                    MeterLevels {
                        peak_l: pk_l,
                        peak_r: pk_r,
                    },
                );

                for &(bus_id, gain, enabled, pre_fader) in &tr.sends {
                    if enabled && !pre_fader && gain > 0.0 {
                        if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                            for i in 0..frames {
                                bl[i] += work_l[i] * gain;
                                br[i] += work_r[i] * gain;
                            }
                        }
                    }
                }

                match tr.output {
                    TrackOutputRoute::Master => {
                        for i in 0..frames {
                            master_l[i] += work_l[i];
                            master_r[i] += work_r[i];
                        }
                    }
                    TrackOutputRoute::Bus(bus_id) => {
                        if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                            for i in 0..frames {
                                bl[i] += work_l[i];
                                br[i] += work_r[i];
                            }
                        }
                    }
                    TrackOutputRoute::None => {}
                }
            }

            let consumed = (frames * 2).min(input_carry.len());
            if consumed > 0 {
                input_carry.drain(0..consumed);
            }

            // Pass 2A (FxBus) then Pass 2B (SyncroomBus) so FX Reverb can route into SYNCROOM Bus!
            // SyncroomBus is Solo-Safe so soloing your own track never mutes remote session partners.
            for bus_stage in [TrackKind::FxBus, TrackKind::SyncroomBus] {
                for tr in &snap.tracks {
                    if tr.kind != bus_stage {
                        continue;
                    }
                    if let Some((bl, br)) = bus_bufs.get(&tr.id) {
                        work_l[..frames].copy_from_slice(&bl[..frames]);
                        work_r[..frames].copy_from_slice(&br[..frames]);
                    } else {
                        work_l.fill(0.0);
                        work_r.fill(0.0);
                    }

                    for &(ins_id, enabled) in &tr.inserts {
                        if !enabled {
                            continue;
                        }
                        if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                            if let Some(mut inst) = inst_arc.try_lock() {
                                inst.process_stereo(
                                    &mut work_l,
                                    &mut work_r,
                                    &[],
                                    snap.bpm as f64,
                                    sample_pos,
                                );
                            }
                        }
                    }

                    let solo_safe = tr.kind == TrackKind::SyncroomBus;
                    let audible = !tr.mute && (solo_safe || !snap.any_solo || tr.solo);
                    let (pl, pr) = pan_gains(tr.pan);
                    let gain_l = if audible { tr.volume * pl } else { 0.0 };
                    let gain_r = if audible { tr.volume * pr } else { 0.0 };

                    let mut pk_l: f32 = 0.0;
                    let mut pk_r: f32 = 0.0;
                    for i in 0..frames {
                        work_l[i] *= gain_l;
                        work_r[i] *= gain_r;
                        pk_l = pk_l.max(work_l[i].abs());
                        pk_r = pk_r.max(work_r[i].abs());
                    }
                    frame_meters.insert(
                        tr.id,
                        MeterLevels {
                            peak_l: pk_l,
                            peak_r: pk_r,
                        },
                    );

                    match tr.output {
                        TrackOutputRoute::Master => {
                            for i in 0..frames {
                                master_l[i] += work_l[i];
                                master_r[i] += work_r[i];
                            }
                        }
                        TrackOutputRoute::Bus(target_id) if target_id != tr.id => {
                            if let Some((bl, br)) = bus_bufs.get_mut(&target_id) {
                                for i in 0..frames {
                                    bl[i] += work_l[i];
                                    br[i] += work_r[i];
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }

            // Pass 3: Master Inserts
            for &(ins_id, enabled) in &snap.master.inserts {
                if !enabled {
                    continue;
                }
                if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                    if let Some(mut inst) = inst_arc.try_lock() {
                        inst.process_stereo(
                            &mut master_l,
                            &mut master_r,
                            &[],
                            snap.bpm as f64,
                            sample_pos,
                        );
                    }
                }
            }

            // Metronome click
            if snap.metronome_enabled {
                let samples_per_beat = (sample_rate as f64) * 60.0 / (snap.bpm as f64);
                let click_len = sample_rate as f64 * 0.025;
                for i in 0..frames {
                    if metro_beat_samples < click_len {
                        let freq = if metro_beat_index.is_multiple_of(4) {
                            1200.0_f32
                        } else {
                            800.0_f32
                        };
                        let env = (1.0 - (metro_beat_samples / click_len) as f32).powi(2);
                        let click = (metro_phase * std::f32::consts::TAU).sin()
                            * env
                            * snap.metronome_gain;
                        master_l[i] += click;
                        master_r[i] += click;
                        metro_phase = (metro_phase + freq / sample_rate as f32) % 1.0;
                    } else {
                        metro_phase = 0.0;
                    }
                    metro_beat_samples += 1.0;
                    if metro_beat_samples >= samples_per_beat {
                        metro_beat_samples -= samples_per_beat;
                        metro_beat_index = metro_beat_index.wrapping_add(1);
                    }
                }
            }

            // Master volume + pan + NaN-safe clamp
            let (mpl, mpr) = pan_gains(snap.master.pan);
            let m_gain_l = if snap.master.mute {
                0.0
            } else {
                snap.master.volume * mpl
            };
            let m_gain_r = if snap.master.mute {
                0.0
            } else {
                snap.master.volume * mpr
            };
            let mut m_pk_l: f32 = 0.0;
            let mut m_pk_r: f32 = 0.0;
            for i in 0..frames {
                let l = sanitize_sample(master_l[i] * m_gain_l);
                let r = sanitize_sample(master_r[i] * m_gain_r);
                out_l[i] = l;
                out_r[i] = r;
                m_pk_l = m_pk_l.max(l.abs());
                m_pk_r = m_pk_r.max(r.abs());
            }
            frame_meters.insert(
                0,
                MeterLevels {
                    peak_l: m_pk_l,
                    peak_r: m_pk_r,
                },
            );

            if let Some(mut m_guard) = meters_ref.try_lock() {
                for (&id, &lv) in &frame_meters {
                    let prev = m_guard.entry(id).or_default();
                    prev.peak_l = lv.peak_l.max(prev.peak_l * 0.85);
                    prev.peak_r = lv.peak_r.max(prev.peak_r * 0.85);
                }
            }

            sample_pos += frames as i64;

            let elapsed_sec = t0.elapsed().as_secs_f32();
            let budget_sec = frames as f32 / sample_rate as f32;
            let load = ((elapsed_sec / budget_sec.max(1e-6)) * 100.0).clamp(0.0, 999.0);
            smoothed_cpu = smoothed_cpu * 0.9 + load * 0.1;
            cpu_ref.store(smoothed_cpu.to_bits(), Ordering::Relaxed);
        };

        let mut tmp_l = vec![0.0_f32; 2048];
        let mut tmp_r = vec![0.0_f32; 2048];

        let stream = match default_out_cfg.sample_format() {
            SampleFormat::F32 => out_device
                .build_output_stream(
                    &out_stream_cfg,
                    move |data: &mut [f32], _| {
                        let ch = out_channels.max(1);
                        let frames = data.len() / ch;
                        if tmp_l.len() < frames {
                            tmp_l.resize(frames, 0.0);
                            tmp_r.resize(frames, 0.0);
                        }
                        render_block(frames, &mut tmp_l[..frames], &mut tmp_r[..frames]);
                        for f in 0..frames {
                            data[f * ch] = tmp_l[f];
                            if ch > 1 {
                                data[f * ch + 1] = tmp_r[f];
                            }
                            for extra in 2..ch {
                                data[f * ch + extra] = 0.0;
                            }
                        }
                    },
                    |_| {},
                    None,
                )
                .map_err(|e| format!("Failed to build f32 output stream: {}", e))?,
            SampleFormat::I16 => out_device
                .build_output_stream(
                    &out_stream_cfg,
                    move |data: &mut [i16], _| {
                        let ch = out_channels.max(1);
                        let frames = data.len() / ch;
                        if tmp_l.len() < frames {
                            tmp_l.resize(frames, 0.0);
                            tmp_r.resize(frames, 0.0);
                        }
                        render_block(frames, &mut tmp_l[..frames], &mut tmp_r[..frames]);
                        for f in 0..frames {
                            data[f * ch] = (tmp_l[f] * 32767.0) as i16;
                            if ch > 1 {
                                data[f * ch + 1] = (tmp_r[f] * 32767.0) as i16;
                            }
                            for extra in 2..ch {
                                data[f * ch + extra] = 0;
                            }
                        }
                    },
                    |_| {},
                    None,
                )
                .map_err(|e| format!("Failed to build i16 output stream: {}", e))?,
            fmt => return Err(format!("Unsupported output sample format: {:?}", fmt)),
        };

        stream
            .play()
            .map_err(|e| format!("Failed to start audio stream: {}", e))?;

        self.output_stream = Some(stream);
        self.actual_sample_rate = sample_rate;
        self.actual_buffer_size = cfg.buffer_size;
        self.active_output_name = out_name;
        self.active_input_name = active_in_name;
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }
}
