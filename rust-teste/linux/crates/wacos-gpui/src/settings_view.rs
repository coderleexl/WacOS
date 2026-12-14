//! Independent native GPUI System Settings window backed by `wacos_core::settings_model`.

use crate::{images::ImageCache, state::SharedSettings};
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, ScrollDelta, ScrollEvent, SharedString, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, div, img,
    prelude::*, px, rgb, rgba, size,
};
use wacos_core::{
    settings::{AppearanceMode, Settings},
    settings_model::{self, Action, Capabilities, CustomRow, Kind, PageId, Row},
    shell_state::local_hour,
    theme::Theme,
};

const SIDEBAR_WIDTH: f32 = 246.0;

pub fn open_settings_window(
    shared: SharedSettings,
    font_family: &'static str,
    initial_page: PageId,
    cx: &mut App,
) {
    let bounds = Bounds::centered(None, size(px(860.0), px(620.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(if crate::hosted() { "系统设置 · AIOS" } else { "系统设置 · WacOS (GPUI)" })),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("wacos-settings-gpui".into()),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| SettingsView::new(shared, font_family, initial_page, window, cx))
    })
    .detach_and_log_err(cx);
}

fn linux_capabilities(settings: &Settings) -> Capabilities {
    let mut caps = Capabilities {
        light_mode_active: !settings.dark,
        multiple_monitors: false,
        ..Default::default()
    };
    for key in [
        "tema_modo",
        "tema",
        "liquid_estilo",
        "destaque",
        "ampliacao",
        "dock_tamanho",
        "dock_ampliacao_tamanho",
        "dock_posicao",
        "dock_ocultar",
        "dock_espaco",
        "dock_margem",
        "dock_raio",
        "dock_cor_modo",
        "dock_indicador_grande",
        "barra_desligada",
        "barra_altura",
        "barra_spotlight",
        "relogio_formato",
        "relogio_segundos",
        "relogio_curto",
        "reduzir_transparencia",
        "reduzir_movimento",
        "liquid_refracao",
        "vidro_tinta",
    ] {
        caps.allow(key);
    }
    caps.actions.insert(Action::RestoreDockDefaults);
    caps
}

struct SettingsView {
    shared: SharedSettings,
    font_family: &'static str,
    focus: FocusHandle,
    images: ImageCache,
    active_page: PageId,
    query: String,
    scroll: f32,
    status: Option<String>,
}

impl SettingsView {
    fn new(
        shared: SharedSettings,
        font_family: &'static str,
        initial_page: PageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let s = shared.snapshot();
        let images = ImageCache::new(s.theme(), wacos_core::catalog::icon_theme(), s.dark);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        eprintln!("WacOS GPUI Settings opened: gpu={:?}", window.gpu_specs());
        Self {
            shared,
            font_family,
            focus,
            images,
            active_page: initial_page,
            query: String::new(),
            scroll: 0.0,
            status: None,
        }
    }

    fn mutate(&mut self, f: impl FnOnce(&mut Settings)) {
        if let Err(err) = self.shared.update(|s| {
            f(s);
            s.dark = s.effective_dark(local_hour());
        }) {
            self.status = Some(format!("保存失败：{err}"));
        } else {
            self.status = None;
        }
    }

    fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        if ev.keystroke.modifiers.control && (key == "w" || key == "q") {
            window.remove_window();
            return;
        }
        match key {
            "escape" => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.scroll = 0.0;
                    cx.notify();
                } else {
                    window.remove_window();
                }
            }
            "backspace" => {
                self.query.pop();
                self.scroll = 0.0;
                cx.notify();
            }
            _ => {
                if !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt
                    && let Some(ch) = &ev.keystroke.key_char
                    && !ch.chars().any(|c| c.is_control())
                {
                    self.query.push_str(ch);
                    self.scroll = 0.0;
                    cx.notify();
                }
            }
        }
    }

    fn render_custom_row(
        &mut self,
        custom: CustomRow,
        settings: &Settings,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fg = if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) };
        let muted = if dark { rgba(0xffffff99) } else { rgba(0x1d1d1f99) };
        match custom {
            CustomRow::AppearanceModes => {
                let current = settings.appearance_mode();
                let mut row = div().flex().items_center().gap(px(10.0));
                for (mode, label, bg_hex) in [
                    (AppearanceMode::Light, "浅色", 0xf2f4f8),
                    (AppearanceMode::Dark, "暗色", 0x1e2236),
                    (AppearanceMode::Auto, "自动", 0x45537a),
                ] {
                    let selected = current == mode;
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("app-mode-{label}")))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.mutate(|s| s.set_appearance_mode(mode));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(64.0))
                                    .h(px(42.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(bg_hex))
                                    .border_2()
                                    .border_color(if selected {
                                        rgb(0x0a84ff)
                                    } else {
                                        rgb(if dark { 0x44485a } else { 0xc8ccd4 })
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(if selected { rgb(0x0a84ff) } else { fg })
                                    .child(label),
                            ),
                    );
                }
                row.into_any_element()
            }
            CustomRow::Theme => {
                let current = settings.theme();
                let mut row = div().flex().flex_wrap().gap(px(8.0));
                for (theme, label) in [
                    (Theme::Tahoe, "Tahoe"),
                    (Theme::GoldenGate, "Golden Gate"),
                    (Theme::Sequoia, "Sequoia"),
                    (Theme::Leopard, "Leopard"),
                ] {
                    let selected = current == theme;
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("theme-{label}")))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(if selected {
                                rgba(0x0a84ffff)
                            } else {
                                rgba(if dark { 0xffffff18 } else { 0x00000010 })
                            })
                            .text_size(px(12.5))
                            .text_color(if selected { rgb(0xffffff) } else { fg })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.mutate(|s| s.set_theme(theme));
                                    cx.notify();
                                }),
                            )
                            .child(label),
                    );
                }
                row.into_any_element()
            }
            CustomRow::GlassStyle => {
                let cur = settings.value("liquid_estilo", "nitido");
                let mut row = div().flex().gap(px(8.0));
                for (val, label) in [("nitido", "透明 (Clear)"), ("tingido", "着色 (Tinted)")] {
                    let selected = cur == val;
                    let v = val.to_owned();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("glass-{val}")))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(if selected {
                                rgba(0x0a84ffff)
                            } else {
                                rgba(if dark { 0xffffff18 } else { 0x00000010 })
                            })
                            .text_size(px(12.5))
                            .text_color(if selected { rgb(0xffffff) } else { fg })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.mutate(|s| s.set_value("liquid_estilo", v.clone()));
                                    cx.notify();
                                }),
                            )
                            .child(label),
                    );
                }
                row.into_any_element()
            }
            CustomRow::AccentColors => {
                let cur = settings.value("destaque", "azul");
                let mut row = div().flex().items_center().gap(px(8.0));
                for (val, hex) in [
                    ("azul", 0x0a84ff),
                    ("roxo", 0x9b59b6),
                    ("rosa", 0xff2d55),
                    ("vermelho", 0xff3b30),
                    ("laranja", 0xff9500),
                    ("amarelo", 0xffcc00),
                    ("verde", 0x34c759),
                    ("grafite", 0x8e8e93),
                ] {
                    let selected = cur == val;
                    let v = val.to_owned();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("accent-{val}")))
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(11.0))
                            .bg(rgb(hex))
                            .border_2()
                            .border_color(if selected {
                                rgb(0xffffff)
                            } else {
                                rgb(hex)
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.mutate(|s| s.set_value("destaque", v.clone()));
                                    cx.notify();
                                }),
                            ),
                    );
                }
                row.into_any_element()
            }
            _ => div()
                .text_size(px(12.0))
                .text_color(muted)
                .child("当前外观样式已在桌面实时预览")
                .into_any_element(),
        }
    }

    fn render_row(
        &mut self,
        row: &Row,
        settings: &Settings,
        dark: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fg = if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) };
        let muted = if dark { rgba(0xffffff88) } else { rgba(0x1d1d1f88) };
        let disabled_fg = if dark { rgba(0xffffff55) } else { rgba(0x1d1d1f55) };

        if let Some(custom) = row.custom {
            let custom_el = self.render_custom_row(custom, settings, dark, cx);
            return div()
                .w_full()
                .py(px(10.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(fg)
                                .child(row.label),
                        )
                        .when(!row.detail.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(muted)
                                    .child(row.detail),
                            )
                        }),
                )
                .child(custom_el)
                .into_any_element();
        }

        let control: AnyElement = match row.kind {
            Kind::Toggle => {
                let key = row.key.unwrap_or(row.id);
                let default_on = row.fallback == "1";
                let on = settings.enabled(key, default_on);
                let enabled = row.enabled;
                let key_owned = key.to_owned();
                div()
                    .id(SharedString::from(format!("set-toggle-{}", row.id)))
                    .w(px(40.0))
                    .h(px(22.0))
                    .rounded(px(11.0))
                    .p(px(2.0))
                    .bg(if on && enabled {
                        rgb(0x34c759)
                    } else if dark {
                        rgb(0x424658)
                    } else {
                        rgb(0xcbd0da)
                    })
                    .flex()
                    .items_center()
                    .when(on, |el| el.justify_end())
                    .when(enabled, |el| {
                        el.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.mutate(|s| {
                                    s.set_value(&key_owned, if on { "0" } else { "1" }.into());
                                });
                                cx.notify();
                            }),
                        )
                    })
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(9.0))
                            .bg(rgb(0xffffff)),
                    )
                    .into_any_element()
            }
            Kind::Popup => {
                let key = row.key.unwrap_or(row.id);
                let current = settings.value(key, row.fallback);
                let mut pills = div().flex().flex_wrap().gap(px(4.0));
                for (i, choice) in row.options.iter().enumerate() {
                    let selected = current == choice.value;
                    let key_owned = key.to_owned();
                    let val_owned = choice.value.to_owned();
                    let enabled = row.enabled && choice.enabled;
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("set-pop-{}-{i}", row.id)))
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(if selected {
                                rgba(0x0a84ffff)
                            } else {
                                rgba(if dark { 0xffffff16 } else { 0x0000000d })
                            })
                            .text_size(px(11.5))
                            .text_color(if selected {
                                rgb(0xffffff).into()
                            } else if enabled {
                                fg.into()
                            } else {
                                disabled_fg
                            })
                            .when(enabled, |el| {
                                el.cursor_pointer().on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.mutate(|s| s.set_value(&key_owned, val_owned.clone()));
                                        cx.notify();
                                    }),
                                )
                            })
                            .child(choice.label),
                    );
                }
                pills.into_any_element()
            }
            Kind::Slider => {
                let key = row.key.unwrap_or(row.id);
                let cur = settings
                    .number(key, row.default)
                    .clamp(row.min, row.max);
                let span = (row.max - row.min).max(0.001);
                let ratio = ((cur - row.min) / span).clamp(0.0, 1.0);
                let enabled = row.enabled;
                let key_dec = key.to_owned();
                let key_inc = key.to_owned();
                let step = if span <= 2.0 { 0.1 } else { (span / 10.0).max(1.0) };
                let min = row.min;
                let max = row.max;
                let fmt_val = move |v: f32| {
                    if span <= 2.0 {
                        format!("{v:.2}")
                    } else {
                        format!("{}", v.round() as i32)
                    }
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("set-sl-dec-{}", row.id)))
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(6.0))
                            .bg(rgba(if dark { 0xffffff18 } else { 0x00000010 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(if enabled { fg.into() } else { disabled_fg })
                            .when(enabled, |el| {
                                el.cursor_pointer().on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = (cur - step).clamp(min, max);
                                        this.mutate(|s| s.set_value(&key_dec, fmt_val(next)));
                                        cx.notify();
                                    }),
                                )
                            })
                            .child("−"),
                    )
                    .child(
                        div()
                            .w(px(110.0))
                            .h(px(6.0))
                            .rounded(px(3.0))
                            .bg(rgba(if dark { 0xffffff22 } else { 0x00000018 }))
                            .child(
                                div()
                                    .w(px(110.0 * ratio))
                                    .h_full()
                                    .rounded(px(3.0))
                                    .bg(rgb(0x0a84ff)),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("set-sl-inc-{}", row.id)))
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(6.0))
                            .bg(rgba(if dark { 0xffffff18 } else { 0x00000010 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(if enabled { fg.into() } else { disabled_fg })
                            .when(enabled, |el| {
                                el.cursor_pointer().on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let next = (cur + step).clamp(min, max);
                                        this.mutate(|s| s.set_value(&key_inc, fmt_val(next)));
                                        cx.notify();
                                    }),
                                )
                            })
                            .child("+"),
                    )
                    .child(
                        div()
                            .w(px(36.0))
                            .text_size(px(11.5))
                            .text_color(muted)
                            .child(fmt_val(cur)),
                    )
                    .into_any_element()
            }
            Kind::Link => {
                let target = row.target;
                div()
                    .id(SharedString::from(format!("set-link-{}", row.id)))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .bg(rgba(if dark { 0xffffff16 } else { 0x0000000d }))
                    .text_size(px(12.0))
                    .text_color(if target.is_some() { rgb(0x0a84ff).into() } else { disabled_fg })
                    .when_some(target, |el, page| {
                        el.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.active_page = page;
                                this.scroll = 0.0;
                                cx.notify();
                            }),
                        )
                    })
                    .child("打开 ›")
                    .into_any_element()
            }
            Kind::Button => {
                let action = row.action;
                let enabled = row.enabled && action.is_some();
                let label = if row.button.is_empty() {
                    row.label
                } else {
                    row.button
                };
                div()
                    .id(SharedString::from(format!("set-btn-{}", row.id)))
                    .px(px(12.0))
                    .py(px(5.0))
                    .rounded(px(7.0))
                    .bg(rgba(if enabled {
                        if dark { 0xffffff22 } else { 0x00000014 }
                    } else {
                        0xffffff0c
                    }))
                    .text_size(px(12.0))
                    .text_color(if enabled { fg.into() } else { disabled_fg })
                    .when(enabled, |el| {
                        el.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if action == Some(Action::RestoreDockDefaults) {
                                    this.mutate(settings_model::restore_dock_defaults);
                                    this.status = Some("已恢复程序坞默认设置".into());
                                }
                                cx.notify();
                            }),
                        )
                    })
                    .child(label)
                    .into_any_element()
            }
            Kind::Value => div()
                .text_size(px(12.0))
                .text_color(muted)
                .child(row.detail)
                .into_any_element(),
            Kind::Custom => div().into_any_element(),
        };

        let subtext = if !row.enabled {
            row.disabled_reason.unwrap_or(row.detail)
        } else {
            row.detail
        };

        div()
            .w_full()
            .py(px(9.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if row.enabled { fg.into() } else { disabled_fg })
                            .child(row.label),
                    )
                    .when(!subtext.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(if row.enabled { muted } else { disabled_fg })
                                .child(subtext),
                        )
                    }),
            )
            .child(control)
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.shared.snapshot();
        let dark = settings.dark;
        let theme = settings.theme();
        let caps = linux_capabilities(&settings);

        let bg = if dark { rgb(0x1c1e26) } else { rgb(0xf4f5f8) };
        let sidebar_bg = if dark { rgb(0x232632) } else { rgb(0xe9ecf2) };
        let card_bg = if dark { rgb(0x272a36) } else { rgb(0xffffff) };
        let border_col = if dark { rgba(0xffffff1a) } else { rgba(0x00000014) };
        let fg = if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) };
        let muted = if dark { rgba(0xffffff88) } else { rgba(0x1d1d1f88) };

        let sidebar_items = settings_model::sidebar_items();
        let search_hits = if self.query.trim().is_empty() {
            Vec::new()
        } else {
            settings_model::search(&self.query, &settings, theme, &caps)
        };

        // Left sidebar
        let mut sidebar = div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .bg(sidebar_bg)
            .rounded_tl(px(13.0))
            .rounded_bl(px(13.0))
            .border_r_1()
            .border_color(border_col)
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            // macOS traffic lights + draggable window header
            .child(
                div()
                    .id("settings-drag-bar")
                    .w_full()
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .child(
                        div()
                            .id("set-tl-close")
                            .w(px(12.0))
                            .h(px(12.0))
                            .rounded(px(6.0))
                            .bg(rgb(0xff5f57))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                cx.stop_propagation();
                                window.remove_window();
                            }),
                    )
                    .child(
                        div()
                            .id("set-tl-min")
                            .w(px(12.0))
                            .h(px(12.0))
                            .rounded(px(6.0))
                            .bg(rgb(0xfebc2e))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                cx.stop_propagation();
                                window.minimize_window();
                            }),
                    )
                    .child(
                        div()
                            .id("set-tl-max")
                            .w(px(12.0))
                            .h(px(12.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x28c840))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                cx.stop_propagation();
                                window.zoom_window();
                            }),
                    ),
            )
            // Search input
            .child(
                div()
                    .w_full()
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgba(if dark { 0xffffff14 } else { 0x0000000c }))
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(if self.query.is_empty() { muted } else { fg.into() })
                    .child(if self.query.is_empty() {
                        "搜索设置（直接键入）".to_owned()
                    } else {
                        format!("{}|", self.query)
                    }),
            )
            // User profile pill
            .child(
                div()
                    .w_full()
                    .p(px(8.0))
                    .rounded(px(10.0))
                    .bg(rgba(if dark { 0xffffff0e } else { 0xffffffaa }))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(36.0))
                            .h(px(36.0))
                            .rounded(px(18.0))
                            .bg(rgb(0x0a84ff))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child("C"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(std::env::var("USER").unwrap_or_else(|_| "coderleex".into())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(muted)
                                    .child("WacOS Linux · GPUI Skia"),
                            ),
                    ),
            );

        let nav_entries: [(&str, PageId, &str, u32); 5] = [
            ("外观", PageId::Appearance, "circle.lefthalf.filled", 0x0a84ff),
            ("桌面与程序坞", PageId::DesktopDock, "dock.rectangle", 0x34c759),
            ("自定义程序坞", PageId::CustomizeDock, "dock.rectangle", 0x5856d6),
            ("控制中心", PageId::ControlCenter, "switch.2", 0x8e8e93),
            ("透明度与效果", PageId::Transparency, "sparkles", 0x32ade6),
        ];
        let mut nav_list = div().flex().flex_col().gap(px(3.0)).overflow_hidden();
        for (label, page_id, symbol, color) in nav_entries {
            let active = self.active_page == page_id && self.query.trim().is_empty();
            let sym = self.images.symbol(symbol, 0xffffff, 28);
            nav_list = nav_list.child(
                div()
                    .id(SharedString::from(format!("sb-{}", page_id.id())))
                    .w_full()
                    .px(px(8.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(if active {
                        rgba(0x0a84ffe6)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(move |s| {
                        s.bg(if active {
                            rgba(0x0a84ffe6)
                        } else {
                            rgba(if dark { 0xffffff14 } else { 0x0000000c })
                        })
                    })
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.active_page = page_id;
                            this.query.clear();
                            this.scroll = 0.0;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(6.0))
                            .bg(rgb(color))
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(sym.map(|ic| img(ic).w(px(14.0)).h(px(14.0)))),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if active { rgb(0xffffff) } else { fg })
                            .child(label),
                    ),
            );
        }
        // Keep the rest of the macOS sidebar catalog visible (disabled preview items)
        let extra_count = sidebar_items.iter().filter(|i| i.page.is_none()).count();
        if extra_count > 0 {
            nav_list = nav_list.child(
                div()
                    .pt(px(8.0))
                    .px(px(8.0))
                    .text_size(px(11.0))
                    .text_color(muted)
                    .child("其他系统分组"),
            );
            for item in sidebar_items.iter().filter(|i| i.page.is_none()).take(7) {
                let sym_name = if item.symbol.is_empty() && item.id == "bluetooth" {
                    "bluetooth"
                } else {
                    item.symbol
                };
                let sym = self.images.symbol(sym_name, 0xffffff, 24);
                nav_list = nav_list.child(
                    div()
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(9.0))
                        .opacity(0.55)
                        .child(
                            div()
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(6.0))
                                .bg(rgb(item.color))
                                .flex()
                                .items_center()
                                .justify_center()
                                .children(sym.map(|ic| img(ic).w(px(12.0)).h(px(12.0)))),
                        )
                        .child(div().text_size(px(12.5)).text_color(fg).child(item.label)),
                );
            }
        }
        sidebar = sidebar.child(nav_list);

        // Right detail pane
        let page = settings_model::page(self.active_page, &settings, theme, &caps);
        let mut content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .mt(px(-self.scroll));

        if !self.query.trim().is_empty() {
            content = content.child(
                div()
                    .text_size(px(17.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(format!("搜索结果：{}", self.query)),
            );
            if search_hits.is_empty() {
                content = content.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(muted)
                        .child("没有匹配的设置项"),
                );
            } else {
                let mut card = div()
                    .w_full()
                    .rounded(px(12.0))
                    .bg(card_bg)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .flex_col();
                for (i, hit) in search_hits.iter().take(20).enumerate() {
                    let target = hit.page;
                    let hit_label = hit
                        .row
                        .and_then(|row_id| {
                            let p = settings_model::page(target, &settings, theme, &caps);
                            p.groups
                                .into_iter()
                                .flat_map(|g| g.rows)
                                .find(|r| r.id == row_id)
                                .map(|r| r.label)
                        })
                        .unwrap_or_else(|| target.title());
                    card = card.child(
                        div()
                            .id(SharedString::from(format!("hit-{i}")))
                            .w_full()
                            .px(px(14.0))
                            .py(px(9.0))
                            .border_b_1()
                            .border_color(border_col)
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(move |s| {
                                s.bg(rgba(if dark { 0xffffff12 } else { 0x00000008 }))
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.active_page = target;
                                    this.query.clear();
                                    this.scroll = 0.0;
                                    cx.notify();
                                }),
                            )
                            .child(div().text_size(px(13.0)).text_color(fg).child(hit_label))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(muted)
                                    .child(hit.page.title()),
                            ),
                    );
                }
                content = content.child(card);
            }
        } else {
            content = content.child(
                div()
                    .id("settings-content-drag-hdr")
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                        if ev.click_count >= 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(page.title),
                    )
                    .when_some(self.status.clone(), |el, msg| {
                        el.child(div().text_size(px(12.0)).text_color(rgb(0x34c759)).child(msg))
                    }),
            );

            for group in &page.groups {
                if !group.title.is_empty() {
                    content = content.child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child(group.title),
                    );
                }
                let mut card = div()
                    .w_full()
                    .rounded(px(12.0))
                    .bg(card_bg)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .flex_col();
                for (idx, row) in group.rows.iter().enumerate() {
                    let row_el = self.render_row(row, &settings, dark, cx);
                    let mut wrap = div().w_full().child(row_el);
                    if idx + 1 < group.rows.len() && !row.no_line {
                        wrap = wrap.border_b_1().border_color(border_col);
                    }
                    card = card.child(wrap);
                }
                content = content.child(card);
            }
        }

        let outer_border = if dark { rgba(0xffffff28) } else { rgba(0x00000020) };
        div()
            .id("wacos-settings-root")
            .size_full()
            .rounded(px(14.0))
            .overflow_hidden()
            .border_1()
            .border_color(outer_border)
            .bg(bg)
            .font_family(self.font_family)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .child(sidebar)
            .child(
                div()
                    .id("settings-scroll-pane")
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        let dy = match ev.delta {
                            ScrollDelta::Pixels(p) => f32::from(p.y),
                            ScrollDelta::Lines(l) => l.y * 36.0,
                        };
                        this.scroll = (this.scroll - dy).clamp(0.0, 2200.0);
                        cx.notify();
                    }))
                    .child(content),
            )
    }
}
