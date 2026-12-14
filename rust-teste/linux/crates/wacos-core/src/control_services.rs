//! GUI-side media/backlight requests and drafts. Writes are submitted by Shell
//! through its existing system_action worker, then observed by fresh reads.

use crate::{
    brightness::{self, BrightnessStatus},
    media::{self, MediaStatus},
};
use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ControlOperation {
    Media,
    Brightness,
    Bluetooth,
}

pub struct ControlServices {
    pub media: MediaStatus,
    pub brightness: BrightnessStatus,
    pub brightness_draft: Option<f32>,
    media_request: Option<Receiver<MediaStatus>>,
    brightness_request: Option<Receiver<BrightnessStatus>>,
    action: Option<ControlOperation>,
    last_media: Instant,
    last_brightness: Instant,
    was_visible: bool,
}

impl Default for ControlServices {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlServices {
    pub fn new() -> Self {
        Self {
            media: MediaStatus::default(),
            brightness: BrightnessStatus::default(),
            brightness_draft: None,
            media_request: None,
            brightness_request: None,
            action: None,
            last_media: Instant::now(),
            last_brightness: Instant::now(),
            was_visible: false,
        }
    }

    /// Call after Shell::poll_system so action completion has already been
    /// consumed. Keep polling while hidden to finish requests without stale state.
    /// Returns the recommended repaint delay for the UI framework, if any.
    pub fn poll(&mut self, visible: bool, system_busy: bool) -> Option<Duration> {
        if let Some(receiver) = &self.media_request {
            match receiver.try_recv() {
                Ok(status) => {
                    self.media = status;
                    self.media_request = None;
                    self.last_media = Instant::now();
                }
                Err(TryRecvError::Disconnected) => {
                    self.media = MediaStatus {
                        unavailable: vec!["Media request did not return a result".into()],
                        ..Default::default()
                    };
                    self.media_request = None;
                    self.last_media = Instant::now();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(receiver) = &self.brightness_request {
            match receiver.try_recv() {
                Ok(status) => {
                    self.brightness = status;
                    self.brightness_request = None;
                    self.last_brightness = Instant::now();
                }
                Err(TryRecvError::Disconnected) => {
                    self.brightness = BrightnessStatus {
                        unavailable: vec!["Brightness request did not return a result".into()],
                        ..Default::default()
                    };
                    self.brightness_request = None;
                    self.last_brightness = Instant::now();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.action.is_some() && !system_busy {
            match self.action.take() {
                Some(ControlOperation::Media) => self.refresh_media(),
                Some(ControlOperation::Brightness) => {
                    self.brightness_draft = None;
                    self.refresh_brightness();
                }
                _ => {}
            }
        }
        if visible && !system_busy {
            let opened = !self.was_visible;
            if self.media_request.is_none()
                && (opened || self.last_media.elapsed() >= Duration::from_secs(2))
            {
                self.refresh_media();
            }
            if self.brightness_request.is_none()
                && self.brightness_draft.is_none()
                && (opened || self.last_brightness.elapsed() >= Duration::from_secs(5))
            {
                self.refresh_brightness();
            }
        }
        if !visible {
            self.brightness_draft = None;
        }
        self.was_visible = visible;
        if self.media_request.is_some()
            || self.brightness_request.is_some()
            || self.action.is_some()
        {
            Some(Duration::from_millis(50))
        } else if visible {
            Some(Duration::from_secs(1))
        } else {
            None
        }
    }

    pub fn begin_action(&mut self, operation: ControlOperation) {
        self.action = Some(operation);
        // A read started before the click must not overwrite the post-action state.
        match operation {
            ControlOperation::Media => self.media_request = None,
            ControlOperation::Brightness => self.brightness_request = None,
            ControlOperation::Bluetooth => {}
        }
    }

    fn refresh_media(&mut self) {
        self.media_request = Some(media::MediaStatus::request());
    }

    fn refresh_brightness(&mut self) {
        self.brightness_request = Some(brightness::BrightnessStatus::request_device(
            self.brightness.device.clone(),
        ));
    }

    pub fn media_loading(&self) -> bool {
        self.media_request.is_some() && !self.media.available
    }
    pub fn brightness_loading(&self) -> bool {
        self.brightness_request.is_some() && self.brightness.value.is_none()
    }

    pub fn media_empty_label(&self) -> &'static str {
        if self.media_loading() {
            "正在读取…"
        } else if self.media.available && !self.media.partial {
            "未在播放"
        } else {
            "媒体不可用"
        }
    }

    pub fn media_problem(&self) -> String {
        read_problem(ControlOperation::Media, &self.media.unavailable)
    }
    pub fn brightness_problem(&self) -> String {
        read_problem(ControlOperation::Brightness, &self.brightness.unavailable)
    }
}

/// Display actionable outcomes without leaking command lines, service names,
/// filesystem paths or treating an error as an enabled/disabled system state.
pub fn action_error(operation: ControlOperation, detail: &str) -> String {
    let component = match operation {
        ControlOperation::Media => "播放控制",
        ControlOperation::Brightness => "亮度调整",
        ControlOperation::Bluetooth => "蓝牙切换",
    };
    let lower = detail.to_lowercase();
    let reason = if [
        "permission",
        "not permitted",
        "accessdenied",
        "not authorized",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        "访问被拒绝，请检查当前会话的权限"
    } else if lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("cancelled")
    {
        "等待响应超时，请重试"
    } else if lower.contains("support") {
        "当前设备不支持此操作"
    } else if lower.contains("unavailable")
        || lower.contains("no such")
        || lower.contains("not provided")
        || lower.contains("no session")
        || lower.contains("serviceunknown")
    {
        "设备或应用当前不可用"
    } else {
        "操作未完成，请重试"
    };
    format!("{component}失败：{reason}")
}

fn read_problem(operation: ControlOperation, errors: &[String]) -> String {
    let component = if operation == ControlOperation::Media {
        "媒体"
    } else {
        "显示器亮度"
    };
    let detail = errors.join(" ").to_lowercase();
    if detail.contains("multiple backlight") {
        return "检测到多个背光设备，暂未选择要控制的显示器".into();
    }
    if detail.contains("read-only") {
        return "可以读取亮度，当前无法调整".into();
    }
    if detail.contains("no readable backlight") || detail.contains("backlight devices unavailable")
    {
        return "未检测到可读取的背光设备".into();
    }
    if detail.contains("permission")
        || detail.contains("not permitted")
        || detail.contains("accessdenied")
    {
        return format!("无法读取{component}，当前会话没有访问权限");
    }
    if detail.contains("no session") || detail.contains("could not connect") {
        return format!("无法连接当前会话的{component}服务");
    }
    if detail.contains("timeout") || detail.contains("timed out") || detail.contains("cancelled") {
        return format!("读取{component}超时，请稍后重试");
    }
    format!("{component}当前不可用")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn failed_player_queries_do_not_claim_nothing_is_playing() {
        let mut services = ControlServices::new();
        assert_eq!(services.media_empty_label(), "媒体不可用");
        services.media.available = true;
        assert_eq!(services.media_empty_label(), "未在播放");
        services.media.partial = true;
        assert_eq!(services.media_empty_label(), "媒体不可用");
    }

    #[test]
    fn stale_pre_action_snapshot_is_discarded() {
        let mut services = ControlServices::new();
        let (sender, receiver) = mpsc::channel();
        services.media_request = Some(receiver);
        sender
            .send(MediaStatus {
                available: true,
                ..Default::default()
            })
            .unwrap();
        services.begin_action(ControlOperation::Media);
        let _ = services.poll(false, true);
        assert!(!services.media.available);
        assert!(services.media_request.is_none());
    }

    #[test]
    fn user_errors_keep_the_reason_and_omit_backend_details() {
        let message = action_error(
            ControlOperation::Brightness,
            "brightnessctl: /sys/class/backlight/x: Permission denied",
        );
        assert!(message.contains("权限"));
        assert!(!message.contains("brightnessctl") && !message.contains("/sys"));
        assert!(read_problem(
            ControlOperation::Media,
            &["Session D-Bus: Operation not permitted".into()]
        )
        .contains("权限"));
    }
}
