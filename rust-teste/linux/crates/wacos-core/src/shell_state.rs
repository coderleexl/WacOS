//! Shared shell UI state machines, clock formatting, labels, and animation helpers.

use crate::{
    catalog::Application,
    cli::Panel,
    motion,
    settings::Settings,
    theme::Theme,
    window_manager::ApplicationIdentity,
};
use std::time::Instant;

pub struct Transition {
    pub panel: Panel,
    pub animation: motion::PanelTransition,
    pub epoch: Instant,
}

impl Transition {
    pub fn new(panel: Panel) -> Self {
        let kind = if panel == Panel::Controls {
            motion::PanelKind::ControlCenter
        } else {
            motion::PanelKind::Panel
        };
        Self {
            panel,
            animation: if panel == Panel::None {
                motion::PanelTransition::settled(kind, false)
            } else {
                motion::PanelTransition::new(kind, true, 0.0)
            },
            epoch: Instant::now(),
        }
    }

    pub fn options(reduced: bool) -> motion::MotionOptions {
        motion::MotionOptions {
            liquid: true,
            reduce_motion: reduced,
        }
    }

    pub fn sample(&self, reduced: bool) -> motion::Panel {
        self.animation.sample(
            self.epoch.elapsed().as_secs_f64() * 1000.0,
            Self::options(reduced),
        )
    }

    pub fn set_visible(&mut self, visible: bool, reduced: bool) {
        self.animation.set_visible(
            visible,
            self.epoch.elapsed().as_secs_f64() * 1000.0,
            Self::options(reduced),
        );
    }
}

pub struct Press {
    pub down: bool,
    pub from: f32,
    pub at: Instant,
}

impl Press {
    pub fn new() -> Self {
        Self {
            down: false,
            from: 0.0,
            at: Instant::now(),
        }
    }

    pub fn value(&self) -> f32 {
        let target = if self.down { 1.0 } else { 0.0 };
        let t = self.at.elapsed().as_secs_f32();
        if t >= 0.6 {
            target
        } else {
            self.from + (target - self.from) * motion::spring(t, 0.5, 0.85)
        }
    }

    pub fn update(&mut self, down: bool, reduced: bool) -> f32 {
        if self.down != down {
            self.from = self.value();
            self.at = Instant::now();
            self.down = down;
        }
        if reduced {
            0.0
        } else {
            self.value()
        }
    }
}

impl Default for Press {
    fn default() -> Self {
        Self::new()
    }
}

pub fn app_identity(app: &Application) -> ApplicationIdentity {
    ApplicationIdentity {
        desktop_id: app.id.clone(),
        startup_wm_class: app.startup_wm_class(),
        executable: app.executable.clone(),
    }
}

pub fn local_hour() -> u8 {
    gio::glib::DateTime::now_local()
        .map(|time| time.hour() as u8)
        .unwrap_or(12)
}

pub fn format_clock(settings: &Settings) -> (String, bool) {
    let seconds = settings.enabled("relogio_segundos", false);
    let clock = if settings.value("relogio_formato", "auto") == "12" {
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
    let format = if settings.enabled("relogio_curto", false) {
        clock.to_owned()
    } else {
        format!("%a %b %d  {clock}")
    };
    let text = gio::glib::DateTime::now_local()
        .ok()
        .and_then(|t| t.format(&format).ok())
        .map(|s| s.to_string())
        .unwrap_or_default();
    (text, seconds)
}

pub fn menubar_height(settings: &Settings) -> f32 {
    let base = match settings.theme() {
        Theme::Sequoia => 26.0,
        Theme::Leopard => 22.0,
        _ => 30.0,
    };
    base + match settings.value("barra_altura", "padrao") {
        "menor" => -3.0,
        "maior" => 6.0,
        _ => 0.0,
    }
}

pub fn short_name(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

pub fn control_title(id: &str) -> &'static str {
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
        "bateria" => "低电量模式",
        _ => "控制",
    }
}
