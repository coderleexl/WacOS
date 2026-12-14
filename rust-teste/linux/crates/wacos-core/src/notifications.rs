//! Desktop notification observer for macOS-style Dock attention bounces and badges.
//!
//! Observes `org.freedesktop.Notifications.Notify` calls on the user's session D-Bus
//! using `dbus-monitor` (non-blocking background thread) so incoming notifications can
//! bounce the matching Dock icon without replacing the host notification daemon.

use crate::catalog::Application;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver},
    },
    thread,
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NotificationEvent {
    pub app_name: String,
    pub desktop_entry: Option<String>,
    pub summary: String,
}

pub struct NotificationMonitor {
    rx: Receiver<NotificationEvent>,
    child: Arc<Mutex<Option<Child>>>,
}

impl NotificationMonitor {
    /// Start observing session bus `org.freedesktop.Notifications.Notify` calls.
    /// Returns `None` cleanly if `dbus-monitor` is unavailable or fails to spawn.
    pub fn spawn() -> Option<Self> {
        let mut child = Command::new("dbus-monitor")
            .args([
                "--session",
                "type='method_call',interface='org.freedesktop.Notifications',member='Notify'",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let child_handle = Arc::new(Mutex::new(Some(child)));
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut parser = DbusNotifyParser::default();
            for line in reader.lines().map_while(Result::ok) {
                if let Some(event) = parser.feed_line(&line) {
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            }
            if let Some(event) = parser.flush() {
                let _ = tx.send(event);
            }
        });
        Some(Self {
            rx,
            child: child_handle,
        })
    }

    pub fn drain(&self) -> Vec<NotificationEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

impl Drop for NotificationMonitor {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[derive(Default)]
struct DbusNotifyParser {
    in_notify: bool,
    string_index: usize,
    expect_desktop_entry: bool,
    current: NotificationEvent,
}

impl DbusNotifyParser {
    fn feed_line(&mut self, line: &str) -> Option<NotificationEvent> {
        let trimmed = line.trim();
        if trimmed.starts_with("method call ") && trimmed.contains("member=Notify") {
            let finished = self.flush();
            self.in_notify = true;
            self.string_index = 0;
            self.expect_desktop_entry = false;
            self.current = NotificationEvent::default();
            return finished;
        }
        if !self.in_notify {
            return None;
        }
        // A new message header ends the current Notify payload.
        if trimmed.starts_with("method return ")
            || trimmed.starts_with("signal ")
            || trimmed.starts_with("error ")
            || trimmed.starts_with("method call ")
        {
            return self.flush();
        }
        // The final parameter of org.freedesktop.Notifications.Notify is `int32 <expire_timeout>`.
        if self.string_index >= 3 && trimmed.starts_with("int32 ") {
            return self.flush();
        }
        if let Some(value) = extract_dbus_string(trimmed) {
            if self.expect_desktop_entry {
                if !value.is_empty() {
                    self.current.desktop_entry = Some(value);
                }
                self.expect_desktop_entry = false;
                return None;
            }
            if value == "desktop-entry" {
                self.expect_desktop_entry = true;
                return None;
            }
            // Standard org.freedesktop.Notifications.Notify string positions:
            // 0: app_name, 1: app_icon, 2: summary, 3: body
            match self.string_index {
                0 => self.current.app_name = value,
                2 => self.current.summary = value,
                _ => {}
            }
            self.string_index += 1;
        }
        None
    }

    fn flush(&mut self) -> Option<NotificationEvent> {
        if !self.in_notify {
            return None;
        }
        self.in_notify = false;
        let ev = std::mem::take(&mut self.current);
        if ev.app_name.is_empty() && ev.desktop_entry.is_none() && ev.summary.is_empty() {
            None
        } else {
            Some(ev)
        }
    }
}

fn extract_dbus_string(trimmed: &str) -> Option<String> {
    let rest = if let Some(s) = trimmed.strip_prefix("string \"") {
        s
    } else if let Some(idx) = trimmed.find("variant       string \"") {
        &trimmed[idx + "variant       string \"".len()..]
    } else if let Some(idx) = trimmed.find("string \"") {
        &trimmed[idx + "string \"".len()..]
    } else {
        return None;
    };
    let end = rest.rfind('"')?;
    Some(rest[..end].to_owned())
}

/// Match an incoming notification to a discovered desktop application ID.
pub fn match_notification_to_app(
    event: &NotificationEvent,
    apps: &[Application],
) -> Option<String> {
    if let Some(entry) = &event.desktop_entry {
        let low = entry.to_ascii_lowercase();
        let with_ext = if low.ends_with(".desktop") {
            low.clone()
        } else {
            format!("{low}.desktop")
        };
        if let Some(app) = apps.iter().find(|a| {
            let id = a.id.to_ascii_lowercase();
            id == low || id == with_ext || id.trim_end_matches(".desktop") == low
        }) {
            return Some(app.id.clone());
        }
    }

    let hint = event.app_name.trim().to_ascii_lowercase();
    if hint.is_empty() {
        return None;
    }
    // 1. Exact ID / name / executable basename match
    if let Some(app) = apps.iter().find(|a| {
        a.name.to_ascii_lowercase() == hint
            || a.id.trim_end_matches(".desktop").to_ascii_lowercase() == hint
            || a.executable
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase() == hint)
    }) {
        return Some(app.id.clone());
    }
    // 2. Substring match on ID or name
    apps.iter()
        .find(|a| {
            a.name.to_ascii_lowercase().contains(&hint)
                || a.id.to_ascii_lowercase().contains(&hint)
        })
        .map(|a| a.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dbus_monitor_notify_payload_with_desktop_entry() {
        let sample = "\
method call time=1734144000.123 sender=:1.42 -> destination=org.freedesktop.Notifications serial=10 path=/org/freedesktop/Notifications; interface=org.freedesktop.Notifications; member=Notify
   string \"Google Chrome\"
   uint32 0
   string \"google-chrome\"
   string \"New Message\"
   string \"Hello from WacOS\"
   array [
   ]
   array [
      dict entry(
         string \"desktop-entry\"
         variant             string \"google-chrome\"
      )
   ]
   int32 -1
";
        let mut parser = DbusNotifyParser::default();
        let mut events = Vec::new();
        for line in sample.lines() {
            if let Some(ev) = parser.feed_line(line) {
                events.push(ev);
            }
        }
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].app_name, "Google Chrome");
        assert_eq!(events[0].desktop_entry.as_deref(), Some("google-chrome"));
        assert_eq!(events[0].summary, "New Message");
    }

    #[test]
    fn matches_notification_by_desktop_entry_or_name() {
        let mut chrome = Application::settings();
        chrome.id = "google-chrome.desktop".into();
        chrome.name = "Google Chrome".into();
        let apps = vec![chrome, Application::finder()];
        let ev = NotificationEvent {
            app_name: "Chrome".into(),
            desktop_entry: Some("google-chrome".into()),
            summary: "Hi".into(),
        };
        assert_eq!(
            match_notification_to_app(&ev, &apps).as_deref(),
            Some("google-chrome.desktop")
        );
    }
}
