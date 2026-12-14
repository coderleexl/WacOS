//! Real Linux backlight state. Reads sysfs; writes only via an explicitly
//! requested brightnessctl action. No guessed desktop-monitor brightness.

use crate::system_status::command_with_timeout;
use std::{
    env, fs,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

const ROOT: &str = "/sys/class/backlight";
const MAX_DEVICES: usize = 32;

#[derive(Clone, Debug)]
pub struct BacklightDevice {
    pub id: String,
    pub kind: String,
    pub current: u64,
    pub maximum: u64,
    /// Actual normalized hardware brightness, or requested brightness when
    /// this kernel driver has no actual_brightness attribute.
    pub value: f32,
    pub actual: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BrightnessStatus {
    pub value: Option<f32>,
    pub device: Option<String>,
    pub devices: Vec<BacklightDevice>,
    /// Tool presence only. Permission and device support are checked on action.
    pub write_tool_available: bool,
    pub unavailable: Vec<String>,
}

impl BrightnessStatus {
    pub fn read() -> Self {
        Self::read_device(None)
    }

    /// Multiple backlights require an explicit selection; they are not silently
    /// mapped to the monitor containing the preview window.
    pub fn read_device(selected: Option<&str>) -> Self {
        let mut status = read_from(Path::new(ROOT), selected);
        status.write_tool_available = executable_available("brightnessctl");
        if !status.write_tool_available {
            status
                .unavailable
                .push("brightnessctl is unavailable; hardware brightness is read-only".into());
        }
        status
    }

    pub fn request() -> Receiver<Self> {
        Self::request_device(None)
    }

    pub fn request_device(selected: Option<String>) -> Receiver<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::read_device(selected.as_deref()));
        });
        receiver
    }
}

fn read_from(root: &Path, selected: Option<&str>) -> BrightnessStatus {
    let mut status = BrightnessStatus::default();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            status
                .unavailable
                .push(format!("Backlight devices unavailable: {error}"));
            return status;
        }
    };
    let mut names = Vec::new();
    for entry in entries.take(MAX_DEVICES + 1) {
        match entry {
            Ok(entry) => match entry.file_name().into_string() {
                Ok(id) if valid_device(&id) => names.push(id),
                _ => status
                    .unavailable
                    .push("Backlight has an unsupported device name".into()),
            },
            Err(error) => status
                .unavailable
                .push(format!("Backlight directory: {error}")),
        }
    }
    names.sort();
    if names.len() > MAX_DEVICES {
        names.truncate(MAX_DEVICES);
        status
            .unavailable
            .push("Backlight device limit reached".into());
    }
    for id in names {
        match read_one(root, &id) {
            Ok(device) => status.devices.push(device),
            Err(error) => status.unavailable.push(error),
        }
    }
    let chosen = match selected {
        Some(id) => status.devices.iter().find(|device| device.id == id),
        None if status.devices.len() == 1 => status.devices.first(),
        None => None,
    };
    if let Some(device) = chosen {
        status.value = Some(device.value);
        status.device = Some(device.id.clone());
    } else if let Some(id) = selected {
        status
            .unavailable
            .push(format!("Selected backlight {id} is unavailable"));
    } else if status.devices.len() > 1 {
        status
            .unavailable
            .push("Multiple backlight devices are present; select the intended device".into());
    } else if status.devices.is_empty() {
        status
            .unavailable
            .push("No readable backlight hardware is available".into());
    }
    status
}

fn read_one(root: &Path, id: &str) -> Result<BacklightDevice, String> {
    if !valid_device(id) {
        return Err("Invalid backlight device name".into());
    }
    let directory = root.join(id);
    let maximum = number(&directory.join("max_brightness"))?;
    if maximum == 0 {
        return Err(format!("Backlight {id} reports a zero maximum"));
    }
    let actual_path = directory.join("actual_brightness");
    // Permission/read failures must not silently masquerade as hardware state.
    let (current, actual) = match fs::metadata(&actual_path) {
        Ok(_) => (number(&actual_path)?, true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (number(&directory.join("brightness"))?, false)
        }
        Err(error) => return Err(format!("Backlight {id}: {error}")),
    };
    if current > maximum {
        return Err(format!("Backlight {id} current value exceeds its maximum"));
    }
    let kind = text(&directory.join("type")).unwrap_or_default();
    Ok(BacklightDevice {
        id: id.into(),
        kind,
        current,
        maximum,
        value: current as f32 / maximum as f32,
        actual,
    })
}

fn text(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(129)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() > 128 {
        return Err(format!("{}: unexpected attribute size", path.display()));
    }
    String::from_utf8(bytes)
        .map(|value| value.trim().into())
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn number(path: &Path) -> Result<u64, String> {
    text(path)?
        .parse()
        .map_err(|_| format!("{}: invalid numeric brightness", path.display()))
}

fn valid_device(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with(['.', '-'])
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte))
}

fn executable_available(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|directory| {
            fs::metadata(directory.join(program)).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
    })
}

fn target_value(value: f32, maximum: u64) -> Result<u64, String> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) || maximum == 0 {
        return Err(
            "Brightness must be finite and between 0 and 1, with a positive hardware maximum"
                .into(),
        );
    }
    Ok((f64::from(value) * maximum as f64)
        .round()
        .min(maximum as f64) as u64)
}

/// Explicit user action only. Never writes sysfs directly or invokes sudo.
/// Re-read afterward; successful command submission is not fabricated state.
pub fn set_brightness(device: &str, value: f32) -> Result<(), String> {
    if !valid_device(device) {
        return Err("Invalid backlight device name".into());
    }
    let actual_device = read_one(Path::new(ROOT), device)?;
    let raw = target_value(value, actual_device.maximum)?.to_string();
    command_with_timeout(
        "brightnessctl",
        &["--class", "backlight", "--device", device, "set", &raw],
        Duration::from_millis(1200),
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

pub fn request_action(device: String, value: f32) -> Receiver<Result<(), String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(set_brightness(&device, value));
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path, id: &str, actual: Option<&str>, requested: &str, maximum: &str) {
        let device = root.join(id);
        fs::create_dir(&device).unwrap();
        fs::write(device.join("brightness"), requested).unwrap();
        fs::write(device.join("max_brightness"), maximum).unwrap();
        fs::write(device.join("type"), "raw\n").unwrap();
        if let Some(actual) = actual {
            fs::write(device.join("actual_brightness"), actual).unwrap();
        }
    }

    #[test]
    fn reads_actual_hardware_value_instead_of_requested_value() {
        let directory = tempfile::tempdir().unwrap();
        fixture(
            directory.path(),
            "intel_backlight",
            Some("300\n"),
            "500",
            "1000\n",
        );
        let status = read_from(directory.path(), None);
        assert_eq!(status.value, Some(0.3));
        assert_eq!(status.device.as_deref(), Some("intel_backlight"));
        assert!(status.devices[0].actual);
        assert_eq!(status.devices[0].kind, "raw");
    }

    #[test]
    fn missing_hardware_and_invalid_values_stay_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(read_from(directory.path(), None).value, None);
        fixture(
            directory.path(),
            "broken",
            Some("not a number"),
            "100",
            "1000",
        );
        assert_eq!(read_from(directory.path(), None).value, None);
        fs::write(directory.path().join("broken/actual_brightness"), "1200").unwrap();
        assert_eq!(read_from(directory.path(), None).value, None);
        fs::write(directory.path().join("broken/max_brightness"), "0").unwrap();
        assert_eq!(read_from(directory.path(), None).value, None);
    }

    #[test]
    fn fallback_is_explicit_and_multiple_devices_need_selection() {
        let directory = tempfile::tempdir().unwrap();
        fixture(directory.path(), "device_a", None, "5", "10");
        let status = read_from(directory.path(), None);
        assert_eq!(status.value, Some(0.5));
        assert!(!status.devices[0].actual);
        fixture(directory.path(), "device_b", Some("2"), "2", "10");
        assert_eq!(read_from(directory.path(), None).value, None);
        assert_eq!(
            read_from(directory.path(), Some("device_b")).value,
            Some(0.2)
        );
        assert_eq!(read_from(directory.path(), Some("missing")).value, None);
    }

    #[test]
    fn action_values_and_device_ids_are_validated_without_writing() {
        assert_eq!(target_value(0.25, 120000).unwrap(), 30000);
        assert_eq!(target_value(0.0, 1000).unwrap(), 0);
        assert_eq!(target_value(1.0, 1000).unwrap(), 1000);
        for value in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(target_value(value, 1000).is_err());
        }
        for id in ["../intel_backlight", "*", "--help", "", "a/b", "."] {
            assert!(!valid_device(id));
        }
    }
}
