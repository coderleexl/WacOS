use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "legacy_schema")]
    pub schema_version: u32,
    /// Original ajustes.txt keys. Defaults stay in getters, never prefill this map.
    pub preferences: BTreeMap<String, String>,
    /// Unknown JSON fields survive older/newer preview versions.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
    #[serde(skip)]
    baseline: RefCell<Option<serde_json::Value>>,
    /// None distinguishes first launch from a deliberately empty Dock.
    pub pins: Option<Vec<String>>,
    pub dark: bool,
    pub magnify: bool,
    pub reduce_motion: bool,
    /// Desktop-entry IDs in the user's Apps grid order. Empty means name order.
    pub app_order: Vec<String>,
    /// Hidden only from the Apps browser; desktop entries remain installed.
    pub hidden_apps: Vec<String>,
    /// None loads the original default controls; Some([]) stays intentionally empty.
    pub control_layout: Option<Vec<String>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            preferences: BTreeMap::new(),
            extra: BTreeMap::new(),
            baseline: RefCell::new(None),
            pins: None,
            dark: false,
            magnify: false,
            reduce_motion: false,
            app_order: Vec::new(),
            hidden_apps: Vec::new(),
            control_layout: None,
        }
    }
}

pub const SCHEMA_VERSION: u32 = 1;
fn legacy_schema() -> u32 {
    0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppearanceMode {
    Light,
    Dark,
    Auto,
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|p| p.join("wacos-linux-preview/state.json"))
}

impl Settings {
    pub fn value<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        if key == "ampliacao" {
            return if self.magnify { "1" } else { "0" };
        }
        self.preferences
            .get(key)
            .map(String::as_str)
            .unwrap_or(fallback)
    }

    pub fn number(&self, key: &str, default: f32) -> f32 {
        self.value(key, "")
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or(default)
    }
    pub fn enabled(&self, key: &str, default: bool) -> bool {
        match self.value(key, if default { "1" } else { "0" }) {
            "1" => true,
            "0" => false,
            _ => default,
        }
    }
    pub fn set_value(&mut self, key: &str, value: String) {
        if key == "ampliacao" {
            self.magnify = value == "1";
        }
        if key == "aparencia_auto" {
            if value == "1" {
                self.preferences
                    .insert("appearance_source".into(), "auto".into());
            } else if self.value("appearance_source", "") == "auto" {
                self.preferences.insert(
                    "appearance_source".into(),
                    if self.dark { "dark" } else { "light" }.into(),
                );
            }
        }
        if key == "appearance_source" {
            match value.as_str() {
                "light" => {
                    self.dark = false;
                    self.preferences.insert("aparencia_auto".into(), "0".into());
                }
                "dark" => {
                    self.dark = true;
                    self.preferences.insert("aparencia_auto".into(), "0".into());
                }
                "auto" => {
                    self.preferences.insert("aparencia_auto".into(), "1".into());
                }
                _ => {}
            }
        }
        self.preferences.insert(key.into(), value);
        self.schema_version = self.schema_version.max(SCHEMA_VERSION);
    }
    pub fn appearance_mode(&self) -> AppearanceMode {
        match self.value("appearance_source", "") {
            "light" => AppearanceMode::Light,
            "dark" => AppearanceMode::Dark,
            "auto" => AppearanceMode::Auto,
            _ if self.enabled("aparencia_auto", false) => AppearanceMode::Auto,
            _ if self.dark => AppearanceMode::Dark,
            _ => AppearanceMode::Light,
        }
    }
    pub fn set_appearance_mode(&mut self, mode: AppearanceMode) {
        self.set_value(
            "appearance_source",
            match mode {
                AppearanceMode::Light => "light",
                AppearanceMode::Dark => "dark",
                AppearanceMode::Auto => "auto",
            }
            .into(),
        );
        self.set_value("tema", "auto".into());
    }
    /// Original Auto schedule: light 07:00–18:59, dark otherwise.
    pub fn effective_dark(&self, local_hour: u8) -> bool {
        match self.appearance_mode() {
            AppearanceMode::Light => false,
            AppearanceMode::Dark => true,
            AppearanceMode::Auto => !(7..19).contains(&local_hour),
        }
    }
    pub fn theme(&self) -> crate::theme::Theme {
        let explicit = ["liquid_glass", "golden_gate", "leopard"]
            .iter()
            .any(|key| self.preferences.contains_key(*key));
        crate::theme::Theme::from_flags(
            self.enabled("liquid_glass", !explicit),
            self.enabled("golden_gate", false),
            self.enabled("leopard", false),
        )
    }
    pub fn set_theme(&mut self, theme: crate::theme::Theme) {
        let (liquid, golden, leopard) = theme.flags();
        for (key, flag) in [
            ("liquid_glass", liquid),
            ("golden_gate", golden),
            ("leopard", leopard),
        ] {
            self.set_value(key, if flag { "1" } else { "0" }.into());
        }
        if golden {
            self.set_value("liquid_estilo", "nitido".into());
        }
    }
    /// Explicit compatibility import only. Does not read any user path or apply
    /// hardware changes. Unknown keys, empty values and embedded '=' survive.
    pub fn import_ajustes(&mut self, text: &str) -> usize {
        let imported = parse_ajustes(text);
        let count = imported.len();
        for (key, value) in imported {
            self.set_value(&key, value);
        }
        count
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let raw: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|e| format!("配置读取失败：{e}"))?;
                let mut settings: Self = serde_json::from_value(raw.clone())
                    .map_err(|e| format!("配置读取失败：{e}"))?;
                settings.schema_version = settings.schema_version.max(SCHEMA_VERSION);
                if let Some(value) = settings.preferences.get("ampliacao") {
                    settings.magnify = value == "1";
                }
                match settings.appearance_mode() {
                    AppearanceMode::Light => settings.dark = false,
                    AppearanceMode::Dark => settings.dark = true,
                    AppearanceMode::Auto => {}
                }
                *settings.baseline.borrow_mut() = Some(raw);
                Ok(settings)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("配置读取失败：{e}")),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("无效的配置路径")?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        let mut current = serde_json::to_value(self).map_err(|e| e.to_string())?;
        current["schema_version"] = self.schema_version.max(SCHEMA_VERSION).into();
        if self.preferences.contains_key("ampliacao") {
            current["preferences"]["ampliacao"] = if self.magnify { "1" } else { "0" }.into();
        }
        // Three-way merge only our changes. A remote deletion of an unchanged
        // unknown key remains deleted; an explicit local deletion is respected.
        // Atomic rename prevents partial files, not concurrent transactions:
        // the process-wide settings owner must serialize reads and saves.
        let mut disk = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("配置读取失败，未覆盖文件：{e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => return Err(e.to_string()),
        };
        if !disk.is_object() {
            return Err("配置不是对象，未覆盖文件".into());
        }
        merge_changes(self.baseline.borrow().as_ref(), &current, &mut disk);
        serde_json::to_writer_pretty(&mut file, &disk).map_err(|e| e.to_string())?;
        file.write_all(b"\n").map_err(|e| e.to_string())?;
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        *self.baseline.borrow_mut() = Some(current);
        Ok(())
    }
}

fn merge_changes(
    base: Option<&serde_json::Value>,
    current: &serde_json::Value,
    disk: &mut serde_json::Value,
) {
    if base == Some(current) {
        return;
    }
    if let (Some(local), Some(remote)) = (current.as_object(), disk.as_object_mut()) {
        let previous = base.and_then(serde_json::Value::as_object);
        if let Some(previous) = previous {
            for key in previous.keys() {
                if !local.contains_key(key) {
                    remote.remove(key);
                }
            }
        }
        for (key, value) in local {
            let old = previous.and_then(|b| b.get(key));
            if old == Some(value) {
                continue;
            }
            if let Some(target) = remote.get_mut(key) {
                merge_changes(old, value, target);
            } else {
                remote.insert(key.clone(), value.clone());
            }
        }
    } else {
        *disk = current.clone();
    }
}

pub fn parse_ajustes(text: &str) -> BTreeMap<String, String> {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .filter_map(|line| {
            let line = line.trim_end_matches(' ');
            if line.starts_with('#') {
                return None;
            }
            line.split_once('=')
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
        })
        .collect()
}

pub fn serialize_ajustes(preferences: &BTreeMap<String, String>) -> String {
    let mut text = String::from("\u{feff}");
    for (key, value) in preferences {
        text.push_str(key);
        text.push('=');
        text.push_str(value);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_settings_preserve_empty_dock_and_unicode() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config/state.json");
        assert!(Settings::load(&path).unwrap().pins.is_none());
        let mut settings = Settings {
            pins: Some(vec!["终端.desktop".into()]),
            dark: true,
            app_order: vec!["终端.desktop".into(), "浏览器.desktop".into()],
            hidden_apps: vec!["工具.desktop".into()],
            control_layout: Some(vec!["wifi".into(), "som".into()]),
            ..Default::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().pins, settings.pins);
        settings.pins = Some(vec![]);
        settings.control_layout = Some(vec![]);
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().pins, Some(vec![]));
        assert_eq!(Settings::load(&path).unwrap().control_layout, Some(vec![]));
        assert!(Settings::load(&path).unwrap().dark);
        assert_eq!(Settings::load(&path).unwrap().app_order, settings.app_order);
        assert_eq!(
            Settings::load(&path).unwrap().hidden_apps,
            settings.hidden_apps
        );
        std::fs::write(&path, "broken").unwrap();
        assert!(Settings::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
    }

    #[test]
    fn existing_settings_gain_empty_editing_state_without_losing_preferences() {
        let settings: Settings =
            serde_json::from_str(r#"{"pins":[],"dark":true,"magnify":true,"reduce_motion":true}"#)
                .unwrap();
        assert_eq!(settings.pins, Some(vec![]));
        assert!(settings.dark && settings.magnify && settings.reduce_motion);
        assert!(settings.app_order.is_empty() && settings.hidden_apps.is_empty());
        assert!(settings.control_layout.is_none());
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_state_roundtrips_without_filling_preferences_or_losing_empty_lists() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        std::fs::write(&path,r#"{"dark":true,"magnify":true,"reduce_motion":true,"pins":[],"control_layout":[],"app_order":["a.desktop"],"future":{"nested":[1,"中"]}}"#).unwrap();
        let s = Settings::load(&path).unwrap();
        assert_eq!(s.schema_version, SCHEMA_VERSION);
        assert!(s.preferences.is_empty());
        assert_eq!(s.value("ampliacao", "0"), "1");
        assert_eq!(s.appearance_mode(), AppearanceMode::Dark);
        s.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(loaded.pins, Some(vec![]));
        assert_eq!(loaded.control_layout, Some(vec![]));
        assert!(loaded.reduce_motion);
        assert_eq!(loaded.extra["future"], json!({"nested":[1,"中"]}));
        assert!(loaded.preferences.is_empty());
    }
    #[test]
    fn explicit_false_auto_and_legacy_toggle_remain_distinct() {
        let mut s = Settings::default();
        assert_eq!(s.schema_version, SCHEMA_VERSION);
        s.magnify = true;
        s.set_value("ampliacao", "0".into());
        assert!(!s.magnify);
        assert!(!s.enabled("ampliacao", true));
        s.magnify = true;
        assert_eq!(s.value("ampliacao", "0"), "1");
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        s.save(&path).unwrap();
        assert!(Settings::load(&path).unwrap().magnify);
        s.set_appearance_mode(AppearanceMode::Auto);
        assert!(!s.effective_dark(7));
        assert!(!s.effective_dark(18));
        assert!(s.effective_dark(19));
        assert!(s.effective_dark(6));
        s.save(&path).unwrap();
        assert_eq!(
            Settings::load(&path).unwrap().appearance_mode(),
            AppearanceMode::Auto
        );
        s.set_value("aparencia_auto", "0".into());
        assert_ne!(s.appearance_mode(), AppearanceMode::Auto);
        s.set_appearance_mode(AppearanceMode::Dark);
        s.import_ajustes("aparencia_auto=1\n");
        assert_eq!(s.appearance_mode(), AppearanceMode::Auto);
    }
    #[test]
    fn explicit_import_preserves_upstream_format_and_unknowns() {
        let mut s = Settings::default();
        assert_eq!(s.import_ajustes("\u{feff}#skip=x\r\nampliacao=1\nempty=   \napps_ordem=a|b=c\nfuture=甲\nwithout equals\n"),4);
        assert!(s.magnify);
        assert_eq!(s.value("empty", "fallback"), "");
        assert_eq!(s.value("apps_ordem", ""), "a|b=c");
        let exported = serialize_ajustes(&s.preferences);
        assert!(exported.starts_with('\u{feff}'));
        assert_eq!(parse_ajustes(&exported), s.preferences);
        for bad in ["NaN", "inf", "-inf", "", "garbage"] {
            s.set_value("size", bad.into());
            assert_eq!(s.number("size", 48.0), 48.0);
        }
        s.set_value("size", " 72.5 ".into());
        assert_eq!(s.number("size", 48.0), 72.5);
    }
    #[test]
    fn themes_use_source_precedence_without_touching_wallpaper() {
        let mut s = Settings::default();
        assert_eq!(s.theme(), crate::theme::Theme::Tahoe);
        s.set_value("wallpaper", "mine.jpg".into());
        for theme in [
            crate::theme::Theme::GoldenGate,
            crate::theme::Theme::Tahoe,
            crate::theme::Theme::Sequoia,
            crate::theme::Theme::Leopard,
        ] {
            s.set_theme(theme);
            assert_eq!(s.theme(), theme);
            assert_eq!(s.value("wallpaper", ""), "mine.jpg");
        }
        s.set_theme(crate::theme::Theme::GoldenGate);
        assert_eq!(s.value("liquid_estilo", ""), "nitido");
        s.import_ajustes("liquid_glass=1\nleopard=1\n");
        assert_eq!(s.theme(), crate::theme::Theme::GoldenGate);
    }
    #[test]
    fn three_way_save_preserves_other_owner_updates_and_explicit_deletions() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        std::fs::write(&path,json!({"schema_version":8,"preferences":{"size":"48","delete_local":"old","delete_remote":"old"},"remote_delete":1,"local_delete":2,"future":{"keep":1}}).to_string()).unwrap();
        let mut a = Settings::load(&path).unwrap();
        let mut b = Settings::load(&path).unwrap();
        b.set_value("remote", "new".into());
        b.preferences.remove("delete_remote");
        b.extra.remove("remote_delete");
        b.save(&path).unwrap();
        a.set_value("size", "64".into());
        a.preferences.remove("delete_local");
        a.extra.remove("local_delete");
        a.save(&path).unwrap();
        let merged = Settings::load(&path).unwrap();
        assert_eq!(merged.schema_version, 8);
        assert_eq!(merged.value("remote", ""), "new");
        assert_eq!(merged.value("size", ""), "64");
        assert!(!merged.preferences.contains_key("delete_remote"));
        assert!(!merged.preferences.contains_key("delete_local"));
        assert!(!merged.extra.contains_key("remote_delete"));
        assert!(!merged.extra.contains_key("local_delete"));
        assert_eq!(merged.extra["future"], json!({"keep":1}));
        a.set_value("another", "value".into());
        a.save(&path).unwrap();
        let again = Settings::load(&path).unwrap();
        assert_eq!(again.value("remote", ""), "new");
        assert!(!again.extra.contains_key("remote_delete"));
    }
    #[test]
    fn save_refuses_a_file_corrupted_after_load() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        Settings::default().save(&path).unwrap();
        let mut s = Settings::load(&path).unwrap();
        s.set_value("tamanho", "64".into());
        for invalid in ["broken", "null", "[]"] {
            std::fs::write(&path, invalid).unwrap();
            assert!(s.save(&path).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
        }
    }
}
