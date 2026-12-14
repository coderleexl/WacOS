//! WacOS maximize/restore mathematics and snapshot preparation, without a WM or GL.
//!
//! Ported from the original WacOS `shell/src/ampliar.rs::{at,animate,grow,
//! animate_clip,fade,signature,sig_diff,check_ready}` and `shell/src/ui.rs::comp_curve`.
//! Original WacOS copyright and repository LICENSE apply. This is the flags-4
//! maximize/restore effect, separate from Genie and from the general window-move
//! effect. Callers own native visibility, capture, completion and cancellation.
//!
//! Positions are physical **screen** coordinates; a renderer subtracts its overlay
//! origin once. Images are top-left-origin, premultiplied RGBA8 (the Windows source
//! uses BGRA8). Normal motion never stretches the image. The fallback deliberately
//! has no new rectangular/rounded clip: the captured alpha scales with the image.

use crate::genie::RectPx;
use std::fmt;

pub const ZOOM_DURATION_MS: f64 = 240.0;
pub const ZOOM_FALLBACK_DURATION_MS: f64 = 300.0;
pub const ZOOM_FADE_MS: f64 = 50.0;
pub const ZOOM_FADE_CLEANUP_MS: f64 = 170.0;
pub const ZOOM_KNOTS: usize = 30;
pub const ZOOM_FALLBACK_KNOTS: usize = 28;
pub const ZOOM_FADE_KNOTS: usize = 8;
pub const SIGNATURE_SIZE: [usize; 2] = [64, 32];
pub const SIGNATURE_LEN: usize = SIGNATURE_SIZE[0] * SIGNATURE_SIZE[1];
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;
pub const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;

const ZOOM_SECONDS: f32 = 0.24;
const FALLBACK_SECONDS: f32 = 0.30;
const FADE_SECONDS: f32 = 0.05;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZoomError {
    InvalidGeometry,
    InvalidDpi,
    InvalidImageSize,
    InvalidImageLength { expected: usize, actual: usize },
    InvalidPremultipliedPixel { index: usize },
    InvalidRadius,
    InvalidTimestamp,
    AllocationFailed,
}

impl fmt::Display for ZoomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGeometry => f.write_str("Zoom rectangles must have finite integer physical edges and positive bounded dimensions"),
            Self::InvalidDpi => f.write_str("Zoom DPI must be finite and positive"),
            Self::InvalidImageSize => f.write_str("Zoom image dimensions or byte count exceed the bounded allocation limits"),
            Self::InvalidImageLength { expected, actual } => write!(f, "Zoom RGBA snapshot has {actual} bytes; expected {expected}"),
            Self::InvalidPremultipliedPixel { index } => write!(f, "Zoom pixel {index} is not premultiplied RGBA8"),
            Self::InvalidRadius => f.write_str("Zoom radius must be finite, nonnegative and bounded"),
            Self::InvalidTimestamp => f.write_str("Zoom time must be finite, nonnegative and not precede the observation start"),
            Self::AllocationFailed => f.write_str("Could not allocate the bounded Zoom snapshot"),
        }
    }
}

impl std::error::Error for ZoomError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomGeometry {
    pub from: RectPx,
    pub to: RectPx,
    /// Actual workarea of the monitor nearest `to`, not the full screen.
    pub workarea: RectPx,
    pub capture_size: [u32; 2],
    /// Actual DPI, e.g. 96 or 192; not a pixels-per-point multiplier.
    pub dpi: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    Clip,
    ScaleFallback,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomFrame {
    pub position: [f32; 2],
    /// Physical displayed width/height. In fallback this is only a bound, not
    /// permission to apply an additional clip to the captured image.
    pub clip_size: [f32; 2],
    pub scale: [f32; 2],
    pub radius: f32,
    pub opacity: f32,
    pub done: bool,
    pub clip: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoomImage {
    pub size: [u32; 2],
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Cubic {
    coefficients: [f32; 4],
}

/// The exact AddCubic coefficients constructed by `ui::comp_curve`. Fixed-size
/// storage covers all three source curves without a frame-time allocation.
#[derive(Clone, Debug)]
struct Curve {
    segments: [Cubic; ZOOM_KNOTS - 1],
    count: usize,
    dt: f32,
    duration: f32,
    last: f32,
}

impl Curve {
    fn new(values: &[f32], duration: f32) -> Self {
        debug_assert!((2..=ZOOM_KNOTS).contains(&values.len()));
        let count = values.len();
        let dt = duration / (count - 1) as f32;
        let slope = |k: usize| {
            if k == 0 {
                (values[1] - values[0]) / dt
            } else if k == count - 1 {
                (values[k] - values[k - 1]) / dt
            } else {
                (values[k + 1] - values[k - 1]) / (2.0 * dt)
            }
        };
        let mut segments = [Cubic::default(); ZOOM_KNOTS - 1];
        for k in 0..count - 1 {
            let (p0, p1, m0, m1) = (values[k], values[k + 1], slope(k), slope(k + 1));
            let d = (p1 - p0) / dt;
            segments[k].coefficients = [
                p0,
                m0,
                (3.0 * d - 2.0 * m0 - m1) / dt,
                (m0 + m1 - 2.0 * d) / (dt * dt),
            ];
        }
        Self {
            segments,
            count,
            dt,
            duration,
            last: values[count - 1],
        }
    }

    fn sample(&self, seconds: f64) -> f32 {
        if seconds >= f64::from(self.duration) {
            return self.last;
        }
        let k = ((seconds / f64::from(self.dt)) as usize).min(self.count - 2);
        // AddCubic takes the segment start as f64, but its coefficients are f32.
        let t = (seconds - k as f64 * f64::from(self.dt)) as f32;
        let [a, b, c, d] = self.segments[k].coefficients;
        a + t * (b + t * (c + t * d))
    }
}

#[derive(Clone, Debug)]
pub struct ZoomPlan {
    geometry: ZoomGeometry,
    mode: ZoomMode,
    /// x/y plus clip width/height/radius, or x/y plus scale X/Y/zero.
    curves: [Curve; 5],
}

impl ZoomPlan {
    pub fn new(geometry: ZoomGeometry, mode: ZoomMode) -> Result<Self, ZoomError> {
        if !valid_rect(geometry.from) || !valid_rect(geometry.to) || !valid_rect(geometry.workarea)
        {
            return Err(ZoomError::InvalidGeometry);
        }
        image_byte_len(geometry.capture_size)?;
        let radius = 13.0 * geometry.dpi / 96.0;
        if !geometry.dpi.is_finite() || geometry.dpi <= 0.0 || !valid_radius(radius) {
            return Err(ZoomError::InvalidDpi);
        }
        let (count, duration) = match mode {
            ZoomMode::Clip => (ZOOM_KNOTS, ZOOM_SECONDS),
            ZoomMode::ScaleFallback => (ZOOM_FALLBACK_KNOTS, FALLBACK_SECONDS),
        };
        let mut values = [[0.0; 5]; ZOOM_KNOTS];
        let r0 = if covers(geometry.from, geometry.workarea) {
            0.0
        } else {
            radius
        };
        let r1 = if covers(geometry.to, geometry.workarea) {
            0.0
        } else {
            radius
        };
        for (k, knot) in values.iter_mut().take(count).enumerate() {
            let e = match mode {
                ZoomMode::Clip => 1.0 - (1.0 - k as f32 / (count - 1) as f32).powi(3),
                ZoomMode::ScaleFallback => {
                    // Preserve animate(t0=0)'s f32 operation order before easing.
                    let t = FALLBACK_SECONDS * k as f32 / (count - 1) as f32;
                    let t = (t / FALLBACK_SECONDS).min(1.0);
                    if t < 0.5 {
                        4.0 * t * t * t
                    } else {
                        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                    }
                }
            };
            let r = rounded_rect(geometry.from, geometry.to, e);
            knot[0] = r.left;
            knot[1] = r.top;
            match mode {
                ZoomMode::Clip => {
                    knot[2] = r.width();
                    knot[3] = r.height();
                    knot[4] = r0 + (r1 - r0) * e;
                }
                ZoomMode::ScaleFallback => {
                    knot[2] = r.width() / geometry.capture_size[0] as f32;
                    knot[3] = r.height() / geometry.capture_size[1] as f32;
                }
            }
        }
        let curves = std::array::from_fn(|i| {
            let column: [f32; ZOOM_KNOTS] = values.map(|knot| knot[i]);
            Curve::new(&column[..count], duration)
        });
        Ok(Self {
            geometry,
            mode,
            curves,
        })
    }

    pub fn geometry(&self) -> ZoomGeometry {
        self.geometry
    }

    pub fn mode(&self) -> ZoomMode {
        self.mode
    }

    pub fn duration_ms(&self) -> f64 {
        match self.mode {
            ZoomMode::Clip => ZOOM_DURATION_MS,
            ZoomMode::ScaleFallback => ZOOM_FALLBACK_DURATION_MS,
        }
    }

    pub fn knot_count(&self) -> usize {
        self.curves[0].count
    }

    /// Source T_SHOW requests the real window at 1ms if the destination is wholly
    /// inside the old image; otherwise duration minus 30ms. This does not imply
    /// WM completion, nor remove the minimum hold until the motion endpoint.
    pub fn native_show_delay_ms(&self) -> f64 {
        if covers(self.geometry.from, self.geometry.to) {
            1.0
        } else {
            self.duration_ms() - 30.0
        }
    }

    pub fn sample(&self, elapsed_ms: f64) -> Result<ZoomFrame, ZoomError> {
        valid_time(elapsed_ms)?;
        let done = elapsed_ms >= self.duration_ms();
        let at = |i: usize| {
            if done {
                self.curves[i].last
            } else {
                self.curves[i].sample(elapsed_ms / 1000.0)
            }
        };
        let clip = self.mode == ZoomMode::Clip;
        let scale = if clip { [1.0, 1.0] } else { [at(2), at(3)] };
        Ok(ZoomFrame {
            position: [at(0), at(1)],
            clip_size: if clip {
                [at(2), at(3)]
            } else {
                [
                    scale[0] * self.geometry.capture_size[0] as f32,
                    scale[1] * self.geometry.capture_size[1] as f32,
                ]
            },
            scale,
            radius: if clip { at(4) } else { 0.0 },
            opacity: 1.0,
            done,
            clip,
        })
    }
}

fn valid_rect(r: RectPx) -> bool {
    // All integers in this range are representable in f32. Native source RECTs
    // are integers; accepting fractional edges would silently change `at`.
    [r.left, r.top, r.right, r.bottom]
        .iter()
        .all(|v| v.is_finite() && v.fract() == 0.0 && v.abs() <= 16_777_216.0)
        && r.width() > 0.0
        && r.height() > 0.0
        && r.width() <= MAX_IMAGE_DIMENSION as f32
        && r.height() <= MAX_IMAGE_DIMENSION as f32
}

fn covers(outer: RectPx, inner: RectPx) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

fn rounded_rect(a: RectPx, b: RectPx, e: f32) -> RectPx {
    // RECT subtraction is integer in the source, then converted to f32.
    let l = |a: f32, b: f32| (a + (b as i32 - a as i32) as f32 * e).round();
    RectPx {
        left: l(a.left, b.left),
        top: l(a.top, b.top),
        right: l(a.right, b.right),
        bottom: l(a.bottom, b.bottom),
    }
}

fn valid_radius(radius: f32) -> bool {
    radius.is_finite() && (0.0..=MAX_IMAGE_DIMENSION as f32).contains(&radius)
}

fn valid_time(ms: f64) -> Result<(), ZoomError> {
    if ms.is_finite() && ms >= 0.0 {
        Ok(())
    } else {
        Err(ZoomError::InvalidTimestamp)
    }
}

fn image_byte_len(size: [u32; 2]) -> Result<usize, ZoomError> {
    if size.iter().any(|v| *v == 0 || *v > MAX_IMAGE_DIMENSION) {
        return Err(ZoomError::InvalidImageSize);
    }
    let bytes = (size[0] as usize)
        .checked_mul(size[1] as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ZoomError::InvalidImageSize)?;
    if bytes > MAX_IMAGE_BYTES {
        Err(ZoomError::InvalidImageSize)
    } else {
        Ok(bytes)
    }
}

fn validate_image(pixels: &[u8], size: [u32; 2]) -> Result<(), ZoomError> {
    let expected = image_byte_len(size)?;
    if pixels.len() != expected {
        return Err(ZoomError::InvalidImageLength {
            expected,
            actual: pixels.len(),
        });
    }
    if let Some(index) = pixels
        .chunks_exact(4)
        .position(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3])
    {
        return Err(ZoomError::InvalidPremultipliedPixel { index });
    }
    Ok(())
}

/// Extend the old screenshot to fit the target, without scaling or resampling.
/// This also replaces the original right/bottom corner margins, exactly as grow.
/// Votes use stored premultiplied RGB, not unpremultiplied colors, ignoring alpha.
/// The source HashMap gives no specified winner for equal counts; this port uses
/// the lowest original BGRA-order 15-bit key for reproducible ties only.
pub fn grow_rgba(
    pixels: &[u8],
    size: [u32; 2],
    target_size: [u32; 2],
    radius: f32,
) -> Result<ZoomImage, ZoomError> {
    validate_image(pixels, size)?;
    image_byte_len(target_size)?;
    if !valid_radius(radius) {
        return Err(ZoomError::InvalidRadius);
    }
    let [w, h] = size;
    let grown = [w.max(target_size[0]), h.max(target_size[1])];
    let bytes = image_byte_len(grown)?;
    let r = radius.ceil() as u32 + 1;
    let cx = if w > 2 * r { w - 1 - r } else { w - 1 };
    let cy = if h > 2 * r { h - 1 - r } else { h - 1 };
    // At most 16384 source-edge votes fit u32. Fixed bounded histogram avoids
    // randomized HashMap iteration and allocation proportional to the image.
    let mut counts = [0_u32; 1 << 15];
    let mut add = |x: u32, y: u32| {
        let i = (y as usize * w as usize + x as usize) * 4;
        let key = ((pixels[i + 2] as usize >> 3) << 10)
            | ((pixels[i + 1] as usize >> 3) << 5)
            | (pixels[i] as usize >> 3);
        counts[key] += 1;
    };
    let mut y = r;
    while y + r < h {
        add(cx, y);
        y += 2;
    }
    let mut x = r;
    while x + r < w {
        add(x, cy);
        x += 2;
    }
    let mut best = 0;
    let mut votes = 0;
    for (key, &count) in counts.iter().enumerate() {
        if count > votes {
            best = key;
            votes = count;
        }
    }
    let fill = [
        ((best & 31) * 255 / 31) as u8,
        (((best >> 5) & 31) * 255 / 31) as u8,
        (((best >> 10) & 31) * 255 / 31) as u8,
        255,
    ];
    let mut out = Vec::new();
    out.try_reserve_exact(bytes)
        .map_err(|_| ZoomError::AllocationFailed)?;
    out.resize(bytes, 0);
    let stride = grown[0] as usize * 4;
    for y in 0..grown[1] {
        let dst = &mut out[y as usize * stride..(y as usize + 1) * stride];
        let copy = if y <= cy { (cx as usize + 1) * 4 } else { 0 };
        if copy != 0 {
            let source = y as usize * w as usize * 4;
            dst[..copy].copy_from_slice(&pixels[source..source + copy]);
        }
        for pixel in dst[copy..].chunks_exact_mut(4) {
            pixel.copy_from_slice(&fill);
        }
    }
    Ok(ZoomImage {
        size: grown,
        pixels: out,
    })
}

/// The flags-4 8-node smoothstep fade. Geometry is held at its endpoint while
/// the coordinator applies this opacity, then frees resources after 170ms.
pub fn fade_opacity(elapsed_ms: f64) -> Result<f32, ZoomError> {
    valid_time(elapsed_ms)?;
    if elapsed_ms >= ZOOM_FADE_MS {
        return Ok(0.0);
    }
    let values: [f32; ZOOM_FADE_KNOTS] = std::array::from_fn(|k| {
        let t = k as f32 / (ZOOM_FADE_KNOTS - 1) as f32;
        1.0 - t * t * (3.0 - 2.0 * t)
    });
    Ok(Curve::new(&values, FADE_SECONDS).sample(elapsed_ms / 1000.0))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowSignature {
    pub samples: [u8; SIGNATURE_LEN],
}

pub fn signature_rgba(pixels: &[u8], size: [u32; 2]) -> Result<WindowSignature, ZoomError> {
    validate_image(pixels, size)?;
    let [w, h] = size;
    let mut samples = [0; SIGNATURE_LEN];
    for y in 0..SIGNATURE_SIZE[1] {
        for x in 0..SIGNATURE_SIZE[0] {
            let sx = ((x as f32 + 0.5) * w as f32 / SIGNATURE_SIZE[0] as f32) as usize;
            let sy = ((y as f32 + 0.5) * h as f32 / SIGNATURE_SIZE[1] as f32) as usize;
            let i = (sy * w as usize + sx) * 4;
            samples[y * SIGNATURE_SIZE[0] + x] = ((u32::from(pixels[i]) * 299
                + u32::from(pixels[i + 1]) * 587
                + u32::from(pixels[i + 2]) * 114)
                / 1000) as u8;
        }
    }
    Ok(WindowSignature { samples })
}

/// Source sig_diff: integer parts-per-thousand, strict >10 intensity change.
/// The source sentinel for invalid/empty input is 255, not 1000.
pub fn signature_difference(a: &[u8], b: &[u8]) -> u32 {
    if a.len() != b.len() || a.is_empty() {
        return 255;
    }
    let changed = a
        .iter()
        .zip(b)
        .filter(|(a, b)| a.abs_diff(**b) > 10)
        .count();
    (changed as u128 * 1000 / a.len() as u128) as u32
}

/// Pure source check_ready state. `custom_chrome` means source flags bit 8;
/// ordinary flags-4 maximize uses false. Minimum motion hold takes precedence
/// over every ready timeout, and observations before it do not seed a signature.
#[derive(Clone, Debug)]
pub struct ReadyTracker {
    shown_ms: f64,
    min_hold_until_ms: f64,
    custom_chrome: bool,
    first: Option<WindowSignature>,
    last: Option<WindowSignature>,
    changed: bool,
}

impl ReadyTracker {
    pub fn new(
        shown_ms: f64,
        min_hold_until_ms: f64,
        custom_chrome: bool,
    ) -> Result<Self, ZoomError> {
        valid_time(shown_ms)?;
        valid_time(min_hold_until_ms)?;
        Ok(Self {
            shown_ms,
            min_hold_until_ms,
            custom_chrome,
            first: None,
            last: None,
            changed: false,
        })
    }

    pub fn observe(
        &mut self,
        now_ms: f64,
        signature: Option<&WindowSignature>,
    ) -> Result<bool, ZoomError> {
        valid_time(now_ms)?;
        if now_ms < self.shown_ms {
            return Err(ZoomError::InvalidTimestamp);
        }
        if now_ms < self.min_hold_until_ms {
            return Ok(false);
        }
        let elapsed = now_ms - self.shown_ms;
        if elapsed >= 350.0 {
            return Ok(true);
        }
        let Some(sig) = signature else {
            return Ok(elapsed >= 100.0);
        };
        let (Some(first), Some(last)) = (&self.first, &self.last) else {
            self.first = Some(sig.clone());
            self.last = Some(sig.clone());
            return Ok(false);
        };
        if signature_difference(&sig.samples, &first.samples) > 20 {
            self.changed = true;
        }
        let stable = signature_difference(&sig.samples, &last.samples) <= 3;
        self.last = Some(sig.clone());
        Ok(
            stable
                && (self.changed || (!self.custom_chrome && elapsed >= 45.0) || elapsed >= 220.0),
        )
    }
}
