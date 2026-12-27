use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntervalUnit {
    Seconds,
    Minutes,
    Hours,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum LatencyMode {
    Off,
    Dynamic,
    Fixed,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopupMode {
    Always,
    WhenMinimized,
    Never,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartupMode {
    EmptyProbes,
    MultiInput,
    Favorite,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Theme {
    pub name: String,
    pub description: String,
    pub builtin: bool,
    /// (background, foreground) per status, RGBA.
    pub inactive: ([u8; 4], [u8; 4]),
    pub up: ([u8; 4], [u8; 4]),
    pub down: ([u8; 4], [u8; 4]),
    pub slow: ([u8; 4], [u8; 4]),
    pub indeterminate: ([u8; 4], [u8; 4]),
    pub error: ([u8; 4], [u8; 4]),
    pub comment: ([u8; 4], [u8; 4]),
    pub window_bg: [u8; 4],
    pub dark_ui: bool,
}

const fn c(r: u8, g: u8, b: u8) -> [u8; 4] {
    [r, g, b, 255]
}

impl Theme {
    pub fn builtins() -> Vec<Theme> {
        vec![
            Theme {
                name: "Default".into(),
                description: "Light window, bright status colors".into(),
                builtin: true,
                inactive: (c(0xe4, 0xe7, 0xeb), c(0x40, 0x46, 0x4f)),
                up: (c(0x2e, 0xa0, 0x43), c(0xff, 0xff, 0xff)),
                down: (c(0xd9, 0x36, 0x36), c(0xff, 0xff, 0xff)),
                slow: (c(0xe8, 0xc2, 0x2e), c(0x2b, 0x22, 0x00)),
                indeterminate: (c(0xf0, 0x8c, 0x1a), c(0xff, 0xff, 0xff)),
                error: (c(0xf0, 0x8c, 0x1a), c(0xff, 0xff, 0xff)),
                comment: (c(0xcf, 0xd6, 0xde), c(0x2a, 0x30, 0x38)),
                window_bg: c(0xf4, 0xf5, 0xf7),
                dark_ui: false,
            },
            Theme {
                name: "Dark".into(),
                description: "Dark window, muted status colors".into(),
                builtin: true,
                inactive: (c(0x33, 0x37, 0x3d), c(0xb8, 0xbe, 0xc6)),
                up: (c(0x1e, 0x6b, 0x34), c(0xe6, 0xff, 0xea)),
                down: (c(0x8f, 0x22, 0x26), c(0xff, 0xe6, 0xe6)),
                slow: (c(0x86, 0x6c, 0x12), c(0xff, 0xf6, 0xd6)),
                indeterminate: (c(0x99, 0x55, 0x10), c(0xff, 0xef, 0xdd)),
                error: (c(0x99, 0x55, 0x10), c(0xff, 0xef, 0xdd)),
                comment: (c(0x26, 0x2a, 0x30), c(0xd0, 0xd5, 0xdc)),
                window_bg: c(0x1b, 0x1d, 0x21),
                dark_ui: true,
            },
            Theme {
                name: "High contrast".into(),
                description: "Black window, saturated colors".into(),
                builtin: true,
                inactive: (c(0x20, 0x20, 0x20), c(0xff, 0xff, 0xff)),
                up: (c(0x00, 0xc8, 0x3c), c(0x00, 0x00, 0x00)),
                down: (c(0xff, 0x1e, 0x1e), c(0xff, 0xff, 0xff)),
                slow: (c(0xff, 0xea, 0x00), c(0x00, 0x00, 0x00)),
                indeterminate: (c(0xff, 0x8c, 0x00), c(0x00, 0x00, 0x00)),
                error: (c(0xff, 0x8c, 0x00), c(0x00, 0x00, 0x00)),
                comment: (c(0x00, 0x00, 0x00), c(0xff, 0xff, 0xff)),
                window_bg: c(0x00, 0x00, 0x00),
                dark_ui: true,
            },
        ]
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Favorite {
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub hosts: Vec<String>,
    pub columns: usize,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    // Monitoring
    pub ping_interval: u32,
    pub interval_unit: IntervalUnit,
    pub ping_timeout: u32,
    pub down_after: u32,
    pub latency_mode: LatencyMode,
    pub latency_threshold_ms: u32,
    pub slow_after: u32,
    // Advanced
    pub ttl: u32,
    pub data_size: usize,
    pub use_custom_data: bool,
    pub custom_data: String,
    pub dont_fragment: bool,
    // Popups
    pub popup_mode: PopupMode,
    pub popup_auto_close: bool,
    pub popup_close_secs: u32,
    // Email
    pub email_enabled: bool,
    pub smtp_server: String,
    pub smtp_port: u16,
    pub smtp_starttls: bool,
    pub smtp_user: String,
    pub smtp_password: String,
    pub email_from: String,
    pub email_to: String,
    // Sounds
    pub sound_down: bool,
    pub sound_down_file: String,
    pub sound_up: bool,
    pub sound_up_file: String,
    // Logging
    pub log_output: bool,
    pub log_status: bool,
    pub log_folder: String,
    // Window
    pub always_on_top: bool,
    // Startup
    pub startup_mode: StartupMode,
    pub startup_probes: usize,
    pub startup_columns: usize,
    pub startup_favorite: String,
    pub start_minimized: bool,
    pub remember_size: bool,
    pub width: f32,
    pub height: f32,
    // Appearance
    pub theme: String,
    pub themes: Vec<Theme>,
    pub probe_spacing: f32,
    // Data
    pub favorites: Vec<Favorite>,
    pub aliases: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            ping_interval: 2,
            interval_unit: IntervalUnit::Seconds,
            ping_timeout: 2,
            down_after: 2,
            latency_mode: LatencyMode::Off,
            latency_threshold_ms: 100,
            slow_after: 2,
            ttl: 128,
            data_size: 32,
            use_custom_data: false,
            custom_data: String::new(),
            dont_fragment: false,
            popup_mode: PopupMode::Always,
            popup_auto_close: true,
            popup_close_secs: 10,
            email_enabled: false,
            smtp_server: String::new(),
            smtp_port: 587,
            smtp_starttls: true,
            smtp_user: String::new(),
            smtp_password: String::new(),
            email_from: String::new(),
            email_to: String::new(),
            sound_down: false,
            sound_down_file: String::new(),
            sound_up: false,
            sound_up_file: String::new(),
            log_output: false,
            log_status: false,
            log_folder: dirs::document_dir()
                .or_else(dirs::home_dir)
                .map(|p| p.join("PingWall logs").to_string_lossy().into_owned())
                .unwrap_or_default(),
            always_on_top: false,
            startup_mode: StartupMode::EmptyProbes,
            startup_probes: 2,
            startup_columns: 2,
            startup_favorite: String::new(),
            start_minimized: false,
            remember_size: false,
            width: 800.0,
            height: 400.0,
            theme: "Default".into(),
            themes: Theme::builtins(),
            probe_spacing: 2.0,
            favorites: Vec::new(),
            aliases: BTreeMap::new(),
        }
    }
}

/// Write a file that only the owner can read. The config can hold an SMTP
/// password, so the mode is set before any content is written.
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // `mode` only applies to new files: also tighten an existing one.
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(data)
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("pingwall")
            .join("config.json")
    }

    pub fn load() -> Config {
        let mut cfg: Config = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // Always refresh the built-in themes, keep user themes.
        cfg.themes.retain(|t| !t.builtin);
        let mut all = Theme::builtins();
        all.append(&mut cfg.themes);
        cfg.themes = all;
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        write_private(&p, serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())
    }

    pub fn interval_secs(&self) -> u64 {
        let mult = match self.interval_unit {
            IntervalUnit::Seconds => 1,
            IntervalUnit::Minutes => 60,
            IntervalUnit::Hours => 3600,
        };
        (self.ping_interval.max(1) as u64 * mult).min(86_400)
    }

    pub fn payload(&self) -> Vec<u8> {
        if self.use_custom_data {
            self.custom_data.as_bytes().to_vec()
        } else {
            // Same pattern as Windows ping: "abcdefghijklmnopqrstuvwabcdefghi..."
            (0..self.data_size.min(65500))
                .map(|i| b'a' + (i % 23) as u8)
                .collect()
        }
    }

    pub fn theme(&self) -> &Theme {
        self.themes
            .iter()
            .find(|t| t.name == self.theme)
            .unwrap_or(&self.themes[0])
    }

    pub fn alias_for(&self, host: &str) -> Option<&String> {
        self.aliases.get(&host.trim().to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::write_private;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn write_private_is_owner_only() {
        let dir = std::env::temp_dir().join(format!("pingwall-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        let new = dir.join("new.json");
        write_private(&new, b"secret").unwrap();
        assert_eq!(mode(&new), 0o600);

        let old = dir.join("old.json");
        std::fs::write(&old, "previous, longer content").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&old, b"secret").unwrap();
        assert_eq!(mode(&old), 0o600);
        assert_eq!(std::fs::read(&old).unwrap(), b"secret");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
