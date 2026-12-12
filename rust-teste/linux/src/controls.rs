//! Tahoe control-center geometry and source assets from shell/src/central.rs.
use super::control_services::{self, ControlOperation};
use super::*;
use wacos_linux_preview::{
    brightness,
    control_edit::DragSource,
    control_layout::{self, Bounds, Detail},
    media::{self, MediaAction, PlaybackState},
};

impl Shell {
    pub(super) fn controls(&mut self, ui: &mut egui::Ui, canvas: Rect, state: motion::Panel) {
        let origin = pos2(canvas.right() - 324.0, self.menubar_height() + 4.0);
        let anchor = origin + vec2(control_layout::PANEL_WIDTH * 0.8, 0.0);
        let transform = |r: Rect| {
            Rect::from_min_max(
                anchor + (r.min - anchor) * state.scale,
                anchor + (r.max - anchor) * state.scale,
            )
        };
        let placed = |bounds: Bounds| transform(bounds_rect(bounds, origin));
        if self.control_edit.detail.is_some() {
            self.control_detail_view(ui, canvas, origin, state);
            return;
        }
        if self.control_edit.editing {
            self.control_gallery(ui, canvas, origin, state);
        }
        let editing = self.control_edit.editing;
        let mut layout = self.control_edit.layout();
        let pane = placed(Bounds::new(
            0.0,
            0.0,
            308.0,
            layout.panel_height(editing, None),
        ));
        // Empty gaps belong to this panel too; they must not dismiss it.
        ui.interact(pane, egui::Id::new("control-panel"), Sense::click());
        if editing && self.control_edit.is_pressed() {
            if ui.input(|i| !i.pointer.primary_down() && !i.pointer.primary_released()) {
                self.control_edit.cancel_drag();
            } else if let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
                let local = anchor + (pointer - anchor) / state.scale.max(0.01) - origin;
                self.control_edit
                    .update_drag([local.x, local.y], pane.contains(pointer));
                if ui.input(|i| i.pointer.primary_released()) {
                    self.control_edit.release(pane.contains(pointer));
                }
                layout = self.control_edit.layout();
            } else if ui.input(|i| !i.pointer.primary_down()) {
                self.control_edit.cancel_drag();
            }
        }
        let dragged = self.control_edit.dragged_id().map(str::to_owned);
        layout
            .slots
            .sort_by_key(|slot| dragged.as_deref() == Some(slot.control.id));
        let white = Color32::WHITE.gamma_multiply(state.fade * 0.96);
        let secondary = Color32::WHITE.gamma_multiply(state.fade * 0.72);
        let busy = self.system_action.is_some() || self.control_details.busy() || editing;
        for slot in &layout.slots {
            let id = slot.control.id;
            let index = legacy_index(id);
            let press_index = control_layout::CTLS
                .iter()
                .position(|c| c.id == id)
                .unwrap();
            let title = control_title(id);
            let w = &slot.bounds.width;
            let h = &slot.bounds.height;
            let bounds = if dragged.as_deref() == Some(id) {
                self.control_edit.dragged_bounds().unwrap_or(slot.bounds)
            } else {
                slot.bounds
            };
            let original = placed(bounds);
            let down = ui.input(|i| {
                !editing
                    && i.pointer.primary_down()
                    && i.pointer
                        .press_origin()
                        .is_some_and(|p| original.contains(p))
            });
            let released_here = self.presses[press_index].down
                && ui.input(|i| {
                    i.pointer.primary_released()
                        && i.pointer.hover_pos().is_some_and(|p| original.contains(p))
                });
            let grow = self.presses[press_index].update(down, self.reduced);
            if self.presses[press_index].at.elapsed().as_secs_f32() < 0.6 {
                ui.ctx().request_repaint();
            }
            let r =
                Rect::from_center_size(original.center(), original.size() * (1.0 + 0.06 * grow));
            let scale = state.scale * (1.0 + 0.06 * grow);
            let pt = |x: f32, y: f32| r.min + vec2(x, y) * scale;
            let rect =
                |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pt(x, y), vec2(w, h) * scale);
            let radius = if index == 2 {
                30.0
            } else if matches!(index, 9 | 10) {
                26.0
            } else {
                32.0
            };
            self.material(
                ui,
                r,
                canvas,
                GlassStyle {
                    radius: radius * scale,
                    opacity: state.fade,
                    ..Default::default()
                },
                Material::Controls,
            );
            // Source adds a subtle white fill over the optical surface.
            ui.painter().rect_filled(
                r,
                (radius * scale) as u8,
                Color32::from_white_alpha(
                    ((if self.settings.dark { 0.03 } else { 0.06 }) * 255.0 * state.fade) as u8,
                ),
            );
            if matches!(index, 0 | 1 | 3 | 8) {
                let c = pt(32.0, 32.0);
                let on = match index {
                    0 => self.system.wifi == Some(true),
                    1 => self.system.bluetooth == Some(true),
                    _ => false,
                };
                if on {
                    ui.painter().circle_filled(c, 21.0 * scale, white);
                }
                let symbol = match index {
                    0 => "wifi",
                    1 => "bluetooth",
                    8 => "moon.fill",
                    _ => "dot.radiowaves.left.and.right",
                };
                let icon_color = if on {
                    Color32::from_rgb(10, 133, 255).gamma_multiply(state.fade)
                } else {
                    white
                };
                self.symbol(
                    ui,
                    symbol,
                    Rect::from_center_size(c, vec2(23.5, 23.5) * scale),
                    icon_color,
                );
                let sub = match index {
                    0 => match self.system.wifi {
                        Some(false) => "已关闭".into(),
                        Some(true) if !self.system.wifi_name.is_empty() => {
                            short_name(&self.system.wifi_name, 10)
                        }
                        Some(true) => "未连接".into(),
                        None => {
                            if self.system_request.is_some() {
                                "正在读取…".into()
                            } else {
                                "不可用".into()
                            }
                        }
                    },
                    1 => match self.system.bluetooth {
                        Some(true) => "已开启",
                        Some(false) => "已关闭",
                        None => "不可用",
                    }
                    .into(),
                    3 => "不可用".into(),
                    _ => String::new(),
                };
                text(
                    ui,
                    pt(60.0, if sub.is_empty() { 32.0 } else { 24.0 }),
                    Align2::LEFT_CENTER,
                    title,
                    12.5 * scale,
                    state.fade * 0.96,
                );
                if !sub.is_empty() {
                    text(
                        ui,
                        pt(60.0, 42.0),
                        Align2::LEFT_CENTER,
                        &sub,
                        10.5 * scale,
                        state.fade * 0.72,
                    );
                }
                let icon_response = ui.interact(
                    rect(10.0, 10.0, 44.0, 44.0),
                    egui::Id::new(("control-icon", index)),
                    if editing {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );
                if icon_response.clicked() && !busy {
                    if index == 0 {
                        if let Some(enabled) = self.system.wifi {
                            self.system_action(move || system_status::set_wifi(!enabled));
                        } else {
                            self.show_system_error("Wi-Fi");
                        }
                    } else if index == 1 {
                        if let Some(enabled) = self.system.bluetooth {
                            self.control_services
                                .begin_action(ControlOperation::Bluetooth);
                            self.system_action(move || {
                                system_status::set_bluetooth_power(!enabled).map_err(|error| {
                                    system_status::CommandError::Io(control_services::action_error(
                                        ControlOperation::Bluetooth,
                                        &error.to_string(),
                                    ))
                                })
                            });
                        } else {
                            self.status = "蓝牙当前不可用，无法读取设备状态".into();
                        }
                    } else {
                        self.status = format!("{title}：Linux 操作接口尚未接入");
                    }
                }
                let response = ui.interact(
                    rect(56.0, 0.0, *w - 56.0, *h),
                    egui::Id::new(("control-detail", index)),
                    if editing {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );
                if response.clicked() {
                    if let Some(detail) = Detail::for_control(id) {
                        self.open_control_detail(detail, slot.bounds);
                    } else {
                        self.status = "AirDrop 尚未接入 Linux".into();
                    }
                }
            } else if index == 2 {
                let player = self.control_services.media.player.clone();
                let art = rect(16.0, 14.0, 46.0, 46.0);
                ui.painter().rect_filled(
                    art,
                    9,
                    Color32::from_white_alpha((0.16 * 255.0 * state.fade) as u8),
                );
                self.symbol(ui, "music.note", art.shrink(13.0 * scale), secondary);
                if let Some(uri) = player
                    .as_ref()
                    .and_then(|player| player.cover_path.as_ref())
                    .and_then(|path| gio::glib::filename_to_uri(path, None).ok())
                {
                    let image = egui::Image::from_uri(uri.to_string())
                        .corner_radius((9.0 * scale) as u8)
                        .tint(Color32::WHITE.gamma_multiply(state.fade));
                    if matches!(
                        image.load_for_size(ui.ctx(), art.size()),
                        Ok(egui::load::TexturePoll::Ready { .. })
                    ) {
                        image.paint_at(ui, art);
                    }
                }
                let title = player
                    .as_ref()
                    .map(|player| {
                        if player.title.is_empty() {
                            "未知标题"
                        } else {
                            player.title.as_str()
                        }
                    })
                    .unwrap_or_else(|| self.control_services.media_empty_label());
                control_label(
                    ui,
                    rect(16.0, 66.0, 112.0, 18.0),
                    title,
                    12.5 * scale,
                    white,
                );
                if let Some(player) = &player {
                    control_label(
                        ui,
                        rect(16.0, 84.0, 112.0, 16.0),
                        &player.artists.join("、"),
                        10.5 * scale,
                        secondary,
                    );
                } else if !self.control_services.media_loading()
                    && !self.control_services.media.unavailable.is_empty()
                {
                    control_label(
                        ui,
                        rect(16.0, 84.0, 112.0, 16.0),
                        "无法读取播放状态",
                        10.5 * scale,
                        secondary,
                    );
                    ui.interact(
                        rect(12.0, 12.0, 116.0, 88.0),
                        egui::Id::new("media-status"),
                        Sense::hover(),
                    )
                    .on_hover_text(self.control_services.media_problem());
                }
                for (button, x, action, label) in [
                    (0, 34.0, MediaAction::Previous, "上一首"),
                    (1, 70.0, MediaAction::PlayPause, "播放或暂停"),
                    (2, 106.0, MediaAction::Next, "下一首"),
                ] {
                    let enabled = !busy
                        && player
                            .as_ref()
                            .is_some_and(|player| action.supported(player));
                    let color = white.gamma_multiply(if enabled { 1.0 } else { 0.35 });
                    let hit = rect(x - 17.0, 103.0, 34.0, 30.0);
                    let response = ui.interact(
                        hit,
                        egui::Id::new(("media-transport", button)),
                        if enabled {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if button == 1 {
                        let playing = player
                            .as_ref()
                            .is_some_and(|player| player.playback == Some(PlaybackState::Playing));
                        self.symbol(
                            ui,
                            if playing { "pause.fill" } else { "play.fill" },
                            rect(62.0, 109.0, 16.0, 18.0),
                            color,
                        );
                    } else {
                        transport(ui, pt(x, 118.0), scale, button == 2, color);
                    }
                    if response.clicked() && enabled {
                        if let Some(player) = &player {
                            let bus_name = player.bus_name.clone();
                            self.control_services.begin_action(ControlOperation::Media);
                            self.system_action(move || {
                                media::perform(&bus_name, action).map_err(|error| {
                                    system_status::CommandError::Io(control_services::action_error(
                                        ControlOperation::Media,
                                        &error,
                                    ))
                                })
                            });
                        }
                    }
                    response.on_hover_text(if enabled {
                        label.to_string()
                    } else {
                        format!("{label}当前不可用")
                    });
                }
            } else if matches!(index, 9 | 10) {
                text(
                    ui,
                    pt(16.0, 18.0),
                    Align2::LEFT_CENTER,
                    title,
                    12.5 * scale,
                    state.fade * 0.96,
                );
                let sound = index == 10;
                self.control_slider(
                    ui,
                    canvas,
                    r.min,
                    scale,
                    state.fade,
                    sound,
                    if sound { 244.0 } else { 276.0 },
                    busy,
                    false,
                    if sound {
                        "main-sound"
                    } else {
                        "main-brightness"
                    },
                );
                let header = ui.interact(
                    rect(0.0, 0.0, *w, 30.0),
                    egui::Id::new(("control-bar-detail", id)),
                    if editing {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );
                if header.clicked() {
                    self.open_control_detail(Detail::for_control(id).unwrap(), slot.bounds);
                }
                if sound {
                    ui.painter().circle_filled(
                        pt(266.0, 43.0),
                        14.0 * scale,
                        Color32::from_white_alpha((51.0 * state.fade) as u8),
                    );
                    self.symbol(ui, "airplay.audio", rect(258.0, 35.0, 16.0, 16.0), white);
                    if ui
                        .interact(
                            rect(250.0, 27.0, 32.0, 32.0),
                            egui::Id::new("audio-outputs"),
                            if editing {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        )
                        .clicked()
                    {
                        self.open_control_detail(Detail::Sound, slot.bounds);
                    }
                }
            } else {
                let symbol = slot.control.symbol;
                let on = index == 6 && self.settings.dark;
                if on {
                    ui.painter().circle_filled(r.center(), 31.0 * scale, white);
                }
                self.control_symbol(
                    ui,
                    symbol,
                    Rect::from_center_size(r.center(), vec2(32.0, 32.0) * scale),
                    if on {
                        Color32::from_rgb(60, 64, 73).gamma_multiply(state.fade)
                    } else {
                        white
                    },
                );
                let response = ui.interact(
                    original,
                    egui::Id::new(("control", id)),
                    if editing {
                        Sense::hover()
                    } else {
                        Sense::click()
                    },
                );
                if index == 6
                    && std::env::var_os("WACOS_TRACE_UI").is_some()
                    && ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released())
                {
                    eprintln!("appearance response clicked={} hovered={} captured={} released_here={} pointer={:?}",response.clicked(),response.hovered(),response.is_pointer_button_down_on(),released_here,ui.input(|i|i.pointer.hover_pos()));
                }
                if !editing && (response.clicked() || (released_here && response.hovered())) {
                    if index == 6 {
                        self.toggle_appearance();
                    } else {
                        self.control_extra_action(id);
                    }
                }
                response.on_hover_text(title);
            }
        }
        if editing {
            for empty in layout.empty_slots() {
                let r = placed(empty);
                ui.painter().circle_filled(
                    r.center(),
                    r.width() / 2.0,
                    Color32::from_white_alpha(
                        ((if self.settings.dark { 0.06 } else { 0.14 }) * 255.0 * state.fade) as u8,
                    ),
                );
                ui.painter().circle_stroke(
                    r.center(),
                    r.width() / 2.0 - 0.5,
                    Stroke::new(
                        state.scale,
                        Color32::from_white_alpha(
                            ((if self.settings.dark { 0.14 } else { 0.30 }) * 255.0 * state.fade)
                                as u8,
                        ),
                    ),
                );
            }
            for slot in &layout.slots {
                if dragged.as_deref() == Some(slot.control.id) {
                    continue;
                }
                let [x, y] = slot.remove_center();
                let badge = placed(Bounds::new(x - 10.0, y - 10.0, 20.0, 20.0));
                ui.painter().circle_filled(
                    badge.center(),
                    10.0 * state.scale,
                    Color32::from_rgba_unmultiplied(107, 107, 115, 245),
                );
                ui.painter().circle_stroke(
                    badge.center(),
                    10.0 * state.scale,
                    Stroke::new(state.scale, white),
                );
                ui.painter().line_segment(
                    [
                        badge.center() - vec2(5.0, 0.0) * state.scale,
                        badge.center() + vec2(5.0, 0.0) * state.scale,
                    ],
                    Stroke::new(2.0 * state.scale, white),
                );
                let remove = ui.interact(
                    placed(slot.remove_hit_bounds()),
                    egui::Id::new(("control-remove", slot.control.id)),
                    Sense::click(),
                );
                if remove.clicked() {
                    self.control_edit.remove(slot.control.id);
                }
                if ui.input(|i| i.pointer.primary_pressed() && !i.pointer.primary_released()) {
                    if let Some(point) = ui.input(|i| i.pointer.press_origin()) {
                        if placed(slot.bounds).contains(point)
                            && !placed(slot.remove_hit_bounds()).contains(point)
                        {
                            let local = anchor + (point - anchor) / state.scale.max(0.01) - origin;
                            self.control_edit.press(
                                slot.control.id,
                                [local.x, local.y],
                                DragSource::Panel,
                            );
                        }
                    }
                }
            }
        }
        let edit = placed(layout.edit_button(editing));
        self.material(
            ui,
            edit,
            canvas,
            GlassStyle {
                radius: 12.0 * state.scale,
                opacity: state.fade,
                ..Default::default()
            },
            Material::Controls,
        );
        text(
            ui,
            edit.center(),
            Align2::CENTER_CENTER,
            if editing { "完成" } else { "编辑控制项" },
            11.0 * state.scale,
            state.fade,
        );
        if ui
            .interact(edit, egui::Id::new("edit-controls"), Sense::click())
            .clicked()
        {
            if editing {
                self.control_edit.end_edit();
            } else {
                self.control_edit.start_edit();
                self.control_gallery_query.clear();
                self.control_gallery_category = None;
                self.control_gallery_scroll = 0.0;
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn control_slider(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        origin: egui::Pos2,
        scale: f32,
        fade: f32,
        sound: bool,
        right: f32,
        busy: bool,
        status_on_track: bool,
        slider_id: &str,
    ) {
        let pt = |x: f32, y: f32| origin + vec2(x, y) * scale;
        let rect =
            |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pt(x, y), vec2(w, h) * scale);
        let white = Color32::WHITE.gamma_multiply(fade * 0.96);
        let value = if sound {
            self.volume_draft.or(self.system.volume)
        } else {
            self.control_services
                .brightness_draft
                .or(self.control_services.brightness.value)
        };
        let writable = !busy
            && if sound {
                self.system.volume.is_some()
            } else {
                self.control_services.brightness.write_tool_available
                    && self.control_services.brightness.device.is_some()
            };
        self.symbol(
            ui,
            if sound { "speaker.fill" } else { "sun.min" },
            rect(14.0, 36.5, 13.0, 13.0),
            white,
        );
        self.symbol(
            ui,
            if sound {
                "speaker.wave.3.fill"
            } else {
                "sun.max"
            },
            rect(right - 16.0, 35.0, 16.0, 16.0),
            white,
        );
        let track = rect(36.0, 40.5, right - 62.0, 5.0);
        ui.painter()
            .rect_filled(track, 3, Color32::from_black_alpha((90.0 * fade) as u8));
        if let Some(value) = value {
            let response = ui.interact(
                track.expand2(vec2(2.0, 12.0) * scale),
                egui::Id::new(("control-slider", slider_id)),
                if writable {
                    Sense::click_and_drag()
                } else {
                    Sense::hover()
                },
            );
            if writable && (response.dragged() || response.drag_stopped() || response.clicked()) {
                if let Some(p) = response.interact_pointer_pos() {
                    let draft = Some(
                        ((p.x - track.left() - 10.0 * scale) / (track.width() - 20.0 * scale))
                            .clamp(0.0, 1.0),
                    );
                    if sound {
                        self.volume_draft = draft;
                    } else {
                        self.control_services.brightness_draft = draft;
                    }
                }
            }
            let level = if sound {
                self.volume_draft
            } else {
                self.control_services.brightness_draft
            }
            .unwrap_or(value)
            .clamp(0.0, 1.0);
            let kx = track.left() + 10.0 * scale + level * (track.width() - 20.0 * scale);
            ui.painter().rect_filled(
                Rect::from_min_max(track.min, pos2(kx, track.bottom())),
                3,
                white,
            );
            let pressing = writable && response.is_pointer_button_down_on();
            let amount = ui.ctx().animate_bool_with_time(
                egui::Id::new(("control-lens", slider_id)),
                pressing,
                if self.reduced { 0.0 } else { 0.12 },
            );
            let knob = Rect::from_center_size(
                pos2(kx, pt(0.0, 43.0).y),
                vec2(20.0, 16.0) * scale * (1.0 + 0.25 * amount),
            );
            if amount > 0.001 {
                self.glass(ui, knob, canvas, knob.height() / 2.0, fade);
                let lens = ui.painter().with_clip_rect(knob);
                lens.line_segment(
                    [
                        pos2(knob.left(), knob.center().y),
                        pos2(kx, knob.center().y),
                    ],
                    Stroke::new(9.5 * scale, white),
                );
            }
            ui.painter().rect_filled(
                knob,
                (knob.height() / 2.0) as u8,
                white.gamma_multiply(1.0 - amount * 0.8),
            );
            if writable && (response.drag_stopped() || response.clicked()) {
                if sound {
                    if let Some(level) = self.volume_draft {
                        self.system_action(move || system_status::set_volume(level));
                    }
                } else if let (Some(level), Some(device)) = (
                    self.control_services.brightness_draft,
                    self.control_services.brightness.device.clone(),
                ) {
                    self.control_services
                        .begin_action(ControlOperation::Brightness);
                    self.system_action(move || {
                        brightness::set_brightness(&device, level).map_err(|error| {
                            system_status::CommandError::Io(control_services::action_error(
                                ControlOperation::Brightness,
                                &error,
                            ))
                        })
                    });
                }
            }
            if !sound && !writable && !busy {
                response.on_hover_text(self.control_services.brightness_problem());
            }
        } else {
            text(
                ui,
                pt(145.0, if status_on_track { 43.0 } else { 18.0 }),
                Align2::CENTER_CENTER,
                if !sound && self.control_services.brightness_loading() {
                    "正在读取…"
                } else {
                    "不可用"
                },
                10.5 * scale,
                fade * 0.6,
            );
            if !sound {
                ui.interact(
                    rect(12.0, 4.0, 268.0, 52.0),
                    egui::Id::new("brightness-status"),
                    Sense::hover(),
                )
                .on_hover_text(self.control_services.brightness_problem());
            }
        }
    }
    pub(super) fn open_control_detail(&mut self, detail: Detail, bounds: Bounds) {
        self.control_edit.open_detail(
            detail,
            bounds,
            self.started.elapsed().as_secs_f64() * 1000.0,
        );
        self.control_details.refresh();
    }
    fn control_extra_action(&mut self, id: &str) {
        match id {
            "launchpad" => self.toggle(Panel::Apps),
            "spotlight" => self.toggle(Panel::Spotlight),
            "ajustestela" | "luznoturna" | "hdr" | "espelhar" => {
                self.open_control_settings(Detail::Display)
            }
            _ => self.status = format!("{}尚未接入 Linux", control_title(id)),
        }
    }
    fn show_system_error(&mut self, component: &str) {
        self.status = self
            .system
            .unavailable
            .iter()
            .find(|e| e.contains(component))
            .cloned()
            .unwrap_or_else(|| format!("{component} 不可用"));
    }
}
pub(super) fn control_label(ui: &egui::Ui, rect: Rect, label: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(
        label.into(),
        FontId::proportional(size),
        color,
        rect.width(),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.painter().with_clip_rect(rect).galley(
        pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}
fn transport(ui: &egui::Ui, c: egui::Pos2, scale: f32, forward: bool, color: Color32) {
    let direction = if forward { 1.0 } else { -1.0 };
    for x in [-5.0, 5.0] {
        let c = c + vec2(x * scale, 0.0);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-5.0 * direction, -7.0) * scale,
                c + vec2(5.0 * direction, 0.0) * scale,
                c + vec2(-5.0 * direction, 7.0) * scale,
            ],
            color,
            Stroke::NONE,
        ));
    }
}

pub(super) fn bounds_rect(bounds: Bounds, origin: egui::Pos2) -> Rect {
    Rect::from_min_size(
        origin + vec2(bounds.x, bounds.y),
        vec2(bounds.width, bounds.height),
    )
}
fn legacy_index(id: &str) -> usize {
    match id {
        "wifi" => 0,
        "bluetooth" => 1,
        "tocando" => 2,
        "airdrop" => 3,
        "organizador" => 4,
        "espelhar" => 5,
        "escuro" => 6,
        "captura" => 7,
        "foco" => 8,
        "tela" => 9,
        "som" => 10,
        _ => 11,
    }
}
pub(super) fn control_title(id: &str) -> &str {
    match id {
        "wifi" => "Wi-Fi",
        "bluetooth" => "蓝牙",
        "tocando" => "正在播放",
        "airdrop" => "AirDrop",
        "mission" => "调度中心",
        "organizador" => "台前调度",
        "espelhar" => "屏幕镜像",
        "escuro" => "深色模式",
        "captura" => "截屏",
        "foco" => "专注模式",
        "tela" => "显示器",
        "som" => "声音",
        "calculadora" => "计算器",
        "bloquear" => "锁定屏幕",
        "mesa" => "显示桌面",
        "launchpad" => "应用",
        "spotlight" => "聚焦搜索",
        "monitor" => "活动监视器",
        "terminal" => "终端",
        "lupa" => "放大镜",
        "teclado" => "屏幕键盘",
        "alarme" => "闹钟",
        "cronometro" => "秒表",
        "temporizador" => "计时器",
        "luznoturna" => "夜览",
        "hdr" => "HDR",
        "ajustestela" => "显示器设置",
        "bateria" => "低电量模式",
        _ => id,
    }
}
