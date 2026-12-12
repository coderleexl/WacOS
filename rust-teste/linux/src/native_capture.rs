//! Capture a focused native child without closing it. Immediate Glow viewports
//! require the framebuffer callback, rather than the root Screenshot command.
use super::{glass::GlassRenderer, *};
#[derive(Default)]
pub(super) struct NativeCapture {
    sequence: usize,
    pending: Option<PathBuf>,
    request: Option<Receiver<Result<egui::ColorImage, String>>>,
}
impl NativeCapture {
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        directory: Option<&PathBuf>,
        prefix: &str,
        message: &mut String,
    ) {
        if let Some(receiver) = &self.request {
            match receiver.try_recv() {
                Ok(result) => {
                    self.request = None;
                    if let Some(path) = self.pending.take() {
                        match result {
                            Ok(frame) => {
                                let bytes: Vec<_> = frame
                                    .pixels
                                    .iter()
                                    .flat_map(|pixel| pixel.to_array())
                                    .collect();
                                if let Err(error) = image::save_buffer(
                                    path,
                                    &bytes,
                                    frame.width() as u32,
                                    frame.height() as u32,
                                    image::ColorType::Rgba8,
                                ) {
                                    *message = error.to_string();
                                }
                            }
                            Err(error) => *message = error,
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.request = None;
                    self.pending = None;
                    *message = "截图读取未完成".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.request.is_none() && ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            if let Some(directory) = directory {
                self.sequence += 1;
                self.pending = Some(directory.join(format!("{prefix}-{:03}.png", self.sequence)));
                let (sender, receiver) = mpsc::sync_channel(1);
                self.request = Some(receiver);
                ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::new(("native-capture", prefix)),
                ))
                .add(GlassRenderer::capture(ctx.content_rect(), sender));
            }
        }
        if self.request.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}
