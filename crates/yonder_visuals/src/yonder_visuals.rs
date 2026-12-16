//! Data-only vector artwork shared by the explainer and the native player.
//! Coordinates are absolute on a 320 × 180 stage, with y increasing downwards.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Illustration {
    pub alt: String,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    #[serde(default)]
    pub origin: [f32; 2],
    pub paths: Vec<Shape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<Frame>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    // Absolute move, then lines, quadratic or cubic Béziers. No SVG markup.
    pub points: Vec<Vec<f32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    #[serde(default = "one")]
    pub width: f32,
}

fn one() -> f32 {
    1.
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default)]
    pub rotation: f32,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default = "one")]
    pub opacity: f32,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            offset: [0.; 2],
            rotation: 0.,
            scale: 1.,
            opacity: 1.,
        }
    }
}

impl Layer {
    pub fn frame(&self, step: usize, fraction: f32) -> Frame {
        let at = |index| {
            self.frames
                .get(index)
                .or(self.frames.last())
                .copied()
                .unwrap_or_default()
        };
        let from = at(step.saturating_sub(1));
        let to = at(step);
        let mix = |a: f32, b: f32| a + (b - a) * fraction.clamp(0., 1.);
        Frame {
            offset: [
                mix(from.offset[0], to.offset[0]),
                mix(from.offset[1], to.offset[1]),
            ],
            rotation: mix(from.rotation, to.rotation),
            scale: mix(from.scale, to.scale),
            opacity: mix(from.opacity, to.opacity),
        }
    }
}

impl Illustration {
    pub fn validate(&self, steps: usize) -> Result<()> {
        ensure!(
            (1..=180).contains(&self.alt.trim().chars().count()),
            "describe the picture in 1 to 180 characters"
        );
        ensure!(
            (1..=16).contains(&self.layers.len()),
            "use 1 to 16 illustration layers"
        );
        let bounded = |values: &[f32]| values.iter().all(|v| v.abs() <= 640.);
        let mut commands = 0;
        let mut visible = false;
        for layer in &self.layers {
            ensure!(bounded(&layer.origin), "keep the origin within ±640");
            ensure!(
                layer.frames.len() <= steps,
                "use at most one frame per narrated step"
            );
            visible |=
                layer.frames.is_empty() || layer.frames.iter().any(|frame| frame.opacity > 0.);
            for frame in &layer.frames {
                ensure!(
                    bounded(&frame.offset)
                        && frame.rotation.abs() <= 360.
                        && (0.05..=5.).contains(&frame.scale)
                        && (0.0..=1.).contains(&frame.opacity),
                    "check frame offset, rotation, scale (0.05–5) and opacity (0–1)"
                );
            }
            ensure!(
                (1..=32).contains(&layer.paths.len()),
                "give each layer 1 to 32 paths"
            );
            for path in &layer.paths {
                ensure!(
                    path.fill.is_some() || path.stroke.is_some(),
                    "each path needs a fill or stroke"
                );
                for color in path.fill.iter().chain(&path.stroke) {
                    ensure!(
                        color.len() == 7
                            && color.starts_with('#')
                            && color.bytes().skip(1).all(|b| b.is_ascii_hexdigit()),
                        "use #RRGGBB colors"
                    );
                }
                ensure!(
                    (0.1..=16.).contains(&path.width),
                    "stroke width must be 0.1 to 16"
                );
                commands += path.points.len();
                ensure!(commands <= 512, "use at most 512 path commands per picture");
                ensure!(
                    (2..=64).contains(&path.points.len())
                        && path.points.first().is_some_and(|p| p.len() == 2),
                    "start each path with [x,y], then give 1 to 63 segments"
                );
                ensure!(
                    path.points
                        .iter()
                        .all(|p| matches!(p.len(), 2 | 4 | 6) && bounded(p)),
                    "use 2, 4 or 6 coordinates per segment within ±640"
                );
                ensure!(
                    path.stroke.is_some()
                        || path.points.len() > 2
                        || path.points.last().is_some_and(|p| p.len() > 2),
                    "a straight line needs a stroke"
                );
            }
        }
        ensure!(visible, "at least one layer must be visible");
        Ok(())
    }
}
