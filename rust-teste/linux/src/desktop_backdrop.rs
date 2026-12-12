//! Client-area mapping of the optional X11 capture into the GPU backdrop.
use super::*;
use wacos_linux_preview::backdrop_x11::{CaptureConfig, X11Backdrop};

pub(super) struct LiveBackdrop {
    worker: X11Backdrop,
    last_pixels: Option<image::RgbaImage>,
    last_error: String,
    reported: bool,
}
impl LiveBackdrop {
    pub(super) fn new(wallpaper: image::RgbaImage) -> Result<Self, String> {
        let worker = X11Backdrop::spawn(CaptureConfig {
            wallpaper: Some(wallpaper),
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
        Ok(Self {
            worker,
            last_pixels: None,
            last_error: String::new(),
            reported: false,
        })
    }
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        renderer: &Arc<Mutex<GlassRenderer>>,
    ) -> Option<String> {
        ctx.request_repaint_after(Duration::from_millis(67));
        let result = self.worker.take_latest()?;
        let error = match result {
            Ok(frame) => {
                // No frame is accepted until the current preview hierarchy was
                // positively excluded. A missing PID must not create feedback.
                if frame.excluded_windows.is_empty() {
                    return self.error("等待预览窗口登记后再采样背景".into());
                }
                if !self.reported {
                    eprintln!(
                        "BACKDROP_READY {}",
                        serde_json::json!({"excluded":frame.excluded_windows,"captured":frame.captured_windows,"has_client_content":frame.has_client_content,"background":format!("{:?}",frame.background)})
                    );
                    self.reported = true;
                }
                // egui-winit reports inner_rect in egui points (including zoom).
                let density = ctx.pixels_per_point();
                let inner = ctx.input(|i| i.viewport().inner_rect);
                let inner = inner?;
                let pixels = crop_client(&frame.rgba, frame.origin, inner, density)?;
                if self.last_pixels.as_ref() != Some(&pixels) {
                    if let Ok(mut renderer) = renderer.lock() {
                        renderer.update_background(&pixels);
                    }
                    self.last_pixels = Some(pixels);
                }
                let recovered = !self.last_error.is_empty();
                self.last_error.clear();
                return recovered.then(String::new);
            }
            Err(error) => format!("实时桌面背景暂不可用：{error}"),
        };
        self.error(error)
    }
    fn error(&mut self, error: String) -> Option<String> {
        if self.last_error == error {
            None
        } else {
            self.last_error = error.clone();
            Some(error)
        }
    }
}
fn crop_client(
    source: &image::RgbaImage,
    origin: [i32; 2],
    client: Rect,
    density: f32,
) -> Option<image::RgbaImage> {
    if !density.is_finite() || density <= 0.0 {
        return None;
    }
    let width = (client.width() * density).round() as u32;
    let height = (client.height() * density).round() as u32;
    if width == 0 || height == 0 || width as u64 * height as u64 > 32 * 1024 * 1024 {
        return None;
    }
    let left = (client.left() * density).round() as i64 - i64::from(origin[0]);
    let top = (client.top() * density).round() as i64 - i64::from(origin[1]);
    let sx = left.max(0).min(i64::from(source.width()));
    let sy = top.max(0).min(i64::from(source.height()));
    let right = (left + i64::from(width)).clamp(0, i64::from(source.width()));
    let bottom = (top + i64::from(height)).clamp(0, i64::from(source.height()));
    let mut result = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
    if right > sx && bottom > sy {
        let visible = image::imageops::crop_imm(
            source,
            sx as u32,
            sy as u32,
            (right - sx) as u32,
            (bottom - sy) as u32,
        )
        .to_image();
        image::imageops::replace(&mut result, &visible, sx - left, sy - top);
    }
    Some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_crop_keeps_root_coordinates_and_offscreen_padding() {
        let source =
            image::RgbaImage::from_fn(12, 8, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        let crop = crop_client(
            &source,
            [0, 0],
            Rect::from_min_size(pos2(2.0, 1.0), vec2(3.0, 2.0)),
            2.0,
        )
        .unwrap();
        assert_eq!(crop.dimensions(), (6, 4));
        assert_eq!(crop.get_pixel(0, 0).0, [4, 2, 0, 255]);
        assert_eq!(crop.get_pixel(5, 3).0, [9, 5, 0, 255]);
        let crop = crop_client(
            &source,
            [0, 0],
            Rect::from_min_size(pos2(-2.0, -1.0), vec2(4.0, 3.0)),
            1.0,
        )
        .unwrap();
        assert_eq!(crop.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(crop.get_pixel(2, 1).0, [0, 0, 0, 255]);
        assert_eq!(crop.get_pixel(3, 2).0, [1, 1, 0, 255]);
    }
}
