//! Tahoe detail surfaces backed by asynchronous Linux device inventories.
use super::controls::{bounds_rect, control_label};
use super::*;
use wacos_linux_preview::{
    connectivity::{
        self, ActionOutcome, ConnectivityAction, ConnectivityError, ConnectivityStatus,
    },
    control_layout::{Bounds, Detail, DetailCounts},
};

pub(super) struct DetailServices {
    snapshot: ConnectivityStatus,
    request: Option<Receiver<ConnectivityStatus>>,
    action: Option<Receiver<Result<ActionOutcome, ConnectivityError>>>,
    last_read: Instant,
    system_was_busy: bool,
}
impl DetailServices {
    pub(super) fn new() -> Self {
        Self {
            snapshot: ConnectivityStatus::default(),
            request: None,
            action: None,
            last_read: Instant::now(),
            system_was_busy: false,
        }
    }
    pub(super) fn refresh(&mut self) {
        if self.action.is_none() {
            self.request = Some(ConnectivityStatus::request());
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.action.is_some()
    }
    fn act(&mut self, action: ConnectivityAction) {
        if self.action.is_some() {
            return;
        }
        self.request = None;
        self.action = Some(connectivity::request_action(action));
    }
    fn poll(&mut self, ctx: &egui::Context, visible: bool, system_busy: bool) -> Option<String> {
        let mut message = None;
        if let Some(request) = &self.request {
            match request.try_recv() {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.request = None;
                    self.last_read = Instant::now();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.request = None;
                    self.last_read = Instant::now();
                    message = Some("设备状态读取中断，请稍后重试".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(action) = &self.action {
            let completed = match action.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(ConnectivityError::Failed("worker disconnected".into())))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = completed {
                self.action = None;
                message = Some(match result {
                    Ok(ActionOutcome::Confirmed) => String::new(),
                    Ok(ActionOutcome::Requested) => "请求已提交，等待设备更新状态".into(),
                    Err(ConnectivityError::NeedsConfiguration { .. }) => {
                        "此设备需要配置，请打开下方系统设置完成连接".into()
                    }
                    Err(ConnectivityError::Timeout(_)) => "设备响应超时，请稍后重试".into(),
                    Err(ConnectivityError::Unavailable(_)) => "设备服务当前不可用".into(),
                    Err(_) => "操作未完成，请检查设备或在系统设置中重试".into(),
                });
                self.refresh();
            }
        }
        if system_busy && !self.system_was_busy {
            self.request = None;
        }
        if !system_busy && self.system_was_busy && visible {
            self.refresh();
        }
        self.system_was_busy = system_busy;
        if visible
            && !system_busy
            && self.action.is_none()
            && self.request.is_none()
            && self.last_read.elapsed() >= Duration::from_secs(5)
        {
            self.refresh();
        }
        if self.request.is_some() || self.action.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if visible {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        message
    }
}

impl Shell {
    pub(super) fn poll_control_details(&mut self, ctx: &egui::Context) {
        let visible =
            self.transition.panel == Panel::Controls && self.control_edit.detail.is_some();
        let was_busy = self.control_details.busy();
        if let Some(message) = self
            .control_details
            .poll(ctx, visible, self.system_action.is_some())
        {
            self.status = message;
        }
        if was_busy && !self.control_details.busy() && self.system_action.is_none() {
            // A different output changes the volume target too. Refresh the
            // slider and SSID now instead of waiting for the periodic read.
            self.volume_draft = None;
            self.system_request = Some(SystemStatus::request());
        }
    }
    pub(super) fn control_detail_view(
        &mut self,
        ui: &mut egui::Ui,
        canvas: Rect,
        origin: egui::Pos2,
        state: motion::Panel,
    ) {
        let snapshot = self.control_details.snapshot.clone();
        let active = snapshot.wifi.networks.iter().find(|n| n.active);
        let current_wifi = active
            .map(|n| n.ssid.clone())
            .unwrap_or_else(|| self.system.wifi_name.clone());
        let networks = wifi_rows(&snapshot.wifi.networks, &current_wifi);
        let counts = DetailCounts {
            connected_wifi: !current_wifi.is_empty(),
            networks: networks.len(),
            bluetooth_devices: snapshot.bluetooth.devices.len(),
            outputs: snapshot.audio.sinks.len(),
        };
        let Some(frame) = self.control_edit.detail_frame(
            self.started.elapsed().as_secs_f64() * 1000.0,
            counts,
            self.reduced,
        ) else {
            return;
        };
        if frame.moving {
            ui.ctx().request_repaint();
        }
        let anchor = origin + vec2(308.0 * 0.8, 0.0);
        let transform = |r: Rect| {
            Rect::from_min_max(
                anchor + (r.min - anchor) * state.scale,
                anchor + (r.max - anchor) * state.scale,
            )
        };
        let placed = |b: Bounds| transform(bounds_rect(b, origin));
        let r = placed(frame.bounds);
        let full = placed(frame.full_bounds);
        let scale = state.scale;
        let fade = state.fade * frame.content_opacity;
        let white = Color32::WHITE.gamma_multiply(fade * 0.96);
        let secondary = Color32::WHITE.gamma_multiply(fade * 0.72);
        let blue = Color32::from_rgb(10, 133, 255).gamma_multiply(fade);
        let pt = |x: f32, y: f32| full.min + vec2(x, y) * scale;
        let rect =
            |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pt(x, y), vec2(w, h) * scale);
        // The original detail keeps the parent window size; clicking its empty
        // space returns to the grid, while clicking inside the card stays put.
        let outer = placed(Bounds::new(
            0.0,
            0.0,
            308.0,
            self.control_edit
                .layout()
                .panel_height(false, Some(frame.full_bounds.height)),
        ));
        let blank = ui.interact(
            outer,
            egui::Id::new("control-detail-outside"),
            Sense::click(),
        );
        if blank.clicked() {
            self.control_edit.close_detail();
        }
        self.material(
            ui,
            r,
            canvas,
            GlassStyle {
                radius: 26.0 * scale,
                opacity: state.fade,
                ..Default::default()
            },
            Material::Controls,
        );
        ui.painter().rect_filled(
            r,
            (26.0 * scale) as u8,
            Color32::from_white_alpha(
                ((if self.settings.dark { 0.03 } else { 0.06 }) * 255.0 * state.fade) as u8,
            ),
        );
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(full));
        content.set_clip_rect(r.intersect(ui.clip_rect()));
        let ui = &mut content;
        ui.interact(r, egui::Id::new("control-detail-card"), Sense::click());
        let title = detail_title(frame.kind);
        control_label(
            ui,
            rect(14.0, 10.0, 200.0, 24.0),
            title,
            16.0 * scale,
            white,
        );
        let busy = self.system_action.is_some() || self.control_details.busy() || frame.moving;
        let loading = self.control_details.request.is_some();
        if matches!(frame.kind, Detail::Wifi | Detail::Bluetooth) {
            let on = if frame.kind == Detail::Wifi {
                self.system.wifi
            } else {
                self.system.bluetooth
            };
            let switch = rect(224.0, 10.0, 54.0, 24.0);
            ui.painter().rect_filled(
                switch,
                (12.0 * scale) as u8,
                if on == Some(true) {
                    blue
                } else {
                    Color32::from_white_alpha((56.0 * fade) as u8)
                },
            );
            let knob = Rect::from_center_size(
                pos2(
                    if on == Some(true) {
                        switch.right() - 20.0 * scale
                    } else {
                        switch.left() + 20.0 * scale
                    },
                    switch.center().y,
                ),
                vec2(36.0, 20.0) * scale,
            );
            ui.painter().rect_filled(
                knob,
                (10.0 * scale) as u8,
                white.gamma_multiply(if on.is_some() { 1.0 } else { 0.4 }),
            );
            if ui
                .interact(
                    switch,
                    egui::Id::new("detail-radio-switch"),
                    if !busy && on.is_some() {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                )
                .clicked()
            {
                if let Some(on) = on {
                    if frame.kind == Detail::Wifi {
                        self.system_action(move || system_status::set_wifi(!on));
                    } else {
                        self.system_action(move || system_status::set_bluetooth_power(!on));
                    }
                }
            }
        }
        let mut y = 44.0;
        match frame.kind {
            Detail::Wifi => {
                if !current_wifi.is_empty() {
                    control_label(
                        ui,
                        rect(14.0, y, 264.0, 16.0),
                        "已连接网络",
                        10.5 * scale,
                        secondary,
                    );
                    y += 16.0;
                    let secure =
                        active.is_none_or(|n| !n.security.is_empty() && n.security != "--");
                    if self.detail_row(
                        ui,
                        rect(4.0, y, 284.0, 32.0),
                        &current_wifi,
                        "wifi",
                        Some(blue),
                        secure,
                        fade,
                        !busy,
                        "wifi-active",
                    ) {
                        self.open_control_settings(Detail::Wifi);
                    }
                    y += 32.0;
                }
                control_label(
                    ui,
                    rect(14.0, y, 264.0, 22.0),
                    "其他网络",
                    11.5 * scale,
                    secondary,
                );
                y += 22.0;
                if networks.is_empty() {
                    control_label(
                        ui,
                        rect(14.0, y, 264.0, 32.0),
                        empty_label(
                            loading,
                            snapshot.wifi.available,
                            snapshot.wifi.partial,
                            "未发现其他网络",
                        ),
                        13.0 * scale,
                        secondary,
                    );
                    y += 32.0;
                }
                for (index, network) in networks.iter().enumerate() {
                    let secure = !network.security.is_empty() && network.security != "--";
                    if self.detail_row(
                        ui,
                        rect(4.0, y, 284.0, 32.0),
                        &network.ssid,
                        "wifi",
                        None,
                        secure,
                        fade,
                        !busy,
                        ("wifi", index),
                    ) {
                        self.control_details.act(ConnectivityAction::ConnectWifi {
                            network: (*network).clone(),
                            profile_uuid: None,
                        });
                    }
                    y += 32.0;
                }
            }
            Detail::Bluetooth => {
                control_label(
                    ui,
                    rect(14.0, y, 264.0, 16.0),
                    "设备",
                    10.5 * scale,
                    secondary,
                );
                y += 16.0;
                if snapshot.bluetooth.devices.is_empty() {
                    control_label(
                        ui,
                        rect(14.0, y, 264.0, 32.0),
                        empty_label(
                            loading,
                            snapshot.bluetooth.available,
                            snapshot.bluetooth.partial,
                            "未发现已知设备",
                        ),
                        13.0 * scale,
                        secondary,
                    );
                    y += 32.0;
                }
                for (index, device) in snapshot.bluetooth.devices.iter().take(6).enumerate() {
                    let on = device.connected == Some(true);
                    let name = if on {
                        device
                            .battery
                            .map(|b| format!("{b}%  {}", device.name))
                            .unwrap_or_else(|| device.name.clone())
                    } else {
                        device.name.clone()
                    };
                    if self.detail_row(
                        ui,
                        rect(4.0, y, 284.0, 32.0),
                        &name,
                        "headphones",
                        on.then_some(blue),
                        false,
                        fade,
                        !busy,
                        ("bluetooth", index),
                    ) {
                        self.control_details.act(if on {
                            ConnectivityAction::DisconnectBluetooth {
                                address: device.address.clone(),
                            }
                        } else {
                            ConnectivityAction::ConnectBluetooth {
                                address: device.address.clone(),
                            }
                        });
                    }
                    y += 32.0;
                }
            }
            Detail::Focus => {
                for (index, (name, symbol)) in [
                    ("勿扰模式", "moon.fill"),
                    ("工作", "briefcase.fill"),
                    ("睡眠", "bed.double.fill"),
                    ("减少打扰", "person.crop.circle.fill"),
                ]
                .iter()
                .enumerate()
                {
                    if self.detail_row(
                        ui,
                        rect(4.0, y, 284.0, 32.0),
                        name,
                        symbol,
                        None,
                        false,
                        fade,
                        !busy,
                        ("focus", index),
                    ) {
                        self.status = "专注模式尚未接入系统通知，请在系统设置中调整".into();
                    }
                    y += 32.0;
                }
            }
            Detail::Display | Detail::Sound => {
                let sound = frame.kind == Detail::Sound;
                self.control_slider(
                    ui,
                    canvas,
                    pt(0.0, y - 28.0),
                    scale,
                    fade,
                    sound,
                    278.0,
                    busy,
                    true,
                    if sound {
                        "detail-sound"
                    } else {
                        "detail-brightness"
                    },
                );
                y += 30.0;
                if sound {
                    control_label(
                        ui,
                        rect(14.0, y, 264.0, 16.0),
                        "输出",
                        10.5 * scale,
                        secondary,
                    );
                    y += 16.0;
                    if snapshot.audio.sinks.is_empty() {
                        control_label(
                            ui,
                            rect(14.0, y, 264.0, 32.0),
                            empty_label(
                                loading,
                                snapshot.audio.available,
                                snapshot.audio.partial,
                                "未发现输出设备",
                            ),
                            13.0 * scale,
                            secondary,
                        );
                        y += 32.0;
                    }
                    for (index, sink) in snapshot.audio.sinks.iter().enumerate() {
                        if self.detail_row(
                            ui,
                            rect(4.0, y, 284.0, 32.0),
                            &sink.description,
                            "speaker.wave.2.fill",
                            (sink.is_default == Some(true)).then_some(blue),
                            false,
                            fade,
                            !busy,
                            ("sink", index),
                        ) {
                            self.control_details
                                .act(ConnectivityAction::SetDefaultSink {
                                    name: sink.name.clone(),
                                });
                        }
                        y += 32.0;
                    }
                } else {
                    y += 12.0;
                    for (index, (x, label, symbol, on)) in [
                        (
                            14.0,
                            "深色模式",
                            "circle.lefthalf.filled",
                            self.settings.dark,
                        ),
                        (153.0, "夜览", "sun.max", false),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let card = rect(*x, y, 125.0, 69.0);
                        ui.painter().rect_filled(
                            card,
                            (14.0 * scale) as u8,
                            Color32::from_white_alpha(
                                ((if *on { 0.30 } else { 0.12 }) * 255.0 * fade) as u8,
                            ),
                        );
                        self.symbol(ui, symbol, rect(*x + 12.0, y + 10.0, 20.0, 20.0), white);
                        control_label(
                            ui,
                            rect(*x + 12.0, y + 41.0, 105.0, 20.0),
                            label,
                            11.5 * scale,
                            white,
                        );
                        if ui
                            .interact(
                                card,
                                egui::Id::new(("display-card", index)),
                                if frame.moving {
                                    Sense::hover()
                                } else {
                                    Sense::click()
                                },
                            )
                            .clicked()
                        {
                            if index == 0 {
                                self.toggle_appearance();
                            } else {
                                self.open_control_settings(Detail::Display);
                            }
                        }
                    }
                    y += 69.0;
                }
            }
        }
        ui.painter().line_segment(
            [pt(14.0, y + 5.0), pt(278.0, y + 5.0)],
            Stroke::new(scale, Color32::from_white_alpha((35.0 * fade) as u8)),
        );
        y += 11.0;
        let link = rect(14.0, y, 264.0, 22.0);
        control_label(ui, link, &format!("{title}设置…"), 13.0 * scale, white);
        if ui
            .interact(
                link,
                egui::Id::new("detail-settings"),
                if frame.moving {
                    Sense::hover()
                } else {
                    Sense::click()
                },
            )
            .clicked()
        {
            self.open_control_settings(frame.kind);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn detail_row(
        &mut self,
        ui: &mut egui::Ui,
        row: Rect,
        label: &str,
        symbol: &str,
        on: Option<Color32>,
        lock: bool,
        fade: f32,
        enabled: bool,
        id: impl std::hash::Hash,
    ) -> bool {
        let scale = row.height() / 32.0;
        let white = Color32::WHITE.gamma_multiply(fade * 0.96);
        let center = pos2(row.left() + 23.0 * scale, row.center().y);
        ui.painter().circle_filled(
            center,
            13.0 * scale,
            on.unwrap_or(Color32::from_white_alpha((46.0 * fade) as u8)),
        );
        self.control_symbol(
            ui,
            symbol,
            Rect::from_center_size(center, vec2(14.0, 14.0) * scale),
            white,
        );
        control_label(
            ui,
            Rect::from_min_max(
                pos2(row.left() + 44.0 * scale, row.top()),
                pos2(
                    row.right() - (if lock { 32.0 } else { 10.0 }) * scale,
                    row.bottom(),
                ),
            ),
            label,
            13.0 * scale,
            white,
        );
        if lock {
            self.symbol(
                ui,
                "lock.fill",
                Rect::from_center_size(
                    pos2(row.right() - 18.0 * scale, row.center().y),
                    vec2(12.0, 12.0) * scale,
                ),
                white.gamma_multiply(0.72),
            );
        }
        ui.interact(
            row,
            egui::Id::new(("detail-row", id)),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        )
        .clicked()
    }
    pub(super) fn open_control_settings(&mut self, detail: Detail) {
        // The port's built-in Settings is still separate work. These links open
        // the user's actual installed Linux settings application explicitly.
        let preferred: &[&str] = match detail {
            Detail::Wifi => &["gnome-wifi-panel.desktop", "nm-connection-editor.desktop"],
            Detail::Bluetooth => &["blueman-manager.desktop", "gnome-bluetooth-panel.desktop"],
            Detail::Sound => &["pavucontrol.desktop", "gnome-sound-panel.desktop"],
            Detail::Display => &["gnome-display-panel.desktop"],
            Detail::Focus => &["gnome-notifications-panel.desktop"],
        };
        let id = preferred
            .iter()
            .chain(
                [
                    "org.deepin.dde.control-center.desktop",
                    "org.gnome.Settings.desktop",
                    "systemsettings.desktop",
                ]
                .iter(),
            )
            .find_map(|id| {
                self.apps
                    .iter()
                    .find(|app| app.id == *id)
                    .map(|app| app.id.clone())
            });
        if let Some(id) = id {
            self.launch(&id);
        } else {
            self.status = format!("未找到可打开的{}设置应用", detail_title(detail));
        }
    }
}
fn detail_title(detail: Detail) -> &'static str {
    match detail {
        Detail::Wifi => "Wi-Fi",
        Detail::Bluetooth => "蓝牙",
        Detail::Focus => "专注模式",
        Detail::Display => "显示器",
        Detail::Sound => "声音",
    }
}
fn empty_label(loading: bool, available: bool, partial: bool, empty: &str) -> &str {
    if loading {
        "正在读取…"
    } else if !available || partial {
        "设备列表暂时不可用"
    } else {
        empty
    }
}

/// Upstream merges duplicate SSIDs by strongest signal, omits hidden/current
/// networks, then shows at most six. Keep the selected AP's actual BSSID/profile
/// metadata so the explicit connection request still addresses that device.
fn wifi_rows<'a>(
    networks: &'a [connectivity::WifiNetwork],
    current_ssid: &str,
) -> Vec<&'a connectivity::WifiNetwork> {
    let mut rows: Vec<_> = networks
        .iter()
        .filter(|network| {
            !network.active && !network.ssid.is_empty() && network.ssid != current_ssid
        })
        .collect();
    rows.sort_by_key(|network| std::cmp::Reverse(network.signal));
    let mut names = std::collections::HashSet::new();
    rows.retain(|network| names.insert(network.ssid.as_str()));
    rows.truncate(6);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wifi_rows_use_strongest_ap_and_exclude_current_ssid_on_other_bands() {
        let network = |ssid: &str, bssid: &str, signal| connectivity::WifiNetwork {
            ssid: ssid.into(),
            bssid: bssid.into(),
            signal: Some(signal),
            ..Default::default()
        };
        let networks = vec![
            network("Work", "weak", 20),
            network("Home", "other-band", 95),
            network("", "hidden", 100),
            network("Work", "strong", 85),
            network("Cafe", "cafe", 60),
        ];
        let rows = wifi_rows(&networks, "Home");
        assert_eq!(
            rows.iter().map(|n| n.bssid.as_str()).collect::<Vec<_>>(),
            ["strong", "cafe"]
        );
    }
}
