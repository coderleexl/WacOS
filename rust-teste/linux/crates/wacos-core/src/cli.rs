//! Shared command-line options and framework / renderer selection.

use crate::settings_model::PageId;
use std::{path::PathBuf, time::Duration};

/// Active UI framework backend.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Framework {
    #[default]
    Egui,
    Gpui,
}

impl Framework {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "egui" | "eframe" => Ok(Self::Egui),
            "gpui" => Ok(Self::Gpui),
            other => Err(format!(
                "Unknown framework {other:?}; expected `egui` or `gpui`"
            )),
        }
    }

    pub fn from_env() -> Result<Option<Self>, String> {
        match std::env::var("WACOS_FRAMEWORK") {
            Ok(v) if !v.trim().is_empty() => Self::parse(&v).map(Some),
            _ => Ok(None),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Egui => "egui",
            Self::Gpui => "gpui",
        }
    }
}

/// Skia presentation backend when running under the GPUI framework.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SkiaBackendChoice {
    #[default]
    Auto,
    Vulkan,
    Gl,
    Cpu,
}

impl SkiaBackendChoice {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "vulkan" | "vk" => Ok(Self::Vulkan),
            "gl" | "egl" | "opengl" => Ok(Self::Gl),
            "cpu" | "raster" | "software" => Ok(Self::Cpu),
            other => Err(format!(
                "Unknown Skia backend {other:?}; expected `auto`, `vulkan`, `gl`, or `cpu`"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vulkan => "vulkan",
            Self::Gl => "gl",
            Self::Cpu => "cpu",
        }
    }
}

/// GPUI renderer choice; defaults to the custom Skia renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuiRendererChoice {
    Skia(SkiaBackendChoice),
    Wgpu,
}

impl Default for GpuiRendererChoice {
    fn default() -> Self {
        Self::Skia(SkiaBackendChoice::Auto)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Panel {
    #[default]
    None,
    Spotlight,
    Apps,
    Controls,
}

#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub framework: Option<Framework>,
    pub gpui_renderer: GpuiRendererChoice,
    pub panel: Panel,
    pub screenshot: Option<PathBuf>,
    pub quit_after: Option<Duration>,
    pub fullscreen: bool,
    pub appearance: Option<bool>,
    pub animate_background: bool,
    pub capture_dir: Option<PathBuf>,
    pub live_backdrop: bool,
    pub settings_page: Option<PageId>,
    pub finder_location: Option<String>,
    pub list_apps: bool,
    pub help: bool,
}

impl LaunchOptions {
    pub fn help_text() -> &'static str {
        "WacOS Linux\n\
--framework egui|gpui (or WACOS_FRAMEWORK env)\n\
--skia[=auto|vulkan|gl|cpu] (GPUI Skia backend; default for gpui)\n\
--wgpu (GPUI wgpu renderer)\n\
--scene desktop|controls|apps|spotlight\n\
--appearance dark|light\n\
--settings (open built-in Settings)\n\
--finder PATH_OR_URI (open built-in Finder)\n\
--settings-page aparencia|dock|personalizar_dock|central|transparencia\n\
--fullscreen\n\
--live-backdrop (experimental X11 window sampling)\n\
--animate-background (wallpaper sampling diagnostic)\n\
--screenshot PATH (capture desktop once and exit)\n\
--capture-dir DIR (F12 saves the focused viewport without closing)\n\
--quit-after-ms N\n\
--list-apps\n\
Ctrl+Space: Spotlight; Ctrl+1: Apps; Ctrl+M: Dock magnification; Ctrl+Q: quit\n\
In Settings: Ctrl+W / Ctrl+Q close only Settings"
    }

    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut opts = Self {
            framework: Framework::from_env()?,
            ..Default::default()
        };
        let mut iter = args.into_iter().map(|s| s.as_ref().to_owned());
        while let Some(arg) = iter.next() {
            if let Some(value) = arg.strip_prefix("--framework=") {
                opts.framework = Some(Framework::parse(value)?);
                continue;
            }
            if let Some(value) = arg.strip_prefix("--skia=") {
                opts.gpui_renderer = GpuiRendererChoice::Skia(SkiaBackendChoice::parse(value)?);
                continue;
            }
            match arg.as_str() {
                "--framework" => {
                    let value = iter
                        .next()
                        .ok_or_else(|| "--framework needs `egui` or `gpui`".to_owned())?;
                    opts.framework = Some(Framework::parse(&value)?);
                }
                "--skia" => {
                    opts.gpui_renderer = GpuiRendererChoice::Skia(SkiaBackendChoice::Auto);
                }
                "--wgpu" => {
                    opts.gpui_renderer = GpuiRendererChoice::Wgpu;
                }
                "--finder" => {
                    let value = iter
                        .next()
                        .ok_or_else(|| "--finder needs a path or URI".to_owned())?;
                    opts.finder_location = Some(value);
                }
                "--settings" => {
                    opts.settings_page = Some(PageId::Appearance);
                }
                "--settings-page" => {
                    let value = iter.next();
                    let page = value.as_deref().and_then(PageId::from_id);
                    if page.is_none() {
                        return Err(
                            "--settings-page needs aparencia, dock, personalizar_dock, central or transparencia"
                                .into(),
                        );
                    }
                    opts.settings_page = page;
                }
                "--scene" => {
                    opts.panel = match iter.next().as_deref() {
                        Some("controls") => Panel::Controls,
                        Some("apps") => Panel::Apps,
                        Some("spotlight") => Panel::Spotlight,
                        _ => Panel::None,
                    };
                }
                "--screenshot" => {
                    opts.screenshot = iter.next().map(PathBuf::from);
                }
                "--capture-dir" => {
                    opts.capture_dir = iter.next().map(PathBuf::from);
                }
                "--quit-after-ms" => {
                    opts.quit_after = iter
                        .next()
                        .and_then(|s| s.parse().ok())
                        .map(Duration::from_millis);
                }
                "--fullscreen" => opts.fullscreen = true,
                "--animate-background" => opts.animate_background = true,
                "--live-backdrop" => opts.live_backdrop = true,
                "--appearance" => {
                    opts.appearance = match iter.next().as_deref() {
                        Some("dark") => Some(true),
                        Some("light") => Some(false),
                        _ => return Err("--appearance needs dark or light".into()),
                    };
                }
                "--list-apps" => opts.list_apps = true,
                "--help" | "-h" => opts.help = true,
                other => return Err(format!("Unknown argument {other}")),
            }
        }
        if opts.live_backdrop && opts.animate_background {
            return Err("--live-backdrop and --animate-background cannot be combined".into());
        }
        Ok(opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_framework_and_skia_backend_flags() {
        let opts = LaunchOptions::parse([
            "--framework",
            "gpui",
            "--skia=vulkan",
            "--scene",
            "controls",
            "--appearance",
            "dark",
        ])
        .unwrap();
        assert_eq!(opts.framework, Some(Framework::Gpui));
        assert_eq!(
            opts.gpui_renderer,
            GpuiRendererChoice::Skia(SkiaBackendChoice::Vulkan)
        );
        assert_eq!(opts.panel, Panel::Controls);
        assert_eq!(opts.appearance, Some(true));
    }

    #[test]
    fn rejects_invalid_framework_or_backend() {
        assert!(LaunchOptions::parse(["--framework=unknown"]).is_err());
        assert!(LaunchOptions::parse(["--skia=metal"]).is_err());
    }
}
