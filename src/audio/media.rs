use crate::audio::stretch::warp;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Frames summarised by one waveform peak entry.
pub const PEAK_BLOCK: usize = 256;

/// A fully decoded audio file (stereo, f32) plus a peak summary for drawing.
pub struct AudioData {
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// (min, max) of the mono mix per PEAK_BLOCK frames
    pub peaks: Vec<(f32, f32)>,
}

impl AudioData {
    pub fn from_channels(sample_rate: u32, left: Vec<f32>, right: Vec<f32>) -> Self {
        let peaks = left
            .chunks(PEAK_BLOCK)
            .zip(right.chunks(PEAK_BLOCK))
            .map(|(l, r)| {
                l.iter()
                    .zip(r)
                    .fold((0.0_f32, 0.0_f32), |(lo, hi), (a, b)| {
                        let m = (a + b) * 0.5;
                        (lo.min(m), hi.max(m))
                    })
            })
            .collect();
        Self {
            sample_rate: sample_rate.max(1),
            left,
            right,
            peaks,
        }
    }

    pub fn frames(&self) -> usize {
        self.left.len()
    }

    pub fn duration_sec(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }

    /// Linear-interpolated stereo sample at a fractional frame position.
    #[inline]
    pub fn sample_at(&self, pos: f64) -> (f32, f32) {
        if pos < 0.0 {
            return (0.0, 0.0);
        }
        let i = pos as usize;
        let n = self.left.len();
        if i + 1 < n {
            let t = (pos - i as f64) as f32;
            (
                self.left[i] + (self.left[i + 1] - self.left[i]) * t,
                self.right[i] + (self.right[i + 1] - self.right[i]) * t,
            )
        } else if i < n {
            (self.left[i], self.right[i])
        } else {
            (0.0, 0.0)
        }
    }

    /// Min / max of the mono mix between two frame positions.
    pub fn peak_range(&self, f0: f64, f1: f64) -> (f32, f32) {
        let b0 = (f0.max(0.0) as usize) / PEAK_BLOCK;
        let b1 = ((f1.max(0.0) as usize) / PEAK_BLOCK + 1).min(self.peaks.len());
        if b0 >= b1 {
            return (0.0, 0.0);
        }
        self.peaks[b0..b1]
            .iter()
            .fold((0.0_f32, 0.0_f32), |(lo, hi), &(a, b)| {
                (lo.min(a), hi.max(b))
            })
    }
}

pub const AUDIO_FILE_EXTENSIONS: [&str; 7] = ["wav", "mp3", "flac", "ogg", "m4a", "aac", "mp4"];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_FILE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn decode_audio_file(path: &Path) -> Result<AudioData, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error as SymError;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("未対応の形式: {}", e))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "音声トラックがありません".to_string())?;
    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("未対応のコーデック: {}", e))?;

    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut buf: Option<(u64, SampleBuffer<f32>)> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                let ch = spec.channels.count().max(1);
                let cap = decoded.capacity() as u64;
                if buf.as_ref().map(|(c, _)| *c < cap).unwrap_or(true) {
                    buf = Some((cap, SampleBuffer::new(cap, spec)));
                }
                let (_, sb) = buf.as_mut().expect("sample buffer");
                sb.copy_interleaved_ref(decoded);
                for frame in sb.samples().chunks_exact(ch) {
                    left.push(frame[0]);
                    right.push(if ch > 1 { frame[1] } else { frame[0] });
                }
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }

    if left.is_empty() || sample_rate == 0 {
        return Err("音声データが空です".to_string());
    }
    Ok(AudioData::from_channels(sample_rate, left, right))
}

/// Resolution of a written WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavFormat {
    Int16,
    Int24,
    Float32,
}

impl WavFormat {
    fn bytes(self) -> u32 {
        match self {
            WavFormat::Int16 => 2,
            WavFormat::Int24 => 3,
            WavFormat::Float32 => 4,
        }
    }
}

/// Writes 32-bit float stereo WAV.
pub fn write_wav_f32(
    path: &Path,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
) -> std::io::Result<()> {
    write_wav(path, sample_rate, left, right, WavFormat::Float32)
}

/// Writes stereo WAV. Integer formats clip at full scale.
pub fn write_wav(
    path: &Path,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
    format: WavFormat,
) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::File::create(path)?;
    write_pcm_wav(file, sample_rate, left, Some(right), format)
}

/// Also writes directly into project archives. Buffer only a block, not a second
/// copy of the complete render. A missing right channel means mono.
pub fn write_pcm_wav(
    mut writer: impl std::io::Write,
    sample_rate: u32,
    left: &[f32],
    right: Option<&[f32]>,
    format: WavFormat,
) -> std::io::Result<()> {
    let channels: u16 = if right.is_some() { 2 } else { 1 };
    let frames = right.map_or(left.len(), |r| r.len().min(left.len()));
    let bytes = format.bytes();
    let frame_len = bytes * u32::from(channels);
    let data_len = u32::try_from(frames)
        .ok()
        .and_then(|n| n.checked_mul(frame_len))
        .filter(|n| *n <= u32::MAX - 36)
        .ok_or_else(|| std::io::Error::other("WAV のサイズが 4 GiB を超えます"))?;
    let mut out = Vec::with_capacity(65536);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    let tag: u16 = if format == WavFormat::Float32 { 3 } else { 1 };
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * frame_len).to_le_bytes());
    out.extend_from_slice(&(frame_len as u16).to_le_bytes());
    out.extend_from_slice(&(bytes as u16 * 8).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        for v in std::iter::once(left[i]).chain(right.map(|r| r[i])) {
            match format {
                WavFormat::Float32 => out.extend_from_slice(&v.to_le_bytes()),
                WavFormat::Int16 => {
                    let n = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    out.extend_from_slice(&n.to_le_bytes());
                }
                WavFormat::Int24 => {
                    let n = (v.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    out.extend_from_slice(&n.to_le_bytes()[..3]);
                }
            }
        }
        if out.len() >= 65536 - 8 {
            writer.write_all(&out)?;
            out.clear();
        }
    }
    writer.write_all(&out)
}

/// A file's bend markers and its audio stretched to them.
type Bent = (Vec<(f64, f64)>, Arc<AudioData>);

/// Decoded files shared by the arrangement view and the audio engine.
#[derive(Default)]
pub struct AudioPool {
    entries: HashMap<PathBuf, Result<Arc<AudioData>, String>>,
    /// Files with bend markers: the markers and the audio stretched to them,
    /// which is what everything plays and draws
    bent: HashMap<PathBuf, Bent>,
}

impl AudioPool {
    pub fn load(&mut self, path: &Path) -> Result<Arc<AudioData>, String> {
        match self.bent.get(path) {
            Some((_, data)) => Ok(Arc::clone(data)),
            None => self.load_original(path),
        }
    }

    /// The file as it is on disk, whatever its bend markers say.
    pub fn load_original(&mut self, path: &Path) -> Result<Arc<AudioData>, String> {
        self.entries
            .entry(path.to_path_buf())
            .or_insert_with(|| decode_audio_file(path).map(Arc::new))
            .clone()
    }

    /// Registers audio that is already in memory (a fresh recording).
    pub fn insert(&mut self, path: PathBuf, data: AudioData) -> Arc<AudioData> {
        let data = Arc::new(data);
        self.entries.insert(path, Ok(Arc::clone(&data)));
        data
    }

    pub fn get(&self, path: &Path) -> Option<Arc<AudioData>> {
        if let Some((_, data)) = self.bent.get(path) {
            return Some(Arc::clone(data));
        }
        self.entries
            .get(path)
            .and_then(|r| r.as_ref().ok())
            .cloned()
    }

    /// The bend markers of the song as (file, [(time played, time recorded)]).
    /// Files whose markers changed are stretched again.
    pub fn set_bends(&mut self, bends: Vec<(PathBuf, Vec<(f64, f64)>)>) {
        self.bent
            .retain(|path, _| bends.iter().any(|(p, _)| p == path));
        for (path, markers) in bends {
            if self.bent.get(&path).is_some_and(|(m, _)| *m == markers) {
                continue;
            }
            let Ok(data) = self.load_original(&path) else {
                continue;
            };
            let end = data.duration_sec();
            let mut anchors = vec![(0.0, 0.0)];
            anchors.extend(markers.iter().filter(|m| m.0 < end && m.1 < end));
            anchors.push((end, end));
            let stretched = Arc::new(warp(&data, &anchors));
            self.bent.insert(path, (markers, stretched));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pcm_wav() {
        // 16-bit stereo, 22050 Hz, 100 frames of a ramp
        let frames = 100u32;
        let mut bytes = Vec::new();
        let data_len = frames * 4;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&22050u32.to_le_bytes());
        bytes.extend_from_slice(&(22050u32 * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v = (i as i16) * 300;
            bytes.extend_from_slice(&v.to_le_bytes());
            bytes.extend_from_slice(&(-v).to_le_bytes());
        }
        let path = std::env::temp_dir().join(format!("ldaw_test_{}.wav", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let data = decode_audio_file(&path);
        let _ = std::fs::remove_file(&path);
        let data = data.expect("decode");
        assert_eq!(data.sample_rate, 22050);
        assert_eq!(data.frames(), frames as usize);
        assert!((data.left[10] - 3000.0 / 32768.0).abs() < 1e-4);
        assert!((data.right[10] + 3000.0 / 32768.0).abs() < 1e-4);
    }

    #[test]
    fn float_wav_roundtrip() {
        let path = std::env::temp_dir().join(format!("ldaw_rec_{}.wav", std::process::id()));
        write_wav_f32(&path, 48_000, &[0.25, -0.5, 0.75], &[0.1, 0.2, 0.3]).unwrap();
        let data = decode_audio_file(&path);
        let _ = std::fs::remove_file(&path);
        let data = data.expect("decode");
        assert_eq!(data.sample_rate, 48_000);
        assert_eq!(data.left, vec![0.25, -0.5, 0.75]);
        assert_eq!(data.right, vec![0.1, 0.2, 0.3]);
    }

    #[test]
    fn integer_wavs_clip_at_full_scale() {
        for (format, name) in [(WavFormat::Int16, "16"), (WavFormat::Int24, "24")] {
            let path = std::env::temp_dir().join(format!("ldaw_{}_{}.wav", name, std::process::id()));
            write_wav(&path, 44_100, &[0.5, 2.0, -2.0], &[-0.25, 0.0, 1.0], format).unwrap();
            let data = decode_audio_file(&path);
            let _ = std::fs::remove_file(&path);
            let data = data.expect("decode");
            assert_eq!(data.sample_rate, 44_100);
            for (got, want) in [(&data.left, [0.5, 1.0, -1.0]), (&data.right, [-0.25, 0.0, 1.0])] {
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{got:?}");
            }
        }
    }

    #[test]
    fn interpolation_and_peaks() {
        let data = AudioData::from_channels(48_000, vec![0.0, 1.0, 0.0], vec![0.0, -1.0, 0.0]);
        assert_eq!(data.sample_at(0.5), (0.5, -0.5));
        assert_eq!(data.sample_at(5.0), (0.0, 0.0));
        assert_eq!(data.peaks.len(), 1);
        let (lo, hi) = data.peak_range(0.0, 3.0);
        assert!(lo <= 0.0 && hi >= 0.0);
    }
}
