//! Pure coordinate and input-shape model for the independent Dock viewport.
//!
//! All floating rectangles are `[left, top, right, bottom]` in logical points.
//! Root `inner_rect` is in absolute screen points; input-region rectangles are
//! local to the Dock viewport. No native query, GL operation or egui state is
//! performed here. In particular, child observations never change a request.

use std::fmt;

const MAX_DIMENSION: u32 = i16::MAX as u32;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometryError(pub &'static str);

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for GeometryError {}

/// Physical pixel rectangle. Screen origins may be negative; region origins
/// returned by `InputRegionBuilder` are clipped to the native client surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    /// `[x, y, width, height]`, unlike the floating-point bounds arguments.
    pub fn xywh(self) -> [i32; 4] {
        [self.x, self.y, self.width as i32, self.height as i32]
    }

    pub fn contains(self, pixel: [i32; 2]) -> bool {
        let [x, y] = pixel.map(i64::from);
        x >= i64::from(self.x)
            && y >= i64::from(self.y)
            && x < i64::from(self.x) + i64::from(self.width)
            && y < i64::from(self.y) + i64::from(self.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceGeometry {
    rect: PixelRect,
    ppp: f32,
}

impl SurfaceGeometry {
    /// `inner_rect_points = [left, top, right, bottom]`, absolute screen points.
    /// Quantize both screen edges once, not the width separately. This preserves
    /// alignment at fractional DPI and across a negative monitor origin.
    pub fn from_root(inner_rect_points: [f32; 4], ppp: f32) -> Result<Self, GeometryError> {
        validate_ppp(ppp)?;
        let bounds = scaled_bounds(inner_rect_points, ppp)
            .ok_or(GeometryError("Invalid root inner rectangle"))?;
        let mut edges = [0_i32; 4];
        for (out, value) in edges.iter_mut().zip(bounds) {
            let value = value.round();
            if value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
                return Err(GeometryError("Root screen coordinates exceed i32"));
            }
            *out = value as i32;
        }
        let [left, top, right, bottom] = edges;
        let width = i64::from(right) - i64::from(left);
        let height = i64::from(bottom) - i64::from(top);
        if width <= 0 || height <= 0 || width > u32::MAX as i64 || height > u32::MAX as i64 {
            return Err(GeometryError("Empty or oversized root pixel rectangle"));
        }
        validate_size([width as u32, height as u32])?;
        Ok(Self {
            rect: PixelRect {
                x: left,
                y: top,
                width: width as u32,
                height: height as u32,
            },
            ppp,
        })
    }

    pub fn physical_rect(self) -> PixelRect {
        self.rect
    }

    pub fn pixels_per_point(self) -> f32 {
        self.ppp
    }

    /// Canonical native-builder position, derived only from the root request.
    pub fn position_points(self) -> [f32; 2] {
        [self.rect.x as f32 / self.ppp, self.rect.y as f32 / self.ppp]
    }

    /// Full root-sized local canvas. Never substitute a tight Dock plate canvas
    /// here: that would alter the material's wallpaper cover/sample mapping.
    pub fn size_points(self) -> [f32; 2] {
        [
            self.rect.width as f32 / self.ppp,
            self.rect.height as f32 / self.ppp,
        ]
    }

    pub fn local_to_screen(self, local_points: [f32; 2]) -> Option<[f32; 2]> {
        if local_points.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let result = [
            self.rect.x as f32 + local_points[0] * self.ppp,
            self.rect.y as f32 + local_points[1] * self.ppp,
        ];
        result
            .iter()
            .all(|value| value.is_finite())
            .then_some(result)
    }

    pub fn screen_to_local(self, screen_pixels: [f32; 2]) -> Option<[f32; 2]> {
        if screen_pixels.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let result = [
            (screen_pixels[0] - self.rect.x as f32) / self.ppp,
            (screen_pixels[1] - self.rect.y as f32) / self.ppp,
        ];
        result
            .iter()
            .all(|value| value.is_finite())
            .then_some(result)
    }

    /// Compare a child observation without feeding it into the requested
    /// position/size. None, placeholder dimensions and wrong PPP remain unready;
    /// a legitimate screen origin `(0, 0)` is accepted when it was requested.
    pub fn matches_observed(
        self,
        child_rect_points: Option<[f32; 4]>,
        child_ppp: f32,
        tolerance_px: f32,
    ) -> bool {
        if !tolerance_px.is_finite()
            || tolerance_px < 0.0
            || !child_ppp.is_finite()
            || (child_ppp - self.ppp).abs() > self.ppp * 0.00001
        {
            return false;
        }
        let Some(actual) = child_rect_points.and_then(|rect| scaled_bounds(rect, child_ppp)) else {
            return false;
        };
        let expected = [
            f64::from(self.rect.x),
            f64::from(self.rect.y),
            f64::from(self.rect.x) + f64::from(self.rect.width),
            f64::from(self.rect.y) + f64::from(self.rect.height),
        ];
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= f64::from(tolerance_px))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Bottom,
}

/// A union of native input rectangles. Bounds refer to pixel centers, matching
/// the logical hit geometry rather than the visible opacity of a screenshot.
/// Rectangles may overlap: X Shape unions them. Invalid additions are ignored,
/// never converted to a permissive full-window input region.
pub struct InputRegionBuilder {
    size: [u32; 2],
    ppp: f32,
    rectangles: Vec<PixelRect>,
}

impl InputRegionBuilder {
    pub fn new(size_px: [u32; 2], ppp: f32) -> Result<Self, GeometryError> {
        validate_ppp(ppp)?;
        validate_size(size_px)?;
        Ok(Self {
            size: size_px,
            ppp,
            rectangles: Vec::new(),
        })
    }

    /// Add a plate/item/menu/drag hit rectangle `[left, top, right, bottom]`.
    /// Pass each real popup response rectangle explicitly; a plate-only shape
    /// cannot receive clicks on a menu extending above or beside the Dock.
    pub fn rect(&mut self, bounds_points: [f32; 4]) -> &mut Self {
        if let Some(bounds) = scaled_bounds(bounds_points, self.ppp) {
            self.push_bounds(bounds);
        }
        self
    }

    pub fn rounded_rect(&mut self, bounds_points: [f32; 4], radius_points: f32) -> &mut Self {
        let Some([left, top, right, bottom]) = scaled_bounds(bounds_points, self.ppp) else {
            return self;
        };
        if !radius_points.is_finite() || radius_points < 0.0 {
            return self;
        }
        let radius = (f64::from(radius_points) * f64::from(self.ppp))
            .min((right - left) * 0.5)
            .min((bottom - top) * 0.5);
        if radius == 0.0 {
            self.push_bounds([left, top, right, bottom]);
            return self;
        }
        let y0 = center_edge(top, self.size[1]);
        let y1 = center_edge(bottom, self.size[1]);
        let mut previous: Option<PixelRect> = None;
        for y in y0..y1 {
            let center_y = f64::from(y) + 0.5;
            let dy = if center_y < top + radius {
                top + radius - center_y
            } else if center_y > bottom - radius {
                center_y - (bottom - radius)
            } else {
                0.0
            };
            let inset = radius - (radius * radius - dy * dy).max(0.0).sqrt();
            let x0 = center_edge(left + inset, self.size[0]);
            let x1 = center_edge(right - inset, self.size[0]);
            if x1 <= x0 {
                continue;
            }
            let row = PixelRect {
                x: x0,
                y,
                width: (x1 - x0) as u32,
                height: 1,
            };
            if let Some(run) = &mut previous {
                if run.x == row.x
                    && run.width == row.width
                    && i64::from(run.y) + i64::from(run.height) == i64::from(y)
                {
                    run.height += 1;
                    continue;
                }
                self.rectangles.push(*run);
            }
            previous = Some(row);
        }
        if let Some(run) = previous {
            self.rectangles.push(run);
        }
        self
    }

    /// The caller chooses source-specific edge thickness (usually 2 points).
    /// Include this even when the hidden-bar preference disables its drawing,
    /// if automatic reveal still requires an interactive screen edge.
    pub fn edge(&mut self, edge: Edge, thickness_points: f32) -> &mut Self {
        if !thickness_points.is_finite() || thickness_points <= 0.0 {
            return self;
        }
        let [width, height] = self.size.map(f64::from);
        let thickness = f64::from(thickness_points) * f64::from(self.ppp);
        let bounds = match edge {
            Edge::Left => [0.0, 0.0, thickness.min(width), height],
            Edge::Right => [(width - thickness).max(0.0), 0.0, width, height],
            Edge::Bottom => [0.0, (height - thickness).max(0.0), width, height],
        };
        self.push_bounds(bounds);
        self
    }

    pub fn finish(mut self) -> Vec<PixelRect> {
        self.rectangles
            .sort_unstable_by_key(|rect| (rect.y, rect.x, rect.height, rect.width));
        self.rectangles.dedup();
        self.rectangles
    }

    fn push_bounds(&mut self, [left, top, right, bottom]: [f64; 4]) {
        let x0 = center_edge(left, self.size[0]);
        let y0 = center_edge(top, self.size[1]);
        let x1 = center_edge(right, self.size[0]);
        let y1 = center_edge(bottom, self.size[1]);
        if x1 > x0 && y1 > y0 {
            self.rectangles.push(PixelRect {
                x: x0,
                y: y0,
                width: (x1 - x0) as u32,
                height: (y1 - y0) as u32,
            });
        }
    }
}

fn center_edge(value: f64, limit: u32) -> i32 {
    (value - 0.5).ceil().clamp(0.0, f64::from(limit)) as i32
}

fn validate_ppp(ppp: f32) -> Result<(), GeometryError> {
    if !ppp.is_finite() || ppp <= 0.0 {
        Err(GeometryError(
            "Pixels per point must be finite and positive",
        ))
    } else {
        Ok(())
    }
}

fn validate_size([width, height]: [u32; 2]) -> Result<(), GeometryError> {
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        Err(GeometryError(
            "Dock surface dimensions exceed bounded X11 input geometry",
        ))
    } else {
        Ok(())
    }
}

fn scaled_bounds(bounds: [f32; 4], ppp: f32) -> Option<[f64; 4]> {
    if bounds.iter().any(|value| !value.is_finite())
        || bounds[2] <= bounds[0]
        || bounds[3] <= bounds[1]
    {
        return None;
    }
    Some(bounds.map(|value| f64::from(value) * f64::from(ppp)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(rectangles: &[PixelRect], x: i32, y: i32) -> bool {
        rectangles.iter().any(|rect| rect.contains([x, y]))
    }

    #[test]
    fn physical_root_uses_ltrb_and_negative_monitor_origin() {
        let geometry = SurfaceGeometry::from_root([-1280.0, 40.0, 0.0, 840.0], 1.25).unwrap();
        assert_eq!(geometry.physical_rect().xywh(), [-1600, 50, 1600, 1000]);
        assert_eq!(geometry.position_points(), [-1280.0, 40.0]);
        assert_eq!(geometry.size_points(), [1280.0, 800.0]);
        assert_eq!(geometry.pixels_per_point(), 1.25);
        assert_eq!(
            geometry.local_to_screen([40.0, 10.0]),
            Some([-1550.0, 62.5])
        );
        assert_eq!(
            geometry.screen_to_local([-1550.0, 62.5]),
            Some([40.0, 10.0])
        );
    }

    #[test]
    fn fractional_edges_quantize_once_and_round_trip_target() {
        let geometry = SurfaceGeometry::from_root([0.4, 0.4, 100.8, 80.8], 1.25).unwrap();
        assert_eq!(geometry.physical_rect().xywh(), [1, 1, 125, 100]);
        let [x, y] = geometry.position_points();
        let [w, h] = geometry.size_points();
        assert!(geometry.matches_observed(Some([x, y, x + w, y + h]), 1.25, 0.01));
    }

    #[test]
    fn bootstrap_and_drift_observations_never_become_requests() {
        let geometry = SurfaceGeometry::from_root([240.0, 68.0, 1520.0, 868.0], 1.0).unwrap();
        assert!(!geometry.matches_observed(None, 1.0, 1.0));
        assert!(!geometry.matches_observed(Some([0.0, 0.0, 10000.0, 10000.0]), 1.0, 1.0));
        for observed in [[0.0, 0.0, 1280.0, 800.0], [240.0, 68.0, 1520.0, 868.0]] {
            let _ready = geometry.matches_observed(Some(observed), 1.0, 1.0);
            assert_eq!(geometry.physical_rect().xywh(), [240, 68, 1280, 800]);
        }
        assert!(geometry.matches_observed(Some([240.0, 68.0, 1520.0, 868.0]), 1.0, 0.0));
        assert!(!geometry.matches_observed(Some([240.0, 68.0, 1520.0, 868.0]), 1.25, 1.0));
        let origin = SurfaceGeometry::from_root([0.0, 0.0, 1280.0, 800.0], 1.0).unwrap();
        assert!(origin.matches_observed(Some([0.0, 0.0, 1280.0, 800.0]), 1.0, 0.0));
    }

    #[test]
    fn invalid_geometry_fails_without_full_surface_fallback() {
        for ppp in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(SurfaceGeometry::from_root([0.0, 0.0, 100.0, 100.0], ppp).is_err());
            assert!(InputRegionBuilder::new([100, 100], ppp).is_err());
        }
        for bounds in [
            [0.0; 4],
            [1.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, f32::INFINITY, 1.0],
            [0.0, 0.0, 10000.0, 10000.0],
        ] {
            assert!(SurfaceGeometry::from_root(bounds, 1.0).is_err());
        }
        assert!(InputRegionBuilder::new([0, 100], 1.0).is_err());
        assert!(InputRegionBuilder::new([32768, 1], 1.0).is_err());
        let mut builder = InputRegionBuilder::new([100, 100], 1.0).unwrap();
        builder.rect([f32::NAN, 0.0, 100.0, 100.0]);
        builder.rounded_rect([0.0, 0.0, 100.0, 100.0], f32::NAN);
        builder.edge(Edge::Bottom, f32::INFINITY);
        assert!(builder.finish().is_empty());
    }

    #[test]
    fn rounded_plate_matches_independent_circle_hit_at_every_pixel() {
        let mut builder = InputRegionBuilder::new([80, 60], 1.25).unwrap();
        builder.rounded_rect([8.0, 8.0, 56.0, 40.0], 8.0);
        let rectangles = builder.finish();
        assert!(
            rectangles.len() < 40,
            "equal neighboring scanlines should merge"
        );
        for y in 0..60 {
            for x in 0..80 {
                let px = x as f64 + 0.5;
                let py = y as f64 + 0.5;
                let nearest_x = px.clamp(20.0, 60.0);
                let nearest_y = py.clamp(20.0, 40.0);
                let expected = (10.0..70.0).contains(&px)
                    && (10.0..50.0).contains(&py)
                    && (px - nearest_x).powi(2) + (py - nearest_y).powi(2) <= 100.0;
                assert_eq!(hits(&rectangles, x, y), expected, "pixel {x},{y}");
            }
        }
    }

    #[test]
    fn menu_expansion_and_clipped_regions_do_not_swallow_empty_canvas() {
        let mut builder = InputRegionBuilder::new([100, 100], 1.0).unwrap();
        builder.rounded_rect([20.0, 80.0, 80.0, 100.0], 8.0);
        builder.rect([35.0, 20.0, 65.0, 80.0]); // Actual popup above the plate.
        builder.rect([-20.0, 40.0, 5.0, 50.0]); // Native edge clips only this part.
        let rectangles = builder.finish();
        assert!(hits(&rectangles, 50, 30));
        assert!(hits(&rectangles, 50, 90));
        assert!(hits(&rectangles, 0, 45));
        assert!(!hits(&rectangles, 10, 10));
        assert!(!hits(&rectangles, 20, 80));
        assert!(rectangles.iter().all(|r| r.x >= 0
            && r.y >= 0
            && r.x as u32 + r.width <= 100
            && r.y as u32 + r.height <= 100));
    }

    #[test]
    fn invisible_auto_hide_edge_still_has_exact_two_point_input() {
        for edge in [Edge::Left, Edge::Right, Edge::Bottom] {
            let mut builder = InputRegionBuilder::new([200, 160], 2.0).unwrap();
            builder.edge(edge, 2.0);
            let rectangles = builder.finish();
            let expected = match edge {
                Edge::Left => [0, 0, 4, 160],
                Edge::Right => [196, 0, 4, 160],
                Edge::Bottom => [0, 156, 200, 4],
            };
            assert_eq!(rectangles.len(), 1);
            assert_eq!(rectangles[0].xywh(), expected);
            assert!(!hits(&rectangles, 100, 80));
        }
    }

    #[test]
    fn rounded_clipping_preserves_original_corner_and_zero_radius_matches_rect() {
        let mut clipped = InputRegionBuilder::new([30, 30], 1.0).unwrap();
        clipped.rounded_rect([-10.0, -10.0, 20.0, 20.0], 10.0);
        assert!(hits(&clipped.finish(), 0, 0)); // Clipping must not invent a corner at 0,0.
        let mut plain = InputRegionBuilder::new([30, 30], 1.0).unwrap();
        plain.rect([0.9, 1.5, 20.5, 21.9]);
        let mut round = InputRegionBuilder::new([30, 30], 1.0).unwrap();
        round.rounded_rect([0.9, 1.5, 20.5, 21.9], 0.0);
        assert_eq!(plain.finish(), round.finish());
    }
}
