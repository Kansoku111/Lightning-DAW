//! The regular WAV path has no external dependencies. For other codecs stream
//! interleaved f32 to FFmpeg; there is no intermediate full-size WAV on disk.
use super::{output, CheckedWriter};
use crate::audio::media::{write_pcm_wav, AudioData, WavFormat};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Wav(WavFormat),
    Mp3(u16),
    Mp3Vbr,
    Flac16,
    Flac24,
    Aac(u16),
    Vorbis(u8),
    Opus(u16),
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav(_) => "wav",
            Self::Mp3(_) | Self::Mp3Vbr => "mp3",
            Self::Flac16 | Self::Flac24 => "flac",
            Self::Aac(_) => "m4a",
            Self::Vorbis(_) => "ogg",
            Self::Opus(_) => "opus",
        }
    }

    // Use the source rate unless the encoder cannot represent it. Opus uses
    // a 48 kHz clock even for 44.1 kHz input.
    pub fn rate(self, requested: u32) -> u32 {
        match self {
            Self::Opus(_) => 48000,
            Self::Mp3(_) | Self::Mp3Vbr | Self::Vorbis(_) => match requested {
                44100 | 88200 | 176400 => 44100,
                _ => 48000,
            },
            Self::Aac(_) if requested > 96000 => {
                if requested == 176400 {
                    88200
                } else {
                    96000
                }
            }
            _ => requested,
        }
    }

    fn args(self, cmd: &mut Command) {
        match self {
            Self::Wav(depth) => {
                let pcm = match depth {
                    WavFormat::Int16 => "pcm_s16le",
                    WavFormat::Int24 => "pcm_s24le",
                    WavFormat::Float32 => "pcm_f32le",
                };
                cmd.args(["-c:a", pcm]);
            }
            Self::Mp3(k) => {
                cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{k}k")]);
            }
            Self::Mp3Vbr => {
                cmd.args(["-c:a", "libmp3lame", "-q:a", "0"]);
            }
            Self::Flac16 | Self::Flac24 => {
                cmd.args([
                    "-c:a",
                    "flac",
                    "-sample_fmt",
                    if self == Self::Flac16 { "s16" } else { "s32" },
                ]);
            }
            Self::Aac(k) => {
                cmd.args(["-c:a", "aac", "-b:a", &format!("{k}k")]);
            }
            Self::Vorbis(q) => {
                cmd.args(["-c:a", "libvorbis", "-q:a", &q.to_string()]);
            }
            Self::Opus(k) => {
                cmd.args(["-c:a", "libopus", "-b:a", &format!("{k}k"), "-vbr", "on"]);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub formats: Vec<Format>,
    pub rate: Option<u32>,
    pub mono: bool,
    pub normalize: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            formats: vec![Format::Wav(WavFormat::Int24)],
            rate: None,
            mono: false,
            normalize: false,
        }
    }
}

impl Options {
    pub fn needs_encoder(&self, source_rate: u32) -> bool {
        self.rate.is_some_and(|r| r != source_rate)
            || self.formats.iter().any(|f| !matches!(f, Format::Wav(_)))
    }
}

pub fn ffmpeg() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .into_iter()
        .chain(std::env::split_paths(&path))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(exe))
        .find(|p| p.is_file())
}

pub const NO_ENCODER: &str =
    "FFmpeg が必要です。アプリと同じフォルダーまたは PATH に配置してください。";

/// Returns whether any integer output was over full scale.
pub fn save(
    folder: &Path,
    name: &str,
    mut data: AudioData,
    options: &Options,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    if options.mono {
        for (l, r) in data.left.iter_mut().zip(&data.right) {
            *l = (*l + r) * 0.5;
        }
        data.right.clear();
    }
    let check_peak = options.formats.iter().any(|f| !matches!(f, Format::Wav(WavFormat::Float32)));
    let peak = if check_peak || options.normalize {
        data.left.iter().chain(&data.right).fold(0.0_f32, |p, v| p.max(v.abs()))
    } else {
        0.
    };
    if options.normalize && peak > 0.0 {
        let gain = 10.0_f32.powf(-1.0 / 20.0) / peak;
        for v in data.left.iter_mut().chain(&mut data.right) {
            *v *= gain;
        }
    }
    let encoder = options.needs_encoder(data.sample_rate).then(ffmpeg).flatten();
    let mut errors = Vec::new();
    for &format in &options.formats {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let rate = format.rate(options.rate.unwrap_or(data.sample_rate));
        let ext = format.extension();
        let result = output(folder, name, ext, cancel, |temp| {
            if let Format::Wav(depth) = format {
                if rate == data.sample_rate {
                    let right = (!options.mono).then_some(data.right.as_slice());
                    return write_pcm_wav(
                        CheckedWriter(temp, cancel),
                        rate,
                        &data.left,
                        right,
                        depth,
                    )
                    .map_err(|e| e.to_string());
                }
            }
            let exe = encoder.as_ref().ok_or(NO_ENCODER)?;
            encode(Command::new(exe), temp.path(), &data, format, rate, cancel)
                .map_err(|e| e.to_string())
        });
        if let Err(e) = result {
            errors.push(format!("{ext}: {e}"));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join(", "));
    }
    Ok(!options.normalize && peak > 1.0 && check_peak)
}

fn encode(
    mut cmd: Command,
    path: &Path,
    data: &AudioData,
    format: Format,
    rate: u32,
    cancel: &AtomicBool,
) -> std::io::Result<()> {
    use std::io::Error;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mono = data.right.is_empty();
    cmd.args(["-nostdin", "-loglevel", "error", "-y", "-f", "f32le", "-ar"])
        .arg(data.sample_rate.to_string())
        .args(["-ac", if mono { "1" } else { "2" }, "-i", "pipe:0", "-ar"])
        .arg(rate.to_string());
    format.args(&mut cmd);
    // Do not block the encoder on a full stderr pipe while we feed its stdin.
    let mut log = tempfile::tempfile()?;
    let mut child = cmd
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()?;
    let mut input = CheckedWriter(child.stdin.take().expect("piped stdin"), cancel);
    let mut bytes = Vec::with_capacity(65536);
    let sent = data.left.chunks(8192).enumerate().try_for_each(|(block, left)| {
        bytes.clear();
        for (i, sample) in left.iter().enumerate() {
            bytes.extend_from_slice(&sample.to_le_bytes());
            if !mono {
                bytes.extend_from_slice(&data.right[block * 8192 + i].to_le_bytes());
            }
        }
        input.write_all(&bytes)
    });
    drop(input);
    let status = child.wait()?;
    if !status.success() {
        log.rewind()?;
        let mut msg = Vec::new();
        log.take(1024).read_to_end(&mut msg)?;
        return Err(Error::other(format!(
            "FFmpeg {status}: {}",
            String::from_utf8_lossy(&msg).trim()
        )));
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::media::decode_audio_file;

    #[test]
    #[ignore = "requires FFmpeg"]
    fn export_converts_rate_after_mono_downmix() {
        let tmp = tempfile::tempdir().unwrap();
        let data = AudioData::from_channels(48000, vec![0.75; 48000], vec![-0.25; 48000]);
        let settings = Options {
            formats: vec![Format::Wav(WavFormat::Int16), Format::Flac16, Format::Mp3Vbr],
            mono: true,
            rate: Some(44100),
            normalize: false,
        };
        let clipped = save(tmp.path(), "mono", data, &settings, &AtomicBool::new(false)).unwrap();
        assert!(!clipped);
        for ext in ["wav", "flac", "mp3"] {
            let path = tmp.path().join(format!("mono.{ext}"));
            let decoded = decode_audio_file(&path).unwrap();
            assert_eq!(decoded.sample_rate, 44100);
            if ext != "mp3" {
                assert_eq!(decoded.frames(), 44100);
                assert!((decoded.left[2048] - 0.25).abs() < 0.0001);
            }
        }
    }
}
