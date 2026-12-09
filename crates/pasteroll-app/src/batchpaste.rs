//! How a destination receives a selection containing attachments.
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchMode {
    Auto,
    Chat,
    Inline,
    Files,
    Paths,
}

impl BatchMode {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Chat, Self::Inline, Self::Files, Self::Paths];

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Chat => "chat",
            Self::Inline => "inline",
            Self::Files => "files",
            Self::Paths => "paths",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Chat => "Text + attachments",
            Self::Inline => "Inline content",
            Self::Files => "Attachments only",
            Self::Paths => "Paths only",
        }
    }

    pub fn for_app(path: Option<&Path>, exe: &str, fallback: Self) -> Self {
        if let Some(text) = path.and_then(|p| read(p).ok()) {
            for line in text.lines().rev() {
                if let Some((name, mode)) = line.split_once('=') {
                    if name.trim().strip_prefix("preferred.").is_some_and(|name| name.eq_ignore_ascii_case(exe)) {
                        if let Some(mode) = Self::ALL.into_iter().find(|m| m.key() == mode.trim()) {
                            return mode;
                        }
                    }
                }
            }
        }
        match exe.to_ascii_lowercase().as_str() {
            "codex.exe" | "codex" | "chatgpt.exe" | "chatgpt" => Self::Chat,
            _ => fallback,
        }
    }

    pub fn save(self, path: &Path, exe: &str) -> Result<(), String> {
        if exe.trim().is_empty()
            || exe.len() > 256
            || exe.chars().any(|c| c.is_control() || c == '=' || c == '#')
        {
            return Err("The destination has no usable application name".into());
        }
        let old = read(path)?;
        let mut text = String::new();
        for line in old.lines() {
            if !line
                .split_once('=')
                .is_some_and(|(name, _)| name.trim().strip_prefix("preferred.").is_some_and(|name| name.eq_ignore_ascii_case(exe)))
            {
                text.push_str(line);
                text.push('\n');
            }
        }
        text.push_str(&format!("preferred.{} = {}\n", exe.to_ascii_lowercase(), self.key()));
        if text.len() > 64 * 1024 {
            return Err("Too many saved paste modes".into());
        }
        crate::files::save_replacing(path, text.as_bytes())
            .map_err(|_| "Could not save the app's paste mode".into())
    }
}

fn read(path: &Path) -> Result<String, String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() || !m.is_file() || m.len() > 64 * 1024 => {
            return Err("Cannot read paste_modes.txt safely".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(_) => return Err("Cannot read paste_modes.txt".into()),
        _ => {}
    }
    std::fs::read_to_string(path).map_err(|_| "Cannot read paste_modes.txt".into())
}
