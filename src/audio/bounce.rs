//! Making new audio from events, without waiting for playback.

use crate::audio::engine::{render_audio_clips, RtAudioClip, Segment};
use crate::audio::media::{write_wav_f32, AudioData, AudioPool};
use crate::model::session::{db_to_linear, Clip, ClipContent};
use std::path::{Path, PathBuf};

/// What the audio events sound like on their own (no track volume or effects)
/// between `start` and `end`, in beats.
pub fn mix_events(
    clips: &[Clip],
    start: f64,
    end: f64,
    bpm: f32,
    pool: &mut AudioPool,
) -> Result<AudioData, String> {
    let mut sources = Vec::new();
    for c in clips {
        let ClipContent::Audio { path, offset_sec } = &c.content else {
            continue;
        };
        let data = pool
            .load(path)
            .map_err(|e| format!("{}: {}", c.name, e))?;
        sources.push(RtAudioClip {
            start: c.start,
            end: c.end(),
            offset_sec: *offset_sec,
            data,
            gain: db_to_linear(c.gain_db),
            fade_in: c.fade_in,
            fade_out: c.fade_out,
            fx: Vec::new(),
            ara: None,
        });
    }
    let rate = sources
        .iter()
        .map(|c| c.data.sample_rate)
        .max()
        .ok_or_else(|| "オーディオがありません".to_string())?;
    let beat_frames = rate as f64 * 60.0 / bpm.max(1.0) as f64;
    let frames = ((end - start) * beat_frames).round().max(0.0) as usize;
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    // Use the playback offsets and fades even when a split falls between frames.
    let segment = Segment { beat: start, len: frames, ..Default::default() };
    render_audio_clips(&sources, &segment, beat_frames, rate as f64, &mut left, &mut right);
    Ok(AudioData::from_channels(rate, left, right))
}

/// First frame and length of the material an event plays.
fn span(data: &AudioData, offset_sec: f64, length_sec: f64) -> (usize, usize) {
    let sr = data.sample_rate as f64;
    (
        (offset_sec * sr).round().max(0.0) as usize,
        (length_sec * sr).round().max(0.0) as usize,
    )
}

/// Highest sample of the material an event plays.
pub fn peak_of(data: &AudioData, offset_sec: f64, length_sec: f64) -> f32 {
    let (first, len) = span(data, offset_sec, length_sec);
    let part = |v: &[f32]| {
        v.iter()
            .skip(first)
            .take(len)
            .fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    part(&data.left).max(part(&data.right))
}

/// The material an event plays, backwards. Where the file has ended it is silent,
/// so everything stays at its distance from the other end.
pub fn reversed(data: &AudioData, offset_sec: f64, length_sec: f64) -> AudioData {
    let (first, len) = span(data, offset_sec, length_sec);
    let part = |v: &[f32]| -> Vec<f32> {
        (0..len)
            .rev()
            .map(|i| v.get(first + i).copied().unwrap_or(0.0))
            .collect()
    };
    AudioData::from_channels(data.sample_rate, part(&data.left), part(&data.right))
}

/// A file name in `dir` that is not taken: "name.wav", "name (2).wav", ...
pub fn free_wav_path(dir: &Path, name: &str) -> PathBuf {
    crate::model::song::free_path(dir, name, "wav", "Audio")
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
    fn merging_a_split_between_frames_keeps_the_original_samples() {
        let mut pool = AudioPool::default();
        let path = PathBuf::from("click.wav");
        let mut samples = vec![0.0; 22_050];
        samples[6000] = 1.0;
        pool.insert(path.clone(), AudioData::from_channels(44_100, samples, vec![1.0; 22_050]));
        let mut clip = Clip::new(1, "a", ClipContent::Audio { path, offset_sec: 0.0 });
        clip.length = 1.0;
        // At 120 BPM a sixteenth ends at frame 5512.5. Only the first part changes.
        let (mut first, second) = clip.split(0.25, 120.0, 2).unwrap();
        first.gain_db = -6.0;
        let mix = mix_events(&[first, second], 0.0, 1.0, 120.0, &mut pool).unwrap();
        assert_eq!(&mix.left[5999..6002], &[0.0, 1.0, 0.0]);
        // Both frames next to the cut are half a frame into the 64-frame ramps.
        assert_eq!(mix.right[5512], db_to_linear(-6.0) * 0.5 / 64.0);
        assert_eq!(mix.right[5513], 0.5 / 64.0);
    }

    #[test]
    fn peaks_and_reversing_use_the_played_part() {
        let data = AudioData::from_channels(10, vec![0.9, 0.1, -0.5, 0.2], vec![0.0; 4]);
        // 0.1 s in, 0.2 s long: the two middle frames
        assert_eq!(peak_of(&data, 0.1, 0.2), 0.5);
        assert_eq!(reversed(&data, 0.1, 0.2).left, [-0.5, 0.1]);
        // Past the end of the file there is silence
        assert_eq!(reversed(&data, 0.3, 0.3).left, [0.0, 0.0, 0.2]);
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
