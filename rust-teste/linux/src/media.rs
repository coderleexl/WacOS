//! MPRIS metadata and explicit transport actions over the user's session D-Bus.
//! All public `request*` functions run on workers. Discovery never starts or
//! controls a player. Remote artwork is exposed as metadata, never downloaded.

use gio::{
    glib::{self, variant::ToVariant, Variant},
    prelude::*,
};
use std::{
    collections::HashMap,
    env,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const APPLICATION: &str = "org.mpris.MediaPlayer2";
const CALL_TIMEOUT: i32 = 600;
const BUDGET: Duration = Duration::from_millis(2500);
const MAX_PLAYERS: usize = 16;
type Properties = HashMap<String, Variant>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, Default)]
pub struct MediaPlayer {
    pub bus_name: String,
    pub identity: String,
    pub desktop_entry: Option<String>,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub playback: Option<PlaybackState>,
    pub artwork_uri: Option<String>,
    /// Only local file/localhost URIs. No remote artwork download is performed.
    pub cover_path: Option<PathBuf>,
    pub can_control: Option<bool>,
    pub can_play: Option<bool>,
    pub can_pause: Option<bool>,
    pub can_next: Option<bool>,
    pub can_previous: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct MediaStatus {
    /// True when the session bus and its name list were read successfully.
    pub available: bool,
    /// Preferred player if present, otherwise playing, paused, then stopped.
    pub player: Option<MediaPlayer>,
    pub players: Vec<MediaPlayer>,
    pub partial: bool,
    pub unavailable: Vec<String>,
}

impl MediaStatus {
    /// Blocking backend read. Use `request` in the GUI.
    pub fn read() -> Self {
        Self::read_preferred(None)
    }

    pub fn read_preferred(preferred: Option<&str>) -> Self {
        let mut status = Self::default();
        let result = with_session(|connection, cancel| {
            let names = call(
                connection,
                cancel,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "ListNames",
                None,
            )?;
            let (names,) = names
                .get::<(Vec<String>,)>()
                .ok_or("D-Bus ListNames returned an invalid type")?;
            status.available = true;
            let mut names: Vec<_> = names
                .into_iter()
                .filter(|name| valid_player_name(name))
                .collect();
            names.sort();
            if names.len() > MAX_PLAYERS {
                status.partial = true;
                status.unavailable.push(format!(
                    "Only the first {MAX_PLAYERS} MPRIS players are read"
                ));
                names.truncate(MAX_PLAYERS);
            }
            if let Some(index) =
                preferred.and_then(|name| names.iter().position(|candidate| candidate == name))
            {
                names.swap(0, index);
            }
            for name in names {
                if cancel.is_cancelled() {
                    status.partial = true;
                    status
                        .unavailable
                        .push("Media snapshot time budget reached".into());
                    break;
                }
                match properties(connection, cancel, &name, PLAYER) {
                    Ok(properties) => {
                        let mut player = parse_player(&name, &properties);
                        match properties_for_identity(connection, cancel, &name) {
                            Ok(identity) => {
                                player.identity =
                                    string(&identity, "Identity").unwrap_or_else(|| name.clone());
                                player.desktop_entry = string(&identity, "DesktopEntry");
                            }
                            Err(error) => {
                                status.partial = true;
                                status.unavailable.push(format!("{name} identity: {error}"));
                            }
                        }
                        status.players.push(player);
                    }
                    Err(error) => {
                        status.partial = true;
                        status.unavailable.push(format!("{name}: {error}"));
                    }
                }
            }
            Ok(())
        });
        if let Err(error) = result {
            status.unavailable.push(error);
        }
        status.player = choose_player(&status.players, preferred).cloned();
        status
    }

    pub fn request() -> Receiver<Self> {
        Self::request_preferred(None)
    }

    pub fn request_preferred(preferred: Option<String>) -> Receiver<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(Self::read_preferred(preferred.as_deref()));
        });
        receiver
    }
}

fn with_session<T>(
    work: impl FnOnce(&gio::DBusConnection, &gio::Cancellable) -> Result<T, String>,
) -> Result<T, String> {
    let address = env::var("DBUS_SESSION_BUS_ADDRESS")
        .ok()
        .filter(|address| !address.trim().is_empty())
        .ok_or("No session D-Bus address is available")?;
    let cancel = gio::Cancellable::new();
    let timer_cancel = cancel.clone();
    let (finished, timer) = mpsc::channel::<()>();
    thread::spawn(move || {
        if timer.recv_timeout(BUDGET).is_err() {
            timer_cancel.cancel();
        }
    });
    // A private connection avoids changing another component's shared bus.
    let result = gio::DBusConnection::for_address_sync(
        &address,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None::<&gio::DBusAuthObserver>,
        Some(&cancel),
    )
    .map_err(|error| format!("Session D-Bus: {error}"))
    .and_then(|connection| {
        connection.set_exit_on_close(false);
        let result = work(&connection, &cancel);
        let _ = connection.close_sync(Some(&cancel));
        result
    });
    let _ = finished.send(());
    result
}

fn call(
    connection: &gio::DBusConnection,
    cancel: &gio::Cancellable,
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    parameters: Option<&Variant>,
) -> Result<Variant, String> {
    let reply = connection
        .call_sync(
            Some(destination),
            path,
            interface,
            method,
            parameters,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            CALL_TIMEOUT,
            Some(cancel),
        )
        .map_err(|error| error.to_string())?;
    if reply.size() > 64 * 1024 {
        return Err("D-Bus reply exceeds the 64 KiB metadata limit".into());
    }
    Ok(reply)
}

fn properties(
    connection: &gio::DBusConnection,
    cancel: &gio::Cancellable,
    player: &str,
    interface: &str,
) -> Result<Properties, String> {
    let reply = call(
        connection,
        cancel,
        player,
        PATH,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&(interface,).to_variant()),
    )?;
    if reply.type_().as_str() != "(a{sv})" {
        return Err("MPRIS GetAll returned an invalid type".into());
    }
    let (properties,) = reply
        .get::<(Properties,)>()
        .ok_or("MPRIS properties could not be decoded")?;
    Ok(properties)
}

fn properties_for_identity(
    connection: &gio::DBusConnection,
    cancel: &gio::Cancellable,
    player: &str,
) -> Result<Properties, String> {
    properties(connection, cancel, player, APPLICATION)
}

fn string(properties: &Properties, key: &str) -> Option<String> {
    properties
        .get(key)
        .and_then(|value| value.get::<String>())
        .filter(|value| !value.is_empty())
}

fn parse_player(bus_name: &str, properties: &Properties) -> MediaPlayer {
    let metadata = properties
        .get("Metadata")
        .and_then(|value| {
            if value.type_().as_str() == "a{sv}" {
                value.get::<Properties>()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let artwork_uri = string(&metadata, "mpris:artUrl");
    let cover_path = artwork_uri.as_deref().and_then(local_cover);
    let bool_value = |name| properties.get(name).and_then(|value| value.get::<bool>());
    MediaPlayer {
        bus_name: bus_name.into(),
        identity: bus_name.into(),
        title: string(&metadata, "xesam:title").unwrap_or_default(),
        artists: metadata
            .get("xesam:artist")
            .and_then(|value| value.get::<Vec<String>>())
            .unwrap_or_default(),
        album: string(&metadata, "xesam:album"),
        artwork_uri,
        cover_path,
        playback: match string(properties, "PlaybackStatus").as_deref() {
            Some("Playing") => Some(PlaybackState::Playing),
            Some("Paused") => Some(PlaybackState::Paused),
            Some("Stopped") => Some(PlaybackState::Stopped),
            _ => None,
        },
        can_control: bool_value("CanControl"),
        can_play: bool_value("CanPlay"),
        can_pause: bool_value("CanPause"),
        can_next: bool_value("CanGoNext"),
        can_previous: bool_value("CanGoPrevious"),
        ..MediaPlayer::default()
    }
}

fn local_cover(uri: &str) -> Option<PathBuf> {
    let (path, host) = glib::filename_from_uri(uri).ok()?;
    if host
        .as_deref()
        .is_some_and(|host| !host.is_empty() && !host.eq_ignore_ascii_case("localhost"))
    {
        return None;
    }
    if path.is_absolute() {
        Some(path)
    } else {
        None
    }
}

fn choose_player<'a>(
    players: &'a [MediaPlayer],
    preferred: Option<&str>,
) -> Option<&'a MediaPlayer> {
    preferred
        .and_then(|name| players.iter().find(|player| player.bus_name == name))
        .or_else(|| {
            players.iter().min_by_key(|player| match player.playback {
                Some(PlaybackState::Playing) => 0,
                Some(PlaybackState::Paused) => 1,
                Some(PlaybackState::Stopped) => 2,
                None => 3,
            })
        })
}

fn valid_player_name(name: &str) -> bool {
    name.starts_with("org.mpris.MediaPlayer2.")
        && name.len() <= 255
        && name.split('.').all(|part| {
            !part.is_empty()
                && !part.as_bytes()[0].is_ascii_digit()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        })
}

#[derive(Clone, Copy, Debug)]
pub enum MediaAction {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
}

impl MediaAction {
    fn method(self) -> &'static str {
        match self {
            Self::PlayPause => "PlayPause",
            Self::Play => "Play",
            Self::Pause => "Pause",
            Self::Next => "Next",
            Self::Previous => "Previous",
        }
    }

    pub fn supported(self, player: &MediaPlayer) -> bool {
        if player.can_control != Some(true) {
            return false;
        }
        let capable = match self {
            Self::Play => player.can_play,
            Self::Pause => player.can_pause,
            Self::Next => player.can_next,
            Self::Previous => player.can_previous,
            Self::PlayPause => match player.playback {
                Some(PlaybackState::Playing) => player.can_pause,
                Some(PlaybackState::Paused | PlaybackState::Stopped) => player.can_play,
                None => Some(player.can_play == Some(true) && player.can_pause == Some(true)),
            },
        };
        capable == Some(true)
    }
}

/// Only call after an explicit transport-button click, on a worker. Rechecks
/// capabilities and never auto-starts a disappeared player. Refresh afterward.
pub fn perform(bus_name: &str, action: MediaAction) -> Result<(), String> {
    if !valid_player_name(bus_name) {
        return Err("Invalid MPRIS player name".into());
    }
    with_session(|connection, cancel| {
        let player = parse_player(bus_name, &properties(connection, cancel, bus_name, PLAYER)?);
        if !action.supported(&player) {
            return Err(format!(
                "Player does not report support for {}",
                action.method()
            ));
        }
        call(
            connection,
            cancel,
            bus_name,
            PATH,
            PLAYER,
            action.method(),
            None,
        )
        .map(|_| ())
    })
}

pub fn request_action(bus_name: String, action: MediaAction) -> Receiver<Result<(), String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(perform(&bus_name, action));
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Properties {
        let value = Variant::parse(None, r#"{'PlaybackStatus': <'Playing'>, 'CanControl': <true>, 'CanPlay': <true>, 'CanPause': <true>, 'CanGoNext': <false>, 'Metadata': <{'xesam:title': <'你好 — Song'>, 'xesam:artist': <['Artist A', 'Artist B']>, 'xesam:album': <'Album'>, 'mpris:artUrl': <'file:///tmp/cover%20art.png'>}>}"#).unwrap();
        value.get().unwrap()
    }

    #[test]
    fn reads_typed_mpris_metadata_and_capabilities() {
        let player = parse_player("org.mpris.MediaPlayer2.fixture", &fixture());
        assert_eq!(player.title, "你好 — Song");
        assert_eq!(player.artists, ["Artist A", "Artist B"]);
        assert_eq!(player.album.as_deref(), Some("Album"));
        assert_eq!(player.playback, Some(PlaybackState::Playing));
        assert_eq!(player.cover_path, Some(PathBuf::from("/tmp/cover art.png")));
        assert!(MediaAction::PlayPause.supported(&player));
        assert!(!MediaAction::Next.supported(&player));
        assert!(!MediaAction::Previous.supported(&player));
    }

    #[test]
    fn missing_or_unknown_states_are_not_invented() {
        let mut values = Properties::new();
        values.insert("PlaybackStatus".into(), "Buffering".to_variant());
        values.insert("Metadata".into(), "invalid dictionary".to_variant());
        let player = parse_player("org.mpris.MediaPlayer2.fixture", &values);
        assert_eq!(player.playback, None);
        assert_eq!(player.can_control, None);
        assert!(player.title.is_empty());
        assert!(!MediaAction::PlayPause.supported(&player));
    }

    #[test]
    fn artwork_only_exposes_local_file_paths() {
        assert_eq!(
            local_cover("file://localhost/tmp/a%20b.png"),
            Some(PathBuf::from("/tmp/a b.png"))
        );
        assert_eq!(local_cover("https://example.com/art.png"), None);
        assert_eq!(local_cover("file://remote-host/tmp/a.png"), None);
        assert_eq!(local_cover("data:image/png;base64,AAAA"), None);
    }

    #[test]
    fn chooses_playing_player_unless_user_selected_another() {
        let players = vec![
            MediaPlayer {
                bus_name: "paused".into(),
                playback: Some(PlaybackState::Paused),
                ..Default::default()
            },
            MediaPlayer {
                bus_name: "playing".into(),
                playback: Some(PlaybackState::Playing),
                ..Default::default()
            },
        ];
        assert_eq!(choose_player(&players, None).unwrap().bus_name, "playing");
        assert_eq!(
            choose_player(&players, Some("paused")).unwrap().bus_name,
            "paused"
        );
        assert!(choose_player(&[], None).is_none());
    }

    #[test]
    fn invalid_player_destinations_are_rejected_before_connecting() {
        for name in [
            "org.freedesktop.DBus",
            "org.mpris.MediaPlayer2.",
            "org.mpris.MediaPlayer2.a/b",
            "org.mpris.MediaPlayer2.12bad",
        ] {
            assert!(perform(name, MediaAction::Next).is_err());
        }
        assert!(valid_player_name(
            "org.mpris.MediaPlayer2.firefox.instance_123"
        ));
    }
}
