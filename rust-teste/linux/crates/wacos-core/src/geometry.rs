//! Pure corner geometry extracted from ../comum/src/squircle.rs.
//! Original WacOS copyright/license: see ../../../LICENSE.
//! Keeps the upstream 60% continuous-corner curve; Direct2D is not imported.
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Default)]
pub struct SqPerfil {
    pub r: f32,
    /// até onde a curva vai a partir da quina (1,6 × R)
    pub p: f32,
    /// a curva do canto de cima à esquerda, quina em (0,0): de (p, 0) até (0, p)
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
}
impl SqPerfil {
    /// altura da curva na distância dx da borda esquerda
    pub fn y_at(&self, dx: f32) -> f32 {
        if dx >= self.p {
            return 0.0;
        }
        for i in 0..self.xs.len().saturating_sub(1) {
            if dx <= self.xs[i] && dx >= self.xs[i + 1] {
                let t = if self.xs[i] == self.xs[i + 1] {
                    0.0
                } else {
                    (self.xs[i] - dx) / (self.xs[i] - self.xs[i + 1])
                };
                return self.ys[i] + t * (self.ys[i + 1] - self.ys[i]);
            }
        }
        self.p
    }
    /// distância até a curva
    pub fn dist(&self, x: f32, y: f32) -> f32 {
        let mut best = 1e9f32;
        for i in 0..self.xs.len().saturating_sub(1) {
            let (ax, ay) = (self.xs[i], self.ys[i]);
            let (bx, by) = (self.xs[i + 1] - ax, self.ys[i + 1] - ay);
            let l2 = bx * bx + by * by;
            let t = if l2 > 0.0 {
                (((x - ax) * bx + (y - ay) * by) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (ex, ey) = (x - (ax + t * bx), y - (ay + t * by));
            best = best.min(ex * ex + ey * ey);
        }
        best.sqrt()
    }
}
static CACHE: Mutex<Option<HashMap<i32, SqPerfil>>> = Mutex::new(None);
pub fn perfil_sq(r: f32) -> SqPerfil {
    let key = (r.max(0.0) * 8.0).round() as i32; // por raio (1/8 de px)
    if let Some(p) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&key).cloned()))
    {
        return p;
    }
    let r = key as f32 / 8.0;
    let mut pf = SqPerfil {
        r,
        ..Default::default()
    };
    let (sm, deg) = (0.6f32, std::f32::consts::PI / 180.0);
    let p = (1.0 + sm) * r;
    let arc_measure = 90.0 * (1.0 - sm);
    let arc_len = (arc_measure / 2.0 * deg).sin() * r * std::f32::consts::SQRT_2;
    let alpha = (90.0 - arc_measure) / 2.0;
    let p34 = r * (alpha / 2.0 * deg).tan();
    let beta = 45.0 * sm;
    let c = p34 * (beta * deg).cos();
    let d = c * (beta * deg).tan();
    let b = (p - arc_len - c - d) / 3.0;
    let a = 2.0 * b;
    pf.p = p;
    if r <= 0.0 {
        pf.xs = vec![0.0, 0.0];
        pf.ys = vec![0.0, 0.0];
    } else {
        // o traçado do canto de cima à DIREITA, a partir de (0,0) na borda de cima; vira o de cima à esquerda espelhando x
        let mut add = |x: f32, y: f32, pf: &mut SqPerfil| {
            pf.xs.push(p - x);
            pf.ys.push(y);
        };
        let bez = |pts: [f32; 8],
                   first: bool,
                   pf: &mut SqPerfil,
                   add: &mut dyn FnMut(f32, f32, &mut SqPerfil)| {
            let [x0, y0, x1, y1, x2, y2, x3, y3] = pts;
            for k in (if first { 0 } else { 1 })..=16 {
                let t = k as f32 / 16.0;
                let u = 1.0 - t;
                add(
                    u * u * u * x0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x3,
                    u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y3,
                    pf,
                );
            }
        };
        let (p3x, p3y) = (a + b + c, d);
        let (p4x, p4y) = (p3x + arc_len, p3y + arc_len);
        bez(
            [0.0, 0.0, a, 0.0, a + b, 0.0, p3x, p3y],
            true,
            &mut pf,
            &mut add,
        );
        let (cx, cy) = (p - r, r);
        let (a0, a1) = ((p3y - cy).atan2(p3x - cx), (p4y - cy).atan2(p4x - cx));
        for k in 1..=10 {
            let an = a0 + (a1 - a0) * k as f32 / 10.0;
            add(cx + r * an.cos(), cy + r * an.sin(), &mut pf);
        }
        bez(
            [
                p4x,
                p4y,
                p4x + d,
                p4y + c,
                p4x + d,
                p4y + b + c,
                p4x + d,
                p4y + a + b + c,
            ],
            false,
            &mut pf,
            &mut add,
        );
    }
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(key, pf.clone());
    }
    pf
}
/// o raio que cabe num retângulo de meias medidas hw × hh (a curva vai até 1,6 × raio)
pub fn sq_raio(r: f32, hw: f32, hh: f32) -> f32 {
    r.min(hw.min(hh) / 1.6).max(0.0)
}

/// Clockwise contour; renderer-neutral replacement for the Direct2D sink.
pub fn contour(width: f32, height: f32, radius: f32) -> Vec<[f32; 2]> {
    let profile = perfil_sq(sq_raio(radius, width / 2.0, height / 2.0));
    let mut points = Vec::with_capacity(profile.xs.len() * 4 + 4);
    points.push([profile.p, 0.0]);
    for (&x, &y) in profile.xs.iter().zip(&profile.ys) {
        points.push([width - x, y]);
    }
    for (&x, &y) in profile.xs.iter().zip(&profile.ys) {
        points.push([width - y, height - x]);
    }
    for (&x, &y) in profile.xs.iter().zip(&profile.ys) {
        points.push([x, height - y]);
    }
    for (&x, &y) in profile.xs.iter().zip(&profile.ys) {
        points.push([y, x]);
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upstream_curve_stays_inside_small_and_large_rectangles() {
        for (w, h, r) in [
            (64.0, 64.0, 14.0),
            (800.0, 90.0, 20.0),
            (2.0, 1.0, 100.0),
            (0.0, 0.0, 0.0),
        ] {
            for [x, y] in contour(w, h, r) {
                assert!(x.is_finite() && y.is_finite());
                assert!(x >= -0.001 && x <= w + 0.001, "x={x}, w={w}");
                assert!(y >= -0.001 && y <= h + 0.001, "y={y}, h={h}");
            }
        }
        assert!((perfil_sq(10.0).p - 16.0).abs() < 0.001);
    }
}
