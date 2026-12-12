//! Local Quick Look, ported from apps/finder/src/quicklook.rs.
//! Reads are bounded and run away from the UI thread; unsupported media is explicit.
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Vec2};
use gio::prelude::*;
use std::{io::Read, path::Path, sync::mpsc, time::Duration};

pub(super) struct QuickLook {
    uri: String,
    name: String,
    receiver: mpsc::Receiver<Result<Loaded, String>>,
    data: Option<Preview>,
    error: Option<String>,
    metadata: String,
    opened: Option<f64>,
    closing: Option<(f64, f32)>,
    close_requested: bool,
    source: Option<Rect>,
    zoom: f32,
    pan: Vec2,
    scroll: f32,
    open_request: Option<String>,
}
struct Loaded {
    data: LoadedData,
    metadata: String,
}
enum LoadedData {
    Image(image::RgbaImage),
    Text { lines: Vec<String>, truncated: bool },
    Unsupported { reason: String, directory: bool },
}
enum Preview {
    Image(egui::TextureHandle),
    Text { lines: Vec<String>, truncated: bool },
    Unsupported { reason: String, directory: bool },
}
impl QuickLook {
    pub(super) fn new(uri: &str) -> Self {
        let (sender, receiver) = mpsc::sync_channel(1);
        let file = gio::File::for_uri(uri);
        let path = file.path();
        let name = file
            .basename()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| uri.to_owned());
        let spawned = std::thread::Builder::new()
            .name("finder-quicklook".into())
            .spawn(move || {
                let result = path
                    .ok_or_else(|| "此位置不是本地文件，尚未接入远程文件预览".into())
                    .and_then(|path| load(&path));
                let _ = sender.send(result);
            });
        Self {
            uri: uri.into(),
            name,
            receiver,
            data: None,
            error: spawned.err().map(|e| format!("无法启动预览读取：{e}")),
            metadata: String::new(),
            opened: None,
            closing: None,
            close_requested: false,
            source: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            scroll: 0.0,
            open_request: None,
        }
    }
    pub(super) fn uri(&self) -> &str {
        &self.uri
    }
    pub(super) fn set_source_rect(&mut self, rect: Rect) {
        if rect.is_positive() {
            self.source = Some(rect);
        }
    }
    pub(super) fn take_open_request(&mut self) -> Option<String> {
        self.open_request.take()
    }
    pub(super) fn close(&mut self) {
        self.close_requested = true;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, dark: bool, reduced_motion: bool) -> bool {
        if let Ok(result) = self.receiver.try_recv() {
            match result {
                Ok(loaded) => {
                    self.metadata = loaded.metadata;
                    self.data = Some(match loaded.data {
                        LoadedData::Image(image) => {
                            let size = [image.width() as usize, image.height() as usize];
                            Preview::Image(ui.ctx().load_texture(
                                format!("quicklook:{}", self.uri),
                                egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                                egui::TextureOptions::LINEAR,
                            ))
                        }
                        LoadedData::Text { lines, truncated } => Preview::Text { lines, truncated },
                        LoadedData::Unsupported { reason, directory } => {
                            Preview::Unsupported { reason, directory }
                        }
                    });
                }
                Err(error) => self.error = Some(error),
            }
        }
        let now = ui.input(|i| i.time);
        let first_frame = self.opened.is_none();
        let started = *self.opened.get_or_insert(now);
        let open_ease = if reduced_motion {
            1.0
        } else {
            1.0 - (1.0 - ((now - started) / 0.240).clamp(0.0, 1.0) as f32).powi(4)
        };
        if self.close_requested && self.closing.is_none() {
            self.closing = Some((now, open_ease));
        }
        let ease = if let Some((start, from)) = self.closing {
            let t = if reduced_motion {
                1.0
            } else {
                ((now - start) / 0.190).clamp(0.0, 1.0) as f32
            };
            if t >= 1.0 {
                return false;
            }
            from * (1.0 - t * t)
        } else {
            open_ease
        };
        if self.closing.is_some() || open_ease < 1.0 {
            ui.ctx().request_repaint();
        }
        if self.data.is_none() && self.error.is_none() {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let canvas = ui.max_rect();
        let panel = panel_rect(canvas, self.data.as_ref(), is_text_name(&self.name));
        let body = Rect::from_min_max(panel.min + vec2(0.0, 40.0), panel.max);
        let layer = egui::LayerId::new(egui::Order::Foreground, ui.id().with("finder-quicklook"));
        egui::Area::new(layer.id)
            .order(egui::Order::Foreground)
            .fixed_pos(canvas.min)
            .movable(false)
            .fade_in(false)
            .constrain(false)
            .show(ui.ctx(), |area_ui| {
                area_ui.set_min_size(canvas.size());
                let mut overlay = area_ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("quicklook")
                        .layer_id(layer)
                        .max_rect(canvas),
                );
                overlay.set_clip_rect(canvas);
                overlay.set_opacity((ease * 1.6).min(1.0));
                let text_color = if dark {
                    Color32::from_rgb(245, 245, 247)
                } else {
                    Color32::from_rgb(28, 28, 31)
                };
                let secondary = if dark {
                    Color32::from_white_alpha(128)
                } else {
                    Color32::from_black_alpha(128)
                };
                let background = if dark {
                    Color32::from_rgb(28, 28, 31)
                } else {
                    Color32::from_rgb(247, 247, 249)
                };
                // The source has ten low-opacity expanding shadow contours, no dimmed scrim.
                for k in 1..=10 {
                    let k = k as f32;
                    overlay.painter().rect_filled(
                        Rect::from_min_max(
                            panel.min - vec2(k * 2.5, k * 1.5 - 10.0),
                            panel.max + vec2(k * 2.5, k * 3.0 + 10.0),
                        ),
                        12.0 + k * 2.0,
                        Color32::from_black_alpha(8),
                    );
                }
                overlay.painter().rect_filled(panel, 12.0, background);
                let input_allowed = ui.is_enabled() && self.closing.is_none();
                if input_allowed {
                    if ui.input(|i| {
                        i.key_pressed(egui::Key::Escape)
                            || (!first_frame && i.key_pressed(egui::Key::Space))
                    }) {
                        self.close();
                    }
                    if ui.input(|i| {
                        i.pointer.primary_pressed()
                            && i.pointer.interact_pos().is_some_and(|p| !panel.contains(p))
                    }) {
                        self.close();
                    }
                }
                match self.data.as_ref() {
                    Some(Preview::Image(texture)) => {
                        let size = texture.size_vec2();
                        let wheel = if input_allowed && overlay.rect_contains_pointer(body) {
                            wheel(&overlay, 120.0)
                        } else {
                            0.0
                        };
                        if wheel != 0.0 {
                            let old = photo_rect(body, size, self.zoom, self.pan);
                            self.zoom = (self.zoom * 1.0018_f32.powf(wheel)).clamp(1.0, 8.0);
                            if self.zoom <= 1.001 {
                                self.zoom = 1.0;
                                self.pan = Vec2::ZERO;
                            } else if let Some(pointer) =
                                overlay.input(|i| i.pointer.interact_pos())
                            {
                                let fraction = (pointer - old.min) / old.size();
                                let new = photo_rect(body, size, self.zoom, self.pan);
                                self.pan += pointer - (new.min + fraction * new.size());
                            }
                        }
                        let response =
                            overlay.interact(body, overlay.id().with("photo-pan"), Sense::drag());
                        if self.zoom > 1.001 {
                            if response.hovered() {
                                overlay.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }
                            if input_allowed && response.dragged() {
                                self.pan += overlay.input(|i| i.pointer.delta());
                                overlay.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            }
                        }
                        let fitted = photo_rect(body, size, self.zoom, Vec2::ZERO);
                        let extent = (fitted.size() - body.size()).max(Vec2::ZERO) * 0.5;
                        self.pan = self.pan.clamp(-extent, extent);
                        let photo = photo_rect(body, size, self.zoom, self.pan);
                        let dest = photo.intersect(body);
                        let uv = Rect::from_min_max(
                            ((dest.min - photo.min) / photo.size()).to_pos2(),
                            ((dest.max - photo.min) / photo.size()).to_pos2(),
                        );
                        let rounding = egui::CornerRadius {
                            nw: 0,
                            ne: 0,
                            sw: if dest.left() <= body.left() + 0.1
                                && dest.bottom() >= body.bottom() - 0.1
                            {
                                12
                            } else {
                                0
                            },
                            se: if dest.right() >= body.right() - 0.1
                                && dest.bottom() >= body.bottom() - 0.1
                            {
                                12
                            } else {
                                0
                            },
                        };
                        overlay.painter().add(
                            egui::epaint::RectShape::filled(dest, rounding, Color32::WHITE)
                                .with_texture(texture.id(), uv),
                        );
                    }
                    Some(Preview::Text { lines, truncated }) => {
                        let page = Rect::from_min_max(
                            body.min + vec2(14.0, 4.0),
                            body.max - vec2(14.0, 14.0),
                        );
                        overlay.painter().rect_filled(
                            page,
                            6.0,
                            if dark {
                                Color32::from_rgb(41, 41, 43)
                            } else {
                                Color32::WHITE
                            },
                        );
                        let max_scroll =
                            (lines.len() as f32 * 17.0 + 24.0 - page.height()).max(0.0);
                        if input_allowed && overlay.rect_contains_pointer(page) {
                            self.scroll =
                                (self.scroll - wheel(&overlay, 51.0)).clamp(0.0, max_scroll);
                        }
                        let painter = overlay.painter().with_clip_rect(page.shrink(10.0));
                        let first = (self.scroll / 17.0).floor() as usize;
                        for (index, line) in lines.iter().enumerate().skip(first) {
                            let y = page.top() + 12.0 + index as f32 * 17.0 - self.scroll;
                            if y > page.bottom() {
                                break;
                            }
                            painter.text(
                                pos2(page.left() + 14.0, y),
                                Align2::LEFT_TOP,
                                line.chars()
                                    .take((page.width() / 4.0).ceil() as usize + 16)
                                    .collect::<String>(),
                                FontId::monospace(12.0),
                                text_color,
                            );
                        }
                        if max_scroll > 0.0 {
                            let h = (page.height() * page.height() / (page.height() + max_scroll))
                                .max(28.0);
                            let thumb = Rect::from_min_size(
                                pos2(
                                    page.right() - 12.0,
                                    page.top() + (page.height() - h) * self.scroll / max_scroll,
                                ),
                                vec2(4.5, h),
                            );
                            overlay.painter().rect_filled(
                                thumb,
                                2.25,
                                if dark {
                                    Color32::from_white_alpha(89)
                                } else {
                                    Color32::from_black_alpha(77)
                                },
                            );
                            let response = overlay.interact(
                                Rect::from_min_max(pos2(page.right() - 15.0, page.top()), page.max),
                                overlay.id().with("text-scroll"),
                                Sense::drag(),
                            );
                            if input_allowed && response.dragged() {
                                self.scroll = (self.scroll
                                    + overlay.input(|i| i.pointer.delta().y) * max_scroll
                                        / (page.height() - h).max(1.0))
                                .clamp(0.0, max_scroll);
                            }
                        }
                        if *truncated {
                            label(
                                &overlay,
                                Rect::from_min_max(
                                    pos2(body.left() + 18.0, body.bottom() - 14.0),
                                    body.max - vec2(18.0, 0.0),
                                ),
                                "仅预览前 1 MiB / 20,000 行",
                                10.0,
                                secondary,
                                Align2::RIGHT_CENTER,
                            );
                        }
                    }
                    Some(Preview::Unsupported { reason, directory }) => {
                        let size = (body.height() - 150.0).clamp(32.0, 200.0);
                        let top = body.top() + ((body.height() - size - 110.0) * 0.5).max(8.0);
                        let icon = Rect::from_center_size(
                            pos2(body.center().x, top + size * 0.5),
                            vec2(size, size),
                        );
                        if *directory {
                            egui::Image::from_bytes(
                                "bytes://quicklook-folder",
                                include_bytes!("../../../icones/tahoe/folder default.png"),
                            )
                            .paint_at(&overlay, icon);
                        } else {
                            super::finder_content::document(&overlay, icon, &self.name);
                        }
                        let y = icon.bottom() + 16.0;
                        label(
                            &overlay,
                            Rect::from_min_max(
                                pos2(body.left() + 20.0, y),
                                pos2(body.right() - 20.0, y + 26.0),
                            ),
                            &self.name,
                            14.0,
                            text_color,
                            Align2::CENTER_CENTER,
                        );
                        label(
                            &overlay,
                            Rect::from_min_max(
                                pos2(body.left() + 20.0, y + 28.0),
                                pos2(body.right() - 20.0, y + 48.0),
                            ),
                            &self.metadata,
                            11.5,
                            secondary,
                            Align2::CENTER_CENTER,
                        );
                        label(
                            &overlay,
                            Rect::from_min_max(
                                pos2(body.left() + 20.0, y + 50.0),
                                pos2(body.right() - 20.0, y + 90.0),
                            ),
                            reason,
                            12.0,
                            secondary,
                            Align2::CENTER_CENTER,
                        );
                    }
                    None => {
                        label(
                            &overlay,
                            body.shrink(30.0),
                            self.error.as_deref().unwrap_or("正在读取…"),
                            13.0,
                            secondary,
                            Align2::CENTER_CENTER,
                        );
                    }
                }
                let bar = Rect::from_min_size(panel.min, vec2(panel.width(), 40.0));
                let alpha = if matches!(self.data, Some(Preview::Image(_))) {
                    219
                } else {
                    255
                };
                overlay.painter().with_clip_rect(bar).rect_filled(
                    panel,
                    12.0,
                    if dark {
                        Color32::from_rgba_unmultiplied(48, 48, 51, alpha)
                    } else {
                        Color32::from_rgba_unmultiplied(237, 237, 238, alpha)
                    },
                );
                overlay.painter().line_segment(
                    [
                        bar.left_bottom() - vec2(0.0, 0.5),
                        bar.right_bottom() - vec2(0.0, 0.5),
                    ],
                    Stroke::new(
                        1.0,
                        if dark {
                            Color32::from_white_alpha(26)
                        } else {
                            Color32::from_black_alpha(23)
                        },
                    ),
                );
                let close = Rect::from_min_size(panel.min + vec2(10.0, 10.0), vec2(20.0, 20.0));
                overlay.painter().circle_filled(
                    close.center(),
                    9.0,
                    if dark {
                        Color32::from_white_alpha(41)
                    } else {
                        Color32::from_black_alpha(26)
                    },
                );
                overlay.painter().line_segment(
                    [
                        close.center() - vec2(3.0, 3.0),
                        close.center() + vec2(3.0, 3.0),
                    ],
                    Stroke::new(1.5, secondary),
                );
                overlay.painter().line_segment(
                    [
                        close.center() + vec2(-3.0, 3.0),
                        close.center() + vec2(3.0, -3.0),
                    ],
                    Stroke::new(1.5, secondary),
                );
                if overlay
                    .interact(close, overlay.id().with("close"), Sense::click())
                    .clicked()
                    && input_allowed
                {
                    self.close();
                }
                let open = Rect::from_min_size(
                    pos2(panel.right() - 72.0, panel.top() + 8.0),
                    vec2(60.0, 24.0),
                );
                overlay.painter().rect_filled(
                    open,
                    6.0,
                    if dark {
                        Color32::from_white_alpha(31)
                    } else {
                        Color32::from_black_alpha(18)
                    },
                );
                label(
                    &overlay,
                    open,
                    "打开",
                    12.0,
                    text_color,
                    Align2::CENTER_CENTER,
                );
                if overlay
                    .interact(open, overlay.id().with("open"), Sense::click())
                    .clicked()
                    && input_allowed
                {
                    self.open_request = Some(self.uri.clone());
                }
                let share = Rect::from_min_size(
                    pos2(open.left() - 32.0, panel.top() + 8.0),
                    vec2(24.0, 24.0),
                );
                let muted = secondary.gamma_multiply(0.45);
                let c = share.center();
                overlay.painter().line_segment(
                    [c + vec2(-6.0, -1.0), c + vec2(-6.0, 7.0)],
                    Stroke::new(1.2, muted),
                );
                overlay.painter().line_segment(
                    [c + vec2(-6.0, 7.0), c + vec2(6.0, 7.0)],
                    Stroke::new(1.2, muted),
                );
                overlay.painter().line_segment(
                    [c + vec2(6.0, 7.0), c + vec2(6.0, -1.0)],
                    Stroke::new(1.2, muted),
                );
                overlay.painter().line_segment(
                    [c + vec2(0.0, 2.0), c + vec2(0.0, -7.0)],
                    Stroke::new(1.2, muted),
                );
                overlay.painter().line_segment(
                    [c + vec2(-3.0, -4.0), c + vec2(0.0, -7.0)],
                    Stroke::new(1.2, muted),
                );
                overlay.painter().line_segment(
                    [c + vec2(0.0, -7.0), c + vec2(3.0, -4.0)],
                    Stroke::new(1.2, muted),
                );
                overlay
                    .interact(share, overlay.id().with("share"), Sense::hover())
                    .on_hover_text("此 Linux 端尚未接入统一分享服务");
                label(
                    &overlay,
                    Rect::from_min_max(
                        pos2(close.right() + 12.0, bar.top()),
                        pos2(share.left() - 8.0, bar.bottom()),
                    ),
                    &self.name,
                    13.0,
                    text_color,
                    Align2::CENTER_CENTER,
                );
                let (scale, center) = if let Some(source) = self.source {
                    let start =
                        (source.width() / panel.width()).max(source.height() / panel.height());
                    (
                        start + (1.0 - start) * ease,
                        source.center().lerp(panel.center(), ease),
                    )
                } else {
                    (0.94 + 0.06 * ease, panel.center())
                };
                ui.ctx().transform_layer_shapes(
                    layer,
                    egui::emath::TSTransform {
                        scaling: scale,
                        translation: center.to_vec2() - panel.center().to_vec2() * scale,
                    },
                );
            });
        if self.close_requested {
            ui.ctx().request_repaint();
        }
        true
    }
}
fn panel_rect(canvas: Rect, data: Option<&Preview>, text: bool) -> Rect {
    let max = vec2(
        (canvas.width() - 80.0).clamp(120.0, 960.0),
        (canvas.height() - 70.0).clamp(100.0, 720.0),
    );
    let mut size = if text {
        vec2(760.0, 580.0)
    } else {
        vec2(540.0, 440.0)
    };
    if let Some(Preview::Image(texture)) = data {
        let image = texture.size_vec2();
        let k = (max.x / image.x).min((max.y - 40.0) / image.y).min(1.4);
        size = vec2((image.x * k).max(420.0), image.y * k + 40.0);
    }
    Rect::from_center_size(canvas.center() + vec2(0.0, 8.0), size.min(max))
}
fn photo_rect(body: Rect, size: Vec2, zoom: f32, pan: Vec2) -> Rect {
    let scale = (body.width() / size.x).min(body.height() / size.y);
    Rect::from_center_size(body.center() + pan, size * scale * zoom)
}
fn wheel(ui: &egui::Ui, notch: f32) -> f32 {
    ui.input(|i| {
        i.events
            .iter()
            .filter_map(|event| {
                if let egui::Event::MouseWheel { unit, delta, .. } = event {
                    Some(match unit {
                        egui::MouseWheelUnit::Line => delta.y * notch,
                        egui::MouseWheelUnit::Point => delta.y,
                        egui::MouseWheelUnit::Page => delta.y * notch * 3.0,
                    })
                } else {
                    None
                }
            })
            .sum()
    })
}
fn label(ui: &egui::Ui, rect: Rect, value: &str, size: f32, color: Color32, align: Align2) {
    let mut job = egui::text::LayoutJob::simple(
        value.into(),
        FontId::proportional(size),
        color,
        rect.width().max(1.0),
    );
    job.halign = align.x();
    job.wrap.max_rows = if rect.height() > 30.0 { 3 } else { 1 };
    let galley = ui.painter().layout_job(job);
    let x = match align.x() {
        egui::Align::Min => rect.left(),
        egui::Align::Center => rect.center().x,
        egui::Align::Max => rect.right(),
    };
    let y = match align.y() {
        egui::Align::Min => rect.top(),
        egui::Align::Center => rect.center().y - galley.size().y * 0.5,
        egui::Align::Max => rect.bottom() - galley.size().y,
    };
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos2(x, y), galley, color);
}
fn is_text_name(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "log"
            | "json"
            | "xml"
            | "csv"
            | "ini"
            | "cfg"
            | "yaml"
            | "yml"
            | "cpp"
            | "c"
            | "h"
            | "hpp"
            | "cs"
            | "py"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "html"
            | "htm"
            | "css"
            | "cmd"
            | "bat"
            | "ps1"
            | "sh"
            | "toml"
            | "rs"
            | "go"
            | "java"
            | "kt"
            | "lua"
            | "sql"
            | "reg"
            | "srt"
    ) || name == ".gitignore"
}
fn load(path: &Path) -> Result<Loaded, String> {
    let metadata = std::fs::metadata(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| gio::glib::DateTime::from_unix_local(d.as_secs() as i64).ok())
        .and_then(|date| date.format("%Y/%m/%d %H:%M").ok())
        .map(|date| date.to_string())
        .unwrap_or_else(|| "—".into());
    let description = if metadata.is_dir() {
        format!("文件夹 · 修改于 {modified}")
    } else {
        format!("{} 字节 · 修改于 {modified}", metadata.len())
    };
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let data = if metadata.is_dir() {
        LoadedData::Unsupported {
            reason: "文件夹内容可在 Finder 中打开查看".into(),
            directory: true,
        }
    } else if !metadata.is_file() {
        return Err("此位置不是普通文件，未读取设备或管道".into());
    } else if is_text_name(name) {
        let (lines, truncated) = read_text(path, metadata.len())?;
        LoadedData::Text { lines, truncated }
    } else if matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "ico"
    ) {
        if metadata.len() > 32 * 1024 * 1024 {
            return Err("图片超过 32 MiB 预览读取上限".into());
        }
        let mut reader = image::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|e| format!("图片无法解码或超过 8192 像素 / 64 MiB 解码上限：{e}"))?;
        let decoded = if decoded.width() > 4096 || decoded.height() > 4096 {
            decoded.thumbnail(4096, 4096)
        } else {
            decoded
        };
        LoadedData::Image(decoded.to_rgba8())
    } else {
        LoadedData::Unsupported {
            reason: "此文件类型尚未接入 Quick Look 预览，可用默认应用打开".into(),
            directory: false,
        }
    };
    Ok(Loaded {
        data,
        metadata: description,
    })
}
fn read_text(path: &Path, size: u64) -> Result<(Vec<String>, bool), String> {
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]))
                .collect::<Vec<_>>(),
        )
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|v| u16::from_be_bytes([v[0], v[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        match std::str::from_utf8(bytes) {
            Ok(text) => text.into(),
            Err(error) if size > LIMIT && error.valid_up_to() + 4 >= bytes.len() => {
                String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
            }
            Err(_) => return Err("文本不是有效 UTF-8 或带 BOM 的 UTF-16；未猜测编码".into()),
        }
    };
    let mut source = text.split('\n');
    let lines = source
        .by_ref()
        .take(20_000)
        .map(|line| line.trim_end_matches('\r').replace('\t', "    "))
        .collect();
    let truncated = size > LIMIT || source.next().is_some();
    Ok((lines, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;
    #[test]
    fn opening_space_is_not_reused_as_close_and_close_animates() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("small.txt");
        std::fs::write(&path, "hello").unwrap();
        let mut preview = QuickLook::new(&wacos_linux_preview::finder_model::uri_for_path(path));
        let context = egui::Context::default();
        let frame = |preview: &mut QuickLook, time: f64, space: bool| {
            let mut alive = false;
            let events = if space {
                vec![egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: Some(egui::Key::Space),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    alive = preview.show(ui, false, false);
                });
            });
            alive
        };
        assert!(frame(&mut preview, 0.0, true));
        assert!(!preview.close_requested);
        assert!(frame(&mut preview, 0.3, false));
        assert!(frame(&mut preview, 0.4, true));
        assert!(preview.close_requested);
        assert!(frame(&mut preview, 0.41, false));
        assert!(!frame(&mut preview, 0.61, false));
    }
    #[test]
    fn modal_layer_receives_image_zoom_pan_text_wheel_and_close_click() {
        let context = egui::Context::default();
        let mut preview = QuickLook::new("file:///no-preview-test-file");
        preview.receiver = mpsc::channel().1;
        let image = egui::ColorImage::filled([512, 512], Color32::from_rgb(20, 80, 160));
        preview.data = Some(Preview::Image(context.load_texture(
            "test-actual-image",
            image,
            egui::TextureOptions::LINEAR,
        )));
        let frame = |preview: &mut QuickLook, time: f64, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = context.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        preview.show(ui, false, false);
                    });
            });
        };
        frame(&mut preview, 0.0, vec![]);
        frame(&mut preview, 0.3, vec![]);
        frame(
            &mut preview,
            0.4,
            vec![
                egui::Event::PointerMoved(pos2(530.0, 350.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, 3.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            preview.zoom > 1.5,
            "the registered modal must receive the wheel"
        );
        let pointer = |position, pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut preview, 0.5, vec![pointer(pos2(530.0, 350.0), true)]);
        frame(
            &mut preview,
            0.6,
            vec![egui::Event::PointerMoved(pos2(570.0, 380.0))],
        );
        assert!(
            preview.pan.length() > 10.0,
            "zoomed image must respond to drag"
        );
        frame(&mut preview, 0.7, vec![pointer(pos2(570.0, 380.0), false)]);
        preview.data = Some(Preview::Text {
            lines: vec!["actual line".into(); 200],
            truncated: false,
        });
        frame(
            &mut preview,
            0.8,
            vec![
                egui::Event::PointerMoved(pos2(530.0, 350.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, -1.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert_eq!(
            preview.scroll, 51.0,
            "text wheel must use the source 51 DIP step"
        );
        let panel = panel_rect(
            Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0)),
            preview.data.as_ref(),
            false,
        );
        let close = panel.min + vec2(20.0, 20.0);
        frame(
            &mut preview,
            0.9,
            vec![egui::Event::PointerMoved(close), pointer(close, true)],
        );
        frame(&mut preview, 1.0, vec![pointer(close, false)]);
        assert!(
            preview.close_requested,
            "close button must be clickable on modal layer"
        );
    }
    #[test]
    fn small_images_keep_native_pixels_instead_of_expensive_upsampling() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.png");
        image::RgbImage::from_pixel(640, 420, image::Rgb([10, 20, 30]))
            .save(&path)
            .unwrap();
        let loaded = load(&path).unwrap();
        let LoadedData::Image(image) = loaded.data else {
            panic!("expected actual decoded image")
        };
        assert_eq!(image.dimensions(), (640, 420));
        assert_eq!(image.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }
    #[test]
    fn text_reads_are_bounded_and_support_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.txt");
        let mut text = vec![b'a'; 1024 * 1024 + 20];
        text[1] = b'\t';
        std::fs::write(&path, text).unwrap();
        let (lines, truncated) = read_text(&path, 1024 * 1024 + 20).unwrap();
        assert!(truncated);
        assert_eq!(lines[0].len(), 1024 * 1024 + 3);
        std::fs::write(&path, [0xff, 0xfe, b'A', 0, b'\n', 0, b'B', 0]).unwrap();
        let (lines, truncated) = read_text(&path, 8).unwrap();
        assert_eq!(lines, ["A", "B"]);
        assert!(!truncated);
    }
    #[test]
    fn line_count_and_binary_fail_explicitly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.txt");
        std::fs::write(&path, "x\n".repeat(20_005)).unwrap();
        let (lines, truncated) = read_text(&path, 40010).unwrap();
        assert_eq!(lines.len(), 20000);
        assert!(truncated);
        std::fs::write(&path, [0x80, 0, 0xfe]).unwrap();
        assert!(read_text(&path, 3).is_err());
    }
    #[test]
    fn default_panel_and_zoom_match_source() {
        let rect = panel_rect(
            Rect::from_min_size(Pos2::ZERO, vec2(1060.0, 680.0)),
            None,
            true,
        );
        assert_eq!(rect.size(), vec2(760.0, 580.0));
        assert_eq!(rect.center(), pos2(530.0, 348.0));
        let image = photo_rect(
            Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0)),
            vec2(100.0, 100.0),
            2.0,
            Vec2::ZERO,
        );
        assert_eq!(image.size(), vec2(800.0, 800.0));
    }
}
