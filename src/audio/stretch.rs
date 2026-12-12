//! Time stretching (WSOLA): short overlapping pieces of the audio are slid so
//! that its timing changes while its pitch does not.

use crate::audio::media::AudioData;

/// `anchors`: (time in the result, time in the source) in seconds, both
/// ascending, from (0, 0) to the end both share. Between anchors that are equally
/// far apart on both sides the audio comes through unchanged.
pub fn warp(data: &AudioData, anchors: &[(f64, f64)]) -> AudioData {
    let sr = data.sample_rate as f64;
    let size = (0.02 * sr) as usize * 2;
    let hop = (size / 2).max(1);
    let search = (0.01 * sr) as isize;
    let frames = data.frames();
    // Periodic Hann: windows a hop apart add up to exactly one
    let window: Vec<f32> = (0..size)
        .map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / size as f64).cos() as f32)
        .collect();
    let mono: Vec<f32> = data
        .left
        .iter()
        .zip(&data.right)
        .map(|(l, r)| (l + r) * 0.5)
        .collect();
    let at = |v: &[f32], i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| v.get(i))
            .copied()
            .unwrap_or(0.0)
    };

    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    let mut previous: Option<isize> = None;
    let mut start = -(hop as isize);
    while start < frames as isize {
        let centre = (start + hop as isize) as f64 / sr;
        let segment = anchors.windows(2).find(|s| centre < s[1].0);
        // Past the last anchor the audio is where it was
        let (ideal, can_slide) = segment.map_or((start, false), |s| {
            // Pin overlapping windows to the same attack, not their separate centres.
            let (time, original) = if centre - s[0].0 <= s[1].0 - centre { s[0] } else { s[1] };
            if (time - centre).abs() < hop as f64 / sr {
                return (start + ((original - time) * sr).round() as isize, false);
            }
            let slope = (s[1].1 - s[0].1) / (s[1].0 - s[0].0).max(1e-9);
            let source = s[0].1 + (centre - s[0].0) * slope;
            ((source * sr).round() as isize - hop as isize, (slope - 1.0).abs() > 1e-6)
        });
        let from = match previous {
            Some(p) if can_slide => {
                // The piece that best continues the one before
                let natural = p + hop as isize;
                let score = |from: isize| {
                    let (mut dot, mut energy) = (0.0_f32, 1e-9_f32);
                    for i in (0..size as isize).step_by(4) {
                        let b = at(&mono, from + i);
                        dot += at(&mono, natural + i) * b;
                        energy += b * b;
                    }
                    dot / energy.sqrt()
                };
                let mut best = (score(ideal), ideal);
                for d in (-search..=search).step_by(2) {
                    let s = score(ideal + d);
                    if s > best.0 {
                        best = (s, ideal + d);
                    }
                }
                best.1
            }
            _ => ideal,
        };
        for (i, w) in window.iter().enumerate() {
            let out = start + i as isize;
            if out >= 0 && (out as usize) < frames {
                left[out as usize] += at(&data.left, from + i as isize) * w;
                right[out as usize] += at(&data.right, from + i as isize) * w;
            }
        }
        previous = Some(from);
        start += hop as isize;
    }
    AudioData::from_channels(data.sample_rate, left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 8000;

    fn audio(f: impl Fn(usize) -> f32) -> AudioData {
        let v: Vec<f32> = (0..SR as usize).map(f).collect();
        AudioData::from_channels(SR, v.clone(), v)
    }

    /// Half a second of the source spread over three quarters.
    const STRETCH: [(f64, f64); 3] = [(0.0, 0.0), (0.75, 0.5), (1.0, 1.0)];

    #[test]
    fn unmoved_audio_is_unchanged() {
        let a = audio(|i| ((i * 31 % 97) as f32 / 97.0) - 0.5);
        let b = warp(&a, &[(0.0, 0.0), (0.25, 0.25), (1.0, 1.0)]);
        assert_eq!(b.frames(), a.frames());
        assert!(a.left.iter().zip(&b.left).all(|(x, y)| (x - y).abs() < 1e-5));
    }

    #[test]
    fn stretching_keeps_the_pitch() {
        let a = audio(|i| (std::f32::consts::TAU * 440.0 * i as f32 / SR as f32).sin());
        let b = warp(&a, &STRETCH);
        // 440 Hz crosses zero upwards 440 times a second
        let part = &b.left[SR as usize / 10..SR as usize * 6 / 10];
        let rising = part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((212..=228).contains(&rising), "{rising}");
        // and keeps its level
        let peak = part.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!((0.9..1.1).contains(&peak), "{peak}");
    }

    #[test]
    fn compression_keeps_an_attack_at_a_marker_between_hops() {
        let mut a = audio(|i| if (4000..4040).contains(&i) { 1.0 } else { 0.0 });
        a.right[4000..4040].fill(-0.5);
        // The attack moves to 250 ms, between the windows centred at 240 and 260 ms.
        let anchors = [(0.0, 0.0), (0.125, 0.125), (0.25, 0.5), (0.375, 0.875), (1.0, 1.0)];
        let b = warp(&a, &anchors);
        assert!((b.left[2000] - 1.0).abs() < 1e-5);
        assert!((b.right[2000] + 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_material_at_a_marker_moves_with_it() {
        let a = audio(|i| if (4000..4040).contains(&i) { 1.0 } else { 0.0 });
        let b = warp(&a, &STRETCH);
        let loudest = (0..b.frames())
            .max_by(|&x, &y| b.left[x].abs().total_cmp(&b.left[y].abs()))
            .unwrap();
        let time = loudest as f64 / SR as f64;
        assert!((time - 0.75).abs() < 0.015, "{time}");
    }
}
