//! Making new audio from events, without waiting for playback.

use crate::audio::media::{write_wav_f32, AudioData, AudioPool};
use crate::model::session::{Clip, ClipContent};
use std::path::{Path, PathBuf};

/// Frames faded at each edge of an event, as playback does it.
const FADE: f64 = 64.0;

/// What the audio events sound like on their own (no track volume or effects)
/// between `start` and `end`, in beats.
pub fn mix_events(
    clips: &[Clip],
    start: f64,
    end: f64,
    bpm: f32,
    pool: &mut AudioPool,
) -> Result<AudioData, String> {
    let beat_sec = 60.0 / bpm.max(1.0) as f64;
    let mut sources = Vec::new();
    for c in clips {
        let ClipContent::Audio { path, offset_sec } = &c.content else {
            continue;
        };
        let data = pool
            .load(path)
            .map_err(|e| format!("{}: {}", c.name, e))?;
        sources.push((c, *offset_sec, data));
    }
    let rate = sources
        .iter()
        .map(|(_, _, d)| d.sample_rate)
        .max()
        .ok_or_else(|| "オーディオがありません".to_string())?;
    let frames = ((end - start) * beat_sec * rate as f64).round().max(0.0) as usize;
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    for (c, offset_sec, data) in sources {
        let at = ((c.start - start) * beat_sec * rate as f64).round() as usize;
        let len = (c.length * beat_sec * rate as f64).round() as usize;
        let ratio = data.sample_rate as f64 / rate as f64;
        let offset = offset_sec * data.sample_rate as f64;
        for i in 0..len.min(frames.saturating_sub(at)) {
            let (l, r) = data.sample_at(offset + i as f64 * ratio);
            let fade = (i as f64 / FADE).min((len - i) as f64 / FADE).clamp(0.0, 1.0) as f32;
            left[at + i] += l * fade;
            right[at + i] += r * fade;
        }
    }
    Ok(AudioData::from_channels(rate, left, right))
}

/// A file name in `dir` that is not taken: "name.wav", "name (2).wav", ...
pub fn free_wav_path(dir: &Path, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let safe = match safe.trim().trim_end_matches('.') {
        "" => "Audio",
        s => s,
    };
    let mut path = dir.join(format!("{safe}.wav"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{safe} ({n}).wav"));
        n += 1;
    }
    path
}

/// Writes `data` as a new file in `dir` and keeps it in the pool.
pub fn save_new_audio(
    data: AudioData,
    dir: &Path,
    name: &str,
    pool: &mut AudioPool,
) -> Result<PathBuf, String> {
    let path = free_wav_path(dir, name);
    write_wav_f32(&path, data.sample_rate, &data.left, &data.right).map_err(|e| e.to_string())?;
    pool.insert(path.clone(), data);
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_mixed_where_they_sit() {
        let mut pool = AudioPool::default();
        let path = PathBuf::from("ones.wav");
        pool.insert(
            path.clone(),
            AudioData::from_channels(1000, vec![1.0; 2000], vec![0.5; 2000]),
        );
        // 120 BPM: a beat is 500 frames
        let event = |start: f64, length: f64| {
            let content = ClipContent::Audio {
                path: path.clone(),
                offset_sec: 0.0,
            };
            let mut c = Clip::new(1, "a", content);
            (c.start, c.length) = (start, length);
            c
        };
        let clips = [event(1.0, 1.0), event(3.0, 1.0)];
        let mix = mix_events(&clips, 0.0, 6.0, 120.0, &mut pool).unwrap();
        assert_eq!(mix.frames(), 3000);
        assert_eq!((mix.left[250], mix.left[750], mix.left[1250]), (0.0, 1.0, 0.0));
        assert_eq!(mix.right[1750], 0.5);
    }

    #[test]
    fn new_files_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("ldaw_bounce_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = free_wav_path(&dir, "take: 1");
        assert_eq!(first.file_name().unwrap(), "take_ 1.wav");
        std::fs::write(&first, b"").unwrap();
        assert_eq!(free_wav_path(&dir, "take: 1").file_name().unwrap(), "take_ 1 (2).wav");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
