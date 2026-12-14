//! Linux control-center state, read from the current user session.
//!
//! `read` and setters are blocking: use `request` (or another worker) from a GUI.
//! Missing tools, missing services and failed commands remain unavailable; no
//! enabled/connected/volume values are synthesized for presentation.

use std::{
    fmt,
    io::{self, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

const STATUS_TIMEOUT: Duration = Duration::from_millis(1200);
const MAX_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Combined stdout/stderr ceiling; overflowing commands fail instead of truncating state.
pub const MAX_COMMAND_OUTPUT: usize = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub struct SystemStatus {
    /// NetworkManager Wi-Fi radio state, not internet connectivity.
    pub wifi: Option<bool>,
    /// Connected SSID. Empty means no connected SSID was observed.
    pub wifi_name: String,
    /// BlueZ default controller's Powered property.
    pub bluetooth: Option<bool>,
    /// Mean sink-channel volume, normalized to 1.0 = 100%; may exceed 1.0.
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    /// Reasons for unavailable values, suitable for a details/error UI.
    pub unavailable: Vec<String>,
}

impl SystemStatus {
    /// Read actual session state. Call on a worker, never during GUI drawing.
    pub fn read() -> Self {
        let (
            (wifi, wifi_name, wifi_errors),
            (bluetooth, bluetooth_error),
            (volume, muted, audio_errors),
        ) = thread::scope(|scope| {
            let wifi = scope.spawn(read_wifi);
            let bluetooth = scope.spawn(read_bluetooth);
            let audio = scope.spawn(read_audio);
            (
                wifi.join()
                    .unwrap_or_else(|_| (None, String::new(), vec!["Wi-Fi worker failed".into()])),
                bluetooth
                    .join()
                    .unwrap_or_else(|_| (None, Some("Bluetooth worker failed".into()))),
                audio
                    .join()
                    .unwrap_or_else(|_| (None, None, vec!["Audio worker failed".into()])),
            )
        });
        let mut unavailable = wifi_errors;
        unavailable.extend(bluetooth_error);
        unavailable.extend(audio_errors);
        Self {
            wifi,
            wifi_name,
            bluetooth,
            volume,
            muted,
            unavailable,
        }
    }

    /// Start one bounded snapshot request. Poll with `try_recv` on the UI thread.
    pub fn request() -> Receiver<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::read());
        });
        receiver
    }
}

#[derive(Debug)]
pub enum CommandError {
    Unavailable(String),
    Io(String),
    Timeout(String),
    OutputLimit(String),
    Failed {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    InvalidValue(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(p) => write!(f, "{p}: command unavailable"),
            Self::Io(message) | Self::InvalidValue(message) => f.write_str(message),
            Self::Timeout(p) => write!(f, "{p}: command timed out"),
            Self::OutputLimit(p) => write!(f, "{p}: command exceeded output limit"),
            Self::Failed {
                program,
                code,
                stderr,
            } => write!(f, "{program}: exit {code:?}: {}", stderr.trim()),
        }
    }
}

impl std::error::Error for CommandError {}

#[derive(Debug)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Execute directly (no shell), with a deadline and a bounded combined output.
///
/// Nonblocking local sockets avoid pipe-reader threads that can remain stuck
/// when an inherited descriptor stays open. Locale is fixed for tool parsers.
/// The timeout is capped at five seconds. Failed commands never return data as
/// a successful snapshot. This function itself is blocking; use a worker.
pub fn command_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<CommandOutput, CommandError> {
    let io_error = |e: io::Error| CommandError::Io(format!("{program}: {e}"));
    let (mut stdout_reader, stdout_writer) = UnixStream::pair().map_err(io_error)?;
    let (mut stderr_reader, stderr_writer) = UnixStream::pair().map_err(io_error)?;
    stdout_reader.set_nonblocking(true).map_err(io_error)?;
    stderr_reader.set_nonblocking(true).map_err(io_error)?;
    let started = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        // Preserve UTF-8 SSIDs and device names while keeping the status
        // vocabulary used by nmcli, pactl and bluetoothctl in English.
        .env("LC_ALL", "C.UTF-8")
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(stdout_writer)))
        .stderr(Stdio::from(OwnedFd::from(stderr_writer)))
        .spawn()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                CommandError::Unavailable(program.into())
            } else {
                io_error(e)
            }
        })?;
    let deadline = timeout.min(MAX_COMMAND_TIMEOUT);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let outcome = loop {
        let drained = drain(&mut stdout_reader, &mut stdout, stderr.len(), program)
            .and_then(|_| drain(&mut stderr_reader, &mut stderr, stdout.len(), program));
        if let Err(error) = drained {
            break Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // An exit may race the first read: drain once more after reaping.
                let drained = drain(&mut stdout_reader, &mut stdout, stderr.len(), program)
                    .and_then(|_| drain(&mut stderr_reader, &mut stderr, stdout.len(), program));
                if let Err(error) = drained {
                    break Err(error);
                }
                let stdout = String::from_utf8_lossy(&stdout).into_owned();
                let stderr = String::from_utf8_lossy(&stderr).into_owned();
                break if status.success() {
                    Ok(CommandOutput { stdout, stderr })
                } else {
                    Err(CommandError::Failed {
                        program: program.into(),
                        code: status.code(),
                        stderr,
                    })
                };
            }
            Ok(None) => {}
            Err(error) => break Err(io_error(error)),
        }
        if started.elapsed() >= deadline {
            break Err(CommandError::Timeout(program.into()));
        }
        thread::sleep(Duration::from_millis(8).min(deadline.saturating_sub(started.elapsed())));
    };
    if outcome.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    outcome
}

fn drain(
    reader: &mut UnixStream,
    output: &mut Vec<u8>,
    other_len: usize,
    program: &str,
) -> Result<(), CommandError> {
    let mut chunk = [0u8; 2048];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                if output.len() + other_len + n > MAX_COMMAND_OUTPUT {
                    return Err(CommandError::OutputLimit(program.into()));
                }
                output.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(CommandError::Io(format!("{program}: {error}"))),
        }
    }
}

fn read_wifi() -> (Option<bool>, String, Vec<String>) {
    let mut errors = Vec::new();
    let enabled = match command_with_timeout("nmcli", &["radio", "wifi"], STATUS_TIMEOUT) {
        Ok(output) => match output.stdout.trim() {
            "enabled" => Some(true),
            "disabled" => Some(false),
            _ => {
                errors.push("Wi-Fi: unrecognized radio state".into());
                None
            }
        },
        Err(error) => {
            errors.push(format!("Wi-Fi: {error}"));
            None
        }
    };
    let mut name = String::new();
    if enabled == Some(true) {
        match command_with_timeout(
            "nmcli",
            &[
                "-t",
                "--escape",
                "yes",
                "-f",
                "ACTIVE,SSID",
                "device",
                "wifi",
                "list",
                "--rescan",
                "no",
            ],
            STATUS_TIMEOUT,
        ) {
            Ok(output) => name = active_ssid(&output.stdout).unwrap_or_default(),
            Err(error) => errors.push(format!("Wi-Fi connection: {error}")),
        }
    }
    (enabled, name, errors)
}

fn active_ssid(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (active, ssid) = line.split_once(':')?;
        if active != "yes" {
            return None;
        }
        let mut name = String::new();
        let mut escaped = false;
        for ch in ssid.chars() {
            if ch == '\\' && !escaped {
                escaped = true;
            } else {
                name.push(ch);
                escaped = false;
            }
        }
        if escaped {
            name.push('\\');
        }
        Some(name)
    })
}

fn read_bluetooth() -> (Option<bool>, Option<String>) {
    match command_with_timeout("bluetoothctl", &["--timeout", "1", "show"], STATUS_TIMEOUT) {
        Ok(output) => match bool_property(&output.stdout, "Powered") {
            Some(powered) => (Some(powered), None),
            None => (
                None,
                Some("Bluetooth: no controller power state available".into()),
            ),
        },
        Err(error) => (None, Some(format!("Bluetooth: {error}"))),
    }
}

fn bool_property(text: &str, key: &str) -> Option<bool> {
    text.lines().find_map(|line| {
        let (name, value) = line.trim().split_once(':')?;
        if name != key {
            return None;
        }
        match value.trim() {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        }
    })
}

fn read_audio() -> (Option<f32>, Option<bool>, Vec<String>) {
    let mut errors = Vec::new();
    let volume = match command_with_timeout(
        "pactl",
        &["get-sink-volume", "@DEFAULT_SINK@"],
        STATUS_TIMEOUT,
    ) {
        Ok(output) => {
            let value = parse_volume(&output.stdout);
            if value.is_none() {
                errors.push("Volume: no sink channel values available".into());
            }
            value
        }
        Err(error) => {
            errors.push(format!("Volume: {error}"));
            None
        }
    };
    let muted = match command_with_timeout(
        "pactl",
        &["get-sink-mute", "@DEFAULT_SINK@"],
        STATUS_TIMEOUT,
    ) {
        Ok(output) => {
            let value = bool_property(&output.stdout, "Mute");
            if value.is_none() {
                errors.push("Mute: no sink mute state available".into());
            }
            value
        }
        Err(error) => {
            errors.push(format!("Mute: {error}"));
            None
        }
    };
    (volume, muted, errors)
}

fn parse_volume(text: &str) -> Option<f32> {
    let values: Vec<f32> = text
        .split_whitespace()
        .filter_map(|token| token.strip_suffix('%')?.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect();
    if values.is_empty() {
        None
    } else {
        Some(values.iter().sum::<f32>() / values.len() as f32 / 100.0)
    }
}

/// Perform only in response to an explicit user action, on a worker thread.
/// After success, request a fresh snapshot; do not optimistically invent state.
pub fn set_wifi(enabled: bool) -> Result<(), CommandError> {
    command_with_timeout(
        "nmcli",
        &["radio", "wifi", if enabled { "on" } else { "off" }],
        STATUS_TIMEOUT,
    )
    .map(|_| ())
}

/// Explicit Bluetooth power-button action, on a worker thread. Re-read the
/// controller because some bluetoothctl versions print failure with exit zero.
pub fn set_bluetooth_power(enabled: bool) -> Result<(), CommandError> {
    command_with_timeout(
        "bluetoothctl",
        &[
            "--timeout",
            "1",
            "power",
            if enabled { "on" } else { "off" },
        ],
        STATUS_TIMEOUT,
    )?;
    match read_bluetooth() {
        (Some(powered), _) if powered == enabled => Ok(()),
        (_, error) => Err(CommandError::Io(error.unwrap_or_else(|| {
            "Bluetooth power request was not reflected in the controller state".into()
        }))),
    }
}

/// Set volume to 0–100%. Existing amplified volumes can still be read above 1.0.
/// Call on a worker and only after an explicit user interaction.
pub fn set_volume(volume: f32) -> Result<(), CommandError> {
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        return Err(CommandError::InvalidValue(
            "Volume must be finite and between 0 and 1".into(),
        ));
    }
    let percent = format!("{}%", (volume * 100.0).round() as u32);
    command_with_timeout(
        "pactl",
        &["set-sink-volume", "@DEFAULT_SINK@", &percent],
        STATUS_TIMEOUT,
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_tool_states_without_guessing_unknowns() {
        assert_eq!(
            active_ssid("no:guest\nyes:Office\\:Lab\\\\AP\n"),
            Some("Office:Lab\\AP".into())
        );
        assert_eq!(active_ssid("no:guest\n"), None);
        assert_eq!(
            bool_property("Controller xx\n\tPowered: yes\n", "Powered"),
            Some(true)
        );
        assert_eq!(
            bool_property("No default controller available", "Powered"),
            None
        );
        assert_eq!(bool_property("Mute: no\n", "Mute"), Some(false));
        assert_eq!(parse_volume("Volume: front-left: 32768 / 50% / -18 dB, front-right: 65536 / 100% / 0 dB\nbalance 0.00"), Some(0.75));
        assert_eq!(
            parse_volume("Volume: mono: 81920 / 125% / +5.81 dB"),
            Some(1.25)
        );
        assert_eq!(parse_volume("Failure: No such entity"), None);
    }

    #[test]
    fn command_captures_output_and_nonzero_exit() {
        let result = command_with_timeout(
            "/bin/sh",
            &["-c", "printf ok; printf diagnostic >&2"],
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(result.stdout, "ok");
        assert_eq!(result.stderr, "diagnostic");
        assert!(matches!(
            command_with_timeout(
                "/bin/sh",
                &["-c", "printf denied >&2; exit 7"],
                Duration::from_secs(1)
            ),
            Err(CommandError::Failed { code: Some(7), .. })
        ));
    }

    #[test]
    fn command_timeout_kills_and_reaps_child() {
        let start = Instant::now();
        assert!(matches!(
            command_with_timeout("/bin/sleep", &["2"], Duration::from_millis(20)),
            Err(CommandError::Timeout(_))
        ));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn command_output_is_bounded() {
        assert!(matches!(command_with_timeout("/bin/sh", &["-c", "while :; do printf xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; done"], Duration::from_secs(1)), Err(CommandError::OutputLimit(_))));
    }

    #[test]
    fn unavailable_tool_and_invalid_volume_are_explicit() {
        assert!(matches!(
            command_with_timeout(
                "/nonexistent/wacos-status-command",
                &[],
                Duration::from_millis(20)
            ),
            Err(CommandError::Unavailable(_))
        ));
        for value in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(matches!(
                set_volume(value),
                Err(CommandError::InvalidValue(_))
            ));
        }
    }
}
