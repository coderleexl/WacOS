use super::*;
use std::sync::Mutex;

const UUID: &str = "11111111-2222-3333-4444-555555555555";
const HEADPHONES: &str = "02:00:00:00:10:01";
const SPEAKER: &str = "alsa_output.fixture-speakers";
const HEADPHONE_SINK: &str = "bluez_output.fixture-headphones";

#[derive(Default)]
struct Session {
    calls: Vec<(String, Vec<String>, Duration)>,
    actions: Vec<(String, Vec<String>)>,
    wifi_active: bool,
    bluetooth_connected: bool,
    default_sink: String,
}

struct Fixture {
    session: Mutex<Session>,
    unavailable: bool,
    empty: bool,
    secrets_missing: bool,
    unpaired: bool,
    bluetooth_rejected: bool,
    acknowledge_only: bool,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            session: Mutex::new(Session {
                default_sink: SPEAKER.into(),
                ..Default::default()
            }),
            unavailable: false,
            empty: false,
            secrets_missing: false,
            unpaired: false,
            bluetooth_rejected: false,
            acknowledge_only: false,
        }
    }
}

impl Runner for Fixture {
    fn run(
        &self,
        program: &str,
        arguments: &[&str],
        timeout: Duration,
    ) -> Result<String, ConnectivityError> {
        let args: Vec<String> = arguments.iter().map(|value| (*value).into()).collect();
        let mut session = self.session.lock().unwrap();
        session.calls.push((program.into(), args.clone(), timeout));
        assert!(timeout > Duration::ZERO && timeout <= ACTION_BUDGET);
        if self.unavailable {
            return Err(ConnectivityError::Unavailable(format!(
                "{program}: fixture service unavailable"
            )));
        }
        match program {
            "nmcli"
                if arguments
                    == [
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
                    ] =>
            {
                if self.empty {
                    return Ok(String::new());
                }
                let rows = include_str!("wifi.txt");
                Ok(if session.wifi_active {
                    rows.replacen("no:", "yes:", 1)
                } else {
                    rows.into()
                })
            }
            "nmcli"
                if arguments
                    == [
                        "-t",
                        "--escape",
                        "yes",
                        "-f",
                        "UUID,TYPE,NAME",
                        "connection",
                        "show",
                    ] =>
            {
                Ok(if self.empty {
                    String::new()
                } else {
                    include_str!("profiles.txt").into()
                })
            }
            "nmcli"
                if arguments
                    == [
                        "-t",
                        "--escape",
                        "yes",
                        "-f",
                        PROFILE_FIELDS,
                        "connection",
                        "show",
                        "uuid",
                        UUID,
                    ] =>
            {
                Ok(include_str!("profile.txt").into())
            }
            "nmcli"
                if arguments
                    == [
                        "--wait",
                        "3",
                        "connection",
                        "up",
                        "uuid",
                        UUID,
                        "ifname",
                        "wlan0",
                        "ap",
                        "02:00:00:00:00:01",
                    ] =>
            {
                session.actions.push((program.into(), args));
                if self.secrets_missing {
                    return Err(ConnectivityError::Failed(
                        "Secrets were required, but not provided".into(),
                    ));
                }
                if !self.acknowledge_only {
                    session.wifi_active = true;
                }
                Ok("Connection successfully activated".into())
            }
            "bluetoothctl" if arguments == ["show"] => {
                Ok("Controller 02:00:00:00:20:01\n\tPowered: yes\n".into())
            }
            "bluetoothctl" if arguments == ["devices"] => Ok(if self.empty {
                String::new()
            } else {
                include_str!("bluetooth.txt").into()
            }),
            "bluetoothctl" if arguments.len() == 2 && arguments[0] == "info" => {
                assert!(valid_address(arguments[1]));
                let mut info = include_str!("bluetooth-info.txt").replace(HEADPHONES, arguments[1]);
                if self.unpaired {
                    info = info.replace("Paired: yes", "Paired: no");
                }
                if session.bluetooth_connected {
                    info = info.replace("Connected: no", "Connected: yes");
                }
                Ok(info)
            }
            "bluetoothctl"
                if arguments.len() == 4
                    && arguments[..2] == ["--timeout", "3"]
                    && matches!(arguments[2], "connect" | "disconnect") =>
            {
                assert_eq!(arguments[3], HEADPHONES);
                session.actions.push((program.into(), args));
                if self.bluetooth_rejected {
                    return Ok("Failed to connect: org.bluez.Error.Failed".into());
                }
                if !self.acknowledge_only {
                    session.bluetooth_connected = arguments[2] == "connect";
                }
                Ok("Connection successful".into())
            }
            "pactl" if arguments == ["get-default-sink"] => Ok(if self.empty {
                String::new()
            } else {
                format!("{}\n", session.default_sink)
            }),
            "pactl" if arguments == ["--format=json", "list", "sinks"] => Ok(if self.empty {
                "[]".into()
            } else {
                include_str!("sinks.json").into()
            }),
            "pactl" if arguments == ["set-default-sink", HEADPHONE_SINK] => {
                session.actions.push((program.into(), args));
                if !self.acknowledge_only {
                    session.default_sink = HEADPHONE_SINK.into();
                }
                Ok(String::new())
            }
            _ => panic!("Unexpected or forbidden fixture command: {program} {arguments:?}"),
        }
    }
}

fn network() -> WifiNetwork {
    let mut network = parse_wifi(include_str!("wifi.txt")).0.remove(0);
    network.profiles_known = true;
    network.saved_profile_uuids = vec![UUID.into()];
    network
}

#[test]
fn reads_real_shapes_and_preserves_escaped_names_without_scanning() {
    let fixture = Fixture::default();
    let state = read_with(&fixture);
    assert!(
        state.wifi.available && state.wifi.profiles_available && !state.wifi.partial,
        "{:?}",
        state.wifi.unavailable
    );
    assert_eq!(state.wifi.networks.len(), 3);
    let wifi = &state.wifi.networks[0];
    assert_eq!(wifi.ssid, "Office:Lab\\WiFi");
    assert_eq!(wifi.bssid, "02:00:00:00:00:01");
    assert_eq!(wifi.signal, Some(78));
    assert_eq!(wifi.security, "WPA2 WPA3");
    assert_eq!(wifi.saved_profile_uuids, [UUID]);
    assert_eq!(state.wifi.profiles[0].name, "Work: Named Profile");
    assert_eq!(state.wifi.networks[2].signal, None);
    assert!(state.bluetooth.available && !state.bluetooth.partial);
    assert_eq!(state.bluetooth.devices[0].name, "Studio: Headphones");
    assert_eq!(state.bluetooth.devices[0].battery, Some(87));
    assert_eq!(state.bluetooth.devices[0].paired, Some(true));
    assert_eq!(state.bluetooth.devices[0].connected, Some(false));
    assert!(state.audio.available && !state.audio.partial);
    assert_eq!(state.audio.default_sink.as_deref(), Some(SPEAKER));
    assert_eq!(state.audio.sinks[0].description, "内置扬声器 \"Fixture\"");
    assert_eq!(state.audio.sinks[0].is_default, Some(true));
    assert_eq!(state.audio.sinks[0].volume, Some(0.75));
    assert_eq!(state.audio.sinks[1].volume, Some(1.25));
    let session = fixture.session.lock().unwrap();
    assert!(session.actions.is_empty());
    assert!(session
        .calls
        .iter()
        .all(|(program, args, _)| program != "sh"
            && !args
                .iter()
                .any(|arg| matches!(arg.as_str(), "pair" | "trust" | "scan" | "radio"))));
}

#[test]
fn unavailable_services_are_distinct_from_successful_empty_lists() {
    let failed = read_with(&Fixture {
        unavailable: true,
        ..Default::default()
    });
    assert!(!failed.wifi.available && !failed.bluetooth.available && !failed.audio.available);
    assert!(
        !failed.wifi.unavailable.is_empty()
            && !failed.bluetooth.unavailable.is_empty()
            && !failed.audio.unavailable.is_empty()
    );
    let empty = read_with(&Fixture {
        empty: true,
        ..Default::default()
    });
    assert!(
        empty.wifi.available && empty.wifi.profiles_available && empty.wifi.networks.is_empty()
    );
    assert!(empty.bluetooth.available && empty.bluetooth.devices.is_empty());
    assert!(empty.audio.available && empty.audio.sinks.is_empty());
    assert_eq!(empty.audio.default_sink, None);
}

#[test]
fn wifi_activates_only_a_matching_uuid_and_confirms_with_a_fresh_read() {
    let fixture = Fixture::default();
    let result = perform_with(
        &fixture,
        ConnectivityAction::ConnectWifi {
            network: network(),
            profile_uuid: None,
        },
    )
    .unwrap();
    assert_eq!(result, ActionOutcome::Confirmed);
    let session = fixture.session.lock().unwrap();
    assert_eq!(session.actions.len(), 1);
    assert_eq!(session.actions[0].1[5], UUID);
    assert!(!session.actions[0]
        .1
        .iter()
        .any(|arg| arg.contains("Office") || arg.contains("Work")));
}

#[test]
fn new_wifi_and_missing_credentials_require_configuration() {
    let fixture = Fixture::default();
    let mut target = network();
    target.saved_profile_uuids.clear();
    assert!(matches!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectWifi {
                network: target,
                profile_uuid: None
            }
        ),
        Err(ConnectivityError::NeedsConfiguration {
            service: Service::Wifi,
            ..
        })
    ));
    assert!(fixture.session.lock().unwrap().calls.is_empty());
    let denied = Fixture {
        secrets_missing: true,
        ..Default::default()
    };
    assert!(matches!(
        perform_with(
            &denied,
            ConnectivityAction::ConnectWifi {
                network: network(),
                profile_uuid: None
            }
        ),
        Err(ConnectivityError::NeedsConfiguration {
            service: Service::Wifi,
            ..
        })
    ));
    assert!(!denied.session.lock().unwrap().wifi_active);
    let mut unknown_profiles = network();
    unknown_profiles.saved_profile_uuids.clear();
    unknown_profiles.profiles_known = false;
    assert!(matches!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectWifi {
                network: unknown_profiles,
                profile_uuid: None
            }
        ),
        Err(ConnectivityError::Unavailable(_))
    ));
}

#[test]
fn bluetooth_never_pairs_and_checks_zero_exit_failures() {
    let unpaired = Fixture {
        unpaired: true,
        ..Default::default()
    };
    assert!(matches!(
        perform_with(
            &unpaired,
            ConnectivityAction::ConnectBluetooth {
                address: HEADPHONES.into()
            }
        ),
        Err(ConnectivityError::NeedsConfiguration {
            service: Service::Bluetooth,
            ..
        })
    ));
    assert!(unpaired.session.lock().unwrap().actions.is_empty());
    let rejected = Fixture {
        bluetooth_rejected: true,
        ..Default::default()
    };
    assert!(matches!(
        perform_with(
            &rejected,
            ConnectivityAction::ConnectBluetooth {
                address: HEADPHONES.into()
            }
        ),
        Err(ConnectivityError::Failed(_))
    ));
    let fixture = Fixture::default();
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectBluetooth {
                address: HEADPHONES.into()
            }
        )
        .unwrap(),
        ActionOutcome::Confirmed
    );
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::DisconnectBluetooth {
                address: HEADPHONES.into()
            }
        )
        .unwrap(),
        ActionOutcome::Confirmed
    );
    assert!(!fixture.session.lock().unwrap().bluetooth_connected);
}

#[test]
fn audio_changes_default_without_moving_existing_streams() {
    let fixture = Fixture::default();
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::SetDefaultSink {
                name: HEADPHONE_SINK.into()
            }
        )
        .unwrap(),
        ActionOutcome::Confirmed
    );
    let session = fixture.session.lock().unwrap();
    assert_eq!(session.default_sink, HEADPHONE_SINK);
    assert_eq!(
        session.actions,
        vec![(
            "pactl".into(),
            vec!["set-default-sink".into(), HEADPHONE_SINK.into()]
        )]
    );
}

#[test]
fn accepted_requests_are_not_fabricated_as_confirmed_state() {
    let fixture = Fixture {
        acknowledge_only: true,
        ..Default::default()
    };
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectWifi {
                network: network(),
                profile_uuid: None
            }
        )
        .unwrap(),
        ActionOutcome::Requested
    );
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectBluetooth {
                address: HEADPHONES.into()
            }
        )
        .unwrap(),
        ActionOutcome::Requested
    );
    assert_eq!(
        perform_with(
            &fixture,
            ConnectivityAction::SetDefaultSink {
                name: HEADPHONE_SINK.into()
            }
        )
        .unwrap(),
        ActionOutcome::Requested
    );
}

#[test]
fn malformed_data_and_unknown_states_do_not_become_defaults() {
    assert!(parse_sinks("not json", None).is_err());
    assert!(parse_sinks("{}", None).is_err());
    let (sinks, _) = parse_sinks("[{\"name\":\"example\"}]", None).unwrap();
    assert_eq!(sinks[0].is_default, None);
    assert_eq!(sinks[0].muted, None);
    assert_eq!(sinks[0].volume, None);
    assert!(parse_bluetooth_info(HEADPHONES, "", "Device not available").is_err());
    assert_eq!(
        nmcli_columns(r"literal\n:colon\:value:back\\slash"),
        [r"literal\n", "colon:value", r"back\slash"]
    );
    assert_eq!(strip_ansi("\x1b[0;94mDevice\x1b[0m 你好"), "Device 你好");
    let (networks, errors) = parse_wifi("broken row");
    assert!(networks.is_empty() && !errors.is_empty());
}

#[test]
fn invalid_targets_and_exhausted_budgets_execute_nothing() {
    let fixture = Fixture::default();
    assert!(matches!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectBluetooth {
                address: "AA:bad;power off".into()
            }
        ),
        Err(ConnectivityError::InvalidInput(_))
    ));
    assert!(matches!(
        perform_with(
            &fixture,
            ConnectivityAction::SetDefaultSink {
                name: "--help".into()
            }
        ),
        Err(ConnectivityError::InvalidInput(_))
    ));
    assert!(matches!(
        perform_with(
            &fixture,
            ConnectivityAction::ConnectWifi {
                network: network(),
                profile_uuid: Some("not-a-uuid".into())
            }
        ),
        Err(ConnectivityError::InvalidInput(_))
    ));
    assert!(Budget::new(Duration::ZERO)
        .run(&fixture, "nmcli", &[], CALL_LIMIT)
        .is_err());
    assert!(fixture.session.lock().unwrap().calls.is_empty());
}
