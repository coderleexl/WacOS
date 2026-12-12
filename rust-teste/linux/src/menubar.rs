//! Menubar actions available in the Linux session.
use super::*;

impl Shell {
    pub(super) fn menubar_height(&self) -> f32 {
        let base = match self.settings.theme() {
            wacos_linux_preview::theme::Theme::Sequoia => 26.0,
            wacos_linux_preview::theme::Theme::Leopard => 22.0,
            _ => 30.0,
        };
        base + match self.settings.value("barra_altura", "padrao") {
            "menor" => -3.0,
            "maior" => 6.0,
            _ => 0.0,
        }
    }
    pub(super) fn menus(&mut self, ui: &mut egui::Ui, canvas: Rect) {
        if self.settings.enabled("barra_desligada", false) {
            return;
        }
        let height = self.menubar_height();
        let dy = (height - 30.0) / 2.0;
        let bar = Rect::from_min_size(canvas.min, vec2(canvas.width(), height));
        ui.painter()
            .rect_filled(bar, 0, Color32::from_black_alpha(12));
        for row in 0..2 {
            for col in 0..2 {
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        bar.min + vec2(16.0 + col as f32 * 6.0, 9.0 + dy + row as f32 * 6.0),
                        vec2(5.0, 5.0),
                    ),
                    1,
                    Color32::WHITE,
                );
            }
        }
        let logo = ui.interact(
            Rect::from_min_size(bar.min + vec2(8.0, 0.0), vec2(34.0, height)),
            egui::Id::new("system-menu"),
            Sense::click(),
        );
        self.menubar_popup(ui, canvas, logo, "WacOS");
        let mut x = 45.0;
        for (title, w) in [
            ("WacOS", 69.0),
            ("文件", 48.0),
            ("编辑", 48.0),
            ("显示", 48.0),
            ("窗口", 48.0),
            ("帮助", 48.0),
        ] {
            let r = Rect::from_min_size(bar.min + vec2(x, 0.0), vec2(w, height));
            let response = ui.interact(r, egui::Id::new(("menu", title)), Sense::click());
            if response.hovered()
                || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response))
            {
                ui.painter().rect_filled(
                    r.shrink2(vec2(1.0, 2.0)),
                    13,
                    Color32::from_white_alpha(if self.settings.dark { 61 } else { 140 }),
                );
            }
            text(ui, r.center(), Align2::CENTER_CENTER, title, 13.0, 1.0);
            self.menubar_popup(ui, canvas, response, title);
            x += w;
        }
        let seconds = self.settings.enabled("relogio_segundos", false);
        let clock = if self.settings.value("relogio_formato", "auto") == "12" {
            if seconds {
                "%I:%M:%S %p"
            } else {
                "%I:%M %p"
            }
        } else if seconds {
            "%H:%M:%S"
        } else {
            "%H:%M"
        };
        let format = if self.settings.enabled("relogio_curto", false) {
            clock.to_owned()
        } else {
            format!("%a %b %d  {clock}")
        };
        let time = gio::glib::DateTime::now_local()
            .ok()
            .and_then(|t| t.format(&format).ok())
            .map(|s| s.to_string())
            .unwrap_or_default();
        // Longer localized dates and 12-hour clocks with seconds must not
        // paint over the Control Center button or its neighboring status icons.
        let clock_width = ui
            .painter()
            .layout_no_wrap(time.clone(), FontId::proportional(12.0), Color32::WHITE)
            .size()
            .x;
        let control_offset = (clock_width + 56.0).max(204.0);
        if seconds {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        text(
            ui,
            pos2(bar.right() - 14.0, bar.center().y),
            Align2::RIGHT_CENTER,
            &time,
            12.0,
            1.0,
        );
        let control = Rect::from_min_size(
            pos2(bar.right() - control_offset, bar.top() + 3.0 + dy),
            vec2(32.0, 24.0),
        );
        let response = ui.interact(control, egui::Id::new("control-toggle"), Sense::click());
        if response.clicked() {
            self.toggle(Panel::Controls);
        }
        if self.transition.panel == Panel::Controls && self.transition.animation.is_visible() {
            ui.painter().rect_filled(
                control.expand2(vec2(0.0, 1.0)),
                13,
                Color32::from_white_alpha(56),
            );
        }
        for (y, knob) in [(10.0, 9.0), (18.0, 18.0)] {
            ui.painter().rect_stroke(
                Rect::from_min_size(
                    pos2(control.left() + 5.0, bar.top() + y + dy - 2.0),
                    vec2(20.0, 5.0),
                ),
                3,
                Stroke::new(1.2, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
            ui.painter().circle_filled(
                pos2(control.left() + knob, bar.top() + y + dy + 0.5),
                2.0,
                Color32::WHITE,
            );
        }
        if self.settings.enabled("barra_spotlight", true) {
            let search = Rect::from_min_size(
                pos2(bar.right() - control_offset - 38.0, bar.top() + 3.0 + dy),
                vec2(30.0, 24.0),
            );
            search_glyph(ui, search.center(), 6.0, Color32::WHITE);
            if ui
                .interact(search, egui::Id::new("search-toggle"), Sense::click())
                .clicked()
            {
                self.toggle(Panel::Spotlight);
            }
        }
        let mut x = bar.right() - control_offset - 68.0;
        for (key, default, symbol, detail, label) in [
            (
                "barra_wifi",
                true,
                "wifi",
                wacos_linux_preview::control_layout::Detail::Wifi,
                "Wi-Fi",
            ),
            (
                "barra_bluetooth",
                false,
                "proprio.bluetooth",
                wacos_linux_preview::control_layout::Detail::Bluetooth,
                "蓝牙",
            ),
            (
                "barra_som",
                false,
                "speaker.wave.2.fill",
                wacos_linux_preview::control_layout::Detail::Sound,
                "声音",
            ),
        ] {
            if !self.settings.enabled(key, default) {
                continue;
            }
            let hit = Rect::from_center_size(pos2(x, bar.center().y), vec2(28.0, height));
            self.control_symbol(
                ui,
                symbol,
                Rect::from_center_size(hit.center(), vec2(17.0, 17.0)),
                Color32::WHITE,
            );
            let response = ui.interact(hit, egui::Id::new(("menubar-module", key)), Sense::click());
            if response.clicked() {
                if self.transition.panel != Panel::Controls
                    || !self.transition.animation.is_visible()
                {
                    self.toggle(Panel::Controls);
                }
                let id = match detail {
                    wacos_linux_preview::control_layout::Detail::Wifi => "wifi",
                    wacos_linux_preview::control_layout::Detail::Bluetooth => "bluetooth",
                    _ => "som",
                };
                let source = self
                    .control_edit
                    .layout()
                    .slots
                    .iter()
                    .find(|slot| slot.control.id == id)
                    .map(|slot| slot.bounds)
                    .unwrap_or(wacos_linux_preview::control_layout::Bounds::new(
                        8.0, 8.0, 140.0, 64.0,
                    ));
                self.open_control_detail(detail, source);
            }
            response.on_hover_text(label);
            x -= 29.0;
        }
    }
    fn menubar_popup(
        &mut self,
        ui: &egui::Ui,
        canvas: Rect,
        response: egui::Response,
        title: &str,
    ) {
        egui::Popup::menu(&response)
            .frame(egui::Frame::NONE.inner_margin(7.0))
            .show(|ui| {
                ui.set_min_width(190.0);
                let background = ui.painter().add(egui::Shape::Noop);
                match title {
                    "WacOS" => {
                        if ui.button("关于 WacOS").clicked() {
                            self.status = "WacOS · Linux 预览版 · Rust".into();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("系统设置…").clicked() {
                            self.open_settings(None);
                            ui.close();
                        }
                        if ui.button("应用程序").clicked() {
                            self.toggle(Panel::Apps);
                            ui.close();
                        }
                        if ui.button("Spotlight 搜索").clicked() {
                            self.toggle(Panel::Spotlight);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("退出 WacOS    Ctrl Q").clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    "文件" => {
                        if ui.button("个人文件夹").clicked() {
                            self.open_location(&gio::glib::home_dir());
                            ui.close();
                        }
                        if ui.button("下载").clicked() {
                            if let Some(path) =
                                gio::glib::user_special_dir(gio::glib::UserDirectory::Downloads)
                            {
                                self.open_location(&path);
                            } else {
                                self.status = "未设置下载文件夹".into();
                            }
                            ui.close();
                        }
                    }
                    "编辑" => {
                        ui.add_enabled(false, egui::Button::new("撤销"));
                        ui.add_enabled(false, egui::Button::new("剪切"));
                        ui.add_enabled(false, egui::Button::new("复制"));
                        ui.add_enabled(false, egui::Button::new("粘贴"));
                    }
                    "显示" => {
                        if ui.button("控制中心").clicked() {
                            self.toggle(Panel::Controls);
                            ui.close();
                        }
                        ui.separator();
                        ui.checkbox(&mut self.magnify, "Dock 放大");
                        ui.checkbox(&mut self.reduced, "减少动态效果");
                        if ui
                            .button(if self.settings.dark {
                                "切换浅色外观"
                            } else {
                                "切换深色外观"
                            })
                            .clicked()
                        {
                            self.toggle_appearance();
                            ui.close();
                        }
                    }
                    "窗口" => {
                        let windows = self.windows.windows.clone();
                        if windows.is_empty() {
                            ui.add_enabled(false, egui::Button::new("没有可用窗口"));
                        }
                        for window in windows {
                            if ui.button(short_name(&window.title, 28)).clicked() {
                                self.window_action = Some(window_manager::request_action(
                                    WindowAction::Activate(window.id),
                                ));
                                ui.close();
                            }
                        }
                    }
                    _ => {
                        if ui.button("WacOS 使用说明").clicked() {
                            self.open_location(&asset("rust-teste/linux/README.md"));
                            ui.close();
                        }
                    }
                }
                let style = GlassStyle {
                    radius: 10.0,
                    tint: if self.settings.dark {
                        [0.12, 0.12, 0.13, 0.82]
                    } else {
                        [0.97, 0.97, 0.98, 0.84]
                    },
                    dark: self.settings.dark,
                    min_frost: 10.0,
                    ..Default::default()
                };
                ui.painter().set(
                    background,
                    GlassRenderer::glass(&self.renderer, ui.min_rect().expand(7.0), canvas, style),
                );
            });
        let _ = ui;
    }
    fn open_location(&mut self, path: &std::path::Path) {
        use gio::prelude::FileExt;
        let uri = gio::File::for_path(path).uri();
        if let Err(error) =
            gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>)
        {
            self.status = error.to_string();
        }
    }
}
