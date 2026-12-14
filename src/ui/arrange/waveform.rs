//! The playhead moves every frame; the waveform usually doesn't. Keep just the
//! last visible mesh per event, not a copy of the recording or a history of zooms.

use super::view::View;
use crate::audio::media::AudioData;
use crate::model::session::{Clip, ClipId};
use egui::epaint::{TessellationOptions, Tessellator};
use egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke};
use std::sync::{Arc, Weak};

#[derive(PartialEq)]
struct Waveform {
    content: Rect,
    lanes: Rect,
    scroll: f64,
    ppb: f32,
    start: f64,
    offset_sec: f64,
    bpm: f32,
    gain_db: f32,
    ink: Color32,
    clip_rect: Rect,
    scale: f32,
    options: TessellationOptions,
}

// Entries not drawn again are evicted by egui on the next frame. A weak
// reference distinguishes a new recording or bend render at the same path.
type Waves = egui::cache::FramePublisher<ClipId, (Waveform, Weak<AudioData>, Arc<Mesh>)>;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    p: &Painter,
    view: &View,
    content: Rect,
    c: &Clip,
    offset_sec: f64,
    bpm: f32,
    ink: Color32,
    data: &Arc<AudioData>,
) {
    let wave = Waveform {
        content,
        lanes: view.lanes,
        scroll: view.scroll,
        ppb: view.ppb,
        start: c.start,
        offset_sec,
        bpm,
        gain_db: c.gain_db,
        ink,
        clip_rect: p.clip_rect(),
        scale: p.pixels_per_point(),
        options: p.ctx().tessellation_options(|o| *o),
    };
    let source = Arc::downgrade(data);
    let cached = p.ctx().memory_mut(|m| {
        let (old, audio, mesh) = m.caches.cache::<Waves>().get(&c.id)?;
        (*old == wave && audio.ptr_eq(&source)).then(|| Arc::clone(mesh))
    });
    let mesh = cached.unwrap_or_else(|| Arc::new(wave.mesh(view, data)));
    p.ctx().memory_mut(|m| {
        m.caches
            .cache::<Waves>()
            .set(c.id, (wave, source, Arc::clone(&mesh)));
    });
    if !mesh.is_empty() {
        p.add(mesh);
    }
}

impl Waveform {
    fn mesh(&self, view: &View, data: &AudioData) -> Mesh {
        let x0 = self.content.left().max(self.lanes.left()).floor() as i32;
        let x1 = self.content.right().min(self.lanes.right()).ceil() as i32;
        let cy = self.content.center().y;
        let half = self.content.height() * 0.5 - 1.0;
        let sr = data.sample_rate as f64;
        let to_frame = |b: f64| ((b - self.start) * 60.0 / self.bpm as f64 + self.offset_sec) * sr;
        let gain = 10.0_f32.powf(self.gain_db / 20.0);
        // Use egui's own line rasterization (pixel rounding and feathering).
        // Lines don't use the font atlas or the prepared discs.
        let mut tess = Tessellator::new(self.scale, self.options, [0; 2], Vec::new());
        tess.set_clip_rect(self.clip_rect);
        let mut mesh = Mesh::default();
        for x in x0..x1 {
            let f0 = to_frame(view.beat_at(x as f32));
            let f1 = to_frame(view.beat_at(x as f32 + 1.0));
            let (lo, hi) = data.peak_range(f0, f1);
            if hi - lo < 1e-4 {
                continue;
            }
            let (lo, hi) = ((lo * gain).clamp(-1.0, 1.0), (hi * gain).clamp(-1.0, 1.0));
            tess.tessellate_line_segment(
                [
                    Pos2::new(x as f32 + 0.5, cy - hi * half),
                    Pos2::new(x as f32 + 0.5, cy - lo * half + 0.5),
                ],
                Stroke::new(1.0_f32, self.ink),
                &mut mesh,
            );
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::ClipContent;
    use crate::ui::arrange::view::Rows;

    #[test]
    fn reuse_only_while_the_source_and_view_are_unchanged() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(100.0, 40.0));
        let rows = Rows::new(vec![0], 40.0, |_| 0);
        let clip = Clip::new(
            1,
            "take",
            ClipContent::Audio {
                path: "a.wav".into(),
                offset_sec: 0.0,
            },
        );
        let draw = |source: &Arc<AudioData>, scroll, offset| {
            let out = ctx.run(Default::default(), |ctx| {
                let p = ctx.layer_painter(egui::LayerId::background());
                let view = View::new(rect, &rows, 100.0, scroll, 0.0, 40.0);
                paint(
                    &p,
                    &view,
                    rect,
                    &clip,
                    offset,
                    120.0,
                    Color32::WHITE,
                    source,
                );
            });
            out.shapes
                .into_iter()
                .find_map(|s| match s.shape {
                    egui::Shape::Mesh(m) => Some(m),
                    _ => None,
                })
                .unwrap()
        };
        let signal = |v| Arc::new(AudioData::from_channels(1000, vec![v; 1000], vec![v; 1000]));
        let a = signal(0.3);
        let first = draw(&a, 0.0, 0.0);
        assert!(Arc::ptr_eq(&first, &draw(&a, 0.0, 0.0)));
        let moved = draw(&a, 0.1, 0.0);
        assert!(!Arc::ptr_eq(&first, &moved));
        let slipped = draw(&a, 0.1, 0.1);
        assert!(!Arc::ptr_eq(&moved, &slipped));
        let b = signal(0.6);
        assert_ne!(slipped.vertices, draw(&b, 0.1, 0.1).vertices);
    }
}
