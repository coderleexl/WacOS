//! Independent native GPUI Finder window backed by `wacos_core::finder_model` and `finder_undo`.

use crate::{
    images::{ImageCache, rgba_to_render_image},
    state::SharedSettings,
};
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, RenderImage, ScrollDelta, ScrollEvent, SharedString, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, div, img,
    prelude::*, px, rgb, rgba, size,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use wacos_core::{
    finder_model::{
        Browser, Entry, FileAction, Operation, SelectionMode, SortKey, ViewMode, request_action,
        uri_for_path,
    },
    finder_undo::UndoHistory,
    shell_state::short_name,
};

const SIDEBAR_WIDTH: f32 = 200.0;
const QUICK_LOOK_TEXT_LIMIT: usize = 32 * 1024;

pub fn open_finder_window(
    shared: SharedSettings,
    font_family: &'static str,
    initial_location: String,
    cx: &mut App,
) {
    let bounds = Bounds::centered(None, size(px(960.0), px(640.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(if crate::hosted() { "访达 · AIOS" } else { "访达 · WacOS (GPUI)" })),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("wacos-finder-gpui".into()),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| FinderView::new(shared, font_family, initial_location, window, cx))
    })
    .detach_and_log_err(cx);
}

enum QuickLookContent {
    Image(Arc<RenderImage>),
    Text(String),
    Meta(String),
}

struct QuickLook {
    title: String,
    subtitle: String,
    content: QuickLookContent,
}

struct PendingOp {
    action: FileAction,
    op: Operation,
    label: String,
}

struct FinderView {
    shared: SharedSettings,
    font_family: &'static str,
    focus: FocusHandle,
    images: ImageCache,
    browser: Browser,
    undo: UndoHistory,
    pending: Option<PendingOp>,
    search_focused: bool,
    quick_look: Option<QuickLook>,
    last_click: Option<(String, Instant)>,
    status: Option<(String, Instant)>,
}

impl FinderView {
    fn new(
        shared: SharedSettings,
        font_family: &'static str,
        initial_location: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let s = shared.snapshot();
        let images = ImageCache::new(s.theme(), wacos_core::catalog::icon_theme(), s.dark);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let browser = Browser::new(initial_location);

        // Poll async GIO directory discovery and file operations without spinning GPU.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.poll() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        Self {
            shared,
            font_family,
            focus,
            images,
            browser,
            undo: UndoHistory::default(),
            pending: None,
            search_focused: false,
            quick_look: None,
            last_click: None,
            status: None,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    fn poll(&mut self) -> bool {
        let mut changed = self.browser.poll();
        if let Some(mut pending) = self.pending.take() {
            if let Some(result) = pending.op.poll() {
                self.undo.record(&pending.action, &result);
                if let Some(err) = result.error {
                    self.set_status(format!("{}失败：{err}", pending.label));
                } else {
                    self.set_status(format!("已完成{}", pending.label));
                }
                self.browser.reload();
                changed = true;
            } else {
                self.pending = Some(pending);
            }
        }
        if let Some((_, at)) = &self.status
            && at.elapsed() >= Duration::from_secs(4)
        {
            self.status = None;
            changed = true;
        }
        changed
    }

    fn submit_action(&mut self, action: FileAction, label: impl Into<String>) -> bool {
        if self.pending.is_some() {
            self.set_status("正在执行其他文件操作，请稍候");
            return false;
        }
        let label = label.into();
        match request_action(action.clone()) {
            Ok(op) => {
                self.pending = Some(PendingOp { action, op, label });
                true
            }
            Err(err) => {
                self.set_status(format!("{label}失败：{err}"));
                false
            }
        }
    }

    fn open_entry(&mut self, entry: &Entry) {
        self.quick_look = None;
        if entry.is_dir {
            self.browser.navigate(&entry.uri);
        } else {
            let target = entry
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| entry.uri.clone());
            if let Err(err) = std::process::Command::new("xdg-open").arg(&target).spawn() {
                self.set_status(format!("打开 {} 失败：{err}", entry.display_name));
            } else {
                self.set_status(format!("正在打开 {}", entry.display_name));
            }
        }
    }

    fn toggle_quick_look(&mut self) {
        if self.quick_look.is_some() {
            self.quick_look = None;
            return;
        }
        let Some(entry) = self.browser.current().selected_entries().next().cloned() else {
            return;
        };
        let subtitle = format!(
            "{} · {}",
            entry.kind_label(),
            format_size(entry.size, entry.is_dir)
        );
        let content = build_quick_look_content(&entry);
        self.quick_look = Some(QuickLook {
            title: entry.display_name,
            subtitle,
            content,
        });
    }

    fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;

        if ctrl {
            match key {
                "w" | "q" => {
                    if key == "w" && self.browser.tabs().len() > 1 {
                        let idx = self.browser.active_tab();
                        self.browser.close_tab(idx);
                        cx.notify();
                    } else {
                        window.remove_window();
                    }
                    return;
                }
                "t" => {
                    let loc = self.browser.current().location.clone();
                    self.browser.new_tab(&loc);
                    cx.notify();
                    return;
                }
                "f" => {
                    self.search_focused = true;
                    cx.notify();
                    return;
                }
                "h" => {
                    let show = !self.browser.current().show_hidden;
                    self.browser.set_show_hidden(show);
                    cx.notify();
                    return;
                }
                "z" => {
                    if let Some(action) = self.undo.action() {
                        let label = self.undo.label();
                        if self.submit_action(action, label) {
                            self.undo.submitted();
                        }
                    } else if let Some(reason) = self.undo.unavailable_reason() {
                        self.set_status(reason);
                    }
                    cx.notify();
                    return;
                }
                "a" if !self.search_focused => {
                    self.browser.select_all();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        if self.search_focused {
            match key {
                "escape" => {
                    self.search_focused = false;
                    if !self.browser.current().query.is_empty() {
                        self.browser.set_query("");
                    }
                    cx.notify();
                    return;
                }
                "backspace" => {
                    let mut q = self.browser.current().query.clone();
                    q.pop();
                    self.browser.set_query(&q);
                    cx.notify();
                    return;
                }
                "enter" => {
                    self.search_focused = false;
                    cx.notify();
                    return;
                }
                _ => {
                    if !ctrl
                        && !ev.keystroke.modifiers.alt
                        && let Some(ch) = &ev.keystroke.key_char
                        && !ch.chars().any(|c| c.is_control())
                    {
                        let mut q = self.browser.current().query.clone();
                        q.push_str(ch);
                        self.browser.set_query(&q);
                        cx.notify();
                        return;
                    }
                }
            }
        }

        match key {
            "escape" => {
                if self.quick_look.is_some() {
                    self.quick_look = None;
                } else {
                    self.browser.clear_selection();
                }
                cx.notify();
            }
            "space" => {
                self.toggle_quick_look();
                cx.notify();
            }
            "enter" => {
                let entry = self.browser.current().selected_entries().next().cloned();
                if let Some(entry) = entry {
                    self.open_entry(&entry);
                    cx.notify();
                }
            }
            "backspace" => {
                self.browser.up();
                cx.notify();
            }
            "down" | "right" => {
                self.browser.move_focus(1, ev.keystroke.modifiers.shift);
                cx.notify();
            }
            "up" | "left" => {
                self.browser.move_focus(-1, ev.keystroke.modifiers.shift);
                cx.notify();
            }
            "delete" => {
                let uris: Vec<String> = self
                    .browser
                    .current()
                    .selected_entries()
                    .map(|e| e.uri.clone())
                    .collect();
                if !uris.is_empty() && !self.browser.current().location.starts_with("trash:") {
                    self.submit_action(FileAction::Trash { uris }, "移至废纸篓");
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn favorite_places() -> Vec<(&'static str, String, &'static str)> {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
        let mut places = vec![("主目录", uri_for_path(&home), "house")];
        for (label, sub, sym) in [
            ("桌面", "Desktop", "menubar.dock.rectangle"),
            ("文稿", "Documents", "doc"),
            ("下载", "Downloads", "arrow.down.circle"),
            ("图片", "Pictures", "photo"),
        ] {
            let p = home.join(sub);
            if p.is_dir() {
                places.push((label, uri_for_path(&p), sym));
            }
        }
        places.push(("废纸篓", "trash:///".into(), "trash"));
        places.push(("文件系统", "file:///".into(), "internaldrive"));
        places
    }
}

impl Render for FinderView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.shared.snapshot();
        let dark = settings.dark;
        self.images.set_theme(settings.theme());

        let bg = if dark { rgb(0x1b1d24) } else { rgb(0xffffff) };
        let sidebar_bg = if dark { rgb(0x22252f) } else { rgb(0xebedf2) };
        let toolbar_bg = if dark { rgb(0x252834) } else { rgb(0xf5f6f8) };
        let border_col = if dark { rgba(0xffffff1a) } else { rgba(0x00000014) };
        let fg = if dark { rgb(0xffffff) } else { rgb(0x1d1d1f) };
        let muted = if dark { rgba(0xffffff88) } else { rgba(0x1d1d1f88) };
        let hover_bg = rgba(if dark { 0xffffff14 } else { 0x0000000c });

        let tab = self.browser.current().clone();
        let in_trash = tab.location.starts_with("trash:");
        let has_selection = !tab.selection.is_empty();

        // Left sidebar (Favorites)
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
            .gap(px(4.0))
            // macOS traffic lights + draggable header
            .child(
                div()
                    .id("finder-drag-bar")
                    .w_full()
                    .h(px(26.0))
                    .pb(px(6.0))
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
                            .id("fnd-tl-close")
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
                            .id("fnd-tl-min")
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
                            .id("fnd-tl-max")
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
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child("个人收藏"),
            );

        for (idx, (label, uri, sym_name)) in Self::favorite_places().into_iter().enumerate() {
            let active = tab.location == uri || tab.location.trim_end_matches('/') == uri.trim_end_matches('/');
            let sym = self.images.symbol(
                sym_name,
                if active { 0xffffff } else { 0x0a84ff },
                28,
            );
            let target_uri = uri.clone();
            sidebar = sidebar.child(
                div()
                    .id(SharedString::from(format!("finder-fav-{idx}")))
                    .w_full()
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(if active {
                        rgba(0x0a84ffe0)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(move |s| {
                        s.bg(if active {
                            rgba(0x0a84ffe0)
                        } else {
                            hover_bg
                        })
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.search_focused = false;
                            this.quick_look = None;
                            this.browser.navigate(&target_uri);
                            cx.notify();
                        }),
                    )
                    .children(sym.map(|ic| img(ic).w(px(15.0)).h(px(15.0))))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if active { rgb(0xffffff) } else { fg })
                            .child(label),
                    ),
            );
        }

        // Toolbar
        let can_back = tab.can_back();
        let can_forward = tab.can_forward();
        let is_icons = tab.view == ViewMode::Icons;
        let show_hidden = tab.show_hidden;
        let location_title = display_location_title(&tab.location);
        let can_undo = self.undo.available();
        let undo_label = self.undo.label();

        let toolbar = div()
            .id("finder-toolbar")
            .w_full()
            .h(px(46.0))
            .px(px(12.0))
            .bg(toolbar_bg)
            .rounded_tr(px(13.0))
            .border_b_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                if ev.click_count >= 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(tool_btn(
                        "f-back",
                        "‹",
                        can_back,
                        false,
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.browser.back();
                            cx.notify();
                        }),
                    ))
                    .child(tool_btn(
                        "f-fwd",
                        "›",
                        can_forward,
                        false,
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.browser.forward();
                            cx.notify();
                        }),
                    ))
                    .child(tool_btn(
                        "f-up",
                        "↑",
                        !in_trash && tab.location != "file:///",
                        false,
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.browser.up();
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .pl(px(6.0))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(location_title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(tool_btn(
                        "f-view-icons",
                        "图标",
                        true,
                        is_icons,
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.browser.set_view(ViewMode::Icons);
                            cx.notify();
                        }),
                    ))
                    .child(tool_btn(
                        "f-view-list",
                        "列表",
                        true,
                        !is_icons,
                        dark,
                        cx.listener(|this, _, _, cx| {
                            this.browser.set_view(ViewMode::List);
                            cx.notify();
                        }),
                    ))
                    .child(tool_btn(
                        "f-hidden",
                        if show_hidden { "隐藏项:开" } else { "隐藏项:关" },
                        true,
                        show_hidden,
                        dark,
                        cx.listener(move |this, _, _, cx| {
                            this.browser.set_show_hidden(!show_hidden);
                            cx.notify();
                        }),
                    ))
                    .when(!in_trash, |el| {
                        let parent_uri = tab.location.clone();
                        el.child(tool_btn(
                            "f-mkdir",
                            "新建文件夹",
                            true,
                            false,
                            dark,
                            cx.listener(move |this, _, _, cx| {
                                this.submit_action(
                                    FileAction::CreateUniqueDirectory {
                                        parent_uri: parent_uri.clone(),
                                        base_name: "未命名文件夹".into(),
                                    },
                                    "新建文件夹",
                                );
                                cx.notify();
                            }),
                        ))
                    })
                    .when(has_selection && !in_trash, |el| {
                        let uris: Vec<String> =
                            tab.selected_entries().map(|e| e.uri.clone()).collect();
                        el.child(tool_btn(
                            "f-trash",
                            "移至废纸篓",
                            true,
                            false,
                            dark,
                            cx.listener(move |this, _, _, cx| {
                                this.submit_action(
                                    FileAction::Trash { uris: uris.clone() },
                                    "移至废纸篓",
                                );
                                cx.notify();
                            }),
                        ))
                    })
                    .when(has_selection && in_trash, |el| {
                        let uris: Vec<String> =
                            tab.selected_entries().map(|e| e.uri.clone()).collect();
                        el.child(tool_btn(
                            "f-restore",
                            "放回原处",
                            true,
                            false,
                            dark,
                            cx.listener(move |this, _, _, cx| {
                                this.submit_action(
                                    FileAction::RestoreFromTrash { uris: uris.clone() },
                                    "放回原处",
                                );
                                cx.notify();
                            }),
                        ))
                    })
                    .when(can_undo, |el| {
                        el.child(tool_btn(
                            "f-undo",
                            undo_label,
                            true,
                            false,
                            dark,
                            cx.listener(|this, _, _, cx| {
                                if let Some(action) = this.undo.action() {
                                    let lbl = this.undo.label();
                                    if this.submit_action(action, lbl) {
                                        this.undo.submitted();
                                    }
                                }
                                cx.notify();
                            }),
                        ))
                    })
                    // Search box
                    .child(
                        div()
                            .id("finder-search")
                            .w(px(164.0))
                            .h(px(28.0))
                            .px(px(9.0))
                            .rounded(px(7.0))
                            .bg(rgba(if dark { 0xffffff14 } else { 0x0000000c }))
                            .border_1()
                            .border_color(if self.search_focused {
                                rgb(0x0a84ff).into()
                            } else {
                                border_col
                            })
                            .flex()
                            .items_center()
                            .text_size(px(12.0))
                            .text_color(if tab.query.is_empty() { muted } else { fg.into() })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.search_focused = true;
                                    cx.notify();
                                }),
                            )
                            .child(if tab.query.is_empty() {
                                if self.search_focused {
                                    "输入文件名…|".to_owned()
                                } else {
                                    "搜索当前目录".to_owned()
                                }
                            } else if self.search_focused {
                                format!("{}|", tab.query)
                            } else {
                                tab.query.clone()
                            }),
                    ),
            );

        // Tab strip (always visible with + button)
        let mut tab_strip = div()
            .w_full()
            .h(px(30.0))
            .px(px(8.0))
            .bg(if dark { rgb(0x1f222c) } else { rgb(0xeceef3) })
            .border_b_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .gap(px(4.0));

        let active_tab = self.browser.active_tab();
        let tab_count = self.browser.tabs().len();
        for (idx, t) in self.browser.tabs().iter().enumerate() {
            let is_active = idx == active_tab;
            let title = short_name(&display_location_title(&t.location), 16);
            tab_strip = tab_strip.child(
                div()
                    .id(SharedString::from(format!("finder-tab-{idx}")))
                    .h(px(23.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(if is_active {
                        if dark { rgb(0x2d3140) } else { rgb(0xffffff) }
                    } else {
                        if dark { rgb(0x1f222c) } else { rgb(0xeceef3) }
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.browser.activate_tab(idx);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(if is_active { fg.into() } else { muted })
                            .child(title),
                    )
                    .when(tab_count > 1, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("finder-tab-close-{idx}")))
                                .text_size(px(11.0))
                                .text_color(muted)
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.browser.close_tab(idx);
                                        cx.notify();
                                    }),
                                )
                                .child("×"),
                        )
                    }),
            );
        }
        tab_strip = tab_strip.child(
            div()
                .id("finder-new-tab")
                .w(px(24.0))
                .h(px(23.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.0))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let loc = this.browser.current().location.clone();
                        this.browser.new_tab(&loc);
                        cx.notify();
                    }),
                )
                .child("+"),
        );

        // Main content body
        let mut body_inner = div()
            .w_full()
            .p(px(14.0))
            .mt(px(-tab.scroll));

        if let Some(err) = &tab.error {
            body_inner = body_inner.child(
                div()
                    .p(px(20.0))
                    .text_size(px(13.0))
                    .text_color(rgb(0xff453a))
                    .child(format!("无法读取目录：{err}")),
            );
        } else if tab.entries.is_empty() {
            body_inner = body_inner.child(
                div()
                    .p(px(24.0))
                    .text_size(px(13.0))
                    .text_color(muted)
                    .child(if tab.loading {
                        "正在加载…"
                    } else if !tab.query.is_empty() {
                        "没有匹配的文件"
                    } else {
                        "此文件夹为空"
                    }),
            );
        } else if tab.view == ViewMode::Icons {
            let mut grid = div().w_full().flex().flex_wrap().gap(px(10.0));
            for (index, entry) in tab.entries.iter().take(400).enumerate() {
                let selected = tab.selection.contains(&entry.uri);
                let entry_clone = entry.clone();
                let label = short_name(&entry.display_name, 11);
                let icon_el = entry_icon(&mut self.images, entry, 46.0, dark);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("f-item-{index}")))
                        .w(px(104.0))
                        .h(px(90.0))
                        .p(px(6.0))
                        .rounded(px(10.0))
                        .bg(if selected {
                            rgba(0x0a84ff33)
                        } else {
                            rgba(0x00000000)
                        })
                        .border_1()
                        .border_color(if selected {
                            rgba(0x0a84ffaa)
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(move |s| {
                            s.bg(if selected {
                                rgba(0x0a84ff38)
                            } else {
                                hover_bg
                            })
                        })
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.search_focused = false;
                                let mode = if ev.modifiers.control {
                                    SelectionMode::Toggle
                                } else if ev.modifiers.shift {
                                    SelectionMode::Extend
                                } else {
                                    SelectionMode::Replace
                                };
                                this.browser.select(index, mode);
                                let now = Instant::now();
                                let is_double = this
                                    .last_click
                                    .as_ref()
                                    .is_some_and(|(u, at)| *u == entry_clone.uri && now.duration_since(*at) < Duration::from_millis(400));
                                if is_double {
                                    this.last_click = None;
                                    this.open_entry(&entry_clone);
                                } else {
                                    this.last_click = Some((entry_clone.uri.clone(), now));
                                }
                                cx.notify();
                            }),
                        )
                        .child(icon_el)
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_center()
                                .text_size(px(11.5))
                                .text_color(fg)
                                .child(label),
                        ),
                );
            }
            body_inner = body_inner.child(grid);
        } else {
            // List view with column sort headers
            let sort = tab.sort;
            let asc = tab.ascending;
            let mut list = div().w_full().flex().flex_col().gap(px(2.0)).child(
                div()
                    .w_full()
                    .h(px(26.0))
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(sort_hdr("名称", SortKey::Name, sort, asc, true, cx))
                    .child(sort_hdr("种类", SortKey::Kind, sort, asc, false, cx))
                    .child(sort_hdr("大小", SortKey::Size, sort, asc, false, cx)),
            );

            for (index, entry) in tab.entries.iter().take(400).enumerate() {
                let selected = tab.selection.contains(&entry.uri);
                let entry_clone = entry.clone();
                let icon_el = entry_icon(&mut self.images, entry, 20.0, dark);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("f-row-{index}")))
                        .w_full()
                        .h(px(30.0))
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .bg(if selected {
                            rgba(0x0a84ffdd)
                        } else if index % 2 == 1 {
                            rgba(if dark { 0xffffff06 } else { 0x00000005 })
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.search_focused = false;
                                let mode = if ev.modifiers.control {
                                    SelectionMode::Toggle
                                } else if ev.modifiers.shift {
                                    SelectionMode::Extend
                                } else {
                                    SelectionMode::Replace
                                };
                                this.browser.select(index, mode);
                                let now = Instant::now();
                                let is_double = this
                                    .last_click
                                    .as_ref()
                                    .is_some_and(|(u, at)| *u == entry_clone.uri && now.duration_since(*at) < Duration::from_millis(400));
                                if is_double {
                                    this.last_click = None;
                                    this.open_entry(&entry_clone);
                                } else {
                                    this.last_click = Some((entry_clone.uri.clone(), now));
                                }
                                cx.notify();
                            }),
                        )
                        .child(icon_el)
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(if selected { rgb(0xffffff) } else { fg })
                                .child(short_name(&entry.display_name, 46)),
                        )
                        .child(
                            div()
                                .w(px(140.0))
                                .text_size(px(11.5))
                                .text_color(if selected { rgba(0xffffffcc) } else { muted })
                                .child(short_name(&entry.kind_label(), 18)),
                        )
                        .child(
                            div()
                                .w(px(80.0))
                                .text_size(px(11.5))
                                .text_color(if selected { rgba(0xffffffcc) } else { muted })
                                .child(format_size(entry.size, entry.is_dir)),
                        ),
                );
            }
            body_inner = body_inner.child(list);
        }

        // Bottom status bar
        let status_text = self
            .status
            .as_ref()
            .map(|(s, _)| s.clone())
            .or_else(|| tab.warning.clone())
            .unwrap_or_else(|| {
                if tab.selection.is_empty() {
                    format!("{} 个项目 · 按空格快速预览 · Ctrl+H 显示隐藏项", tab.entries.len())
                } else {
                    format!(
                        "共 {} 个项目，已选择 {} 项 · 按空格快速预览",
                        tab.entries.len(),
                        tab.selection.len()
                    )
                }
            });

        let footer = div()
            .w_full()
            .h(px(28.0))
            .px(px(12.0))
            .bg(toolbar_bg)
            .rounded_br(px(13.0))
            .border_t_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.5))
            .text_color(muted)
            .child(short_name(&tab.location, 64))
            .child(status_text);

        let outer_border = if dark { rgba(0xffffff28) } else { rgba(0x00000020) };
        let mut root = div()
            .id("wacos-finder-root")
            .size_full()
            .relative()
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
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(toolbar)
                    .child(tab_strip)
                    .child(
                        div()
                            .id("finder-scroll-pane")
                            .flex_1()
                            .w_full()
                            .overflow_hidden()
                            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                let dy = match ev.delta {
                                    ScrollDelta::Pixels(p) => f32::from(p.y),
                                    ScrollDelta::Lines(l) => l.y * 40.0,
                                };
                                let next = (this.browser.current().scroll - dy).clamp(0.0, 8000.0);
                                this.browser.set_scroll(next);
                                cx.notify();
                            }))
                            .child(body_inner),
                    )
                    .child(footer),
            );

        // Quick Look overlay (Space)
        if let Some(ql) = &self.quick_look {
            let preview_body: AnyElement = match &ql.content {
                QuickLookContent::Image(image) => div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(image.clone()).max_w(px(560.0)).max_h(px(380.0)))
                    .into_any_element(),
                QuickLookContent::Text(text) => div()
                    .flex_1()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgba(if dark { 0x00000040 } else { 0x00000008 }))
                    .overflow_hidden()
                    .text_size(px(12.0))
                    .text_color(fg)
                    .child(text.clone())
                    .into_any_element(),
                QuickLookContent::Meta(info) => div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(muted)
                    .child(info.clone())
                    .into_any_element(),
            };

            root = root.child(
                div()
                    .id("finder-quicklook-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x00000077))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.quick_look = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id("finder-quicklook-card")
                            .w(px(620.0))
                            .h(px(460.0))
                            .p(px(16.0))
                            .rounded(px(14.0))
                            .bg(if dark { rgb(0x232632) } else { rgb(0xf8f9fb) })
                            .border_1()
                            .border_color(border_col)
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child(ql.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(muted)
                                                    .child(ql.subtitle.clone()),
                                            ),
                                    )
                                    .child(tool_btn(
                                        "ql-close",
                                        "关闭",
                                        true,
                                        false,
                                        dark,
                                        cx.listener(|this, _, _, cx| {
                                            this.quick_look = None;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .child(preview_body),
                    ),
            );
        }

        root
    }
}

fn tool_btn(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    active: bool,
    dark: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(if active {
            rgba(0x0a84ffe6)
        } else if dark {
            rgba(0xffffff16)
        } else {
            rgba(0x0000000d)
        })
        .text_size(px(12.0))
        .text_color(if active {
            rgb(0xffffff).into()
        } else if enabled {
            if dark {
                rgb(0xffffff).into()
            } else {
                rgb(0x1d1d1f).into()
            }
        } else if dark {
            rgba(0xffffff44)
        } else {
            rgba(0x1d1d1f44)
        })
        .when(enabled, |el| {
            el.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |ev, window, cx| {
                    cx.stop_propagation();
                    on_click(ev, window, cx);
                },
            )
        })
        .child(label)
}

fn sort_hdr(
    label: &'static str,
    key: SortKey,
    current: SortKey,
    asc: bool,
    flex_grow: bool,
    cx: &mut Context<FinderView>,
) -> AnyElement {
    let suffix = if current == key {
        if asc { " ▲" } else { " ▼" }
    } else {
        ""
    };
    let mut el = div()
        .id(SharedString::from(format!("sort-{label}")))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let next_asc = if this.browser.current().sort == key {
                    !this.browser.current().ascending
                } else {
                    true
                };
                this.browser.set_sort(key, next_asc);
                cx.notify();
            }),
        )
        .child(format!("{label}{suffix}"));
    if flex_grow {
        el = el.flex_1();
    } else if key == SortKey::Kind {
        el = el.w(px(140.0));
    } else {
        el = el.w(px(80.0));
    }
    el.into_any_element()
}

fn entry_icon(
    images: &mut ImageCache,
    entry: &Entry,
    sz: f32,
    dark: bool,
) -> AnyElement {
    if entry.is_dir {
        let pack_name = match entry.name.to_ascii_lowercase().as_str() {
            "desktop" => "folder desktop",
            "documents" => "folder docs",
            "downloads" => "folder downloads",
            "music" => "folder music",
            "pictures" => "folder pictures",
            "videos" => "folder videos",
            _ => "folder default",
        };
        if let Some(ic) = images
            .special_icon(pack_name)
            .or_else(|| images.special_icon("folder default"))
        {
            return img(ic)
                .w(px(sz))
                .h(px(sz))
                .flex_shrink_0()
                .into_any_element();
        }
        return div()
            .w(px(sz))
            .h(px(sz * 0.82))
            .flex_shrink_0()
            .rounded(px(sz * 0.16))
            .bg(rgb(0x4aa3ff))
            .into_any_element();
    }
    let (sym_name, tint) = if entry.content_type.starts_with("image/") {
        ("photo", 0x34c759)
    } else if entry.content_type.starts_with("audio/") {
        ("music.note", 0xff2d55)
    } else if entry.content_type.starts_with("text/")
        || entry.content_type.contains("json")
        || entry.content_type.contains("rust")
        || entry.content_type.contains("script")
    {
        ("doc.text", 0x0a84ff)
    } else {
        ("doc", if dark { 0xc8ccd8 } else { 0x6c7280 })
    };
    if let Some(ic) = images.symbol(sym_name, tint, (sz * 1.5).round() as u32) {
        return img(ic).w(px(sz * 0.85)).h(px(sz * 0.85)).into_any_element();
    }
    div()
        .w(px(sz * 0.72))
        .h(px(sz * 0.88))
        .rounded(px(sz * 0.12))
        .bg(rgb(tint))
        .into_any_element()
}

fn display_location_title(uri: &str) -> String {
    if uri.starts_with("trash:") {
        return "废纸篓".into();
    }
    if let Some(path) = uri.strip_prefix("file://") {
        let p = Path::new(path);
        if p == Path::new("/") {
            return "文件系统".into();
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            return name.to_owned();
        }
    }
    uri.to_owned()
}

fn format_size(size: u64, is_dir: bool) -> String {
    if is_dir {
        return "--".into();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = size as f64;
    let mut unit = 0;
    while val >= 1024.0 && unit + 1 < UNITS.len() {
        val /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{val:.1} {}", UNITS[unit])
    }
}

fn build_quick_look_content(entry: &Entry) -> QuickLookContent {
    if entry.is_dir {
        return QuickLookContent::Meta(format!("文件夹：{}", entry.uri));
    }
    let Some(path) = &entry.path else {
        return QuickLookContent::Meta("仅支持预览本地文件".into());
    };
    if entry.content_type.starts_with("image/") {
        if let Ok(img) = image::open(path) {
            let resized = if img.width() > 960 || img.height() > 720 {
                img.resize(960, 720, image::imageops::FilterType::CatmullRom)
                    .to_rgba8()
            } else {
                img.to_rgba8()
            };
            return QuickLookContent::Image(rgba_to_render_image(resized));
        }
    }
    if entry.size <= 2 * 1024 * 1024
        && let Ok(bytes) = std::fs::read(path)
    {
        let slice = &bytes[..bytes.len().min(QUICK_LOOK_TEXT_LIMIT)];
        if !slice.contains(&0)
            && let Ok(text) = std::str::from_utf8(slice)
        {
            let truncated = if bytes.len() > QUICK_LOOK_TEXT_LIMIT {
                format!("{text}\n\n…（仅显示前 32 KB）")
            } else {
                text.to_owned()
            };
            return QuickLookContent::Text(truncated);
        }
    }
    QuickLookContent::Meta(format!(
        "类型：{}\n路径：{}",
        entry.kind_label(),
        path.display()
    ))
}
