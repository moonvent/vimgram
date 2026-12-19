use directories::ProjectDirs;
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub api_id: i32,
    pub api_hash: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Folder to start in, by name (e.g. "Личка"); the main list otherwise.
    #[serde(default)]
    pub folder: Option<String>,
    /// Show an icon in the tray (waybar's `tray` module).
    #[serde(default = "yes")]
    pub tray: bool,
    /// Closing the window keeps vimgram running in the tray.
    #[serde(default = "yes")]
    pub close_to_tray: bool,
    /// Media of incoming messages in private chats and groups up to this
    /// size (MB) is downloaded right away, so it is kept if deleted.
    #[serde(default = "default_prefetch_mb")]
    pub prefetch_mb: u32,
    /// Media of channel posts not opened for this many days is deleted
    /// (private chats and groups keep theirs); 0 turns this off.
    #[serde(default = "default_channel_media_days")]
    pub channel_media_days: u32,
    /// Moving through the chat list opens the selected chat beside it.
    #[serde(default)]
    pub open_on_select: bool,
    /// Where photos and videos open: over the whole window, or beside the
    /// chat (`s` in the viewer switches).
    #[serde(default)]
    pub viewer: ViewerMode,
    /// Size of message text; the rest of the window grows or shrinks
    /// along with it.
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    /// UI family. Defaults to Inter when installed, otherwise the system sans-serif.
    #[serde(default)]
    pub font: Option<String>,
    /// Times as 9:05 PM (`"12h"`) or 21:05 (`"24h"`).
    #[serde(default)]
    pub clock: Clock,
    /// Use a call microphone with this text in its name (any case).
    #[serde(default)]
    pub call_microphone: Option<String>,
    /// Use a call speaker with this text in its name (any case).
    #[serde(default)]
    pub call_speaker: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Clock {
    #[default]
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "12h")]
    H12,
}

/// 12-hour clock, set once from the config at startup.
static CLOCK_12H: AtomicBool = AtomicBool::new(false);

pub fn set_clock(clock: Clock) {
    CLOCK_12H.store(clock == Clock::H12, Ordering::Relaxed);
}

/// `strftime` format of hours and minutes on the configured clock.
pub fn hm() -> &'static str {
    if CLOCK_12H.load(Ordering::Relaxed) { "%-I:%M %p" } else { "%H:%M" }
}

/// Hours, minutes and seconds on the configured clock.
pub fn hms() -> &'static str {
    if CLOCK_12H.load(Ordering::Relaxed) { "%-I:%M:%S %p" } else { "%H:%M:%S" }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerMode {
    #[default]
    Full,
    Side,
}

fn default_theme() -> String {
    "Tokyo Night".into()
}

fn default_font_size() -> f32 {
    crate::view::TEXT
}

fn yes() -> bool {
    true
}

fn default_prefetch_mb() -> u32 {
    50
}

fn default_channel_media_days() -> u32 {
    1
}

pub fn dirs() -> ProjectDirs {
    ProjectDirs::from("", "", "vimgram").expect("could not determine home directory")
}

/// Bionic reading (`:bionic`) as last switched; off when never.
pub fn load_bionic() -> bool {
    bionic_path().exists()
}

pub fn save_bionic(on: bool) {
    let path = bionic_path();
    let _ = if on {
        path.parent().map(std::fs::create_dir_all);
        std::fs::write(path, "")
    } else {
        std::fs::remove_file(path)
    };
}

fn bionic_path() -> std::path::PathBuf {
    dirs().data_dir().join("bionic")
}

/// Chat sidebar visibility, enabled by default.
pub fn load_sidebar() -> bool {
    !sidebar_disabled_path().exists()
}

pub fn save_sidebar(enabled: bool) -> std::io::Result<()> {
    let path = sidebar_disabled_path();
    if enabled {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    } else {
        std::fs::create_dir_all(dirs().data_dir())?;
        std::fs::write(path, "")
    }
}

fn sidebar_disabled_path() -> std::path::PathBuf {
    dirs().data_dir().join("sidebar-disabled")
}

/// Where files downloaded from messages go: ~/Downloads.
pub fn download_dir() -> std::path::PathBuf {
    let dirs = directories::UserDirs::new();
    dirs.as_ref()
        .and_then(|d| d.download_dir().map(|p| p.to_path_buf()))
        .or_else(|| dirs.as_ref().map(|d| d.home_dir().join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
}

/// The path with the home directory as `~`, to show.
pub fn tilde(path: &std::path::Path) -> String {
    match directories::UserDirs::new().and_then(|d| path.strip_prefix(d.home_dir()).ok().map(|p| p.to_path_buf())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Write `key = value` (`value` already TOML) into config.toml, in place of
/// the line that sets it, so it holds after a restart.
pub fn save_setting(key: &str, value: &str) -> Result<(), String> {
    let path = dirs().config_dir().join("config.toml");
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::write(&path, set_line(&raw, key, value)).map_err(|e| format!("{}: {e}", path.display()))
}

/// `raw` with top-level `key` set to `value`: its line replaced, or a new
/// line after the other top-level ones (before the first `[table]`).
fn set_line(raw: &str, key: &str, value: &str) -> String {
    let line = format!("{key} = {value}");
    let mut lines: Vec<String> = raw.lines().map(str::to_owned).collect();
    let top = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let sets = |l: &str| l.trim_start().strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('='));
    match lines[..top].iter().position(|l| sets(l)) {
        Some(at) => lines[at] = line,
        None => {
            // After the last top-level setting, not after the blank lines before a table.
            let at = lines[..top].iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
            lines.insert(at, line);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let path = dirs().config_dir().join("config.toml");
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_replaces_its_line_or_joins_the_top_ones() {
        let raw = "# creds\nfont_size = 20\nfonts_dir = \"x\"\n\n[archive]\nfont = 1\n";
        assert_eq!(set_line(raw, "font_size", "22"), "# creds\nfont_size = 22\nfonts_dir = \"x\"\n\n[archive]\nfont = 1\n");
        assert_eq!(
            set_line(raw, "font", "\"OpenDyslexic\""),
            "# creds\nfont_size = 20\nfonts_dir = \"x\"\nfont = \"OpenDyslexic\"\n\n[archive]\nfont = 1\n"
        );
        assert_eq!(set_line("", "font", "\"A\""), "font = \"A\"\n");
        // A commented-out line stays as it is.
        assert_eq!(set_line("# font = \"B\"\n", "font", "\"A\""), "# font = \"B\"\nfont = \"A\"\n");
        let set = set_line(raw, "font", "\"A\"");
        assert!(toml::from_str::<toml::Table>(&set).is_ok());
    }

    #[test]
    fn clock_from_config() {
        let parse = |extra: &str| toml::from_str::<Config>(&format!("api_id = 1\napi_hash = \"x\"\n{extra}")).unwrap().clock;
        assert_eq!(parse(""), Clock::H24);
        assert_eq!(parse("clock = \"12h\""), Clock::H12);
        assert_eq!(parse("clock = \"24h\""), Clock::H24);
    }

    #[test]
    fn channel_media_days_from_config() {
        let parse = |extra: &str| toml::from_str::<Config>(&format!("api_id = 1\napi_hash = \"x\"\n{extra}")).unwrap().channel_media_days;
        assert_eq!(parse(""), 1);
        assert_eq!(parse("channel_media_days = 0"), 0);
        assert_eq!(parse("channel_media_days = 3"), 3);
    }
}
