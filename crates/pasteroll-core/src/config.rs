//! The user's config file (`config.toml`).
//!
//! Strict on purpose: an unknown key or a wrong type is an error with a line the user can fix,
//! never silently ignored (a typo in `max_clips` must not leave you with a different limit than you
//! think). Editing through [`set_value`] keeps the user's comments and layout.

use crate::limits::{Limits, GB, MB};
use toml_edit::{value, Array, DocumentMut, Item, Table};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomFilter {
    pub name: String,
    /// Lower-case, without the dot.
    pub extensions: Vec<String>,
}

/// The key that, held while clicking the desktop or a window with an image chosen, opens the
/// Advanced Image Paste window instead of saving or pasting the picture at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickModifier {
    Ctrl,
    Shift,
    Alt,
}

impl ClickModifier {
    pub const ALL: [ClickModifier; 3] = [ClickModifier::Ctrl, ClickModifier::Shift, ClickModifier::Alt];

    pub fn label(self) -> &'static str {
        match self {
            ClickModifier::Ctrl => "Ctrl",
            ClickModifier::Shift => "Shift",
            ClickModifier::Alt => "Alt",
        }
    }

    pub fn parse(text: &str) -> Option<ClickModifier> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(ClickModifier::Ctrl),
            "shift" => Some(ClickModifier::Shift),
            "alt" => Some(ClickModifier::Alt),
            _ => None,
        }
    }
}

/// How the carousel looks. Every feature, the recording, the limits and the stored history are the
/// same in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiMode {
    /// Everything on show: clip list, search bar, filter button, buttons on the card.
    #[default]
    Complete,
    /// Only the current clip, in a smaller window. The search bar and filter menu appear while
    /// they are used; the rest is reached by keyboard (Ctrl+E, Ctrl+F, Delete, Ctrl+Z...).
    NoBloat,
}

impl UiMode {
    pub const ALL: [UiMode; 2] = [UiMode::Complete, UiMode::NoBloat];

    /// The name shown in menus and settings windows.
    pub fn label(self) -> &'static str {
        match self {
            UiMode::Complete => "Complete",
            UiMode::NoBloat => "No Bloat",
        }
    }

    /// The value written to `config.toml`.
    pub fn key(self) -> &'static str {
        match self {
            UiMode::Complete => "complete",
            UiMode::NoBloat => "no-bloat",
        }
    }

    /// Case, spaces, `-` and `_` do not matter: "No Bloat", "no_bloat" and "nobloat" are one mode.
    pub fn parse(text: &str) -> Option<UiMode> {
        let flat: String = text
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match flat.as_str() {
            "complete" => Some(UiMode::Complete),
            "nobloat" => Some(UiMode::NoBloat),
            _ => None,
        }
    }
}

/// The rolls and the shortcut that saves a clip: which computed rolls are in the rotation and
/// which keys roll the carousel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollSettings {
    /// The built-in LEFT and RIGHT rolls are in the rotation (to the left and right of Main). They
    /// can be hidden, never deleted; clips in a hidden one stay in it.
    pub left: bool,
    pub right: bool,
    /// The "Most used" roll is in the rotation.
    pub most_used: bool,
    /// The "Images" roll is in the rotation.
    pub images: bool,
    /// Rolls to the previous roll while the carousel is open (`None`: no key).
    pub left_key: Option<crate::bindings::Combo>,
    /// Rolls to the next roll.
    pub right_key: Option<crate::bindings::Combo>,
    /// Saves the clip shown as a file. Ctrl+S by default; empty disables the shortcut.
    pub save_key: Option<crate::bindings::Combo>,
    /// What a click of a tilt wheel to the left does, and to the right.
    pub tilt_left: crate::bindings::TiltAction,
    pub tilt_right: crate::bindings::TiltAction,
}

impl Default for RollSettings {
    fn default() -> Self {
        use crate::bindings::{Combo, ComboKey, TiltAction};
        RollSettings {
            left: true,
            right: true,
            most_used: false,
            images: false,
            left_key: Some(Combo { ctrl: true, alt: false, shift: false, key: ComboKey::Left }),
            right_key: Some(Combo { ctrl: true, alt: false, shift: false, key: ComboKey::Right }),
            save_key: Some(Combo { ctrl: true, alt: false, shift: false, key: ComboKey::Char('s') }),
            tilt_left: TiltAction::RollLeft,
            tilt_right: TiltAction::RollRight,
        }
    }
}

/// Consent version for `[brain]`. Version 2 requires explicit sharing (an empty default roll
/// allowlist and opt-in temporary handoffs or explicitly confirmed legacy rolls). Unversioned
/// configs (`consent_version < 2`) from earlier betas pause access until confirmed.
pub const BRAIN_CONSENT_VERSION: u32 = 2;

/// Local agent access settings for the read-only MCP server (`pasteroll mcp`).
/// The server has no tool that writes, copies, pastes or deletes anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainSettings {
    /// Master switch. Off until the person turns it on; enabling alone grants zero clips.
    pub enabled: bool,
    /// Versioned consent level. `BRAIN_CONSENT_VERSION` (2) is confirmed; `< 2` with prior
    /// enabled/rolls settings pauses access until reviewed and explicitly confirmed.
    pub consent_version: u32,
    /// Legacy compatibility roll allowlist: empty by default.
    pub rolls: Vec<String>,
    /// Most clips one call may return (the server also caps each call's own `limit`).
    pub max_clips: usize,
    /// Recognized text from local image OCR may be returned when permitted. Off by default.
    pub include_ocr: bool,
    /// Pictures may be returned as MCP image content when permitted. Off by default: they are the
    /// easiest way to leak something a person did not mean to share.
    pub include_images: bool,
    /// Full file paths may be returned (otherwise file names only). Off by default.
    pub include_paths: bool,
    /// Source application name may be returned as metadata. Off by default.
    pub include_source_app: bool,
    /// Longest text of one clip, in characters (the rest is cut and marked).
    pub max_clip_chars: usize,
    /// Largest picture the server returns, in kilobytes.
    pub max_image_kb: usize,
    /// Total text character budget across one MCP tool response.
    pub max_response_chars: usize,
    /// Default expiry in minutes for a temporary handoff.
    pub handoff_minutes: u32,
    /// Local credential/secret protection. Withholds suspicious content by default before matching.
    pub redact_secrets: bool,
    /// Optional Windows hotkey for the accessible shared-items search window.
    pub search_window_key: Option<crate::bindings::Combo>,
}

/// The range `max_clips` may take.
pub const BRAIN_CLIPS_MIN: usize = 1;
pub const BRAIN_CLIPS_MAX: usize = 500;
/// The range `max_clip_chars` may take.
pub const BRAIN_CHARS_MIN: usize = 1_000;
pub const BRAIN_CHARS_MAX: usize = 1_000_000;
/// The range `max_image_kb` may take.
pub const BRAIN_IMAGE_KB_MIN: usize = 64;
pub const BRAIN_IMAGE_KB_MAX: usize = 16_384;
/// The range `max_response_chars` may take.
pub const BRAIN_RESPONSE_CHARS_MIN: usize = 2_000;
pub const BRAIN_RESPONSE_CHARS_MAX: usize = 2_000_000;
/// The range `handoff_minutes` may take.
pub const BRAIN_HANDOFF_MINUTES_MIN: u32 = 1;
pub const BRAIN_HANDOFF_MINUTES_MAX: u32 = 1_440;

impl BrainSettings {
    /// True when an upgraded config has an unversioned `[brain]` table whose old choices cannot be
    /// distinguished from earlier defaults (which preselected Main). Access must pause until the
    /// person reviews and explicitly confirms or clears legacy rolls.
    pub fn legacy_consent_pending(&self) -> bool {
        self.consent_version < BRAIN_CONSENT_VERSION && (self.enabled || !self.rolls.is_empty())
    }
}

impl Default for BrainSettings {
    fn default() -> Self {
        BrainSettings {
            enabled: false,
            consent_version: BRAIN_CONSENT_VERSION,
            rolls: Vec::new(),
            max_clips: 20,
            include_ocr: false,
            include_images: false,
            include_paths: false,
            include_source_app: false,
            max_clip_chars: 20_000,
            max_image_kb: 1_024,
            max_response_chars: 60_000,
            handoff_minutes: 30,
            redact_secrets: true,
            search_window_key: None,
        }
    }
}

/// Whether Pasteroll may look for a newer version on the internet. This is the only thing in the
/// program that ever makes a network request, so nothing happens until the person says yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateCheck {
    /// Not decided yet: no request is made, and the person is asked once.
    #[default]
    Ask,
    /// Once a day, ask GitHub whether a newer version exists and say so. Nothing is downloaded.
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub limits: Limits,
    /// Executable names (lower-case) whose copies are never recorded.
    pub image_ocr: bool,
    pub exclude_apps: Vec<String>,
    /// Capture is paused: nothing new is recorded.
    pub paused: bool,
    pub custom_filters: Vec<CustomFilter>,
    /// Ask for a second Enter before pasting text with line breaks into a terminal.
    pub warn_multiline_in_terminals: bool,
    /// Extra executable names (lower-case) to treat as terminals, besides the built-in list.
    pub terminal_apps: Vec<String>,
    /// Size of the carousel as a percentage of its normal size.
    pub size_percent: u32,
    /// Hold this while clicking where an image should go, to edit it before it is saved or pasted.
    pub advanced_image_modifier: ClickModifier,
    /// The folder Paste Path and the image editor save pictures into. Empty: the Desktop.
    pub image_folder: String,
    /// Which interface the carousel shows.
    pub mode: UiMode,
    /// Whether to look for a newer version (see [`UpdateCheck`]).
    pub updates: UpdateCheck,
    /// The rolls' settings.
    pub rolls: RollSettings,
    /// What the local MCP server may show a coding agent.
    pub brain: BrainSettings,
}

/// The range the carousel size may take, in percent.
pub const SIZE_MIN: u32 = 50;
pub const SIZE_DEFAULT: u32 = 100;
pub const SIZE_MAX: u32 = 200;

impl Default for Config {
    fn default() -> Self {
        Config {
            limits: Limits::default(),
            image_ocr: true,
            exclude_apps: Vec::new(),
            paused: false,
            custom_filters: Vec::new(),
            warn_multiline_in_terminals: true,
            terminal_apps: Vec::new(),
            size_percent: SIZE_DEFAULT,
            advanced_image_modifier: ClickModifier::Ctrl,
            image_folder: String::new(),
            mode: UiMode::Complete,
            updates: UpdateCheck::Ask,
            rolls: RollSettings::default(),
            brain: BrainSettings::default(),
        }
    }
}

pub const TEMPLATE: &str = r#"# Pasteroll configuration. Lines starting with # are comments.

[limits]
# Whichever limit is reached first removes the oldest clips that are not favorites. Favorites are never removed
# automatically and do not count toward these limits.
max_clips = 1000          # 1 .. 1,000,000   (a settings window offers up to 100,000)
max_total_mb = 1024       # 1 MB .. 100,000 MB (a settings window offers up to 10 GB)
max_age_days = 90         # 1 .. 36500, or "never"
max_clip_mb = 64          # 1 .. 64: the largest single clip that is recorded
max_pins = 200            # 0 .. 10,000

[capture]
paused = false
# Copies made in these programs are never recorded (executable names).
image_ocr = true
exclude_apps = []

[paste]
# Pasting text that contains line breaks into a terminal can run commands. With this on, the first
# Enter shows a warning and a second Enter pastes.
warn_multiline_in_terminals = true
# More programs to treat as terminals (the usual ones are built in).
terminal_apps = []
# Holding this key while clicking the desktop or any window with an image chosen opens the image
# editor (outline, resize, crop, shadow and more) instead of saving or pasting the picture right away.
# "ctrl", "shift" or "alt".
advanced_image_modifier = "ctrl"
# The folder the image editor and Paste Path save pictures into. "" means the Desktop. Settings has a
# Browse button for it.
image_folder = ""

[appearance]
# "complete" shows everything. "no-bloat" shows only the current clip: no list and no buttons on the
# card (search, filters and the other tools still work and appear when used). Switch it from the
# tray menu or Settings.
mode = "complete"
# Size of the carousel as a percentage of its normal size, 50 .. 200.
size = 100

[rolls]
# Rolls are separate collections of clips you roll through left and right (make them, and move
# clips into them with the right-click menu; Settings manages them). New copies always go to the
# main roll. LEFT and RIGHT are built in, to the left and the right of Main: hide them here (clips
# in a hidden one stay in it; they are never deleted). The other two add computed rolls.
left_roll = true
right_roll = true
most_used = false
images = false
# Keys that roll to the previous and the next roll while the carousel is open, such as "ctrl+left".
# They need Ctrl or Alt (or be an F key). "" for none.
roll_left_key = "ctrl+left"
roll_right_key = "ctrl+right"
# Save the clip shown as a text file, file list or PNG image. Ctrl+S by default; "" disables it.
save_key = "ctrl+s"
# What a click of a tilt wheel (a sideways wheel, or a scroll wheel that tilts) does while the carousel
# is open: "roll-left", "roll-right" or "none".
tilt_left = "roll-left"
tilt_right = "roll-right"

[brain]
# Local, read-only MCP server (`pasteroll mcp`) for coding agents.
# Off by default with nothing shared. Enabling alone grants zero clips.
# Share selected clips temporarily from Pasteroll ("Share with agent...") or manage settings in
# Settings -> Agent access. Legacy roll sharing is opt-in only (empty by default).
consent_version = 2
enabled = false
rolls = []
include_ocr = false
include_images = false
include_paths = false
include_source_app = false
max_clips = 20
max_clip_chars = 20000
max_image_kb = 1024
max_response_chars = 60000
handoff_minutes = 30
redact_secrets = true
search_window_key = ""

[updates]
# Pasteroll never uses the internet unless you allow it here. true: once a day it asks GitHub
# whether a newer version exists (GitHub sees your IP address and the version you run, nothing
# else) and tells you if there is one. It never downloads or installs anything. false: never.
# Left out: Windows asks you once.
# check_for_updates = false

# Add your own filters for the search dropdown, for example:
# [[filters]]
# name = "Design"
# extensions = ["psd", "ai", "sketch"]
"#;

fn int(item: &Item, key: &str) -> Result<u64, String> {
    match item.as_integer() {
        Some(n) if n >= 0 => Ok(n as u64),
        Some(_) => Err(format!("{key} must not be negative")),
        None => Err(format!("{key} must be a whole number")),
    }
}

/// The longest folder path accepted (Windows' long-path limit is 32,767; no real folder needs this).
const FOLDER_MAX: usize = 1024;

/// A folder path as written in the file: trimmed, no control characters, not absurdly long. Empty is
/// allowed and means the Desktop. Whether the folder exists is checked when a picture is saved.
pub fn clean_folder(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.chars().count() > FOLDER_MAX {
        return Err(format!("image_folder is longer than {FOLDER_MAX} characters"));
    }
    if t.chars().any(char::is_control) {
        return Err("image_folder must not contain control characters".into());
    }
    Ok(t.to_owned())
}

fn strings(item: &Item, key: &str) -> Result<Vec<String>, String> {
    let arr = item.as_array().ok_or_else(|| format!("{key} must be a list of strings"))?;
    arr.iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| format!("{key} must contain only strings")))
        .collect()
}

/// Parses and validates a config file. `Err` carries every problem found.
pub fn parse(text: &str) -> Result<Config, Vec<String>> {
    let doc: DocumentMut = text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?;
    let mut cfg = Config::default();
    let mut problems: Vec<String> = Vec::new();

    for (section, item) in doc.iter() {
        match section {
            "limits" => {
                let Some(t) = item.as_table() else {
                    problems.push("[limits] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    let r: Result<(), String> = (|| {
                        match k {
                            "max_clips" => cfg.limits.max_clips = int(v, k)?,
                            "max_total_mb" => cfg.limits.max_bytes = int(v, k)?.saturating_mul(MB),
                            "max_clip_mb" => cfg.limits.max_clip_bytes = int(v, k)?.saturating_mul(MB),
                            "max_pins" => cfg.limits.max_pins = int(v, k)?.min(u64::from(u32::MAX)) as u32,
                            "max_age_days" => {
                                if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("never")) {
                                    cfg.limits.max_age_days = None;
                                } else {
                                    cfg.limits.max_age_days = Some(int(v, k)?.min(u64::from(u32::MAX)) as u32);
                                }
                            }
                            other => return Err(format!("unknown setting [limits] {other}")),
                        }
                        Ok(())
                    })();
                    if let Err(e) = r {
                        problems.push(e);
                    }
                }
            }
            "capture" => {
                let Some(t) = item.as_table() else {
                    problems.push("[capture] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    match k {
                        "paused" => match v.as_bool() {
                            Some(b) => cfg.paused = b,
                            None => problems.push("paused must be true or false".into()),
                        },
                        "image_ocr" => match v.as_bool() {
                            Some(enabled) => cfg.image_ocr = enabled,
                            None => problems.push("image_ocr must be true or false".into()),
                        },
                        "exclude_apps" => match strings(v, "exclude_apps") {
                            Ok(list) => {
                                cfg.exclude_apps = list.iter().map(|s| s.trim().to_ascii_lowercase()).collect()
                            }
                            Err(e) => problems.push(e),
                        },
                        other => problems.push(format!("unknown setting [capture] {other}")),
                    }
                }
            }
            "paste" => {
                let Some(t) = item.as_table() else {
                    problems.push("[paste] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    match k {
                        "warn_multiline_in_terminals" => match v.as_bool() {
                            Some(b) => cfg.warn_multiline_in_terminals = b,
                            None => problems.push("warn_multiline_in_terminals must be true or false".into()),
                        },
                        "advanced_image_modifier" => match v.as_str().and_then(ClickModifier::parse) {
                            Some(m) => cfg.advanced_image_modifier = m,
                            None => problems.push("advanced_image_modifier must be \"ctrl\", \"shift\" or \"alt\"".into()),
                        },
                        "terminal_apps" => match strings(v, "terminal_apps") {
                            Ok(list) => {
                                cfg.terminal_apps = list.iter().map(|s| s.trim().to_ascii_lowercase()).collect()
                            }
                            Err(e) => problems.push(e),
                        },
                        "image_folder" => match v.as_str().map(clean_folder) {
                            Some(Ok(f)) => cfg.image_folder = f,
                            Some(Err(e)) => problems.push(e),
                            None => problems.push("image_folder must be text (a folder path, or \"\" for the Desktop)".into()),
                        },
                        other => problems.push(format!("unknown setting [paste] {other}")),
                    }
                }
            }
            "filters" => {
                let Some(arr) = item.as_array_of_tables() else {
                    problems.push("filters must be written as [[filters]] entries".into());
                    continue;
                };
                for (i, t) in arr.iter().enumerate() {
                    let name = t.get("name").and_then(Item::as_str).map(str::trim).unwrap_or("");
                    if name.is_empty() {
                        problems.push(format!("[[filters]] #{} needs a name", i + 1));
                        continue;
                    }
                    let exts = match t.get("extensions") {
                        Some(v) => match strings(v, "extensions") {
                            Ok(l) => l,
                            Err(e) => {
                                problems.push(format!("filter {name}: {e}"));
                                continue;
                            }
                        },
                        None => Vec::new(),
                    };
                    for (k, _) in t.iter() {
                        if k != "name" && k != "extensions" {
                            problems.push(format!("unknown setting in filter {name}: {k}"));
                        }
                    }
                    let extensions: Vec<String> = exts
                        .iter()
                        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                        .filter(|e| !e.is_empty())
                        .collect();
                    if extensions.is_empty() {
                        problems.push(format!("filter {name} needs at least one extension"));
                        continue;
                    }
                    cfg.custom_filters.push(CustomFilter { name: name.to_owned(), extensions });
                }
            }
            "appearance" => {
                let Some(t) = item.as_table() else {
                    problems.push("[appearance] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    match k {
                        "size" => {
                            // "auto" was written by an earlier version: it means the normal size
                            if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("auto")) {
                                cfg.size_percent = SIZE_DEFAULT;
                            } else {
                                match int(v, "size") {
                                    Ok(n) if (u64::from(SIZE_MIN)..=u64::from(SIZE_MAX)).contains(&n) => {
                                        cfg.size_percent = n as u32
                                    }
                                    Ok(_) => problems.push(format!("size must be {SIZE_MIN} .. {SIZE_MAX}")),
                                    Err(e) => problems.push(e),
                                }
                            }
                        }
                        "mode" => match v.as_str().and_then(UiMode::parse) {
                            Some(m) => cfg.mode = m,
                            None => problems.push("mode must be \"complete\" or \"no-bloat\"".into()),
                        },
                        other => problems.push(format!("unknown setting [appearance] {other}")),
                    }
                }
            }
            "rolls" => {
                let Some(t) = item.as_table() else {
                    problems.push("[rolls] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    let flag = |v: &Item, name: &str, problems: &mut Vec<String>| {
                        let b = v.as_bool();
                        if b.is_none() {
                            problems.push(format!("{name} must be true or false"));
                        }
                        b
                    };
                    match k {
                        "left_roll" => {
                            if let Some(b) = flag(v, k, &mut problems) {
                                cfg.rolls.left = b;
                            }
                        }
                        "right_roll" => {
                            if let Some(b) = flag(v, k, &mut problems) {
                                cfg.rolls.right = b;
                            }
                        }
                        "most_used" => {
                            if let Some(b) = flag(v, k, &mut problems) {
                                cfg.rolls.most_used = b;
                            }
                        }
                        "images" => {
                            if let Some(b) = flag(v, k, &mut problems) {
                                cfg.rolls.images = b;
                            }
                        }
                        "roll_left_key" | "roll_right_key" | "save_key" => match v.as_str().map(crate::bindings::parse_optional) {
                            Some(Ok(c)) => match k {
                                "roll_left_key" => cfg.rolls.left_key = c,
                                "roll_right_key" => cfg.rolls.right_key = c,
                                _ => cfg.rolls.save_key = c,
                            },
                            Some(Err(e)) => problems.push(format!("{k}: {e}")),
                            None => problems.push(format!("{k} must be text such as \"ctrl+s\", or \"\"")),
                        },
                        "tilt_left" | "tilt_right" => match v.as_str().and_then(crate::bindings::TiltAction::parse) {
                            Some(a) => {
                                if k == "tilt_left" {
                                    cfg.rolls.tilt_left = a;
                                } else {
                                    cfg.rolls.tilt_right = a;
                                }
                            }
                            None => problems.push(format!("{k} must be \"roll-left\", \"roll-right\" or \"none\"")),
                        },
                        other => problems.push(format!("unknown setting [rolls] {other}")),
                    }
                }
            }
            "brain" => {
                let Some(t) = item.as_table() else {
                    problems.push("[brain] must be a table".into());
                    continue;
                };
                let mut has_consent_version = false;
                for (k, v) in t.iter() {
                    match k {
                        "enabled" => match v.as_bool() {
                            Some(b) => cfg.brain.enabled = b,
                            None => problems.push("enabled must be true or false".into()),
                        },
                        "consent_version" => match int(v, k) {
                            Ok(n) if (1..=u64::from(BRAIN_CONSENT_VERSION)).contains(&n) => {
                                cfg.brain.consent_version = n as u32;
                                has_consent_version = true;
                            }
                            Ok(_) => problems.push(format!(
                                "consent_version must be 1 .. {BRAIN_CONSENT_VERSION}"
                            )),
                            Err(e) => problems.push(e),
                        },
                        "include_ocr" => match v.as_bool() {
                            Some(b) => cfg.brain.include_ocr = b,
                            None => problems.push("include_ocr must be true or false".into()),
                        },
                        "include_images" => match v.as_bool() {
                            Some(b) => cfg.brain.include_images = b,
                            None => problems.push("include_images must be true or false".into()),
                        },
                        "include_paths" => match v.as_bool() {
                            Some(b) => cfg.brain.include_paths = b,
                            None => problems.push("include_paths must be true or false".into()),
                        },
                        "include_source_app" => match v.as_bool() {
                            Some(b) => cfg.brain.include_source_app = b,
                            None => problems.push("include_source_app must be true or false".into()),
                        },
                        "redact_secrets" => match v.as_bool() {
                            Some(b) => cfg.brain.redact_secrets = b,
                            None => problems.push("redact_secrets must be true or false".into()),
                        },
                        "rolls" => match strings(v, "rolls") {
                            Ok(names) => {
                                let names: Vec<String> = names
                                    .iter()
                                    .map(|s| s.trim().to_owned())
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                if names.len() > 64 || names.iter().any(|n| n.chars().count() > 64) {
                                    problems.push("rolls may name at most 64 rolls of at most 64 characters".into());
                                } else {
                                    cfg.brain.rolls = names;
                                }
                            }
                            Err(e) => problems.push(e),
                        },
                        "max_clips" => match int(v, k) {
                            Ok(n) if (BRAIN_CLIPS_MIN as u64..=BRAIN_CLIPS_MAX as u64).contains(&n) => {
                                cfg.brain.max_clips = n as usize
                            }
                            Ok(_) => problems.push(format!("max_clips must be {BRAIN_CLIPS_MIN} .. {BRAIN_CLIPS_MAX}")),
                            Err(e) => problems.push(e),
                        },
                        "max_clip_chars" => match int(v, k) {
                            Ok(n) if (BRAIN_CHARS_MIN as u64..=BRAIN_CHARS_MAX as u64).contains(&n) => {
                                cfg.brain.max_clip_chars = n as usize
                            }
                            Ok(_) => problems.push(format!("max_clip_chars must be {BRAIN_CHARS_MIN} .. {BRAIN_CHARS_MAX}")),
                            Err(e) => problems.push(e),
                        },
                        "max_image_kb" => match int(v, k) {
                            Ok(n) if (BRAIN_IMAGE_KB_MIN as u64..=BRAIN_IMAGE_KB_MAX as u64).contains(&n) => {
                                cfg.brain.max_image_kb = n as usize
                            }
                            Ok(_) => problems.push(format!("max_image_kb must be {BRAIN_IMAGE_KB_MIN} .. {BRAIN_IMAGE_KB_MAX}")),
                            Err(e) => problems.push(e),
                        },
                        "max_response_chars" => match int(v, k) {
                            Ok(n)
                                if (BRAIN_RESPONSE_CHARS_MIN as u64..=BRAIN_RESPONSE_CHARS_MAX as u64)
                                    .contains(&n) =>
                            {
                                cfg.brain.max_response_chars = n as usize
                            }
                            Ok(_) => problems.push(format!(
                                "max_response_chars must be {BRAIN_RESPONSE_CHARS_MIN} .. {BRAIN_RESPONSE_CHARS_MAX}"
                            )),
                            Err(e) => problems.push(e),
                        },
                        "handoff_minutes" => match int(v, k) {
                            Ok(n)
                                if (u64::from(BRAIN_HANDOFF_MINUTES_MIN)
                                    ..=u64::from(BRAIN_HANDOFF_MINUTES_MAX))
                                    .contains(&n) =>
                            {
                                cfg.brain.handoff_minutes = n as u32
                            }
                            Ok(_) => problems.push(format!(
                                "handoff_minutes must be {BRAIN_HANDOFF_MINUTES_MIN} .. {BRAIN_HANDOFF_MINUTES_MAX}"
                            )),
                            Err(e) => problems.push(e),
                        },
                        "search_window_key" => match v.as_str().map(crate::bindings::parse_optional) {
                            Some(Ok(c)) => cfg.brain.search_window_key = c,
                            Some(Err(e)) => problems.push(format!("search_window_key: {e}")),
                            None => problems.push(
                                "search_window_key must be text such as \"ctrl+alt+p\", or \"\"".into(),
                            ),
                        },
                        other => problems.push(format!("unknown setting [brain] {other}")),
                    }
                }
                if !has_consent_version {
                    // An older config with a [brain] table and no consent_version may carry the
                    // legacy Main default: mark unversioned (0) so legacy_consent_pending() pauses
                    // access until the person confirms or clears it.
                    cfg.brain.consent_version = 0;
                }
            }
            "updates" => {
                let Some(t) = item.as_table() else {
                    problems.push("[updates] must be a table".into());
                    continue;
                };
                for (k, v) in t.iter() {
                    match k {
                        "check_for_updates" => match v.as_bool() {
                            Some(true) => cfg.updates = UpdateCheck::On,
                            Some(false) => cfg.updates = UpdateCheck::Off,
                            None => problems.push("check_for_updates must be true or false".into()),
                        },
                        other => problems.push(format!("unknown setting [updates] {other}")),
                    }
                }
            }
            other => problems.push(format!("unknown section [{other}]")),
        }
    }
    problems.extend(cfg.limits.problems());
    for (first, first_name, second, second_name) in [
        (cfg.rolls.left_key, "roll_left_key", cfg.rolls.right_key, "roll_right_key"),
        (cfg.rolls.left_key, "roll_left_key", cfg.rolls.save_key, "save_key"),
        (cfg.rolls.right_key, "roll_right_key", cfg.rolls.save_key, "save_key"),
    ] {
        if first.is_some() && first == second {
            problems.push(format!("{first_name} and {second_name} are the same key"));
        }
    }
    if problems.is_empty() {
        Ok(cfg)
    } else {
        Err(problems)
    }
}

/// Sets one setting in the file text, keeping comments and layout. `key` is `max_clips`,
/// `max_total_mb`, `max_age_days`, `max_clip_mb`, `max_pins`, `paused` (with or without its section
/// prefix). The result is validated before it is returned; on error nothing changes.
pub fn set_value(text: &str, key: &str, val: &str) -> Result<String, Vec<String>> {
    if let Some(key) = key.strip_prefix("brain.") {
        return set_brain_value(text, key, val);
    }
    let key = key
        .strip_prefix("limits.")
        .or_else(|| key.strip_prefix("capture."))
        .or_else(|| key.strip_prefix("paste."))
        .or_else(|| key.strip_prefix("appearance."))
        .or_else(|| key.strip_prefix("updates."))
        .or_else(|| key.strip_prefix("rolls."))
        .unwrap_or(key);
    let (section, item) = match key {
        "max_clips" | "max_total_mb" | "max_clip_mb" | "max_pins" => {
            let n: i64 = val
                .trim()
                .replace(',', "")
                .parse()
                .map_err(|_| vec![format!("{key} must be a whole number (got {val:?})")])?;
            ("limits", value(n))
        }
        "max_age_days" => {
            if val.trim().eq_ignore_ascii_case("never") {
                ("limits", value("never"))
            } else {
                let n: i64 = val
                    .trim()
                    .parse()
                    .map_err(|_| vec![format!("max_age_days must be a number of days or \"never\" (got {val:?})")])?;
                ("limits", value(n))
            }
        }
        "paused" | "image_ocr" => {
            let b = match val.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => true,
                "false" | "no" | "off" => false,
                _ => return Err(vec![format!("paused must be true or false (got {val:?})")]),
            };
            ("capture", value(b))
        }
        "warn_multiline_in_terminals" => {
            let b = match val.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => true,
                "false" | "no" | "off" => false,
                _ => return Err(vec![format!("warn_multiline_in_terminals must be true or false (got {val:?})")]),
            };
            ("paste", value(b))
        }
        "advanced_image_modifier" => match ClickModifier::parse(val) {
            Some(m) => ("paste", value(m.label().to_ascii_lowercase())),
            None => return Err(vec![format!("advanced_image_modifier must be ctrl, shift or alt (got {val:?})")]),
        },
        "image_folder" => match clean_folder(val) {
            Ok(f) => ("paste", value(f)),
            Err(e) => return Err(vec![e]),
        },
        "size" => {
            let v = val.trim().trim_end_matches('%');
            if v.eq_ignore_ascii_case("auto") {
                ("appearance", value(i64::from(SIZE_DEFAULT)))
            } else {
                let n: i64 = v
                    .parse()
                    .map_err(|_| vec![format!("size must be a percentage, {SIZE_MIN} .. {SIZE_MAX} (got {val:?})")])?;
                ("appearance", value(n))
            }
        }
        "mode" => match UiMode::parse(val) {
            Some(m) => ("appearance", value(m.key())),
            None => return Err(vec![format!("mode must be complete or no-bloat (got {val:?})")]),
        },
        "check_for_updates" => {
            let b = match val.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => true,
                "false" | "no" | "off" => false,
                _ => return Err(vec![format!("check_for_updates must be true or false (got {val:?})")]),
            };
            ("updates", value(b))
        }
        "most_used" | "images" | "left_roll" | "right_roll" => {
            let b = match val.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => true,
                "false" | "no" | "off" => false,
                _ => return Err(vec![format!("{key} must be true or false (got {val:?})")]),
            };
            ("rolls", value(b))
        }
        "roll_left_key" | "roll_right_key" | "save_key" => match crate::bindings::parse_optional(val) {
            Ok(c) => ("rolls", value(c.map(|c| c.text()).unwrap_or_default())),
            Err(e) => return Err(vec![format!("{key}: {e}")]),
        },
        "tilt_left" | "tilt_right" => match crate::bindings::TiltAction::parse(val) {
            Some(a) => ("rolls", value(a.key())),
            None => return Err(vec![format!("{key} must be roll-left, roll-right or none (got {val:?})")]),
        },
        other => return Err(vec![format!("unknown setting {other}")]),
    };
    write_item(text, section, key, item)
}

/// Sets one `[brain]` setting. `rolls` takes comma-separated roll names.
fn set_brain_value(text: &str, key: &str, val: &str) -> Result<String, Vec<String>> {
    let flag = |key: &str| match val.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(vec![format!("{key} must be true or false (got {val:?})")]),
    };
    if key == "enabled" {
        return set_brain_enabled(text, flag(key)?);
    }
    let (item, key) = match key {
        "consent_version" => {
            let n: i64 = val
                .trim()
                .parse()
                .map_err(|_| vec![format!("consent_version must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "include_ocr" | "include_images" | "include_paths" | "include_source_app" | "redact_secrets" => {
            (value(flag(key)?), key)
        }
        "max_clips" => {
            let n: i64 = val
                .trim()
                .parse()
                .map_err(|_| vec![format!("max_clips must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "max_clip_chars" => {
            let n: i64 = val
                .trim()
                .replace(',', "")
                .parse()
                .map_err(|_| vec![format!("max_clip_chars must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "max_image_kb" => {
            let n: i64 = val
                .trim()
                .replace(',', "")
                .parse()
                .map_err(|_| vec![format!("max_image_kb must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "max_response_chars" => {
            let n: i64 = val
                .trim()
                .replace(',', "")
                .parse()
                .map_err(|_| vec![format!("max_response_chars must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "handoff_minutes" => {
            let n: i64 = val
                .trim()
                .parse()
                .map_err(|_| vec![format!("handoff_minutes must be a whole number (got {val:?})")])?;
            (value(n), key)
        }
        "search_window_key" => match crate::bindings::parse_optional(val) {
            Ok(c) => (value(c.map(|c| c.text()).unwrap_or_default()), key),
            Err(e) => return Err(vec![format!("search_window_key: {e}")]),
        },
        "rolls" => (value(roll_array(val.split(',').map(str::trim))), key),
        other => return Err(vec![format!("unknown setting brain.{other}")]),
    };
    write_item(text, "brain", key, item)
}

/// Safely toggles `[brain] enabled` without silently confirming an unversioned legacy allowlist.
/// On a fresh profile (no legacy pending consent), writes `consent_version = 2` and keeps `rolls = []`.
/// On an upgraded legacy profile with unconfirmed choices, preserves its unversioned state so
/// MCP stays paused until the user explicitly confirms or clears legacy rolls.
pub fn set_brain_enabled(text: &str, enabled: bool) -> Result<String, Vec<String>> {
    let existing = if text.trim().is_empty() { Config::default() } else { parse(text)? };
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get("brain").is_none() {
        doc["brain"] = Item::Table(Table::new());
    }
    let legacy_pending = existing.brain.legacy_consent_pending();
    doc["brain"]["enabled"] = value(enabled);
    if !legacy_pending && enabled {
        doc["brain"]["consent_version"] = value(i64::from(BRAIN_CONSENT_VERSION));
        if doc["brain"].get("rolls").is_none() {
            doc["brain"]["rolls"] = value(Array::new());
        }
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Explicitly confirms versioned consent (setting `consent_version = 2`), optionally updating
/// `enabled` and/or `rolls`, while preserving unrelated settings and comments.
pub fn confirm_brain_consent(
    text: &str,
    enabled: Option<bool>,
    rolls: Option<&[String]>,
) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get("brain").is_none() {
        doc["brain"] = Item::Table(Table::new());
    }
    doc["brain"]["consent_version"] = value(i64::from(BRAIN_CONSENT_VERSION));
    if let Some(en) = enabled {
        doc["brain"]["enabled"] = value(en);
    }
    if let Some(r) = rolls {
        doc["brain"]["rolls"] = value(roll_array(r.iter().map(String::as_str)));
    } else if doc["brain"].get("rolls").is_none() {
        doc["brain"]["rolls"] = value(Array::new());
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Writes the whole list of rolls a coding agent may read (used by `pasteroll brain add/remove`).
pub fn set_brain_rolls(text: &str, rolls: &[String]) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get("brain").is_none() {
        doc["brain"] = Item::Table(Table::new());
    }
    doc["brain"]["rolls"] = value(roll_array(rolls.iter().map(String::as_str)));
    if rolls.is_empty() {
        // Clearing all legacy rolls eliminates any ambiguous legacy Main default.
        doc["brain"]["consent_version"] = value(i64::from(BRAIN_CONSENT_VERSION));
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Updates `[brain]` preferences from the Settings UI without rewriting unrelated sections or
/// silently confirming an unversioned legacy roll allowlist.
pub fn set_brain_settings(text: &str, brain: &BrainSettings) -> Result<String, Vec<String>> {
    let existing = if text.trim().is_empty() { Config::default() } else { parse(text)? };
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get("brain").is_none() {
        doc["brain"] = Item::Table(Table::new());
    }
    doc["brain"]["enabled"] = value(brain.enabled);
    if brain.consent_version >= BRAIN_CONSENT_VERSION || !existing.brain.legacy_consent_pending() {
        doc["brain"]["consent_version"] = value(i64::from(BRAIN_CONSENT_VERSION));
        doc["brain"]["rolls"] = value(roll_array(brain.rolls.iter().map(String::as_str)));
    }
    doc["brain"]["include_ocr"] = value(brain.include_ocr);
    doc["brain"]["include_images"] = value(brain.include_images);
    doc["brain"]["include_paths"] = value(brain.include_paths);
    doc["brain"]["include_source_app"] = value(brain.include_source_app);
    doc["brain"]["redact_secrets"] = value(brain.redact_secrets);
    doc["brain"]["max_clips"] = value(brain.max_clips as i64);
    doc["brain"]["max_clip_chars"] = value(brain.max_clip_chars as i64);
    doc["brain"]["max_response_chars"] = value(brain.max_response_chars as i64);
    doc["brain"]["max_image_kb"] = value(brain.max_image_kb as i64);
    doc["brain"]["handoff_minutes"] = value(i64::from(brain.handoff_minutes));
    doc["brain"]["search_window_key"] = value(
        brain
            .search_window_key
            .as_ref()
            .map(crate::bindings::Combo::text)
            .unwrap_or_default(),
    );
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

fn roll_array<'a>(names: impl Iterator<Item = &'a str>) -> Array {
    let mut a = Array::new();
    for name in names {
        let name = name.trim();
        if !name.is_empty() {
            a.push(name);
        }
    }
    a
}

/// Puts one item in its section and checks the whole file still loads.
fn write_item(text: &str, section: &str, key: &str, item: Item) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get(section).is_none() {
        doc[section] = Item::Table(Table::new());
    }
    doc[section][key] = item;
    let out = doc.to_string();
    parse(&out)?; // never write a file we would refuse to load
    Ok(out)
}

/// Adds or replaces an app in `exclude_apps`.
pub fn add_excluded_app(text: &str, exe: &str) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    if doc.get("capture").is_none() {
        doc["capture"] = Item::Table(Table::new());
    }
    let exe = exe.trim().to_ascii_lowercase();
    let arr = doc["capture"]["exclude_apps"].or_insert(value(Array::new()));
    let arr = arr.as_array_mut().ok_or_else(|| vec!["exclude_apps must be a list".to_owned()])?;
    if !arr.iter().any(|v| v.as_str() == Some(exe.as_str())) {
        arr.push(exe);
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Removes an app from `exclude_apps` (a no-op when it is not there).
pub fn remove_excluded_app(text: &str, exe: &str) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?;
    let exe = exe.trim().to_ascii_lowercase();
    if let Some(arr) = doc.get_mut("capture").and_then(|c| c.get_mut("exclude_apps")).and_then(Item::as_array_mut) {
        arr.retain(|v| v.as_str().map(str::to_ascii_lowercase).as_deref() != Some(exe.as_str()));
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Removes the custom filter called `name` (case-insensitive; a no-op when it is not there).
pub fn remove_custom_filter(text: &str, name: &str) -> Result<String, Vec<String>> {
    let mut doc: DocumentMut = text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?;
    if let Some(a) = doc.get_mut("filters").and_then(Item::as_array_of_tables_mut) {
        let mut i = 0;
        while i < a.len() {
            let hit = a
                .get(i)
                .and_then(|t| t.get("name"))
                .and_then(Item::as_str)
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(name.trim()));
            if hit {
                a.remove(i);
            } else {
                i += 1;
            }
        }
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// The dropdown has room for this many custom filters.
pub const MAX_CUSTOM_FILTERS: usize = 12;

/// Appends a `[[filters]]` entry. Extensions may be written with or without the dot; the name must
/// not already be used by a built-in filter or an existing custom one.
pub fn add_custom_filter(text: &str, name: &str, extensions: &[String]) -> Result<String, Vec<String>> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 24 || name.chars().any(char::is_control) {
        return Err(vec!["a filter name is 1 to 24 characters".into()]);
    }
    const BUILTIN: [&str; 9] = ["everything", "text", "document", "image", "video", "audio", "compressed", "pinned", "favorites"];
    if BUILTIN.contains(&name.to_lowercase().as_str()) {
        return Err(vec![format!("{name} is already a built-in filter")]);
    }
    let exts: Vec<String> = extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    if exts.is_empty() || exts.len() > 64 || exts.iter().any(|e| e.len() > 16 || !e.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err(vec!["give 1 to 64 extensions made of letters and digits".into()]);
    }
    let existing = if text.trim().is_empty() { Config::default() } else { parse(text)? };
    if existing.custom_filters.len() >= MAX_CUSTOM_FILTERS {
        return Err(vec![format!("at most {MAX_CUSTOM_FILTERS} custom filters; remove one from config.toml first")]);
    }
    if existing.custom_filters.iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
        return Err(vec![format!("there is already a filter called {name}")]);
    }
    let mut doc: DocumentMut = if text.trim().is_empty() {
        TEMPLATE.parse().expect("template is valid")
    } else {
        text.parse().map_err(|e| vec![format!("config.toml is not valid TOML: {e}")])?
    };
    let mut t = Table::new();
    t["name"] = value(name);
    let mut arr = Array::new();
    for e in &exts {
        arr.push(e.as_str());
    }
    t["extensions"] = value(arr);
    match doc.get_mut("filters").and_then(Item::as_array_of_tables_mut) {
        Some(a) => a.push(t),
        None => {
            let mut a = toml_edit::ArrayOfTables::new();
            a.push(t);
            doc["filters"] = Item::ArrayOfTables(a);
        }
    }
    let out = doc.to_string();
    parse(&out)?;
    Ok(out)
}

/// Human-readable summary for `config show`.
pub fn describe(c: &Config) -> String {
    let l = &c.limits;
    let age = l.max_age_days.map_or("never".to_owned(), |d| format!("{d} days"));
    let size = if l.max_bytes % GB == 0 { format!("{} GB", l.max_bytes / GB) } else { format!("{} MB", l.max_bytes / MB) };
    let mut s = format!(
        "clips kept:     {}\ntotal size:     {}\nage:            {}\nper-clip size:  {} MB\npins allowed:   {}\ncapture:        {}\n",
        l.max_clips,
        size,
        age,
        l.max_clip_bytes / MB,
        l.max_pins,
        if c.paused { "paused" } else { "on" },
    );
    s.push_str(&format!(
        "carousel size:  {}\n",
        format!("{}%", c.size_percent)
    ));
    s.push_str(&format!("mode:           {}\n", c.mode.label()));
    s.push_str(&format!(
        "update check:   {}\n",
        match c.updates {
            UpdateCheck::Ask => "not decided yet (Windows asks once)",
            UpdateCheck::On => "once a day",
            UpdateCheck::Off => "never",
        }
    ));
    s.push_str(&format!("image editor:   {}+click where it should go\n", c.advanced_image_modifier.label()));
    s.push_str(&format!(
        "image folder:   {}\n",
        if c.image_folder.is_empty() { "the Desktop" } else { c.image_folder.as_str() }
    ));
    if !c.exclude_apps.is_empty() {
        s.push_str(&format!("excluded apps:  {}\n", c.exclude_apps.join(", ")));
    }
    if !c.custom_filters.is_empty() {
        let names: Vec<&str> = c.custom_filters.iter().map(|f| f.name.as_str()).collect();
        s.push_str(&format!("custom filters: {}\n", names.join(", ")));
    }
    for k in l.above_ui_maximum() {
        s.push_str(&format!("note: {k} is above the settings-window maximum (allowed in this file)\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::*;

    #[test]
    fn the_template_is_valid_and_gives_the_documented_defaults() {
        let c = parse(TEMPLATE).unwrap();
        assert_eq!(c.limits, Limits::default());
        assert!(!c.paused && c.exclude_apps.is_empty() && c.custom_filters.is_empty());
    }

    #[test]
    fn the_agent_brain_is_off_by_default_and_its_limits_are_checked() {
        let c = parse("").unwrap();
        assert_eq!(c.brain, BrainSettings::default());
        assert!(!c.brain.enabled);
        assert!(c.brain.rolls.is_empty(), "new profiles must start with an empty roll allowlist");
        assert!(!c.brain.legacy_consent_pending());
        assert_eq!(parse(TEMPLATE).unwrap().brain, BrainSettings::default());

        let c = parse("[brain]\nconsent_version = 2\nenabled = true\nrolls = [\"Main\", \"Work\"]\nmax_clips = 10\ninclude_ocr = true\ninclude_images = true\ninclude_paths = true\ninclude_source_app = true\nmax_clip_chars = 2000\nmax_image_kb = 512\nmax_response_chars = 10000\nhandoff_minutes = 15\nredact_secrets = false\n").unwrap();
        assert!(c.brain.enabled && c.brain.include_ocr && c.brain.include_images && c.brain.include_paths && c.brain.include_source_app);
        assert!(!c.brain.redact_secrets && !c.brain.legacy_consent_pending());
        assert_eq!(c.brain.rolls, vec!["Main".to_owned(), "Work".to_owned()]);
        assert_eq!((c.brain.max_clips, c.brain.max_clip_chars, c.brain.max_image_kb, c.brain.max_response_chars, c.brain.handoff_minutes), (10, 2000, 512, 10000, 15));

        assert!(parse("[brain]\nenabled = 1\n").is_err());
        assert!(parse("[brain]\nconsent_version = 99\n").is_err());
        assert!(parse("[brain]\nconsent_version = 0\n").is_err());
        assert!(parse("[brain]\nrolls = \"main\"\n").is_err());
        assert!(parse("[brain]\nmax_clips = 0\n").is_err());
        assert!(parse("[brain]\nmax_clip_chars = 10\n").is_err());
        assert!(parse("[brain]\nmax_image_kb = 999999\n").is_err());
        assert!(parse("[brain]\nmax_response_chars = 100\n").is_err());
        assert!(parse("[brain]\nhandoff_minutes = 0\n").is_err());
        assert!(parse("[brain]\nother = true\n").is_err());

        // Fresh profile + brain on grants zero rolls and needs no legacy review.
        let out = set_value("", "brain.enabled", "yes").unwrap();
        let parsed = parse(&out).unwrap();
        assert!(parsed.brain.enabled);
        assert!(parsed.brain.rolls.is_empty());
        assert!(!parsed.brain.legacy_consent_pending());

        let out = set_value(&out, "brain.rolls", "main, Work").unwrap();
        assert_eq!(parse(&out).unwrap().brain.rolls, vec!["main".to_owned(), "Work".to_owned()]);
        assert!(set_value("", "brain.max_clips", "501").is_err(), "validated by parse");
        assert!(set_value("", "brain.nope", "1").is_err());

        // the CLI's list keeps a comma inside a roll name as one name
        let out = set_brain_rolls("", &["Work, Ltd".to_owned(), "Main".to_owned()]).unwrap();
        assert_eq!(parse(&out).unwrap().brain.rolls, vec!["Work, Ltd".to_owned(), "Main".to_owned()]);
    }

    #[test]
    fn legacy_unversioned_brain_config_pauses_access_even_across_disable_and_reenable() {
        // Legacy beta.27 config with enabled = true and rolls = ["main"]
        let legacy_on = "[brain]\nenabled = true\nrolls = [\"main\"]\n";
        let c = parse(legacy_on).unwrap();
        assert!(c.brain.legacy_consent_pending());

        // Legacy beta.27 config with enabled = false and rolls = ["main"]
        let legacy_off = "# user comment\n[limits]\nmax_clips = 500\n[brain]\nenabled = false\nrolls = [\"main\"]\n";
        let c = parse(legacy_off).unwrap();
        assert!(c.brain.legacy_consent_pending());

        // Re-enabling without confirming must NOT silently confirm legacy Main.
        let reenabled = set_brain_enabled(legacy_off, true).unwrap();
        let c2 = parse(&reenabled).unwrap();
        assert!(c2.brain.enabled);
        assert!(c2.brain.legacy_consent_pending(), "legacy Main must stay paused until confirmed");
        assert!(reenabled.contains("# user comment") && reenabled.contains("max_clips = 500"));

        // Disabling a legacy-on profile then re-enabling still requires confirmation.
        let turned_off = set_brain_enabled(legacy_on, false).unwrap();
        let turned_on = set_brain_enabled(&turned_off, true).unwrap();
        assert!(parse(&turned_on).unwrap().brain.legacy_consent_pending());

        // Explicit confirmation or clearing legacy rolls resolves the pause.
        let cleared = set_brain_rolls(&turned_on, &[]).unwrap();
        let c3 = parse(&cleared).unwrap();
        assert!(c3.brain.rolls.is_empty());
        assert!(!c3.brain.legacy_consent_pending());

        let confirmed = confirm_brain_consent(legacy_on, Some(true), Some(&["Work".to_owned()])).unwrap();
        let c4 = parse(&confirmed).unwrap();
        assert!(c4.brain.enabled);
        assert_eq!(c4.brain.rolls, vec!["Work".to_owned()]);
        assert!(!c4.brain.legacy_consent_pending());
    }

    #[test]
    fn the_image_editor_key_defaults_to_ctrl_and_can_be_changed() {
        assert_eq!(parse("").unwrap().advanced_image_modifier, ClickModifier::Ctrl);
        assert_eq!(parse(TEMPLATE).unwrap().advanced_image_modifier, ClickModifier::Ctrl);
        let c = parse("[paste]\nadvanced_image_modifier = \"Shift\"\n").unwrap();
        assert_eq!(c.advanced_image_modifier, ClickModifier::Shift);
        assert!(parse("[paste]\nadvanced_image_modifier = \"win\"\n").is_err());
        assert!(parse("[paste]\nadvanced_image_modifier = 3\n").is_err());
        let out = set_value("", "advanced_image_modifier", "ALT").unwrap();
        assert_eq!(parse(&out).unwrap().advanced_image_modifier, ClickModifier::Alt);
        assert!(set_value("", "paste.advanced_image_modifier", "super").is_err());
        assert!(describe(&c).contains("Shift+click"));
    }

    #[test]
    fn the_image_folder_defaults_to_the_desktop_and_can_be_changed() {
        assert_eq!(parse("").unwrap().image_folder, "", "a file from before the setting existed");
        assert_eq!(parse(TEMPLATE).unwrap().image_folder, "");
        let c = parse("[paste]\nimage_folder = '  C:\\Users\\me\\Pictures\\Pasteroll  '\n").unwrap();
        assert_eq!(c.image_folder, "C:\\Users\\me\\Pictures\\Pasteroll", "spaces around it are not part of it");
        assert!(describe(&c).contains("Pictures"));
        assert!(describe(&Config::default()).contains("the Desktop"));
        assert!(parse("[paste]\nimage_folder = 3\n").is_err());
        assert!(parse("[paste]\nimage_folder = \"a\\u0007b\"\n").is_err(), "a control character");
        assert!(parse(&format!("[paste]\nimage_folder = \"{}\"\n", "x".repeat(2000))).is_err());
        let out = set_value("", "image_folder", "/home/me/Pictures").unwrap();
        assert_eq!(parse(&out).unwrap().image_folder, "/home/me/Pictures");
        let out = set_value(&out, "paste.image_folder", "").unwrap();
        assert_eq!(parse(&out).unwrap().image_folder, "", "an empty value goes back to the Desktop");
        assert!(set_value("", "image_folder", "a\u{7}b").is_err());
    }

    #[test]
    fn the_mode_defaults_to_complete_and_can_be_changed() {
        assert_eq!(parse("").unwrap().mode, UiMode::Complete, "a file from before modes existed");
        assert_eq!(parse(TEMPLATE).unwrap().mode, UiMode::Complete);
        for text in ["no-bloat", "NO_BLOAT", "No Bloat", "nobloat"] {
            let c = parse(&format!("[appearance]
mode = \"{text}\"
")).unwrap();
            assert_eq!(c.mode, UiMode::NoBloat, "{text}");
        }
        assert!(parse("[appearance]
mode = \"minimal\"
").is_err());
        assert!(parse("[appearance]
mode = 1
").is_err());
        let out = set_value("", "mode", "No Bloat").unwrap();
        assert_eq!(parse(&out).unwrap().mode, UiMode::NoBloat);
        assert!(out.contains("mode = \"no-bloat\""), "written in its canonical form");
        let back = set_value(&out, "appearance.mode", "complete").unwrap();
        assert_eq!(parse(&back).unwrap().mode, UiMode::Complete);
        assert!(set_value("", "mode", "tiny").is_err());
        for m in UiMode::ALL {
            assert_eq!(UiMode::parse(m.key()), Some(m));
            assert_eq!(UiMode::parse(m.label()), Some(m));
        }
        assert!(describe(&parse(&out).unwrap()).contains("No Bloat"));
    }

    #[test]
    fn an_empty_file_means_defaults() {
        assert_eq!(parse("").unwrap(), Config::default());
    }

    #[test]
    fn values_are_read_with_units() {
        let c = parse("[limits]\nmax_clips = 5000\nmax_total_mb = 2048\nmax_age_days = 30\nmax_clip_mb = 32\nmax_pins = 50\n")
            .unwrap();
        assert_eq!(c.limits.max_clips, 5_000);
        assert_eq!(c.limits.max_bytes, 2048 * MB);
        assert_eq!(c.limits.max_age_days, Some(30));
        assert_eq!(c.limits.max_clip_bytes, 32 * MB);
        assert_eq!(c.limits.max_pins, 50);
    }

    #[test]
    fn age_can_be_never_but_there_is_no_unlimited_clip_count() {
        assert_eq!(parse("[limits]\nmax_age_days = \"never\"\n").unwrap().limits.max_age_days, None);
        assert_eq!(parse("[limits]\nmax_age_days = \"Never\"\n").unwrap().limits.max_age_days, None);
        let e = parse("[limits]\nmax_clips = \"unlimited\"\n").unwrap_err();
        assert!(e[0].contains("whole number"), "{e:?}");
        assert!(parse("[limits]\nmax_clips = 0\n").is_err());
    }

    #[test]
    fn values_above_the_hard_maximum_are_rejected_with_a_message() {
        let e = parse("[limits]\nmax_clips = 5000000\n").unwrap_err();
        assert!(e.iter().any(|m| m.contains("1,000,000") && m.contains("5,000,000")), "{e:?}");
        let e = parse("[limits]\nmax_total_mb = 200000\n").unwrap_err();
        assert!(e.iter().any(|m| m.contains("max_total_mb")), "{e:?}");
        let e = parse("[limits]\nmax_clip_mb = 256\n").unwrap_err();
        assert!(e.iter().any(|m| m.contains("max_clip_mb")), "{e:?}");
    }

    #[test]
    fn values_between_ui_and_hard_maximum_load() {
        let c = parse("[limits]\nmax_clips = 500000\nmax_total_mb = 51200\n").unwrap();
        assert_eq!(c.limits.max_clips, 500_000);
        assert!(describe(&c).contains("above the settings-window maximum"));
    }

    #[test]
    fn typos_are_errors_not_silent() {
        let e = parse("[limits]\nmax_clipz = 10\n").unwrap_err();
        assert!(e[0].contains("unknown setting") && e[0].contains("max_clipz"), "{e:?}");
        let e = parse("[limit]\nmax_clips = 10\n").unwrap_err();
        assert!(e[0].contains("unknown section"), "{e:?}");
    }

    #[test]
    fn every_problem_is_reported_together() {
        let e = parse("[limits]\nmax_clips = 0\nmax_pins = -1\nbogus = 1\n").unwrap_err();
        assert!(e.len() >= 3, "{e:?}");
    }

    #[test]
    fn invalid_toml_is_reported() {
        assert!(parse("[limits\nmax_clips = ").unwrap_err()[0].contains("not valid TOML"));
    }

    #[test]
    fn capture_settings_and_exclusions_load_lowercased() {
        let c = parse("[capture]\npaused = true\nexclude_apps = [\"KeePass.exe\", \" 1Password.exe \"]\n").unwrap();
        assert!(c.paused);
        assert_eq!(c.exclude_apps, vec!["keepass.exe", "1password.exe"]);
    }

    #[test]
    fn paste_settings_load_and_default_to_warning() {
        assert!(parse("").unwrap().warn_multiline_in_terminals);
        let c = parse("[paste]\nwarn_multiline_in_terminals = false\nterminal_apps = [\"MyTerm.exe\"]\n").unwrap();
        assert!(!c.warn_multiline_in_terminals);
        assert_eq!(c.terminal_apps, vec!["myterm.exe"]);
        assert!(parse("[paste]\nnope = 1\n").is_err());
        assert!(parse("[paste]\nwarn_multiline_in_terminals = \"yes\"\n").is_err());
    }

    #[test]
    fn custom_filters_load_and_are_normalised() {
        let c = parse("[[filters]]\nname = \"Design\"\nextensions = [\".PSD\", \"ai\", \"\"]\n").unwrap();
        assert_eq!(c.custom_filters, vec![CustomFilter { name: "Design".into(), extensions: vec!["psd".into(), "ai".into()] }]);
        assert!(parse("[[filters]]\nname = \"\"\nextensions = [\"a\"]\n").is_err());
        assert!(parse("[[filters]]\nname = \"X\"\nextensions = []\n").is_err());
    }

    #[test]
    fn set_value_keeps_comments_and_other_settings() {
        let text = "# my notes\n[limits]\nmax_clips = 1000 # keep it small\nmax_age_days = 30\n";
        let out = set_value(text, "max_total_mb", "2048").unwrap();
        assert!(out.contains("# my notes") && out.contains("# keep it small"), "{out}");
        let c = parse(&out).unwrap();
        assert_eq!(c.limits.max_bytes, 2048 * MB);
        assert_eq!(c.limits.max_age_days, Some(30));
    }

    #[test]
    fn set_value_refuses_to_write_an_invalid_file() {
        let text = "[limits]\nmax_clips = 1000\n";
        assert!(set_value(text, "max_clips", "9999999").is_err());
        assert!(set_value(text, "max_clips", "lots").is_err());
        assert!(set_value(text, "nope", "1").is_err());
        assert!(set_value(text, "paused", "maybe").is_err());
    }

    #[test]
    fn set_value_accepts_never_and_separators() {
        let out = set_value("", "max_age_days", "never").unwrap();
        assert_eq!(parse(&out).unwrap().limits.max_age_days, None);
        let out = set_value("", "limits.max_clips", "50,000").unwrap();
        assert_eq!(parse(&out).unwrap().limits.max_clips, 50_000);
    }

    #[test]
    fn excluded_apps_can_be_added_once() {
        let a = add_excluded_app("", "KeePass.exe").unwrap();
        let b = add_excluded_app(&a, "keepass.exe").unwrap();
        assert_eq!(parse(&b).unwrap().exclude_apps, vec!["keepass.exe"]);
    }

    #[test]
    fn the_update_check_is_off_until_you_decide() {
        assert_eq!(parse("").unwrap().updates, UpdateCheck::Ask, "a file from before the setting existed");
        assert_eq!(parse(TEMPLATE).unwrap().updates, UpdateCheck::Ask, "the template does not decide for you");
        assert_eq!(Config::default().updates, UpdateCheck::Ask);
        let on = set_value("", "check_for_updates", "yes").unwrap();
        assert_eq!(parse(&on).unwrap().updates, UpdateCheck::On);
        assert!(on.contains("check_for_updates = true"));
        let off = set_value(&on, "updates.check_for_updates", "false").unwrap();
        assert_eq!(parse(&off).unwrap().updates, UpdateCheck::Off);
        assert!(set_value("", "check_for_updates", "maybe").is_err());
        assert!(parse("[updates]\ncheck_for_updates = \"yes\"\n").is_err(), "a word is not a boolean");
        assert!(parse("[updates]\ncheck = true\n").is_err(), "typos are errors");
        assert!(describe(&parse(&on).unwrap()).contains("once a day"));
        assert!(describe(&Config::default()).contains("not decided"));
    }

    #[test]
    fn describe_lists_the_effective_values() {
        let d = describe(&Config::default());
        assert!(d.contains("1000") && d.contains("1 GB") && d.contains("90 days"), "{d}");
        let d = describe(&Config { limits: Limits { max_age_days: None, max_bytes: 10 * GB, ..Limits::default() }, ..Config::default() });
        assert!(d.contains("never") && d.contains("10 GB"));
    }
    #[test]
    fn a_custom_filter_can_be_appended_and_is_read_back() {
        let out = add_custom_filter("", "Design", &[".PSD".into(), "ai".into()]).unwrap();
        let c = parse(&out).unwrap();
        assert_eq!(c.custom_filters, vec![CustomFilter { name: "Design".into(), extensions: vec!["psd".into(), "ai".into()] }]);
        let out2 = add_custom_filter(&out, "Sound", &["wav".into()]).unwrap();
        assert_eq!(parse(&out2).unwrap().custom_filters.len(), 2);
    }

    #[test]
    fn the_number_of_custom_filters_is_capped() {
        let mut text = String::new();
        for i in 0..MAX_CUSTOM_FILTERS {
            text = add_custom_filter(&text, &format!("F{i}"), &["abc".into()]).unwrap();
        }
        assert!(add_custom_filter(&text, "OneMore", &["abc".into()]).is_err());
    }

    #[test]
    fn a_custom_filter_is_validated_before_it_is_written() {
        assert!(add_custom_filter("", "Image", &["png".into()]).is_err(), "built-in name");
        assert!(add_custom_filter("", "", &["png".into()]).is_err());
        assert!(add_custom_filter("", "X", &[]).is_err());
        assert!(add_custom_filter("", "X", &["a b".into()]).is_err());
        let once = add_custom_filter("", "Design", &["psd".into()]).unwrap();
        assert!(add_custom_filter(&once, "design", &["ai".into()]).is_err(), "duplicate name");
    }

    #[test]
    fn the_terminal_warning_can_be_switched_from_a_settings_window() {
        let out = set_value("", "warn_multiline_in_terminals", "false").unwrap();
        assert!(!parse(&out).unwrap().warn_multiline_in_terminals);
        let back = set_value(&out, "paste.warn_multiline_in_terminals", "true").unwrap();
        assert!(parse(&back).unwrap().warn_multiline_in_terminals);
        assert!(set_value("", "warn_multiline_in_terminals", "maybe").is_err());
    }

    #[test]
    fn an_excluded_app_can_be_removed_and_nothing_else_changes() {
        let t = add_excluded_app("", "keepass.exe").unwrap();
        let t = add_excluded_app(&t, "bitwarden.exe").unwrap();
        let out = remove_excluded_app(&t, "KeePass.exe").unwrap();
        assert_eq!(parse(&out).unwrap().exclude_apps, vec!["bitwarden.exe".to_string()]);
        assert_eq!(remove_excluded_app(&out, "nothere.exe").unwrap(), out);
    }

    #[test]
    fn a_custom_filter_can_be_removed_by_name() {
        let t = add_custom_filter("", "Design", &["psd".into()]).unwrap();
        let t = add_custom_filter(&t, "Sound", &["wav".into()]).unwrap();
        let out = remove_custom_filter(&t, "design").unwrap();
        let names: Vec<String> = parse(&out).unwrap().custom_filters.into_iter().map(|f| f.name).collect();
        assert_eq!(names, vec!["Sound".to_string()]);
        let none = remove_custom_filter(&out, "Sound").unwrap();
        assert!(parse(&none).unwrap().custom_filters.is_empty());
    }

}
