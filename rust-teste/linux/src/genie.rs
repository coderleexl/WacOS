//! Platform-neutral port of WacOS's default DirectComposition Genie effect.
//!
//! Source: `../../shell/src/genio.rs::{strip_at,curve,comp_start,half,row_avg}`
//! and its `T_END`/`T_SETTLE` lifecycle. Original WacOS copyright and repository
//! LICENSE apply. This is the 20-knot projective-strip implementation, not the
//! older rectangular DWM-thumbnail fallback or the separate open/close effect.
//!
//! Geometry is in physical screen pixels. Captures and generated textures are
//! top-left-origin, **premultiplied RGBA8**. Drawing must preserve projective UVs,
//! draw levels and strips in reverse index order, average before regular within
//! each strip, and apply global opacity once to the composed result.

use crate::motion::ease;
use std::fmt;

pub const GENIE_DURATION_MS: f64 = 580.0;
pub const GENIE_END_MS: f64 = 600.0;
pub const GENIE_RESTORE_SETTLE_MS: f64 = 320.0;
pub const GENIE_KNOTS: usize = 20;
pub const GENIE_MAX_LEVELS: usize = 6;
const DURATION_SECONDS: f32 = 0.58;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectPx {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectPx {
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    fn valid(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|v| v.is_finite())
            && self.width().is_finite()
            && self.height().is_finite()
            && self.width() > 0.0
            && self.height() > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenieDirection {
    Minimize,
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GenieGeometry {
    pub window: RectPx,
    pub dock_slot: RectPx,
    pub overlay_origin: [f32; 2],
    pub capture_size: [u32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GenieError {
    InvalidGeometry,
    InvalidCaptureSize,
    InvalidSnapshotLength { expected: usize, actual: usize },
    InvalidTimestamp,
}

impl fmt::Display for GenieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGeometry => f.write_str("Genie rectangles must be finite and nonempty"),
            Self::InvalidCaptureSize => f.write_str("Genie capture dimensions must be 4..=16384"),
            Self::InvalidSnapshotLength { expected, actual } => {
                write!(
                    f,
                    "Genie RGBA snapshot has {actual} bytes; expected {expected}"
                )
            }
            Self::InvalidTimestamp => f.write_str("Genie timestamp must be finite"),
        }
    }
}

impl std::error::Error for GenieError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenieLevel {
    pub size: [u32; 2],
    pub strip_count: u32,
}

/// Original matrix order: m11, m21, m41, m22, m24, m42, m44.
/// Given a point in this level's source pixels:
/// X=(m11*x+m21*y+m41)/(m24*y+m44),
/// Y=(m22*y+m42)/(m24*y+m44), relative to `overlay_origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GenieTransform {
    pub coefficients: [f32; 7],
}

impl GenieTransform {
    pub fn project(self, point: [f32; 2]) -> [f32; 2] {
        let [a, b, c, d, e, f, g] = self.coefficients;
        let [x, y] = point;
        let denominator = e * y + g;
        [(a * x + b * y + c) / denominator, (d * y + f) / denominator]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenieStripFrame {
    /// Source-pixel clip, including the original one-row overlap except at the
    /// final strip. Texture coordinates are obtained by dividing by level size.
    pub clip: RectPx,
    pub transform: GenieTransform,
    pub regular_opacity: f32,
    /// Zero if the original did not create an average visual for this strip.
    pub average_opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenieLevelFrame {
    pub level: usize,
    pub strips: Vec<GenieStripFrame>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenieFrame {
    pub levels: Vec<GenieLevelFrame>,
    pub global_opacity: f32,
    /// Geometry is at its final knot. Keep the snapshot until the lifecycle
    /// emits ReleaseSnapshot: 600 ms minimum, or restore's additional settle.
    pub geometry_finished: bool,
}

#[derive(Clone, Copy, Debug)]
struct Cubic {
    coefficients: [f32; 4],
}

#[derive(Clone, Debug)]
struct Curve {
    segments: [Cubic; GENIE_KNOTS - 1],
    last: f32,
}

impl Curve {
    fn new(values: [f32; GENIE_KNOTS]) -> Self {
        // genio.rs::curve: one-sided endpoint slopes, centered interior slopes.
        let dt = DURATION_SECONDS / (GENIE_KNOTS - 1) as f32;
        let slope = |i: usize| {
            if i == 0 {
                (values[1] - values[0]) / dt
            } else if i == GENIE_KNOTS - 1 {
                (values[i] - values[i - 1]) / dt
            } else {
                (values[i + 1] - values[i - 1]) / (2.0 * dt)
            }
        };
        let segments = std::array::from_fn(|i| {
            let (p0, p1, m0, m1) = (values[i], values[i + 1], slope(i), slope(i + 1));
            let d = (p1 - p0) / dt;
            Cubic {
                coefficients: [
                    p0,
                    m0,
                    (3.0 * d - 2.0 * m0 - m1) / dt,
                    (m0 + m1 - 2.0 * d) / (dt * dt),
                ],
            }
        });
        Self {
            segments,
            last: values[GENIE_KNOTS - 1],
        }
    }

    fn sample(&self, seconds: f64) -> f32 {
        if seconds >= f64::from(DURATION_SECONDS) {
            return self.last;
        }
        let seconds = seconds.max(0.0);
        let dt = DURATION_SECONDS / (GENIE_KNOTS - 1) as f32;
        let i = ((seconds / f64::from(dt)) as usize).min(GENIE_KNOTS - 2);
        let t = (seconds - i as f64 * f64::from(dt)) as f32;
        let [a, b, c, d] = self.segments[i].coefficients;
        a + t * (b + t * (c + t * d))
    }
}

#[derive(Clone, Debug)]
struct StripPlan {
    clip: RectPx,
    matrix: [Curve; 7],
    regular: Option<Curve>,
    average: Option<Curve>,
}

#[derive(Clone, Debug)]
pub struct GeniePlan {
    geometry: GenieGeometry,
    direction: GenieDirection,
    levels: Vec<GenieLevel>,
    strips: Vec<Vec<StripPlan>>,
    opacity: Curve,
}

fn smooth(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn edge(geometry: &GenieGeometry, p: f32, v: f32) -> [f32; 3] {
    let (window, slot) = (geometry.window, geometry.dock_slot);
    let funnel = smooth(0.0, 0.35, p);
    let k = smooth(0.05 + (1.0 - v) * 0.35, 1.0, p);
    let y = window.top
        + v * window.height()
        + ((slot.top + v * slot.height()) - (window.top + v * window.height())) * k;
    let cc = if slot.top - window.top > 1.0 {
        smooth(window.top, slot.top, y)
    } else {
        1.0
    };
    let k = cc * funnel;
    [
        window.left + (slot.left - window.left) * k,
        window.right + (slot.right - window.right) * k,
        y,
    ]
}

impl GeniePlan {
    pub fn new(geometry: GenieGeometry, direction: GenieDirection) -> Result<Self, GenieError> {
        if !geometry.window.valid()
            || !geometry.dock_slot.valid()
            || !geometry.overlay_origin.iter().all(|v| v.is_finite())
        {
            return Err(GenieError::InvalidGeometry);
        }
        if !geometry
            .capture_size
            .iter()
            .all(|v| (4..=16384).contains(v))
        {
            return Err(GenieError::InvalidCaptureSize);
        }
        let n0 = ((geometry.window.height() / 6.0).floor() as u32).clamp(24, 110);
        let mut levels = Vec::new();
        let [mut width, height] = geometry.capture_size;
        for index in 0..GENIE_MAX_LEVELS {
            levels.push(GenieLevel {
                size: [width, height],
                strip_count: if index == 0 {
                    n0
                } else {
                    10.max((n0 as f32 * 0.55_f32.powi(index as i32)).round() as u32)
                },
            });
            if width < 24 {
                break;
            }
            width = width.div_ceil(2).max(1);
        }
        let progress: [f32; GENIE_KNOTS] = std::array::from_fn(|i| {
            let e = ease(i as f32 / (GENIE_KNOTS - 1) as f32);
            match direction {
                GenieDirection::Minimize => e,
                GenieDirection::Restore => 1.0 - e,
            }
        });
        let strips = levels
            .iter()
            .enumerate()
            .map(|(level_index, level)| {
                let [width, height] = level.size.map(|n| n as f32);
                (0..level.strip_count)
                    .map(|i| {
                        let (v0, v1) = (
                            i as f32 / level.strip_count as f32,
                            (i + 1) as f32 / level.strip_count as f32,
                        );
                        let (top, bottom) = (v0 * height, v1 * height);
                        let bh = bottom - top;
                        let mut matrix = [[0.0; GENIE_KNOTS]; 7];
                        let (mut regular, mut average) = ([0.0; GENIE_KNOTS], [0.0; GENIE_KNOTS]);
                        let mut low = false;
                        for (k, &p) in progress.iter().enumerate() {
                            let [l0, r0, ya] = edge(&geometry, p, v0);
                            let [l1, r1, yb] = edge(&geometry, p, v1);
                            let [ox, oy] = geometry.overlay_origin;
                            let (l0, r0, l1, r1, ya, yb) =
                                (l0 - ox, r0 - ox, l1 - ox, r1 - ox, ya - oy, yb - oy);
                            let w1 = (r1 - l1).max(0.05);
                            let w0 = (r0 - l0).max(0.3 * w1);
                            let hh = (w0 - w1) / w1;
                            let (a, b, e) = (w0, l1 - l0 + hh * l1, yb - ya + hh * yb);
                            let values = [
                                a / width,
                                b / bh,
                                l0 - b * top / bh,
                                e / bh,
                                hh / bh,
                                ya - e * top / bh,
                                1.0 - hh * top / bh,
                            ];
                            for j in 0..7 {
                                matrix[j][k] = values[j];
                            }
                            let sx = (w0 + w1) / 2.0 / width;
                            let sy = ((yb - ya) / bh).max(0.0);
                            average[k] = if level_index + 1 < levels.len() {
                                smooth(0.5, 0.65, sx)
                            } else {
                                1.0
                            };
                            regular[k] = average[k] * smooth(0.3, 0.5, sy);
                            low |= sy < 0.5;
                        }
                        let fades = regular.iter().any(|v| *v < 0.999);
                        let fades_average = average.iter().any(|v| *v < 0.999);
                        StripPlan {
                            clip: RectPx {
                                left: 0.0,
                                top,
                                right: width,
                                bottom: if i + 1 < level.strip_count {
                                    height.min(bottom + 1.0)
                                } else {
                                    bottom
                                },
                            },
                            matrix: matrix.map(Curve::new),
                            regular: fades.then(|| Curve::new(regular)),
                            average: low.then(|| {
                                Curve::new(if fades_average {
                                    average
                                } else {
                                    [1.0; GENIE_KNOTS]
                                })
                            }),
                        }
                    })
                    .collect()
            })
            .collect();
        Ok(Self {
            geometry,
            direction,
            levels,
            strips,
            opacity: Curve::new(progress.map(|p| 1.0 - smooth(0.75, 1.0, p))),
        })
    }

    pub fn geometry(&self) -> GenieGeometry {
        self.geometry
    }

    pub fn direction(&self) -> GenieDirection {
        self.direction
    }

    pub fn levels(&self) -> &[GenieLevel] {
        &self.levels
    }

    pub fn sample(&self, elapsed_ms: f64) -> GenieFrame {
        // Clock inputs are monotonic elapsed times. Keep invalid input at the
        // first frame rather than propagating NaN into a GPU transform.
        let elapsed_ms = if elapsed_ms.is_nan() {
            0.0
        } else {
            elapsed_ms.max(0.0)
        };
        let seconds = elapsed_ms / 1000.0;
        GenieFrame {
            levels: self
                .strips
                .iter()
                .enumerate()
                .map(|(level, strips)| GenieLevelFrame {
                    level,
                    strips: strips
                        .iter()
                        .map(|strip| GenieStripFrame {
                            clip: strip.clip,
                            transform: GenieTransform {
                                coefficients: std::array::from_fn(|i| {
                                    strip.matrix[i].sample(seconds)
                                }),
                            },
                            regular_opacity: strip
                                .regular
                                .as_ref()
                                .map_or(1.0, |c| c.sample(seconds)),
                            average_opacity: strip
                                .average
                                .as_ref()
                                .map_or(0.0, |c| c.sample(seconds)),
                        })
                        .collect(),
                })
                .collect(),
            global_opacity: self.opacity.sample(seconds),
            geometry_finished: elapsed_ms >= GENIE_DURATION_MS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenieTextureLevel {
    pub size: [u32; 2],
    pub strip_count: u32,
    pub rgba: Vec<u8>,
    pub averaged_rgba: Vec<u8>,
}

/// The original half() averages pairs horizontally only, rounding each byte up;
/// an odd final column is paired with itself. Alpha receives the same treatment.
fn half_width(input: &[u8], size: [u32; 2]) -> Vec<u8> {
    let [width, height] = size.map(|v| v as usize);
    let next_width = width.div_ceil(2);
    let mut output = vec![0; next_width * height * 4];
    for y in 0..height {
        for x in 0..next_width {
            for c in 0..4 {
                let a = input[(y * width + 2 * x) * 4 + c] as u16;
                let b = input[(y * width + (2 * x + 1).min(width - 1)) * 4 + c] as u16;
                output[(y * next_width + x) * 4 + c] = (a + b).div_ceil(2) as u8;
            }
        }
    }
    output
}

fn row_average(input: &[u8], size: [u32; 2], count: u32) -> Vec<u8> {
    let [width, height] = size.map(|v| v as usize);
    let row_len = width * 4;
    let mut output = vec![0; input.len()];
    let mut acc = vec![0_u32; row_len];
    let mut y0 = 0;
    for i in 0..count {
        if y0 >= height {
            break;
        }
        let y1 = if i + 1 < count {
            height.min(((i + 1) as f32 * height as f32 / count as f32 + 0.5).floor() as usize)
        } else {
            height
        };
        if y1 <= y0 {
            continue;
        }
        acc.fill(0);
        for y in y0..y1 {
            for (a, value) in acc.iter_mut().zip(&input[y * row_len..(y + 1) * row_len]) {
                *a += u32::from(*value);
            }
        }
        let rows = (y1 - y0) as u32;
        for (dest, total) in output[y0 * row_len..(y0 + 1) * row_len]
            .iter_mut()
            .zip(&acc)
        {
            *dest = ((total + rows / 2) / rows) as u8;
        }
        for y in y0 + 1..y1 {
            output.copy_within(y0 * row_len..(y0 + 1) * row_len, y * row_len);
        }
        y0 = y1;
    }
    output
}

/// Build the exact width-only levels and per-strip row-average companions.
/// The caller supplies the already-cropped, premultiplied snapshot; this routine
/// neither recaptures a window nor changes corner alpha/color-space semantics.
pub fn prepare_genie_levels(
    plan: &GeniePlan,
    premultiplied_rgba: &[u8],
) -> Result<Vec<GenieTextureLevel>, GenieError> {
    let [w, h] = plan.geometry.capture_size;
    let expected = w as usize * h as usize * 4;
    if premultiplied_rgba.len() != expected {
        return Err(GenieError::InvalidSnapshotLength {
            expected,
            actual: premultiplied_rgba.len(),
        });
    }
    let mut output: Vec<GenieTextureLevel> = Vec::with_capacity(plan.levels.len());
    for (i, level) in plan.levels.iter().enumerate() {
        let rgba = if i == 0 {
            premultiplied_rgba.to_vec()
        } else {
            half_width(&output[i - 1].rgba, output[i - 1].size)
        };
        let averaged_rgba = row_average(&rgba, level.size, level.strip_count);
        output.push(GenieTextureLevel {
            size: level.size,
            strip_count: level.strip_count,
            rgba,
            averaged_rgba,
        });
    }
    Ok(output)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeniePhase {
    Animating,
    /// Geometry has finished at 580 ms; source T_END fires at 600 ms.
    AwaitingEnd,
    RestoreSettle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenieRun {
    pub window_id: u64,
    pub generation: u64,
    pub direction: GenieDirection,
    pub started_ms: f64,
    pub phase: GeniePhase,
    restored_at: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenieEvent {
    /// Backend validates the target still exists, restores/focuses it and
    /// requests real frame/content redraw while retaining the snapshot above.
    RestoreWindow {
        window_id: u64,
    },
    /// Release this generation's snapshot, visuals and pending texture work.
    ReleaseSnapshot {
        window_id: u64,
        generation: u64,
    },
    RefreshDock,
}

/// Source default-engine lifecycle: globally one animation, no reversal blend.
/// Callers must execute events returned by start before presenting the new plan.
#[derive(Default, Debug)]
pub struct GenieLifecycle {
    active: Option<GenieRun>,
    generation: u64,
    last_ms: f64,
}

impl GenieLifecycle {
    pub fn active(&self) -> Option<&GenieRun> {
        self.active.as_ref()
    }

    pub fn start(
        &mut self,
        window_id: u64,
        direction: GenieDirection,
        now_ms: f64,
    ) -> Result<Vec<GenieEvent>, GenieError> {
        if !now_ms.is_finite() {
            return Err(GenieError::InvalidTimestamp);
        }
        let events = self.cancel();
        self.generation = self.generation.wrapping_add(1);
        self.last_ms = now_ms;
        self.active = Some(GenieRun {
            window_id,
            generation: self.generation,
            direction,
            started_ms: now_ms,
            phase: GeniePhase::Animating,
            restored_at: None,
        });
        Ok(events)
    }

    pub fn update(&mut self, now_ms: f64) -> Vec<GenieEvent> {
        if !now_ms.is_finite() {
            return Vec::new();
        }
        let now_ms = now_ms.max(self.last_ms);
        self.last_ms = now_ms;
        let Some(run) = &mut self.active else {
            return Vec::new();
        };
        if let Some(restored_at) = run.restored_at {
            return if now_ms - restored_at >= GENIE_RESTORE_SETTLE_MS {
                self.cancel()
            } else {
                Vec::new()
            };
        }
        let elapsed = now_ms - run.started_ms;
        if elapsed < GENIE_END_MS {
            run.phase = if elapsed >= GENIE_DURATION_MS {
                GeniePhase::AwaitingEnd
            } else {
                GeniePhase::Animating
            };
            return Vec::new();
        }
        if run.direction == GenieDirection::Minimize {
            return self.cancel();
        }
        // The source starts T_SETTLE when restoration actually occurs, not at
        // an assumed original deadline. A late callback still gets 320 ms.
        run.restored_at = Some(now_ms);
        run.phase = GeniePhase::RestoreSettle;
        vec![GenieEvent::RestoreWindow {
            window_id: run.window_id,
        }]
    }

    pub fn cancel(&mut self) -> Vec<GenieEvent> {
        let Some(run) = self.active.take() else {
            return Vec::new();
        };
        let mut events = vec![GenieEvent::ReleaseSnapshot {
            window_id: run.window_id,
            generation: run.generation,
        }];
        // finish_comp clears old visuals before end_common restores a target
        // whose restore was interrupted before real_back.
        if run.direction == GenieDirection::Restore && run.restored_at.is_none() {
            events.push(GenieEvent::RestoreWindow {
                window_id: run.window_id,
            });
        }
        events.push(GenieEvent::RefreshDock);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geometry() -> GenieGeometry {
        GenieGeometry {
            window: RectPx {
                left: 100.0,
                top: 80.0,
                right: 900.0,
                bottom: 680.0,
            },
            dock_slot: RectPx {
                left: 940.0,
                top: 736.0,
                right: 988.0,
                bottom: 784.0,
            },
            overlay_origin: [0.0, 0.0],
            capture_size: [800, 600],
        }
    }

    fn close(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} != {expected}, tolerance {tolerance}"
        );
    }

    #[test]
    fn endpoints_cover_window_and_slot_at_every_level() {
        let mut geo = geometry();
        geo.overlay_origin = [-1920.0, -200.0];
        for direction in [GenieDirection::Minimize, GenieDirection::Restore] {
            let plan = GeniePlan::new(geo, direction).unwrap();
            for elapsed in [0.0, 580.0, 920.0] {
                let at_slot = (direction == GenieDirection::Minimize) == (elapsed > 0.0);
                let target = if at_slot { geo.dock_slot } else { geo.window };
                let frame = plan.sample(elapsed);
                close(
                    frame.global_opacity,
                    if at_slot { 0.0 } else { 1.0 },
                    0.00001,
                );
                for (spec, level) in plan.levels().iter().zip(&frame.levels) {
                    for (i, strip) in level.strips.iter().enumerate() {
                        for (x, side) in [(0.0, target.left), (spec.size[0] as f32, target.right)] {
                            for edge_index in [i, i + 1] {
                                let v = edge_index as f32 / spec.strip_count as f32;
                                let xy = strip.transform.project([x, v * spec.size[1] as f32]);
                                close(xy[0], side - geo.overlay_origin[0], 0.003);
                                close(
                                    xy[1],
                                    target.top + v * target.height() - geo.overlay_origin[1],
                                    0.003,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn independent_midpoint_coordinates_and_projective_center() {
        // Independent f64 reference: bisection inversion of Bezier, homogeneous
        // corner mapping, and Hermite basis functions (not this port's cubic
        // coefficient evaluator). Points are at 290 ms, between knots 9 and 10.
        // The source's f32 Newton stopping rule permits small subpixel errors.
        let plan = GeniePlan::new(geometry(), GenieDirection::Minimize).unwrap();
        let frame = plan.sample(290.0);
        close(frame.global_opacity, 0.885_673_5, 0.0004);
        for (index, points) in [
            (
                10,
                [
                    [849.5897, 602.4253],
                    [978.52844, 602.4253],
                    [853.353, 605.4643],
                    [978.92267, 605.4643],
                    [915.11224, 603.9649],
                ],
            ),
            (
                75,
                [
                    [940.1853, 739.7154],
                    [988.0194, 739.7154],
                    [940.1894, 741.1792],
                    [988.01984, 741.1792],
                    [964.1035, 740.4473],
                ],
            ),
        ] {
            let strip = &frame.levels[0].strips[index];
            let y = index as f32 * 6.0;
            for (source, expected) in [
                [0.0, y],
                [800.0, y],
                [0.0, y + 6.0],
                [800.0, y + 6.0],
                [400.0, y + 3.0],
            ]
            .into_iter()
            .zip(points)
            {
                let point = strip.transform.project(source);
                close(point[0], expected[0], 0.025);
                close(point[1], expected[1], 0.025);
            }
        }
    }

    #[test]
    fn hermite_keeps_source_endpoint_slopes_and_exact_linear_segments() {
        let dt = f64::from(DURATION_SECONDS / 19.0);
        let quadratic = Curve::new(std::array::from_fn(|i| (i * i) as f32));
        // For samples of x², centered interior slopes are exact; one-sided
        // endpoint slopes produce .375, deliberately not analytic .25.
        close(quadratic.sample(0.5 * dt), 0.375, 0.00001);
        close(quadratic.sample(8.5 * dt), 72.25, 0.0001);
        close(quadratic.sample(18.5 * dt), 342.375, 0.0001);
        let linear = Curve::new(std::array::from_fn(|i| 2.0 * i as f32 - 3.0));
        for i in 0..190 {
            let knot = i as f64 / 10.0;
            close(linear.sample(knot * dt), (2.0 * knot - 3.0) as f32, 0.00001);
        }
    }

    #[test]
    fn knots_join_adjacent_trapezoids_and_overlap_one_source_row() {
        let plan = GeniePlan::new(geometry(), GenieDirection::Minimize).unwrap();
        let dt = f64::from(DURATION_SECONDS / 19.0) * 1000.0;
        for knot in 0..20 {
            let frame = plan.sample(knot as f64 * dt);
            for (spec, level) in plan.levels().iter().zip(&frame.levels) {
                for (index, pair) in level.strips.windows(2).enumerate() {
                    let y = (index + 1) as f32 / spec.strip_count as f32 * spec.size[1] as f32;
                    close(
                        pair[0].clip.bottom,
                        (y + 1.0).min(spec.size[1] as f32),
                        0.0001,
                    );
                    for x in [0.0, spec.size[0] as f32] {
                        let a = pair[0].transform.project([x, y]);
                        let b = pair[1].transform.project([x, y]);
                        close(a[0], b[0], 0.004);
                        close(a[1], b[1], 0.004);
                    }
                }
            }
        }
    }

    #[test]
    fn sampling_does_not_depend_on_frame_rate_or_call_order() {
        let plan = GeniePlan::new(geometry(), GenieDirection::Restore).unwrap();
        let reference = plan.sample(347.0);
        for step in [1000.0 / 30.0, 1000.0 / 60.0, 1000.0 / 144.0] {
            let mut t = 0.0;
            while t < 347.0 {
                let _ = plan.sample(t);
                t += step;
            }
            assert_eq!(plan.sample(347.0), reference);
        }
        let _ = plan.sample(920.0);
        assert_eq!(plan.sample(347.0), reference);
        assert_eq!(plan.sample(-1.0), plan.sample(0.0));
        assert_eq!(plan.sample(f64::NAN), plan.sample(0.0));
    }

    #[test]
    fn target_on_upper_monitor_preserves_source_fold_and_average_layer() {
        let mut geo = geometry();
        geo.dock_slot = RectPx {
            left: 600.0,
            top: -1000.0,
            right: 648.0,
            bottom: -952.0,
        };
        let plan = GeniePlan::new(geo, GenieDirection::Minimize).unwrap();
        // Source y(v) can reverse locally for a target on a much higher
        // monitor. Only regular's sy is clamped; row-average remains visible.
        // Do not "fix" this by clamping geometry or requiring positive winding.
        let frame = plan.sample(250.0);
        assert!(frame.global_opacity > 0.5);
        assert!(frame.levels.iter().flat_map(|l| &l.strips).any(|s| {
            let top = s.transform.project([0.0, s.clip.top]);
            let bottom = s.transform.project([0.0, s.clip.bottom]);
            bottom[1] < top[1] && s.average_opacity > 0.5
        }));
    }

    #[test]
    fn horizontal_half_preserves_height_alpha_and_odd_column() {
        let input = [
            0, 0, 0, 0, 1, 2, 3, 4, 10, 20, 30, 40, 11, 21, 31, 41, 80, 90, 100, 110, 2, 4, 6, 8,
            4, 6, 8, 10, 20, 40, 60, 80, 22, 42, 62, 82, 90, 100, 110, 120,
        ];
        assert_eq!(
            half_width(&input, [5, 2]),
            [
                1, 1, 2, 2, 11, 21, 31, 41, 80, 90, 100, 110, 3, 5, 7, 9, 21, 41, 61, 81, 90, 100,
                110, 120,
            ]
        );
    }

    #[test]
    fn row_average_uses_rounded_strip_boundaries_and_all_rgba_channels() {
        let input = [
            0, 0, 0, 0, 2, 4, 6, 8, 4, 8, 12, 16, 8, 16, 24, 32, 10, 20, 30, 40,
        ];
        assert_eq!(
            row_average(&input, [1, 5], 2),
            [2, 4, 6, 8, 2, 4, 6, 8, 2, 4, 6, 8, 9, 18, 27, 36, 9, 18, 27, 36,]
        );
        // More strips than source rows must neither divide by zero nor leave
        // transparent holes: each nonempty group contains one source row.
        assert_eq!(row_average(&input, [1, 5], 24), input);
    }

    #[test]
    fn texture_levels_stop_after_sub24_width_and_preserve_premultiplication() {
        let mut geo = geometry();
        geo.capture_size = [25, 4];
        let plan = GeniePlan::new(geo, GenieDirection::Minimize).unwrap();
        assert_eq!(
            plan.levels().iter().map(|l| l.size).collect::<Vec<_>>(),
            [[25, 4], [13, 4]]
        );
        assert_eq!(plan.levels()[0].strip_count, 100);
        assert_eq!(plan.levels()[1].strip_count, 55);
        let source: Vec<u8> = (0..100).flat_map(|i| [i / 4, i / 2, i, i]).collect();
        let levels = prepare_genie_levels(&plan, &source).unwrap();
        assert_eq!(levels[0].rgba, source);
        for level in levels {
            assert_eq!(level.rgba.len(), level.size[0] as usize * 4 * 4);
            assert_eq!(level.averaged_rgba, level.rgba);
            for pixel in level.rgba.chunks_exact(4) {
                assert!(pixel[..3].iter().all(|c| *c <= pixel[3]));
            }
        }
        geo.capture_size = [4096, 4];
        let plan = GeniePlan::new(geo, GenieDirection::Restore).unwrap();
        assert_eq!(plan.levels().len(), 6);
        assert_eq!(plan.levels()[5].size, [128, 4]);
    }

    #[test]
    fn invalid_geometry_and_snapshot_lengths_are_reported() {
        let mut geo = geometry();
        geo.window.right = geo.window.left;
        assert!(matches!(
            GeniePlan::new(geo, GenieDirection::Minimize),
            Err(GenieError::InvalidGeometry)
        ));
        geo = geometry();
        geo.overlay_origin[0] = f32::NAN;
        assert!(matches!(
            GeniePlan::new(geo, GenieDirection::Minimize),
            Err(GenieError::InvalidGeometry)
        ));
        geo = geometry();
        geo.capture_size = [16385, 4];
        assert!(matches!(
            GeniePlan::new(geo, GenieDirection::Minimize),
            Err(GenieError::InvalidCaptureSize)
        ));
        geo.capture_size = [4, 4];
        let plan = GeniePlan::new(geo, GenieDirection::Minimize).unwrap();
        assert_eq!(
            prepare_genie_levels(&plan, &[0; 63]),
            Err(GenieError::InvalidSnapshotLength {
                expected: 64,
                actual: 63
            })
        );
    }

    #[test]
    fn lifecycle_matches_580_600_920_and_emits_each_action_once() {
        let mut life = GenieLifecycle::default();
        assert!(life
            .start(7, GenieDirection::Restore, 1000.0)
            .unwrap()
            .is_empty());
        assert!(life.update(1579.0).is_empty());
        assert_eq!(life.active().unwrap().phase, GeniePhase::Animating);
        assert!(life.update(1580.0).is_empty());
        assert_eq!(life.active().unwrap().phase, GeniePhase::AwaitingEnd);
        assert_eq!(
            life.update(1600.0),
            [GenieEvent::RestoreWindow { window_id: 7 }]
        );
        assert_eq!(life.active().unwrap().phase, GeniePhase::RestoreSettle);
        assert!(life.update(1919.0).is_empty());
        assert_eq!(
            life.update(1920.0),
            [
                GenieEvent::ReleaseSnapshot {
                    window_id: 7,
                    generation: 1
                },
                GenieEvent::RefreshDock
            ]
        );
        assert!(life.active().is_none());
        assert!(life.update(3000.0).is_empty());
        assert!(life.cancel().is_empty());
        life.start(8, GenieDirection::Minimize, 3000.0).unwrap();
        assert!(life.update(3580.0).is_empty());
        assert_eq!(
            life.update(3600.0),
            [
                GenieEvent::ReleaseSnapshot {
                    window_id: 8,
                    generation: 2
                },
                GenieEvent::RefreshDock
            ]
        );
    }

    #[test]
    fn late_restore_keeps_full_settle_after_real_window_returns() {
        let mut life = GenieLifecycle::default();
        life.start(7, GenieDirection::Restore, 0.0).unwrap();
        assert_eq!(
            life.update(1000.0),
            [GenieEvent::RestoreWindow { window_id: 7 }]
        );
        assert!(life.update(1319.0).is_empty());
        assert!(life.update(900.0).is_empty());
        assert_eq!(
            life.update(1320.0),
            [
                GenieEvent::ReleaseSnapshot {
                    window_id: 7,
                    generation: 1
                },
                GenieEvent::RefreshDock
            ]
        );
    }

    #[test]
    fn replacement_finishes_old_restore_without_inventing_continuous_reversal() {
        let mut life = GenieLifecycle::default();
        life.start(7, GenieDirection::Restore, 0.0).unwrap();
        assert_eq!(
            life.start(7, GenieDirection::Minimize, 200.0).unwrap(),
            [
                GenieEvent::ReleaseSnapshot {
                    window_id: 7,
                    generation: 1
                },
                GenieEvent::RestoreWindow { window_id: 7 },
                GenieEvent::RefreshDock,
            ]
        );
        let new_run = life.active().unwrap().clone();
        assert_eq!(new_run.started_ms, 200.0);
        assert_eq!(new_run.phase, GeniePhase::Animating);
        assert_eq!(new_run.generation, 2);
        assert_eq!(
            life.start(9, GenieDirection::Restore, f64::NAN),
            Err(GenieError::InvalidTimestamp)
        );
        assert_eq!(life.active(), Some(&new_run));
        assert_eq!(
            life.cancel(),
            [
                GenieEvent::ReleaseSnapshot {
                    window_id: 7,
                    generation: 2
                },
                GenieEvent::RefreshDock
            ]
        );
    }
}
