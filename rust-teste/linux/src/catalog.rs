//! Linux application discovery and launch, separate from rendering.
//! GIO applies XDG desktop-entry precedence, visibility and Exec semantics.
use gio::prelude::*;
use std::path::PathBuf;

pub const SETTINGS_ID: &str = "wacos-settings.desktop";
pub const FINDER_ID: &str = "wacos-finder.desktop";

#[derive(Clone)]
pub struct Application {
    pub id: String,
    pub name: String,
    pub description: String,
    pub executable: PathBuf,
    /// XDG desktop-entry categories, supplied by GIO without parsing Exec.
    pub categories: Vec<String>,
    native: Option<gio::AppInfo>,
}

impl Application {
    pub fn finder() -> Self {
        Self {
            id: FINDER_ID.into(),
            name: "Finder".into(),
            description: "WacOS 文件、文件夹、下载与废纸篓 · 文件管理器".into(),
            executable: PathBuf::new(),
            categories: vec!["Utility".into(), "FileManager".into()],
            native: None,
        }
    }
    pub fn settings() -> Self {
        Self {
            id: SETTINGS_ID.into(),
            name: "系统设置".into(),
            description: "WacOS 外观、桌面与程序坞、控制中心 · System Settings".into(),
            executable: PathBuf::new(),
            categories: vec!["Settings".into(), "Utility".into()],
            native: None,
        }
    }
    pub fn category(&self) -> AppCategory {
        AppCategory::from_index(category_for(&self.name, &self.categories))
    }

    pub fn matches_category(&self, category: Option<AppCategory>) -> bool {
        category.is_none_or(|category| self.category() == category)
    }

    /// Explicit X11 window-class association from the desktop entry.
    pub fn startup_wm_class(&self) -> Option<String> {
        self.native
            .as_ref()?
            .downcast_ref::<gio::DesktopAppInfo>()
            .and_then(|desktop| desktop.startup_wm_class())
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string())
    }

    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!(
            "{} {} {} {}",
            self.name,
            self.description,
            self.id,
            self.executable.to_string_lossy()
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|word| haystack.contains(&word.to_lowercase()))
    }

    /// A successful request does not guarantee that the child application will
    /// stay alive. Exec is never parsed here or evaluated through a shell.
    pub fn launch(&self) -> Result<(), String> {
        self.native
            .as_ref()
            .ok_or("内置应用由 WacOS 打开")?
            .launch(&[], Some(&gio::AppLaunchContext::new()))
            .map_err(|error| error.to_string())
    }

    pub fn icon_path(&self, theme: &str) -> Option<PathBuf> {
        if self.id == SETTINGS_ID || self.id == FINDER_ID {
            return Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(if self.id == FINDER_ID {
                    "../../icones/tahoe/Finder.png"
                } else {
                    "../../icones/tahoe/Settings.png"
                }),
            );
        }
        let icon = self.native.as_ref()?.icon()?;
        if let Some(file) = icon.downcast_ref::<gio::FileIcon>() {
            return file.file().path().filter(|p| p.is_file());
        }
        if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
            for name in themed.names() {
                if let Some(path) = freedesktop_icons::lookup(&name)
                    .with_size(64)
                    .with_theme(theme)
                    .with_cache()
                    .find()
                {
                    return Some(path);
                }
            }
        }
        None
    }
}

pub fn discover() -> Vec<Application> {
    let mut apps: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            Some(Application {
                id: app.id()?.to_string(),
                name: app.display_name().to_string(),
                description: app.description().map(|s| s.to_string()).unwrap_or_default(),
                executable: app.executable(),
                categories: app
                    .downcast_ref::<gio::DesktopAppInfo>()
                    .and_then(|desktop| desktop.categories())
                    .map(|value| {
                        value
                            .split(';')
                            .filter(|category| !category.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                native: Some(app),
            })
        })
        .collect();
    apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
    apps
}

pub fn initial_pins(apps: &[Application]) -> Vec<String> {
    let groups: &[&[&str]] = &[
        &[
            FINDER_ID,
            "dde-file-manager.desktop",
            "org.gnome.Nautilus.desktop",
            "org.kde.dolphin.desktop",
            "thunar.desktop",
        ],
        &[
            "scale-browser.desktop",
            "google-chrome.desktop",
            "firefox.desktop",
            "chromium.desktop",
        ],
        &[
            "deepin-terminal.desktop",
            "org.gnome.Terminal.desktop",
            "org.kde.konsole.desktop",
            "xfce4-terminal.desktop",
        ],
        &[
            "deepin-editor.desktop",
            "org.gnome.TextEditor.desktop",
            "org.kde.kate.desktop",
            "code.desktop",
        ],
        &[
            "deepin-calculator.desktop",
            "org.gnome.Calculator.desktop",
            "org.kde.kcalc.desktop",
        ],
        &[
            SETTINGS_ID,
            "org.deepin.dde.control-center.desktop",
            "dde-control-center.desktop",
            "gnome-control-center.desktop",
            "systemsettings.desktop",
        ],
    ];
    let mut pins = Vec::new();
    for group in groups {
        if let Some(id) = group
            .iter()
            .find(|id| apps.iter().any(|app| app.id == **id))
        {
            pins.push((*id).to_string());
        }
    }
    for app in apps {
        if pins.len() >= 6 {
            break;
        }
        if !pins.contains(&app.id) {
            pins.push(app.id.clone());
        }
    }
    pins
}

pub fn icon_theme() -> String {
    // Respect the active user's GTK theme where it is recorded. Fall back to
    // installed themes, without modifying any desktop settings.
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
    if let Some(config) = config {
        if let Ok(text) = std::fs::read_to_string(config.join("gtk-3.0/settings.ini")) {
            for line in text.lines() {
                if let Some((key, value)) = line.split_once('=') {
                    if key.trim() == "gtk-icon-theme-name" && !value.trim().is_empty() {
                        return value.trim().to_owned();
                    }
                }
            }
        }
    }
    ["bloom", "Papirus", "Adwaita", "hicolor"]
        .into_iter()
        .find(|name| PathBuf::from("/usr/share/icons").join(name).is_dir())
        .unwrap_or("hicolor")
        .to_string()
}

/// Same category order as shell/src/launchpad.rs::CATS, localized for this UI.
pub const APP_CATEGORIES: [&str; 9] = [
    "全部",
    "生产力",
    "创意",
    "实用工具",
    "开发",
    "娱乐",
    "社交",
    "游戏",
    "其他",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum AppCategory {
    Productivity = 1,
    Creativity,
    Utilities,
    Development,
    Entertainment,
    Social,
    Games,
    Other,
}

impl AppCategory {
    pub const ALL: [Self; 8] = [
        Self::Productivity,
        Self::Creativity,
        Self::Utilities,
        Self::Development,
        Self::Entertainment,
        Self::Social,
        Self::Games,
        Self::Other,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        APP_CATEGORIES[self.index()]
    }

    fn from_index(index: usize) -> Self {
        Self::ALL
            .get(index.wrapping_sub(1))
            .copied()
            .unwrap_or(Self::Other)
    }
}

/// Linux supplies explicit XDG categories. Map these onto WacOS's existing
/// category groups, then use its original name heuristic only for missing or
/// unrecognized metadata. Development takes precedence over generic Utility.
pub fn category_for(name: &str, categories: &[String]) -> usize {
    let groups: &[(usize, &[&str])] = &[
        (
            1,
            &[
                "Office",
                "WebBrowser",
                "Email",
                "Calendar",
                "ContactManagement",
                "ProjectManagement",
            ],
        ),
        (
            2,
            &["Graphics", "AudioVideoEditing", "AudioVideoProduction"],
        ),
        (4, &["Development"]),
        (7, &["Game"]),
        (
            6,
            &[
                "Chat",
                "InstantMessaging",
                "Telephony",
                "IRCClient",
                "VideoConference",
            ],
        ),
        (5, &["AudioVideo", "Audio", "Video", "Player"]),
        (
            3,
            &[
                "Utility",
                "System",
                "Settings",
                "Accessibility",
                "FileManager",
                "TerminalEmulator",
            ],
        ),
    ];
    for &(category, names) in groups {
        if categories
            .iter()
            .any(|entry| names.contains(&entry.as_str()))
        {
            return category;
        }
    }
    let folded = format!(" {} ", name.to_lowercase());
    for (category, words) in WORDS.iter().enumerate().skip(1) {
        if words.iter().any(|word| folded.contains(word)) {
            return category;
        }
    }
    APP_CATEGORIES.len() - 1
}

// Exact fallback keyword table from shell/src/launchpad.rs::category_of.
// Original WacOS repository LICENSE applies.
const WORDS: [&[&str]; 8] = [
    &[],
    &[
        "word",
        "excel",
        "powerpoint",
        "outlook",
        "onenote",
        "office",
        "teams",
        "notion",
        "notas",
        "notes",
        "calendário",
        "calendar",
        "mail",
        "acrobat",
        "pdf",
        "to do",
        "todo",
        "zoom",
        "chrome",
        "edge",
        "firefox",
        "opera",
        "brave",
        "vivaldi",
        "navegador",
    ],
    &[
        "photoshop",
        "illustrator",
        "premiere",
        "after effects",
        "lightroom",
        "blender",
        "gimp",
        "krita",
        "paint",
        "ableton",
        " live ",
        "fl studio",
        "audacity",
        " obs",
        "davinci",
        "figma",
        "canva",
        "capcut",
        "reaper",
        "fotos",
        "photos",
        "câmera",
        "camera",
        "clipchamp",
        "cubase",
        "studio one",
        "inkscape",
        "affinity",
        "vegas",
        "sony",
        "izotope",
        "native instruments",
        "serum",
        "splice",
    ],
    &[
        "terminal",
        "powershell",
        "prompt",
        "calculadora",
        "calculator",
        "monitor",
        "gerenciador",
        "ajustes",
        "settings",
        "configura",
        "painel de controle",
        "control panel",
        "7-zip",
        "winrar",
        "finder",
        "bloco de notas",
        "notepad",
        "ferrament",
        "tool",
        "captura",
        "snipping",
        "relógio",
        "clock",
        "defender",
        "segurança",
        "update",
        "driver",
        "nvidia",
        "amd ",
        "intel",
        "realtek",
        "logitech",
        "bluetooth",
        "disco",
        "backup",
        "onedrive",
        "dropbox",
        "google drive",
        "vpn",
        "utilit",
        "mapa de caracteres",
        "lupa",
        "teclado",
    ],
    &[
        "visual studio",
        "vs code",
        " code",
        "git",
        "python",
        "node",
        "android studio",
        "intellij",
        "pycharm",
        "docker",
        "wsl",
        "ubuntu",
        "claude",
        "cursor",
        "postman",
        "sql",
        "unity",
        "unreal",
        "godot",
        "java",
        "developer",
        "sdk",
    ],
    &[
        "spotify",
        "netflix",
        "prime video",
        "youtube",
        "vlc",
        "música",
        "music",
        " tv",
        "filmes",
        "movies",
        "media player",
        "twitch",
        "deezer",
        "disney",
        "plex",
        "kindle",
        "podcast",
    ],
    &[
        "discord",
        "whatsapp",
        "telegram",
        "instagram",
        "facebook",
        "messenger",
        "twitter",
        " x ",
        "signal",
        "skype",
        "slack",
        "reddit",
    ],
    &[
        "steam",
        "epic games",
        "xbox",
        "game",
        "jogo",
        "minecraft",
        "roblox",
        "battle.net",
        "riot",
        "valorant",
        "league of",
        "ea app",
        "ubisoft",
        "gog",
        "solitaire",
        "paciência",
        "fortnite",
    ],
];

#[cfg(test)]
mod category_tests {
    use super::*;

    #[test]
    fn desktop_metadata_maps_to_original_groups() {
        for (metadata, expected) in [
            (vec!["Office"], 1),
            (vec!["Graphics"], 2),
            (vec!["System", "TerminalEmulator"], 3),
            (vec!["Utility", "TextEditor", "Development"], 4),
            (vec!["AudioVideo", "Player"], 5),
            (vec!["Network", "InstantMessaging"], 6),
            (vec!["Game"], 7),
        ] {
            let categories = metadata.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(category_for("Unbranded application", &categories), expected);
        }
    }

    #[test]
    fn absent_categories_use_original_name_rules() {
        assert_eq!(category_for("Firefox", &[]), 1);
        assert_eq!(category_for("Blender", &[]), 2);
        assert_eq!(category_for("Terminal", &[]), 3);
        assert_eq!(category_for("Visual Studio Code", &[]), 4);
        assert_eq!(category_for("VLC", &[]), 5);
        assert_eq!(category_for("Telegram", &[]), 6);
        assert_eq!(category_for("Steam", &[]), 7);
        assert_eq!(category_for("Unbranded application", &[]), 8);
    }
}
