//! Read-only connectivity inventories and explicit, bounded device actions.
//!
//! Wi-Fi listing always uses --rescan no. Only an existing profile UUID can be
//! activated; no credentials are read or supplied, and no profile is created.
//! Bluetooth never scans, pairs or trusts devices. Audio switching changes the
//! default sink; it does not silently move existing streams. Actions must follow
//! a user click. `Requested` is not proof that the device reached the new state.

use crate::system_status::{command_with_timeout, CommandError};
use serde_json::Value;
use std::{
    collections::HashMap,
    fmt,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

const READ_BUDGET: Duration = Duration::from_secs(4);
const ACTION_BUDGET: Duration = Duration::from_secs(5);
const CALL_LIMIT: Duration = Duration::from_millis(1000);
const PARALLEL_READS: usize = 8;
const MAX_PROFILES: usize = 48;
const MAX_DEVICES: usize = 64;
const MAX_NETWORKS: usize = 256;
const WIFI_FIELDS: &str = "ACTIVE,SSID,BSSID,SIGNAL,SECURITY,DEVICE";
const PROFILE_FIELDS: &str = "802-11-wireless.ssid,802-11-wireless.bssid,802-11-wireless-security.key-mgmt,connection.interface-name";

#[derive(Clone, Debug, Default)]
pub struct WifiNetwork {
    pub ssid: String,
    pub bssid: String,
    pub signal: Option<u8>,
    pub security: String,
    pub device: String,
    pub active: bool,
    pub saved_profile_uuids: Vec<String>,
    /// False means unreadable profile metadata, not "no saved connection".
    pub profiles_known: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WifiProfile {
    pub uuid: String,
    pub name: String,
    pub ssid: String,
    pub bssid: Option<String>,
    pub key_mgmt: Option<String>,
    pub device: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WifiState {
    pub available: bool,
    pub networks: Vec<WifiNetwork>,
    pub profiles: Vec<WifiProfile>,
    pub profiles_available: bool,
    pub partial: bool,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct BluetoothDevice {
    pub name: String,
    pub address: String,
    pub paired: Option<bool>,
    pub connected: Option<bool>,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct BluetoothState {
    pub available: bool,
    pub powered: Option<bool>,
    pub devices: Vec<BluetoothDevice>,
    pub partial: bool,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioSink {
    pub name: String,
    pub description: String,
    pub state: Option<String>,
    pub muted: Option<bool>,
    pub volume: Option<f32>,
    /// None when the default sink could not be read.
    pub is_default: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioState {
    pub available: bool,
    pub sinks: Vec<AudioSink>,
    pub default_sink: Option<String>,
    pub partial: bool,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ConnectivityStatus {
    pub wifi: WifiState,
    pub bluetooth: BluetoothState,
    pub audio: AudioState,
}

impl ConnectivityStatus {
    /// Blocking read; all three inventories share a four-second total deadline.
    pub fn read() -> Self {
        read_with(&SystemRunner)
    }

    pub fn request() -> Receiver<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::read());
        });
        receiver
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Service {
    Wifi,
    Bluetooth,
    Audio,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConnectivityError {
    Unavailable(String),
    Timeout(String),
    InvalidInput(String),
    Failed(String),
    /// The UI may offer system settings; this backend never asks for secrets,
    /// creates a profile, automatically pairs, or claims a successful connection.
    NeedsConfiguration {
        service: Service,
        message: String,
    },
}

impl fmt::Display for ConnectivityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(message)
            | Self::Timeout(message)
            | Self::InvalidInput(message)
            | Self::Failed(message)
            | Self::NeedsConfiguration { message, .. } => f.write_str(message),
        }
    }
}
impl std::error::Error for ConnectivityError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionOutcome {
    /// The requested state was observed in a fresh read.
    Confirmed,
    /// The command accepted the request, but fresh state did not confirm it.
    Requested,
}

#[derive(Clone, Debug)]
pub enum ConnectivityAction {
    ConnectWifi {
        network: WifiNetwork,
        profile_uuid: Option<String>,
    },
    ConnectBluetooth {
        address: String,
    },
    DisconnectBluetooth {
        address: String,
    },
    SetDefaultSink {
        name: String,
    },
}

/// Explicit click only; blocking worker entry point. No action runs on discovery.
pub fn perform(action: ConnectivityAction) -> Result<ActionOutcome, ConnectivityError> {
    perform_with(&SystemRunner, action)
}

pub fn request_action(
    action: ConnectivityAction,
) -> Receiver<Result<ActionOutcome, ConnectivityError>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(perform(action));
    });
    receiver
}

trait Runner: Sync {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<String, ConnectivityError>;
}
struct SystemRunner;
impl Runner for SystemRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<String, ConnectivityError> {
        command_with_timeout(program, args, timeout)
            .map(|output| output.stdout)
            .map_err(|error| match error {
                CommandError::Unavailable(_) => ConnectivityError::Unavailable(error.to_string()),
                CommandError::Timeout(_) => ConnectivityError::Timeout(error.to_string()),
                _ => ConnectivityError::Failed(error.to_string()),
            })
    }
}

#[derive(Clone, Copy)]
struct Budget {
    started: Instant,
    duration: Duration,
}
impl Budget {
    fn new(duration: Duration) -> Self {
        Self {
            started: Instant::now(),
            duration,
        }
    }
    fn run(
        self,
        runner: &impl Runner,
        program: &str,
        args: &[&str],
        limit: Duration,
    ) -> Result<String, ConnectivityError> {
        let remaining = self.duration.saturating_sub(self.started.elapsed());
        if remaining.is_zero() {
            return Err(ConnectivityError::Timeout(
                "Connectivity request time budget reached".into(),
            ));
        }
        runner.run(program, args, remaining.min(limit))
    }
}

fn read_with(runner: &impl Runner) -> ConnectivityStatus {
    let budget = Budget::new(READ_BUDGET);
    thread::scope(|scope| {
        let wifi = scope.spawn(|| read_wifi(runner, budget));
        let bluetooth = scope.spawn(|| read_bluetooth(runner, budget));
        let audio = scope.spawn(|| read_audio(runner, budget));
        ConnectivityStatus {
            wifi: wifi.join().unwrap_or_else(|_| WifiState {
                unavailable: vec!["Wi-Fi worker failed".into()],
                ..Default::default()
            }),
            bluetooth: bluetooth.join().unwrap_or_else(|_| BluetoothState {
                unavailable: vec!["Bluetooth worker failed".into()],
                ..Default::default()
            }),
            audio: audio.join().unwrap_or_else(|_| AudioState {
                unavailable: vec!["Audio worker failed".into()],
                ..Default::default()
            }),
        }
    })
}

fn wifi_list(runner: &impl Runner, budget: Budget) -> Result<String, ConnectivityError> {
    budget.run(
        runner,
        "nmcli",
        &[
            "-t",
            "--escape",
            "yes",
            "-f",
            WIFI_FIELDS,
            "device",
            "wifi",
            "list",
            "--rescan",
            "no",
        ],
        CALL_LIMIT,
    )
}

fn read_wifi(runner: &impl Runner, budget: Budget) -> WifiState {
    let mut state = WifiState::default();
    match wifi_list(runner, budget) {
        Ok(output) => {
            let (networks, errors) = parse_wifi(&output);
            state.available = errors.is_empty() || !networks.is_empty();
            state.networks = networks;
            state.unavailable.extend(errors);
        }
        Err(error) => state.unavailable.push(error.to_string()),
    }
    let profile_list = budget.run(
        runner,
        "nmcli",
        &[
            "-t",
            "--escape",
            "yes",
            "-f",
            "UUID,TYPE,NAME",
            "connection",
            "show",
        ],
        CALL_LIMIT,
    );
    match profile_list {
        Ok(output) => {
            let (mut profiles, errors) = parse_profile_list(&output);
            let mut complete = errors.is_empty();
            state.unavailable.extend(errors);
            if profiles.len() > MAX_PROFILES {
                profiles.truncate(MAX_PROFILES);
                complete = false;
                state
                    .unavailable
                    .push("Saved Wi-Fi profile limit reached".into());
            }
            for batch in profiles.chunks(PARALLEL_READS) {
                let results = thread::scope(|scope| {
                    let tasks: Vec<_> = batch
                        .iter()
                        .map(|profile| {
                            scope.spawn(move || {
                                read_profile(runner, budget, &profile.uuid, &profile.name)
                            })
                        })
                        .collect();
                    tasks
                        .into_iter()
                        .map(|task| {
                            task.join().unwrap_or_else(|_| {
                                Err(ConnectivityError::Unavailable(
                                    "Wi-Fi profile reader failed".into(),
                                ))
                            })
                        })
                        .collect::<Vec<_>>()
                });
                for result in results {
                    match result {
                        Ok(profile) => state.profiles.push(profile),
                        Err(error) => {
                            complete = false;
                            state.unavailable.push(error.to_string());
                        }
                    }
                }
            }
            state.profiles_available = complete;
        }
        Err(error) => state.unavailable.push(error.to_string()),
    }
    for network in &mut state.networks {
        network.profiles_known = state.profiles_available;
        network.saved_profile_uuids = state
            .profiles
            .iter()
            .filter(|profile| profile_matches(profile, network))
            .map(|profile| profile.uuid.clone())
            .collect();
    }
    state.partial =
        !state.unavailable.is_empty() && (state.available || !state.profiles.is_empty());
    state
}

fn read_profile(
    runner: &impl Runner,
    budget: Budget,
    uuid: &str,
    name: &str,
) -> Result<WifiProfile, ConnectivityError> {
    if !valid_uuid(uuid) {
        return Err(ConnectivityError::InvalidInput(
            "Invalid saved Wi-Fi profile UUID".into(),
        ));
    }
    let output = budget.run(
        runner,
        "nmcli",
        &[
            "-t",
            "--escape",
            "yes",
            "-f",
            PROFILE_FIELDS,
            "connection",
            "show",
            "uuid",
            uuid,
        ],
        CALL_LIMIT,
    )?;
    let mut fields = HashMap::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        let columns = nmcli_columns(line);
        if columns.len() != 2 {
            return Err(ConnectivityError::Unavailable(format!(
                "Wi-Fi profile {uuid}: malformed property output"
            )));
        }
        fields.insert(columns[0].clone(), columns[1].clone());
    }
    let ssid = fields
        .remove("802-11-wireless.ssid")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ConnectivityError::Unavailable(format!("Wi-Fi profile {uuid}: SSID unavailable"))
        })?;
    let optional = |key: &str| {
        fields
            .get(key)
            .filter(|value| !value.is_empty() && value.as_str() != "--")
            .cloned()
    };
    Ok(WifiProfile {
        uuid: uuid.into(),
        name: name.into(),
        ssid,
        bssid: optional("802-11-wireless.bssid"),
        key_mgmt: optional("802-11-wireless-security.key-mgmt"),
        device: optional("connection.interface-name"),
    })
}

fn profile_matches(profile: &WifiProfile, network: &WifiNetwork) -> bool {
    profile.ssid == network.ssid
        && profile
            .bssid
            .as_ref()
            .is_none_or(|bssid| bssid.eq_ignore_ascii_case(&network.bssid))
        && profile
            .device
            .as_ref()
            .is_none_or(|device| device == &network.device)
}

fn parse_wifi(output: &str) -> (Vec<WifiNetwork>, Vec<String>) {
    let mut networks = Vec::new();
    let mut errors = Vec::new();
    for (index, line) in output.lines().filter(|line| !line.is_empty()).enumerate() {
        if networks.len() >= MAX_NETWORKS {
            errors.push("Wi-Fi access-point limit reached".into());
            break;
        }
        let fields = nmcli_columns(line);
        if fields.len() != 6
            || !valid_address(&fields[2])
            || !valid_interface(&fields[5])
            || !matches!(fields[0].as_str(), "yes" | "no")
        {
            errors.push(format!("Wi-Fi row {} has invalid fields", index + 1));
            continue;
        }
        let signal = fields[3].parse::<u8>().ok().filter(|value| *value <= 100);
        if signal.is_none() && !matches!(fields[3].as_str(), "" | "--") {
            errors.push(format!("Wi-Fi row {} has an invalid signal", index + 1));
        }
        networks.push(WifiNetwork {
            active: fields[0] == "yes",
            ssid: fields[1].clone(),
            bssid: fields[2].to_ascii_uppercase(),
            signal,
            security: fields[4].clone(),
            device: fields[5].clone(),
            ..Default::default()
        });
    }
    (networks, errors)
}

fn parse_profile_list(output: &str) -> (Vec<WifiProfile>, Vec<String>) {
    let mut profiles = Vec::new();
    let mut errors = Vec::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        let fields = nmcli_columns(line);
        if fields.len() != 3 {
            errors.push("Saved connection list contains a malformed row".into());
            continue;
        }
        if !matches!(fields[1].as_str(), "802-11-wireless" | "wifi") {
            continue;
        }
        if !valid_uuid(&fields[0]) {
            errors.push("Saved Wi-Fi profile contains an invalid UUID".into());
            continue;
        }
        profiles.push(WifiProfile {
            uuid: fields[0].clone(),
            name: fields[2].clone(),
            ..Default::default()
        });
    }
    (profiles, errors)
}

/// nmcli --escape yes escapes only separators and backslashes; do not turn a
/// literal backslash+n in an SSID into a newline or lose unknown escape bytes.
fn nmcli_columns(line: &str) -> Vec<String> {
    let mut columns = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == ':' {
            columns.push(String::new());
        } else if ch == '\\'
            && chars
                .peek()
                .is_some_and(|next| *next == ':' || *next == '\\')
        {
            columns.last_mut().unwrap().push(chars.next().unwrap());
        } else {
            columns.last_mut().unwrap().push(ch);
        }
    }
    columns
}

fn read_bluetooth(runner: &impl Runner, budget: Budget) -> BluetoothState {
    let mut state = BluetoothState::default();
    match budget.run(runner, "bluetoothctl", &["show"], CALL_LIMIT) {
        Ok(output) => state.powered = bool_field(&strip_ansi(&output), "Powered"),
        Err(error) => {
            state.unavailable.push(error.to_string());
            return state;
        }
    }
    if state.powered.is_none() {
        state
            .unavailable
            .push("No Bluetooth controller state is available".into());
        return state;
    }
    let output = match budget.run(runner, "bluetoothctl", &["devices"], CALL_LIMIT) {
        Ok(output) => strip_ansi(&output),
        Err(error) => {
            state.unavailable.push(error.to_string());
            return state;
        }
    };
    let (mut devices, errors) = parse_bluetooth_list(&output);
    state.available = errors.is_empty() || !devices.is_empty();
    state.unavailable.extend(errors);
    if devices.len() > MAX_DEVICES {
        devices.truncate(MAX_DEVICES);
        state
            .unavailable
            .push("Bluetooth device limit reached".into());
    }
    for batch in devices.chunks(PARALLEL_READS) {
        let results = thread::scope(|scope| {
            let tasks: Vec<_> = batch
                .iter()
                .map(|device| {
                    scope.spawn(move || {
                        bluetooth_info(runner, budget, &device.address, &device.name)
                    })
                })
                .collect();
            tasks
                .into_iter()
                .map(|task| {
                    task.join().unwrap_or_else(|_| {
                        Err(ConnectivityError::Unavailable(
                            "Bluetooth device reader failed".into(),
                        ))
                    })
                })
                .collect::<Vec<_>>()
        });
        for result in results {
            match result {
                Ok(device) => state.devices.push(device),
                Err(error) => state.unavailable.push(error.to_string()),
            }
        }
    }
    state.devices.sort_by_cached_key(|device| {
        (
            device.connected != Some(true),
            device.paired != Some(true),
            device.name.to_lowercase(),
            device.address.clone(),
        )
    });
    state.partial = !state.unavailable.is_empty();
    state
}

fn parse_bluetooth_list(output: &str) -> (Vec<BluetoothDevice>, Vec<String>) {
    let mut devices = Vec::new();
    let mut errors = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let Some(rest) = line.trim().strip_prefix("Device ") else {
            errors.push("Bluetooth device list returned an unexpected response".into());
            continue;
        };
        let (address, name) = rest.split_once(' ').unwrap_or((rest, ""));
        if !valid_address(address) {
            errors.push("Bluetooth device list contains an invalid address".into());
            continue;
        }
        devices.push(BluetoothDevice {
            address: address.to_ascii_uppercase(),
            name: name.into(),
            ..Default::default()
        });
    }
    (devices, errors)
}

fn bluetooth_info(
    runner: &impl Runner,
    budget: Budget,
    address: &str,
    fallback: &str,
) -> Result<BluetoothDevice, ConnectivityError> {
    let output = budget.run(runner, "bluetoothctl", &["info", address], CALL_LIMIT)?;
    parse_bluetooth_info(address, fallback, &strip_ansi(&output))
}

fn parse_bluetooth_info(
    address: &str,
    fallback: &str,
    output: &str,
) -> Result<BluetoothDevice, ConnectivityError> {
    let paired = bool_field(output, "Paired");
    let connected = bool_field(output, "Connected");
    if paired.is_none() && connected.is_none() {
        return Err(ConnectivityError::Unavailable(format!(
            "Bluetooth device {address} state is unavailable"
        )));
    }
    let name = text_field(output, "Alias")
        .or_else(|| text_field(output, "Name"))
        .unwrap_or(fallback)
        .to_string();
    let battery = text_field(output, "Battery Percentage").and_then(|value| {
        let decimal = value
            .split_once('(')
            .and_then(|(_, value)| value.strip_suffix(')'))
            .and_then(|value| value.parse::<u8>().ok());
        decimal
            .or_else(|| {
                value
                    .strip_prefix("0x")
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            })
            .or_else(|| value.parse::<u8>().ok())
            .filter(|value| *value <= 100)
    });
    Ok(BluetoothDevice {
        address: address.to_ascii_uppercase(),
        name,
        paired,
        connected,
        battery,
    })
}

fn text_field<'a>(output: &'a str, field: &str) -> Option<&'a str> {
    output.lines().find_map(|line| {
        let (key, value) = line.trim().split_once(':')?;
        (key == field).then(|| value.trim())
    })
}
fn bool_field(output: &str, field: &str) -> Option<bool> {
    match text_field(output, field) {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}
fn strip_ansi(output: &str) -> String {
    let mut result = String::new();
    let mut chars = output.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for ch in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&ch) {
                    break;
                }
            }
        } else {
            result.push(ch);
        }
    }
    result
}

fn read_audio(runner: &impl Runner, budget: Budget) -> AudioState {
    let mut state = AudioState::default();
    match budget.run(runner, "pactl", &["get-default-sink"], CALL_LIMIT) {
        Ok(output) if valid_sink(output.trim()) => state.default_sink = Some(output.trim().into()),
        Ok(_) => state
            .unavailable
            .push("Default audio sink is unavailable".into()),
        Err(error) => state.unavailable.push(error.to_string()),
    }
    match budget.run(
        runner,
        "pactl",
        &["--format=json", "list", "sinks"],
        CALL_LIMIT,
    ) {
        Ok(output) => match parse_sinks(&output, state.default_sink.as_deref()) {
            Ok((sinks, errors)) => {
                state.available = errors.is_empty() || !sinks.is_empty();
                state.sinks = sinks;
                state.unavailable.extend(errors);
            }
            Err(error) => state.unavailable.push(error.to_string()),
        },
        Err(error) => state.unavailable.push(error.to_string()),
    }
    state.partial = state.available && !state.unavailable.is_empty();
    state
}

fn parse_sinks(
    output: &str,
    default: Option<&str>,
) -> Result<(Vec<AudioSink>, Vec<String>), ConnectivityError> {
    let value: Value = serde_json::from_str(output).map_err(|error| {
        ConnectivityError::Unavailable(format!("Invalid audio sink JSON: {error}"))
    })?;
    let values = value
        .as_array()
        .ok_or_else(|| ConnectivityError::Unavailable("Audio sink JSON is not an array".into()))?;
    let mut sinks = Vec::new();
    let mut errors = Vec::new();
    if values.len() > MAX_DEVICES {
        errors.push("Audio output limit reached".into());
    }
    for value in values.iter().take(MAX_DEVICES) {
        let Some(name) = value
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| valid_sink(name))
        else {
            errors.push("Audio sink has no valid name".into());
            continue;
        };
        let description = value
            .get("description")
            .and_then(Value::as_str)
            .or_else(|| {
                value
                    .pointer("/properties/device.description")
                    .and_then(Value::as_str)
            })
            .unwrap_or(name)
            .to_owned();
        let channels: Vec<_> = value
            .get("volume")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|channels| channels.values())
            .filter_map(|channel| {
                channel
                    .get("value")
                    .and_then(Value::as_f64)
                    .map(|value| value / 65536.0)
                    .or_else(|| {
                        channel
                            .get("value_percent")
                            .and_then(Value::as_str)?
                            .strip_suffix('%')?
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .map(|value| value / 100.0)
                    })
            })
            .filter(|value| value.is_finite() && *value >= 0.0)
            .collect();
        sinks.push(AudioSink {
            name: name.into(),
            description,
            state: value
                .get("state")
                .and_then(Value::as_str)
                .map(str::to_owned),
            muted: value.get("mute").and_then(Value::as_bool),
            is_default: default.map(|default| default == name),
            volume: (!channels.is_empty())
                .then(|| (channels.iter().sum::<f64>() / channels.len() as f64) as f32),
        });
    }
    Ok((sinks, errors))
}

fn perform_with(
    runner: &impl Runner,
    action: ConnectivityAction,
) -> Result<ActionOutcome, ConnectivityError> {
    let budget = Budget::new(ACTION_BUDGET);
    match action {
        ConnectivityAction::ConnectWifi {
            network,
            profile_uuid,
        } => {
            if !valid_address(&network.bssid) || !valid_interface(&network.device) {
                return Err(ConnectivityError::InvalidInput(
                    "Invalid Wi-Fi access-point target".into(),
                ));
            }
            let profile_uuid = match profile_uuid {
                Some(uuid) => uuid,
                None if network.saved_profile_uuids.len() == 1 => {
                    network.saved_profile_uuids[0].clone()
                }
                None if !network.profiles_known => {
                    return Err(ConnectivityError::Unavailable(
                        "Saved Wi-Fi profiles could not be read".into(),
                    ))
                }
                None => {
                    return Err(ConnectivityError::NeedsConfiguration {
                        service: Service::Wifi,
                        message: "Select or configure a saved Wi-Fi profile in system settings"
                            .into(),
                    })
                }
            };
            let profile = read_profile(runner, budget, &profile_uuid, "")?;
            if !profile_matches(&profile, &network) {
                return Err(ConnectivityError::NeedsConfiguration {
                    service: Service::Wifi,
                    message: "The saved Wi-Fi profile does not match this access point".into(),
                });
            }
            budget
                .run(
                    runner,
                    "nmcli",
                    &[
                        "--wait",
                        "3",
                        "connection",
                        "up",
                        "uuid",
                        &profile_uuid,
                        "ifname",
                        &network.device,
                        "ap",
                        &network.bssid,
                    ],
                    Duration::from_secs(4),
                )
                .map_err(|error| configuration_error(error, Service::Wifi))?;
            let confirmed = wifi_list(runner, budget).ok().is_some_and(|output| {
                parse_wifi(&output).0.iter().any(|actual| {
                    actual.active
                        && actual.device == network.device
                        && actual.bssid.eq_ignore_ascii_case(&network.bssid)
                        && actual.ssid == network.ssid
                })
            });
            Ok(if confirmed {
                ActionOutcome::Confirmed
            } else {
                ActionOutcome::Requested
            })
        }
        ConnectivityAction::ConnectBluetooth { address } => {
            bluetooth_action(runner, budget, &address, true)
        }
        ConnectivityAction::DisconnectBluetooth { address } => {
            bluetooth_action(runner, budget, &address, false)
        }
        ConnectivityAction::SetDefaultSink { name } => {
            if !valid_sink(&name) {
                return Err(ConnectivityError::InvalidInput(
                    "Invalid audio output name".into(),
                ));
            }
            let state = read_audio(runner, budget);
            if !state.available {
                return Err(ConnectivityError::Unavailable(state.unavailable.join("; ")));
            }
            if !state.sinks.iter().any(|sink| sink.name == name) {
                return Err(ConnectivityError::Unavailable(
                    "The selected audio output is no longer present".into(),
                ));
            }
            budget.run(runner, "pactl", &["set-default-sink", &name], CALL_LIMIT)?;
            let confirmed = budget
                .run(runner, "pactl", &["get-default-sink"], CALL_LIMIT)
                .ok()
                .is_some_and(|actual| actual.trim() == name);
            Ok(if confirmed {
                ActionOutcome::Confirmed
            } else {
                ActionOutcome::Requested
            })
        }
    }
}

fn bluetooth_action(
    runner: &impl Runner,
    budget: Budget,
    address: &str,
    connect: bool,
) -> Result<ActionOutcome, ConnectivityError> {
    if !valid_address(address) {
        return Err(ConnectivityError::InvalidInput(
            "Invalid Bluetooth address".into(),
        ));
    }
    let before = bluetooth_info(runner, budget, address, "")?;
    if connect && before.paired != Some(true) {
        return Err(if before.paired.is_some() {
            ConnectivityError::NeedsConfiguration {
                service: Service::Bluetooth,
                message: "Pair this Bluetooth device in system settings first".into(),
            }
        } else {
            ConnectivityError::Unavailable("Bluetooth pairing state is unavailable".into())
        });
    }
    let output = budget
        .run(
            runner,
            "bluetoothctl",
            &[
                "--timeout",
                "3",
                if connect { "connect" } else { "disconnect" },
                address,
            ],
            Duration::from_secs(4),
        )
        .map_err(|error| configuration_error(error, Service::Bluetooth))?;
    if output.to_ascii_lowercase().contains("failed")
        || output.to_ascii_lowercase().contains("not available")
    {
        return Err(configuration_error(
            ConnectivityError::Failed(strip_ansi(&output).trim().into()),
            Service::Bluetooth,
        ));
    }
    let confirmed = bluetooth_info(runner, budget, address, "")
        .ok()
        .is_some_and(|device| device.connected == Some(connect));
    Ok(if confirmed {
        ActionOutcome::Confirmed
    } else {
        ActionOutcome::Requested
    })
}

fn configuration_error(error: ConnectivityError, service: Service) -> ConnectivityError {
    let detail = error.to_string().to_lowercase();
    if [
        "secrets",
        "password",
        "authentication",
        "not paired",
        "no agents",
        "not configured",
    ]
    .iter()
    .any(|word| detail.contains(word))
    {
        ConnectivityError::NeedsConfiguration {
            service,
            message: match service {
                Service::Wifi => "Wi-Fi credentials need to be configured in system settings",
                Service::Bluetooth => {
                    "Bluetooth pairing or authentication needs to be completed in system settings"
                }
                Service::Audio => "The audio output needs configuration in system settings",
            }
            .into(),
        }
    } else {
        error
    }
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}
fn valid_address(value: &str) -> bool {
    value.len() == 17
        && value.split(':').count() == 6
        && value
            .split(':')
            .all(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
}
fn valid_interface(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}
fn valid_sink(value: &str) -> bool {
    !value.is_empty()
        && value != "(null)"
        && value.len() <= 512
        && !value.starts_with('-')
        && !value
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
}

#[cfg(test)]
#[path = "../../../tests/fixtures/connectivity/tests.rs"]
mod tests;
