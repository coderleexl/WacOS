mod controls_view;
mod finder_view;
mod glass;
mod images;
mod settings_view;
mod shell;
mod state;

use anyhow::Result;
use gpui::{
    App, Bounds, SharedString, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, prelude::*, px, size,
};
use gpui_platform::{Renderer, SkiaBackend, set_renderer};
use shell::WacOSShell;
use state::SharedSettings;
use wacos_core::{
    catalog::{self, Application},
    cli::{GpuiRendererChoice, LaunchOptions, SkiaBackendChoice},
    settings::{self, AppearanceMode, Settings},
    shell_state::local_hour,
};

fn configure_renderer(choice: GpuiRendererChoice) -> Result<()> {
    let renderer = match choice {
        GpuiRendererChoice::Wgpu => Renderer::Wgpu,
        GpuiRendererChoice::Skia(backend) => Renderer::Skia(match backend {
            SkiaBackendChoice::Auto => SkiaBackend::Auto,
            SkiaBackendChoice::Vulkan => SkiaBackend::Vulkan,
            SkiaBackendChoice::Gl => SkiaBackend::Gl,
            SkiaBackendChoice::Cpu => SkiaBackend::Cpu,
        }),
    };
    set_renderer(renderer)
}

fn load_shared_settings(opts: &LaunchOptions) -> (SharedSettings, Option<String>) {
    let mut config_path = settings::path();
    let loaded = config_path
        .as_ref()
        .map(|p| Settings::load(p))
        .unwrap_or(Ok(Settings::default()));
    let (mut settings, init_err) = match loaded {
        Ok(s) => (s, None),
        Err(e) => {
            config_path = None;
            (Settings::default(), Some(e))
        }
    };
    if let Some(dark) = opts.appearance {
        settings.set_appearance_mode(if dark {
            AppearanceMode::Dark
        } else {
            AppearanceMode::Light
        });
    }
    settings.dark = settings.effective_dark(local_hour());
    (SharedSettings::new(settings, config_path), init_err)
}

// Host integration is opt-in. Standalone runs keep the upstream identity,
// menus, shortcuts and renderer badge.
fn hosted() -> bool {
    std::env::var("WACOS_SESSION").as_deref() == Ok("AIOS")
}

fn main() -> Result<()> {
    let opts = LaunchOptions::parse(std::env::args().skip(1)).map_err(anyhow::Error::msg)?;
    if opts.help {
        println!("{}", LaunchOptions::help_text());
        return Ok(());
    }
    if opts.list_apps {
        let apps: Vec<_> = catalog::discover()
            .into_iter()
            .chain(std::iter::once(Application::settings()))
            .chain(std::iter::once(Application::finder()))
            .map(|a| serde_json::json!({"id": a.id, "name": a.name}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&apps)?);
        return Ok(());
    }

    // Explicitly select the user's custom Skia renderer (or wgpu when requested)
    // once at startup, before creating the first GPUI window.
    configure_renderer(opts.gpui_renderer)?;

    let (shared, init_err) = load_shared_settings(&opts);
    let fullscreen = opts.fullscreen;
    gpui_platform::application().run(move |cx: &mut App| {
        let font_family = images::register_fonts(cx);
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let window_bounds = if fullscreen {
            WindowBounds::Fullscreen(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(if hosted() { "AIOS" } else { "WacOS Linux (GPUI · Skia)" })),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("wacos-linux-gpui".into()),
            ..Default::default()
        };
        let launch = opts.clone();
        let shell_shared = shared.clone();
        let shell_err = init_err.clone();
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| WacOSShell::new(launch, shell_shared, shell_err, font_family, window, cx))
        })
        .detach_and_log_err(cx);

        if let Some(page) = opts.settings_page {
            settings_view::open_settings_window(shared.clone(), font_family, page, cx);
        }
        if let Some(location) = opts.finder_location.clone() {
            finder_view::open_finder_window(shared.clone(), font_family, location, cx);
        }
        cx.activate(true);
    });
    Ok(())
}
