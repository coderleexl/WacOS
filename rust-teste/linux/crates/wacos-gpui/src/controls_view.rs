//! Complete GPUI Control Center: capsules, detail subpages (Wi-Fi/Bluetooth/Audio),
//! gallery editor (`编辑控制项`), Press spring animation, and real screenshot capture.

use crate::{
    glass::rect,
    shell::{DragSlider, WacOSShell, color_with_alpha, media_btn},
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, MouseButton, MouseDownEvent, Pixels, ScrollDelta,
    ScrollEvent, SharedString, div, img, prelude::*, px, rgb, rgba,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    process::Command,
    sync::mpsc,
    time::Instant,
};
use wacos_core::{
    cli::Panel,
    connectivity::{self, ConnectivityAction, ConnectivityStatus},
    control_layout::{self, CTLS, Detail, GALLERY_HEIGHT, GALLERY_WIDTH, PANEL_WIDTH},
    control_services::ControlOperation,
    media::{self, MediaAction, PlaybackState},
    motion,
    settings_model::PageId,
    shell_state::{control_title, short_name},
    system_status,
};

fn category_zh(cat: &str) -> &'static str {
    match cat {
        "Conectividade" => "网络连接",
        "Tocando Agora" => "正在播放",
        "Mesa e Finder" => "桌面与访达",
        "Tela e Brilho" => "显示与亮度",
        "Captura de Tela" => "截屏",
        "Foco" => "专注模式",
        "Sons" => "声音",
        "Utilitários" => "实用工具",
        "Tela Bloqueada" => "锁屏",
        "Acessibilidade" => "辅助功能",
        "Teclados" => "键盘",
        "Relógio" => "时钟",
        "Bateria" => "电池",
        _ => "其他",
    }
}

impl WacOSShell {
    pub(crate) fn persist_control_layout(&mut self) {
        if let Some(saved) = self.control_edit.take_saved_layout() {
            self.mutate_settings(|s| {
                s.control_layout = Some(saved);
            });
        }
    }

    pub(crate) fn trigger_card_press(&mut self, id: &str) {
        let entry = self.card_presses.entry(id.to_owned()).or_default();
        let _ = entry.update(true, self.reduced);
    }

    pub(crate) fn release_all_presses(&mut self) {
        for press in self.card_presses.values_mut() {
            let _ = press.update(false, self.reduced);
        }
    }

    pub(crate) fn open_control_detail(&mut self, detail: Detail) {
        self.control_edit.end_edit();
        self.control_detail = Some(detail);
        if self.connectivity_request.is_none() {
            self.connectivity_request = Some(ConnectivityStatus::request());
        }
    }

    pub(crate) fn run_connectivity_action(&mut self, action: ConnectivityAction, label: &str) {
        if self.connectivity_action.is_some() {
            self.set_status("正在执行连接操作，请稍候");
            return;
        }
        self.set_status(format!("正在{label}…"));
        self.connectivity_action = Some(connectivity::request_action(action));
    }

    pub(crate) fn trigger_screenshot(&mut self) {
        self.transition.set_visible(false, self.reduced);
        let (tx, rx) = mpsc::channel();
        self.screenshot_result = Some(rx);
        self.set_status("正在截取屏幕…");
        std::thread::spawn(move || {
            // Brief delay so Control Center closes before capturing desktop.
            std::thread::sleep(std::time::Duration::from_millis(220));
            let res = capture_desktop_screenshot();
            let _ = tx.send(res);
        });
    }

    pub(crate) fn build_controls(
        &mut self,
        viewport: [f32; 2],
        panel_state: motion::Panel,
        cx: &mut Context<Self>,
    ) -> (Vec<(Bounds<Pixels>, f32, f32)>, Option<AnyElement>) {
        if panel_state.fade <= 0.01 {
            return (Vec::new(), None);
        }

        if let Some(detail) = self.control_detail {
            return self.build_control_detail(detail, viewport, panel_state, cx);
        }

        let origin = self.control_panel_origin(viewport);
        let anchor = [origin[0] + PANEL_WIDTH * 0.8, origin[1]];
        let scale = panel_state.scale;
        let fade = panel_state.fade;
        let dark = self.settings.dark;
        let editing = self.control_edit.editing();
        let layout = self.control_edit.layout();

        let place = |b: control_layout::Bounds| {
            let x = anchor[0] + (origin[0] + b.x - anchor[0]) * scale;
            let y = anchor[1] + (origin[1] + b.y - anchor[1]) * scale;
            (x, y, b.width * scale, b.height * scale)
        };

        let mut glass_cards = Vec::new();
        let mut overlay = div()
            .id("control-center-root")
            .absolute()
            .inset_0();

        for slot in &layout.slots {
            let id = slot.control.id;
            let press_v = self
                .card_presses
                .get(id)
                .map(|p| if self.reduced { 0.0 } else { p.value() })
                .unwrap_or(0.0);
            let card_scale = 1.0 - 0.032 * press_v;
            let (raw_x, raw_y, raw_w, raw_h) = place(slot.bounds);
            let w = raw_w * card_scale;
            let h = raw_h * card_scale;
            let x = raw_x + (raw_w - w) * 0.5;
            let y = raw_y + (raw_h - h) * 0.5;

            let radius = match id {
                "tocando" => 30.0 * scale,
                "tela" | "som" => 26.0 * scale,
                _ => 32.0 * scale,
            };
            glass_cards.push((rect(x, y, w, h), radius, fade));

            let primary_fg = rgba(color_with_alpha(0xffffff, fade * 0.96));
            let secondary_fg = rgba(color_with_alpha(0xffffff, fade * 0.72));

            let card_el: AnyElement = match id {
                "wifi" | "bluetooth" | "airdrop" | "foco" => {
                    let on = match id {
                        "wifi" => self.system.wifi == Some(true),
                        "bluetooth" => self.system.bluetooth == Some(true),
                        _ => false,
                    };
                    let sym_name = match id {
                        "wifi" => "wifi",
                        "bluetooth" => "bluetooth",
                        "foco" => "moon.fill",
                        _ => "dot.radiowaves.left.and.right",
                    };
                    let icon_rgb = if on { 0x0a85ff } else { 0xffffff };
                    let icon = self.images.symbol(sym_name, icon_rgb, 44);
                    let chevron = (id == "wifi" || id == "bluetooth")
                        .then(|| self.images.symbol("chevron.right", 0xffffff, 22))
                        .flatten();
                    let subtitle = match id {
                        "wifi" => match self.system.wifi {
                            Some(false) => "已关闭".to_owned(),
                            Some(true) if !self.system.wifi_name.is_empty() => {
                                // On the demo desktop keep network names in the details pane.
                                if crate::hosted() {
                                    "已连接".to_owned()
                                } else {
                                    short_name(&self.system.wifi_name, 8)
                                }
                            }
                            Some(true) => "未连接".to_owned(),
                            None => "不可用".to_owned(),
                        },
                        "bluetooth" => match self.system.bluetooth {
                            Some(true) => {
                                let conn = self
                                    .connectivity
                                    .bluetooth
                                    .devices
                                    .iter()
                                    .find(|d| d.connected == Some(true));
                                conn.map(|d| short_name(&d.name, 8))
                                    .unwrap_or_else(|| "已开启".to_owned())
                            }
                            Some(false) => "已关闭".to_owned(),
                            None => "不可用".to_owned(),
                        },
                        "airdrop" => "仅限苹果设备".to_owned(),
                        _ => "未开启".to_owned(),
                    };
                    let ctl_id = id.to_owned();
                    let detail_id = id.to_owned();
                    div()
                        .id(SharedString::from(format!("cc-{id}")))
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .px(px(10.0 * scale))
                        .flex()
                        .items_center()
                        .gap(px(9.0 * scale))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // Left circle toggles power
                        .child(
                            div()
                                .id(SharedString::from(format!("cc-toggle-{id}")))
                                .w(px(40.0 * scale))
                                .h(px(40.0 * scale))
                                .rounded(px(20.0 * scale))
                                .bg(rgba(if on {
                                    color_with_alpha(0xffffff, fade * 0.96)
                                } else {
                                    color_with_alpha(0xffffff, fade * 0.14)
                                }))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if this.control_edit.editing() {
                                            return;
                                        }
                                        this.trigger_card_press(&ctl_id);
                                        match ctl_id.as_str() {
                                            "wifi" => {
                                                if let Some(cur) = this.system.wifi {
                                                    this.spawn_system_action(move || {
                                                        system_status::set_wifi(!cur).map_err(|e| {
                                                            format!("Wi-Fi 切换失败：{e}")
                                                        })
                                                    });
                                                }
                                            }
                                            "bluetooth" => {
                                                if let Some(cur) = this.system.bluetooth {
                                                    this.control_services
                                                        .begin_action(ControlOperation::Bluetooth);
                                                    this.spawn_system_action(move || {
                                                        system_status::set_bluetooth_power(!cur)
                                                            .map_err(|e| {
                                                                format!("蓝牙切换失败：{e}")
                                                            })
                                                    });
                                                }
                                            }
                                            _ => {
                                                this.set_status(format!(
                                                    "{} 暂未接入系统服务",
                                                    control_title(&ctl_id)
                                                ));
                                            }
                                        }
                                        cx.notify();
                                    }),
                                )
                                .children(
                                    icon.map(|ic| img(ic).w(px(21.0 * scale)).h(px(21.0 * scale))),
                                ),
                        )
                        // Right label/chevron opens detail subpage for Wi-Fi & Bluetooth
                        .child(
                            div()
                                .id(SharedString::from(format!("cc-detail-{id}")))
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if this.control_edit.editing() {
                                            return;
                                        }
                                        this.trigger_card_press(&detail_id);
                                        match detail_id.as_str() {
                                            "wifi" => this.open_control_detail(Detail::Wifi),
                                            "bluetooth" => {
                                                this.open_control_detail(Detail::Bluetooth)
                                            }
                                            _ => this.set_status(format!(
                                                "{} 暂未接入系统服务",
                                                control_title(&detail_id)
                                            )),
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .justify_center()
                                        .child(
                                            div()
                                                .text_size(px(12.5 * scale))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(primary_fg)
                                                .child(control_title(id)),
                                        )
                                        .when(!subtitle.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(10.5 * scale))
                                                    .text_color(secondary_fg)
                                                    .child(subtitle),
                                            )
                                        }),
                                )
                                .children(chevron.map(|ic| {
                                    img(ic)
                                        .w(px(11.0 * scale))
                                        .h(px(11.0 * scale))
                                        .opacity(0.65)
                                })),
                        )
                        .into_any_element()
                }
                "tocando" => {
                    let note_icon = self.images.symbol("music.note", 0xffffff, 36);
                    let playing = self
                        .control_services
                        .media
                        .player
                        .as_ref()
                        .is_some_and(|p| p.playback == Some(PlaybackState::Playing));
                    let title = self
                        .control_services
                        .media
                        .player
                        .as_ref()
                        .map(|p| short_name(&p.title, 12))
                        .unwrap_or_else(|| self.control_services.media_empty_label().to_owned());
                    let bus = self
                        .control_services
                        .media
                        .player
                        .as_ref()
                        .map(|p| p.bus_name.clone());
                    let prev_sym = self.images.symbol("backward.fill", 0xffffff, 28);
                    let play_sym = self.images.symbol(
                        if playing { "pause.fill" } else { "play.fill" },
                        0xffffff,
                        28,
                    );
                    let next_sym = self.images.symbol("forward.fill", 0xffffff, 28);

                    let bus_prev = bus.clone();
                    let bus_play = bus.clone();
                    let bus_next = bus;

                    div()
                        .id("cc-midia")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .p(px(14.0 * scale))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0 * scale))
                                .child(
                                    div()
                                        .w(px(40.0 * scale))
                                        .h(px(40.0 * scale))
                                        .rounded(px(10.0 * scale))
                                        .bg(rgba(color_with_alpha(0xffffff, fade * 0.16)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .children(note_icon.map(|ic| {
                                            img(ic).w(px(20.0 * scale)).h(px(20.0 * scale))
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0 * scale))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(primary_fg)
                                        .child(title),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_around()
                                .child(media_btn(
                                    "cc-media-prev",
                                    prev_sym,
                                    scale,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(b) = bus_prev.clone() {
                                            this.control_services
                                                .begin_action(ControlOperation::Media);
                                            let _ = media::request_action(b, MediaAction::Previous);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(media_btn(
                                    "cc-media-play",
                                    play_sym,
                                    scale,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(b) = bus_play.clone() {
                                            this.control_services
                                                .begin_action(ControlOperation::Media);
                                            let _ =
                                                media::request_action(b, MediaAction::PlayPause);
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .child(media_btn(
                                    "cc-media-next",
                                    next_sym,
                                    scale,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(b) = bus_next.clone() {
                                            this.control_services
                                                .begin_action(ControlOperation::Media);
                                            let _ = media::request_action(b, MediaAction::Next);
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                        .into_any_element()
                }
                "tela" | "som" => {
                    let is_sound = id == "som";
                    let value = if is_sound {
                        self.volume_draft.or(self.system.volume).unwrap_or(0.5)
                    } else {
                        self.control_services
                            .brightness_draft
                            .or(self.control_services.brightness.value)
                            .unwrap_or(0.7)
                    };
                    let available = if is_sound {
                        self.system.volume.is_some()
                    } else {
                        self.control_services.brightness.write_tool_available
                            && self.control_services.brightness.device.is_some()
                    };
                    let icon_left = self.images.symbol(
                        if is_sound { "speaker.fill" } else { "sun.min" },
                        0xffffff,
                        28,
                    );
                    let icon_right = self.images.symbol(
                        if is_sound {
                            "speaker.wave.3.fill"
                        } else {
                            "sun.max"
                        },
                        0xffffff,
                        28,
                    );
                    let track_left = x + 36.0 * scale;
                    let track_w = (w - 72.0 * scale).max(40.0);
                    let knob_x = (track_w - 16.0 * scale).max(0.0) * value.clamp(0.0, 1.0);
                    let kind = if is_sound {
                        DragSlider::Volume
                    } else {
                        DragSlider::Brightness
                    };

                    div()
                        .id(SharedString::from(format!("cc-{id}")))
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .px(px(14.0 * scale))
                        .py(px(10.0 * scale))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.5 * scale))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(primary_fg)
                                        .child(control_title(id)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0 * scale))
                                        .child(
                                            div()
                                                .text_size(px(11.0 * scale))
                                                .text_color(secondary_fg)
                                                .child(if available {
                                                    format!("{}%", (value * 100.0).round() as u32)
                                                } else {
                                                    "不可用".to_owned()
                                                }),
                                        )
                                        .when(is_sound && !editing, |el| {
                                            el.child(
                                                div()
                                                    .id("cc-audio-detail")
                                                    .px(px(6.0 * scale))
                                                    .py(px(1.0 * scale))
                                                    .rounded(px(6.0 * scale))
                                                    .bg(rgba(color_with_alpha(
                                                        0xffffff,
                                                        fade * 0.14,
                                                    )))
                                                    .hover(|s| s.bg(rgba(0xffffff28)))
                                                    .text_size(px(10.5 * scale))
                                                    .text_color(primary_fg)
                                                    .cursor_pointer()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_control_detail(Detail::Sound);
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .child("输出 ›"),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0 * scale))
                                .children(
                                    icon_left
                                        .map(|ic| img(ic).w(px(14.0 * scale)).h(px(14.0 * scale))),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("cc-slider-{id}")))
                                        .relative()
                                        .flex_1()
                                        .h(px(18.0 * scale))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                if available && !this.control_edit.editing() {
                                                    this.dragging_slider = Some(kind);
                                                    this.update_slider_from_pointer(
                                                        kind,
                                                        f32::from(ev.position.x),
                                                        track_left,
                                                        track_w,
                                                    );
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(5.0 * scale))
                                                .rounded(px(3.0 * scale))
                                                .bg(rgba(color_with_alpha(0x000000, fade * 0.28)))
                                                .child(
                                                    div()
                                                        .w(px(knob_x + 8.0 * scale))
                                                        .h_full()
                                                        .rounded(px(3.0 * scale))
                                                        .bg(rgba(color_with_alpha(
                                                            0xffffff,
                                                            fade * if available {
                                                                0.92
                                                            } else {
                                                                0.35
                                                            },
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(px(knob_x))
                                                .w(px(16.0 * scale))
                                                .h(px(16.0 * scale))
                                                .rounded(px(8.0 * scale))
                                                .bg(rgba(color_with_alpha(
                                                    0xffffff,
                                                    fade * if available { 0.98 } else { 0.45 },
                                                ))),
                                        ),
                                )
                                .children(
                                    icon_right
                                        .map(|ic| img(ic).w(px(14.0 * scale)).h(px(14.0 * scale))),
                                ),
                        )
                        .into_any_element()
                }
                _ => {
                    let active = id == "escuro" && dark;
                    let sym_name = slot.control.symbol;
                    let icon = self.images.symbol(
                        sym_name,
                        if active { 0x3c4049 } else { 0xffffff },
                        44,
                    );
                    let ctl_id = id.to_owned();
                    div()
                        .id(SharedString::from(format!("cc-{id}")))
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(px(radius))
                        .when(active, |el| {
                            el.bg(rgba(color_with_alpha(0xffffff, fade * 0.94)))
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if this.control_edit.editing() {
                                    return;
                                }
                                this.trigger_card_press(&ctl_id);
                                match ctl_id.as_str() {
                                    "escuro" => this.set_dark(!this.settings.dark),
                                    "captura" => this.trigger_screenshot(),
                                    "launchpad" => this.toggle_panel(Panel::Apps),
                                    "spotlight" => this.toggle_panel(Panel::Spotlight),
                                    "ajustestela" => this.open_settings(PageId::Appearance, cx),
                                    "mesa" => this.transition.set_visible(false, this.reduced),
                                    "terminal" => this.launch_matching_app("terminal", "终端"),
                                    "calculadora" => this.launch_matching_app("calc", "计算器"),
                                    "monitor" => this.launch_matching_app("monitor", "系统监视器"),
                                    _ => {
                                        this.set_status(format!(
                                            "{} 暂未接入系统服务",
                                            control_title(&ctl_id)
                                        ));
                                    }
                                }
                                cx.notify();
                            }),
                        )
                        .children(
                            icon.map(|ic| img(ic).w(px(26.0 * scale)).h(px(26.0 * scale))),
                        )
                        .into_any_element()
                }
            };

            overlay = overlay.child(card_el);

            // In edit mode, show macOS red `−` badge at top-left of every active module
            if editing {
                let [rcx, rcy] = slot.remove_center();
                let rx = anchor[0] + (origin[0] + rcx - anchor[0]) * scale - 10.0 * scale;
                let ry = anchor[1] + (origin[1] + rcy - anchor[1]) * scale - 10.0 * scale;
                let remove_id = id.to_owned();
                overlay = overlay.child(
                    div()
                        .id(SharedString::from(format!("cc-rm-{id}")))
                        .absolute()
                        .left(px(rx))
                        .top(px(ry))
                        .w(px(20.0 * scale))
                        .h(px(20.0 * scale))
                        .rounded(px(10.0 * scale))
                        .bg(rgb(0xff3b30))
                        .border_1()
                        .border_color(rgba(0xffffffaa))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0 * scale))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if this.control_edit.remove(&remove_id) {
                                    this.persist_control_layout();
                                }
                                cx.notify();
                            }),
                        )
                        .child("−"),
                );
            }
        }

        // Bottom `编辑控制项` / `完成` glass pill
        let edit_bounds = layout.edit_button(false);
        let (ex, ey, ew, eh) = place(edit_bounds);
        let pill_w = ew.max(118.0 * scale);
        let pill_h = (eh + 4.0 * scale).max(28.0 * scale);
        let pill_x = ex + (ew - pill_w) * 0.5;
        glass_cards.push((rect(pill_x, ey, pill_w, pill_h), pill_h * 0.5, fade));
        overlay = overlay.child(
            div()
                .id("cc-edit-toggle")
                .absolute()
                .left(px(pill_x))
                .top(px(ey))
                .w(px(pill_w))
                .h(px(pill_h))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0 * scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgba(color_with_alpha(0xffffff, fade * 0.94)))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this.control_edit.editing() {
                            this.control_edit.end_edit();
                        } else {
                            this.control_edit.start_edit();
                            this.gallery_scroll = 0.0;
                        }
                        cx.notify();
                    }),
                )
                .child(if editing { "完成编辑" } else { "编辑控制项" }),
        );

        // When editing, also mount the Control Center Gallery picker to the left
        if editing {
            let (gal_rect, gal_el) = self.build_control_gallery(viewport, origin, fade, cx);
            glass_cards.push((gal_rect, 22.0, fade));
            overlay = overlay.child(gal_el);
        }

        (glass_cards, Some(overlay.into_any_element()))
    }

    fn build_control_detail(
        &mut self,
        detail: Detail,
        viewport: [f32; 2],
        panel_state: motion::Panel,
        cx: &mut Context<Self>,
    ) -> (Vec<(Bounds<Pixels>, f32, f32)>, Option<AnyElement>) {
        let origin = self.control_panel_origin(viewport);
        let fade = panel_state.fade;
        let w = PANEL_WIDTH - 16.0;
        let x = origin[0] + 8.0;
        let y = origin[1] + 8.0;

        let primary_fg = rgba(color_with_alpha(0xffffff, fade * 0.96));
        let muted_fg = rgba(color_with_alpha(0xffffff, fade * 0.68));
        let border_col = rgba(color_with_alpha(0xffffff, fade * 0.16));

        let (title, power_state) = match detail {
            Detail::Wifi => ("Wi-Fi", self.system.wifi),
            Detail::Bluetooth => ("蓝牙", self.system.bluetooth),
            Detail::Sound => ("声音输出", None),
            _ => ("控制详情", None),
        };

        let mut list = div().w_full().flex().flex_col().gap(px(4.0));
        let item_count: usize;

        match detail {
            Detail::Wifi => {
                // Deduplicate networks by SSID, keeping active or strongest signal first
                let mut seen = HashSet::new();
                let mut nets: Vec<_> = self
                    .connectivity
                    .wifi
                    .networks
                    .iter()
                    .filter(|n| !n.ssid.is_empty())
                    .cloned()
                    .collect();
                nets.sort_by(|a, b| {
                    b.active
                        .cmp(&a.active)
                        .then_with(|| b.signal.cmp(&a.signal))
                });
                nets.retain(|n| seen.insert(n.ssid.clone()));
                item_count = nets.len().clamp(1, 7);

                if !self.connectivity.wifi.available && nets.is_empty() {
                    list = list.child(empty_detail_row("未检测到可用 Wi-Fi 设备或 NetworkManager", muted_fg));
                } else if nets.is_empty() {
                    list = list.child(empty_detail_row("未发现附近的无线网络", muted_fg));
                } else {
                    for (i, net) in nets.into_iter().take(7).enumerate() {
                        let active = net.active;
                        let sig = net.signal.map(|s| format!("{s}%")).unwrap_or_default();
                        let saved = !net.saved_profile_uuids.is_empty();
                        let ssid_label = short_name(&net.ssid, 20);
                        let profile_uuid = net.saved_profile_uuids.first().cloned();
                        let net_clone = net.clone();
                        let sym = self.images.symbol("wifi", if active { 0xffffff } else { 0xdce4ff }, 24);
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("cc-wifi-net-{i}")))
                                .w_full()
                                .h(px(34.0))
                                .px(px(10.0))
                                .rounded(px(9.0))
                                .bg(rgba(if active { 0x0a84ff55 } else { 0xffffff10 }))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if active {
                                            return;
                                        }
                                        if saved {
                                            let label = format!("连接 {}", net_clone.ssid);
                                            this.run_connectivity_action(
                                                ConnectivityAction::ConnectWifi {
                                                    network: net_clone.clone(),
                                                    profile_uuid: profile_uuid.clone(),
                                                },
                                                &label,
                                            );
                                        } else {
                                            this.set_status(format!(
                                                "“{}”尚未保存配置，请在系统网络设置中首次连接",
                                                net_clone.ssid
                                            ));
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .children(sym.map(|ic| img(ic).w(px(14.0)).h(px(14.0))))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(primary_fg)
                                                .child(ssid_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(if active { rgb(0x5ac8fa).into() } else { muted_fg })
                                        .child(if active {
                                            format!("✓ {sig}")
                                        } else if saved {
                                            sig
                                        } else {
                                            format!("🔒 {sig}")
                                        }),
                                ),
                        );
                    }
                }
            }
            Detail::Bluetooth => {
                let devs = self.connectivity.bluetooth.devices.clone();
                item_count = devs.len().clamp(1, 7);
                if !self.connectivity.bluetooth.available && devs.is_empty() {
                    list = list.child(empty_detail_row("未检测到可用蓝牙适配器", muted_fg));
                } else if devs.is_empty() {
                    list = list.child(empty_detail_row("没有已配对的蓝牙设备", muted_fg));
                } else {
                    for (i, dev) in devs.into_iter().take(7).enumerate() {
                        let connected = dev.connected == Some(true);
                        let name = if dev.name.is_empty() {
                            dev.address.clone()
                        } else {
                            short_name(&dev.name, 18)
                        };
                        let addr = dev.address.clone();
                        let state_text = if connected {
                            dev.battery
                                .map(|b| format!("已连接 · {b}%"))
                                .unwrap_or_else(|| "已连接".into())
                        } else {
                            "未连接".into()
                        };
                        let sym = self.images.symbol("bluetooth", 0xffffff, 24);
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("cc-bt-dev-{i}")))
                                .w_full()
                                .h(px(34.0))
                                .px(px(10.0))
                                .rounded(px(9.0))
                                .bg(rgba(if connected { 0x0a84ff55 } else { 0xffffff10 }))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let action = if connected {
                                            ConnectivityAction::DisconnectBluetooth {
                                                address: addr.clone(),
                                            }
                                        } else {
                                            ConnectivityAction::ConnectBluetooth {
                                                address: addr.clone(),
                                            }
                                        };
                                        this.run_connectivity_action(
                                            action,
                                            if connected { "断开蓝牙" } else { "连接蓝牙" },
                                        );
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .children(sym.map(|ic| img(ic).w(px(14.0)).h(px(14.0))))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(primary_fg)
                                                .child(name),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(if connected {
                                            rgb(0x5ac8fa).into()
                                        } else {
                                            muted_fg
                                        })
                                        .child(state_text),
                                ),
                        );
                    }
                }
            }
            Detail::Sound => {
                let sinks = self.connectivity.audio.sinks.clone();
                item_count = sinks.len().clamp(1, 7);
                if sinks.is_empty() {
                    list = list.child(empty_detail_row("未检测到可用音频输出设备", muted_fg));
                } else {
                    for (i, sink) in sinks.into_iter().take(7).enumerate() {
                        let is_def = sink.is_default == Some(true)
                            || self.connectivity.audio.default_sink.as_deref()
                                == Some(sink.name.as_str());
                        let desc = if sink.description.is_empty() {
                            sink.name.clone()
                        } else {
                            short_name(&sink.description, 22)
                        };
                        let sink_name = sink.name.clone();
                        let sym = self.images.symbol("speaker.wave.2.fill", 0xffffff, 24);
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("cc-sink-{i}")))
                                .w_full()
                                .h(px(34.0))
                                .px(px(10.0))
                                .rounded(px(9.0))
                                .bg(rgba(if is_def { 0x0a84ff55 } else { 0xffffff10 }))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !is_def {
                                            this.run_connectivity_action(
                                                ConnectivityAction::SetDefaultSink {
                                                    name: sink_name.clone(),
                                                },
                                                "切换音频输出",
                                            );
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .children(sym.map(|ic| img(ic).w(px(14.0)).h(px(14.0))))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(primary_fg)
                                                .child(desc),
                                        ),
                                )
                                .when(is_def, |el| {
                                    el.child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(rgb(0x5ac8fa))
                                            .child("✓"),
                                    )
                                }),
                        );
                    }
                }
            }
            _ => {
                item_count = 1;
            }
        }

        let card_h = (118.0 + item_count as f32 * 38.0).min(viewport[1] - 120.0);
        let card_rect = rect(x, y, w, card_h);

        let header = div()
            .w_full()
            .pb(px(8.0))
            .border_b_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("cc-detail-back")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(7.0))
                            .bg(rgba(0xffffff18))
                            .hover(|s| s.bg(rgba(0xffffff2c)))
                            .text_size(px(12.0))
                            .text_color(primary_fg)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.control_detail = None;
                                    cx.notify();
                                }),
                            )
                            .child("‹ 返回"),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(primary_fg)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when_some(power_state, |el, on| {
                        el.child(
                            div()
                                .id("cc-detail-power")
                                .w(px(36.0))
                                .h(px(20.0))
                                .rounded(px(10.0))
                                .p(px(2.0))
                                .bg(if on { rgb(0x34c759) } else { rgb(0x505566) })
                                .flex()
                                .items_center()
                                .when(on, |s| s.justify_end())
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        match detail {
                                            Detail::Wifi => {
                                                this.spawn_system_action(move || {
                                                    system_status::set_wifi(!on)
                                                        .map_err(|e| format!("Wi-Fi 切换失败：{e}"))
                                                });
                                            }
                                            Detail::Bluetooth => {
                                                this.spawn_system_action(move || {
                                                    system_status::set_bluetooth_power(!on)
                                                        .map_err(|e| format!("蓝牙切换失败：{e}"))
                                                });
                                            }
                                            _ => {}
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .h(px(16.0))
                                        .rounded(px(8.0))
                                        .bg(rgb(0xffffff)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("cc-detail-refresh")
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(7.0))
                            .bg(rgba(0xffffff18))
                            .hover(|s| s.bg(rgba(0xffffff2c)))
                            .text_size(px(11.5))
                            .text_color(primary_fg)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.connectivity_request =
                                        Some(ConnectivityStatus::request());
                                    this.set_status("正在刷新设备列表…");
                                    cx.notify();
                                }),
                            )
                            .child("刷新"),
                    ),
            );

        let footer = div()
            .w_full()
            .pt(px(8.0))
            .border_t_1()
            .border_color(border_col)
            .child(
                div()
                    .id("cc-detail-settings")
                    .w_full()
                    .py(px(4.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(rgba(0xffffff18)))
                    .text_size(px(12.0))
                    .text_color(muted_fg)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.control_detail = None;
                            this.transition.set_visible(false, this.reduced);
                            this.open_settings(PageId::ControlCenter, cx);
                            cx.notify();
                        }),
                    )
                    .child("打开控制中心设置…"),
            );

        let panel = div()
            .id("cc-detail-panel")
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(card_h))
            .p(px(14.0))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(div().flex_1().w_full().overflow_hidden().child(list))
            .child(footer);

        (vec![(card_rect, 26.0, fade)], Some(panel.into_any_element()))
    }

    fn build_control_gallery(
        &mut self,
        viewport: [f32; 2],
        panel_origin: [f32; 2],
        fade: f32,
        cx: &mut Context<Self>,
    ) -> (Bounds<Pixels>, AnyElement) {
        let gw = GALLERY_WIDTH.min(viewport[0] - PANEL_WIDTH - 48.0).max(460.0);
        let gh = GALLERY_HEIGHT.min(viewport[1] - 130.0).max(380.0);
        let gx = (panel_origin[0] - gw - 16.0).max(16.0);
        let gy = panel_origin[1] + 8.0;
        let gal_rect = rect(gx, gy, gw, gh);

        let primary_fg = rgba(color_with_alpha(0xffffff, fade * 0.96));
        let muted_fg = rgba(color_with_alpha(0xffffff, fade * 0.68));
        let border_col = rgba(color_with_alpha(0xffffff, fade * 0.16));

        let mut categories: Vec<&'static str> = Vec::new();
        for ctl in CTLS {
            if !categories.contains(&ctl.category) {
                categories.push(ctl.category);
            }
        }

        let mut sidebar = div()
            .w(px(138.0))
            .h_full()
            .pr(px(10.0))
            .border_r_1()
            .border_color(border_col)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .overflow_hidden()
            .child(
                div()
                    .pb(px(6.0))
                    .px(px(6.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(primary_fg)
                    .child("控制项图库"),
            )
            .child(gallery_cat_pill(
                "gal-cat-all",
                "全部控制项",
                self.gallery_category.is_none(),
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.gallery_category = None;
                    this.gallery_scroll = 0.0;
                    cx.notify();
                }),
            ));

        for (i, &cat) in categories.iter().enumerate() {
            let selected = self.gallery_category == Some(cat);
            sidebar = sidebar.child(gallery_cat_pill(
                SharedString::from(format!("gal-cat-{i}")),
                category_zh(cat),
                selected,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.gallery_category = Some(cat);
                    this.gallery_scroll = 0.0;
                    cx.notify();
                }),
            ));
        }

        let active_ids: HashSet<String> = self.control_edit.saved_ids().iter().cloned().collect();
        let mut grid = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .mt(px(-self.gallery_scroll));

        for ctl in CTLS {
            if let Some(cat) = self.gallery_category
                && ctl.category != cat
            {
                continue;
            }
            let added = active_ids.contains(ctl.id);
            let sym = self.images.symbol(ctl.symbol, 0xffffff, 34);
            let id_owned = ctl.id.to_owned();
            let size_tag = format!("{}×{}", ctl.width, ctl.height);
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("gal-item-{}", ctl.id)))
                    .w(px(124.0))
                    .h(px(82.0))
                    .p(px(9.0))
                    .rounded(px(14.0))
                    .bg(rgba(if added { 0x0a84ff44 } else { 0xffffff14 }))
                    .border_1()
                    .border_color(rgba(if added { 0x0a84ffbb } else { 0xffffff1c }))
                    .hover(|s| s.bg(rgba(0xffffff24)))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.control_edit.toggle(&id_owned) {
                                this.persist_control_layout();
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(14.0))
                                    .bg(rgba(if added { 0x0a84ffdd } else { 0xffffff1c }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .children(sym.map(|ic| img(ic).w(px(15.0)).h(px(15.0)))),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(if added { rgb(0x5ac8fa).into() } else { muted_fg })
                                    .child(if added { "✓ 已添加" } else { "+ 添加" }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(primary_fg)
                                    .child(control_title(ctl.id)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(muted_fg)
                                    .child(size_tag),
                            ),
                    ),
            );
        }

        let panel = div()
            .id("cc-gallery-panel")
            .absolute()
            .left(px(gx))
            .top(px(gy))
            .w(px(gw))
            .h(px(gh))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .gap(px(12.0))
                    .overflow_hidden()
                    .child(sidebar)
                    .child(
                        div()
                            .id("cc-gallery-scroll")
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                let dy = match ev.delta {
                                    ScrollDelta::Pixels(p) => f32::from(p.y),
                                    ScrollDelta::Lines(l) => l.y * 36.0,
                                };
                                this.gallery_scroll = (this.gallery_scroll - dy).clamp(0.0, 900.0);
                                cx.notify();
                            }))
                            .child(grid),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("cc-gallery-reset")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(rgba(0xffffff1a))
                            .hover(|s| s.bg(rgba(0xffffff2e)))
                            .text_size(px(12.0))
                            .text_color(primary_fg)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.control_edit.restore_defaults() {
                                        this.persist_control_layout();
                                        this.set_status("已恢复控制中心默认布局");
                                    }
                                    cx.notify();
                                }),
                            )
                            .child("恢复默认"),
                    )
                    .child(
                        div()
                            .id("cc-gallery-done")
                            .px(px(16.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(rgb(0x0a84ff))
                            .hover(|s| s.bg(rgb(0x3399ff)))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.control_edit.end_edit();
                                    cx.notify();
                                }),
                            )
                            .child("完成"),
                    ),
            );

        (gal_rect, panel.into_any_element())
    }
}

fn empty_detail_row(msg: &'static str, color: gpui::Rgba) -> AnyElement {
    div()
        .w_full()
        .py(px(12.0))
        .px(px(8.0))
        .text_size(px(12.0))
        .text_color(color)
        .child(msg)
        .into_any_element()
}

fn gallery_cat_pill(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
    on_click: impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .px(px(8.0))
        .py(px(3.5))
        .rounded(px(6.0))
        .bg(rgba(if selected { 0x0a84ffdd } else { 0x00000000 }))
        .hover(move |s| s.bg(rgba(if selected { 0x0a84ffdd } else { 0xffffff18 })))
        .text_size(px(11.0))
        .text_color(rgb(0xffffff))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label)
}

fn capture_desktop_screenshot() -> Result<PathBuf, String> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
    let dir = home.join("Pictures");
    let _ = std::fs::create_dir_all(&dir);
    let stamp = gio::glib::DateTime::now_local()
        .ok()
        .and_then(|t| t.format("%Y%m%d-%H%M%S").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            format!(
                "{}",
                Instant::now().elapsed().as_secs()
            )
        });
    let out = dir.join(format!("WacOS-{stamp}.png"));
    let out_str = out.to_string_lossy().to_string();

    for (cmd, args) in [
        ("import", vec!["-window", "root", out_str.as_str()]),
        ("scrot", vec![out_str.as_str()]),
        ("gnome-screenshot", vec!["-f", out_str.as_str()]),
    ] {
        if let Ok(status) = Command::new(cmd).args(args).status()
            && status.success()
            && out.exists()
        {
            return Ok(out);
        }
    }
    Err("未找到可用截屏工具（import / scrot / gnome-screenshot）".into())
}
