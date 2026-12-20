//! Shared agent-access CLI commands and verified client setup generators,
//! compiled with the platform keystore adapter.

use crate::keystore;
use pasteroll_core::brain::{self, AccessState, Source};
use pasteroll_core::config;
use std::path::Path;

fn fail(message: impl AsRef<str>) -> i32 {
    eprintln!("{}", message.as_ref());
    1
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Verified MCP clients with documented local STDIO configuration formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupClient {
    Codex,
    ClaudeCode,
    OpenCode,
    ChatGptDesktop,
}

impl SetupClient {
    pub const ALL: [SetupClient; 4] = [
        SetupClient::Codex,
        SetupClient::ClaudeCode,
        SetupClient::OpenCode,
        SetupClient::ChatGptDesktop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SetupClient::Codex => "Codex (~/.codex/config.toml)",
            SetupClient::ClaudeCode => "Claude Code (CLI)",
            SetupClient::OpenCode => "OpenCode (opencode.json)",
            SetupClient::ChatGptDesktop => "ChatGPT desktop (Settings -> MCP servers)",
        }
    }
}

/// Formats verified local STDIO setup instructions for one client, quoting Windows paths
/// and propagating a custom `--db` path when the active profile is not the default database.
pub fn setup_snippet(client: SetupClient, exe: &Path, db: &Path, custom_db: bool) -> String {
    let exe_str = exe.display().to_string();
    let json_exe = pasteroll_core::json::stringify(&pasteroll_core::json::string(exe_str.clone()));
    let toml_exe = exe_str.replace('\\', "\\\\").replace('"', "\\\"");
    let db_str = db.display().to_string();
    let json_db = pasteroll_core::json::stringify(&pasteroll_core::json::string(db_str.clone()));
    let toml_db = db_str.replace('\\', "\\\\").replace('"', "\\\"");

    match client {
        SetupClient::Codex => {
            let args = if custom_db {
                format!("[\"mcp\", \"--db\", \"{toml_db}\"]")
            } else {
                "[\"mcp\"]".to_owned()
            };
            format!(
                "# ~/.codex/config.toml\n[mcp_servers.pasteroll]\ncommand = \"{toml_exe}\"\nargs = {args}"
            )
        }
        SetupClient::ClaudeCode => {
            let args = if custom_db {
                format!(" mcp --db \"{db_str}\"")
            } else {
                " mcp".to_owned()
            };
            format!("claude mcp add --scope user pasteroll -- \"{exe_str}\"{args}")
        }
        SetupClient::OpenCode => {
            let cmd = if custom_db {
                format!("[{json_exe}, \"mcp\", \"--db\", {json_db}]")
            } else {
                format!("[{json_exe}, \"mcp\"]")
            };
            format!(
                "{{\n  \"mcp\": {{\n    \"pasteroll\": {{\n      \"type\": \"local\",\n      \"command\": {cmd},\n      \"enabled\": true\n    }}\n  }}\n}}"
            )
        }
        SetupClient::ChatGptDesktop => {
            let args_line = if custom_db {
                format!("mcp --db \"{db_str}\"")
            } else {
                "mcp".to_owned()
            };
            let toml_args = if custom_db {
                format!("[\"mcp\", \"--db\", \"{toml_db}\"]")
            } else {
                "[\"mcp\"]".to_owned()
            };
            format!(
                "ChatGPT desktop app -> Settings -> MCP servers -> Add server:\n  Name:    pasteroll\n  Type:    STDIO\n  Command: {exe_str}\n  Args:    {args_line}\n\nOr in shared ~/.codex/config.toml:\n  [mcp_servers.pasteroll]\n  command = \"{toml_exe}\"\n  args = {toml_args}\n\nNote: Desktop MCP setup is separate from Skydive screen control."
            )
        }
    }
}

/// `pasteroll brain ...`: manage local agent access, temporary handoffs, and legacy roll consent.
pub fn brain_cmd(db: &Path, args: &[String]) -> i32 {
    let sub = args.get(1).map(String::as_str).unwrap_or("status");
    let cfg = match keystore::load_config(db) {
        Ok(c) => c,
        Err(problems) => return fail(format!("config.toml is not valid:\n{}", problems.join("\n"))),
    };
    let write = |text: &str, what: &str| -> i32 {
        match keystore::write_config_text(db, text) {
            Ok(()) => {
                println!("{what} Agents see the change on their next call.");
                0
            }
            Err(e) => fail(e),
        }
    };
    match sub {
        "status" | "show" | "list" | "" => {
            let state = brain::access_state(&cfg.brain);
            let state_label = match state {
                AccessState::Disabled => "OFF",
                AccessState::ConsentRequired => "PAUSED (confirmation required after upgrade)",
                AccessState::Active => "ON",
            };
            println!("Agent access (MCP): {state_label}");
            println!("  config: {}", keystore::config_path(db).display());
            if cfg.brain.legacy_consent_pending() {
                println!("  NOTICE: Older config has unconfirmed legacy sharing settings.");
                println!("    Saved legacy rolls: {}", if cfg.brain.rolls.is_empty() { "(none)".to_owned() } else { cfg.brain.rolls.join(", ") });
                println!("    Currently shared with agents: 0 clips (access is paused).");
                println!("    To use temporary handoffs only (recommended): pasteroll brain clear-rolls");
                println!("    To explicitly confirm the saved roll list:    pasteroll brain confirm");
                println!("    Restart any previously running MCP clients after migrating.");
            }
            match keystore::open_store(db) {
                Ok(store) => {
                    let now = now_secs();
                    match store.active_handoff(now) {
                        Ok(Some(h)) => {
                            let mins = (h.remaining_secs(now) + 59) / 60;
                            println!(
                                "  active handoff: {} ({} item(s), {}m remaining; paths={}, ocr={}, images={}, app={})",
                                h.handoff_id,
                                h.item_count,
                                mins,
                                on_off(h.permissions.include_paths),
                                on_off(h.permissions.include_ocr),
                                on_off(h.permissions.include_images),
                                on_off(h.permissions.include_source_app),
                            );
                        }
                        Ok(None) => {
                            println!("  active handoff: (none; share clips in Pasteroll with \"Share with agent...\")");
                        }
                        Err(e) => println!("  active handoff: (could not inspect: {e})"),
                    }
                    let choices = match brain::choices(&store) {
                        Ok(c) => c,
                        Err(e) => return fail(e),
                    };
                    let (selected, warnings) = brain::selected_rolls(&store, &cfg.brain).unwrap_or_default();
                    println!("  confirmed legacy rolls:");
                    if selected.is_empty() {
                        println!("    (none)");
                    }
                    for c in &selected {
                        println!("    {} ({} clips)", c.name, c.count);
                    }
                    for w in &warnings {
                        println!("    warning: {w}");
                    }
                    println!("  all rolls:");
                    for c in &choices {
                        let mark = if selected.iter().any(|s| s.source == c.source) { "*" } else { " " };
                        println!("   {mark} {} ({} clips)", c.name, c.count);
                    }
                }
                Err(e) => println!("  (could not open history: {e})"),
            }
            println!(
                "  limits: {} clips/call, {} chars/clip, {} chars/response, handoff {}m, ocr {}, images {} ({} KB max), full paths {}, source app {}, secret protection {}",
                cfg.brain.max_clips,
                cfg.brain.max_clip_chars,
                cfg.brain.max_response_chars,
                cfg.brain.handoff_minutes,
                on_off(cfg.brain.include_ocr),
                on_off(cfg.brain.include_images),
                cfg.brain.max_image_kb,
                on_off(cfg.brain.include_paths),
                on_off(cfg.brain.include_source_app),
                on_off(cfg.brain.redact_secrets),
            );
            0
        }
        "on" | "enable" => {
            let res = keystore::read_config_text(db)
                .and_then(|t| config::set_brain_enabled(&t, true).map_err(|e| e.join("; ")));
            match res {
                Ok(text) => {
                    let parsed = config::parse(&text).ok();
                    let still_paused = parsed.as_ref().is_some_and(|c| c.brain.legacy_consent_pending());
                    if let Err(e) = keystore::write_config_text(db, &text) {
                        return fail(e);
                    }
                    if still_paused {
                        println!(
                            "Agent access is enabled in config.toml, but PAUSED pending review of legacy rolls ({}). Zero clips are shared until you run `pasteroll brain clear-rolls` or `pasteroll brain confirm`.",
                            cfg.brain.rolls.join(", ")
                        );
                    } else {
                        println!("Agent access is on. Enabling alone shares zero clips.");
                        println!("Share chosen clips temporarily from Pasteroll (\"Share with agent...\", Ctrl+Shift+A).");
                    }
                    0
                }
                Err(e) => fail(e),
            }
        }
        "off" | "disable" => {
            let res = keystore::read_config_text(db)
                .and_then(|t| config::set_brain_enabled(&t, false).map_err(|e| e.join("; ")));
            match res {
                Ok(text) => {
                    if let Err(e) = keystore::write_config_text(db, &text) {
                        return fail(e);
                    }
                    if let Ok(mut store) = keystore::open_store(db) {
                        let _ = store.clear_handoff();
                    }
                    println!("Agent access is off and any active shared handoff was cleared. Revocation stops future reads and cannot recall prior results.");
                    0
                }
                Err(e) => fail(e),
            }
        }
        "confirm" => {
            let store = match keystore::open_store(db) {
                Ok(s) => s,
                Err(e) => return fail(e),
            };
            let choices = match brain::choices(&store) {
                Ok(c) => c,
                Err(e) => return fail(e),
            };
            let _ = store.clear_roll_grants();
            for name in &cfg.brain.rolls {
                if let Some(c) = choices.iter().find(|c| c.name.eq_ignore_ascii_case(name)) {
                    if let Source::Custom(id) = c.source {
                        let _ = store.bind_roll_grant(&c.name, id);
                    }
                }
            }
            let text = match keystore::read_config_text(db) {
                Ok(t) => t,
                Err(e) => return fail(e),
            };
            match config::confirm_brain_consent(&text, None, Some(&cfg.brain.rolls)) {
                Ok(out) => {
                    let summary = if cfg.brain.rolls.is_empty() {
                        "Confirmed agent access consent (0 legacy rolls shared).".to_owned()
                    } else {
                        format!(
                            "Confirmed legacy shared rolls: {}. Restart any older running MCP clients.",
                            cfg.brain.rolls.join(", ")
                        )
                    };
                    write(&out, &summary)
                }
                Err(e) => fail(e.join("; ")),
            }
        }
        "clear-rolls" => {
            if let Ok(store) = keystore::open_store(db) {
                let _ = store.clear_roll_grants();
            }
            let text = match keystore::read_config_text(db) {
                Ok(t) => t,
                Err(e) => return fail(e),
            };
            match config::confirm_brain_consent(&text, None, Some(&[])) {
                Ok(out) => write(&out, "Cleared all legacy shared rolls (0 rolls shared)."),
                Err(e) => fail(e.join("; ")),
            }
        }
        "clear-handoff" | "clear" => {
            let mut store = match keystore::open_store(db) {
                Ok(s) => s,
                Err(e) => return fail(e),
            };
            match store.clear_handoff() {
                Ok(true) => {
                    println!("Cleared active shared handoff. Ordinary clipboard history was not changed.");
                    println!("Revocation stops future reads and cannot recall results already returned to a client.");
                    0
                }
                Ok(false) => {
                    println!("No active shared handoff to clear.");
                    0
                }
                Err(e) => fail(e.to_string()),
            }
        }
        "add" | "remove" => {
            let mut words = Vec::new();
            let mut rest = args.iter().skip(2);
            while let Some(word) = rest.next() {
                if word == "--db" {
                    rest.next();
                    continue;
                }
                words.push(word.clone());
            }
            let name = words.join(" ");
            let name = name.trim();
            if name.is_empty() {
                return fail(format!("usage: pasteroll brain {sub} ROLL"));
            }
            if sub == "add" && cfg.brain.legacy_consent_pending() {
                return fail(format!(
                    "Older sharing choices ({}) are paused pending confirmation. Review with `pasteroll brain status`, then run `pasteroll brain clear-rolls` (recommended) or `pasteroll brain confirm` before adding another roll.",
                    cfg.brain.rolls.join(", ")
                ));
            }
            let store = match keystore::open_store(db) {
                Ok(s) => s,
                Err(e) => return fail(e),
            };
            let choices = match brain::choices(&store) {
                Ok(c) => c,
                Err(e) => return fail(e),
            };
            let found = choices.iter().find(|c| c.name.to_lowercase() == name.to_lowercase());
            if sub == "remove" && found.is_none() {
                let mut rolls = cfg.brain.rolls.clone();
                let before = rolls.len();
                rolls.retain(|r| r.to_lowercase() != name.to_lowercase());
                if rolls.len() == before {
                    return fail(format!("{name:?} is not shared with agents."));
                }
                let _ = store.remove_roll_grant(name);
                let text = match keystore::read_config_text(db) {
                    Ok(t) => t,
                    Err(e) => return fail(e),
                };
                return match config::set_brain_rolls(&text, &rolls) {
                    Ok(text) => {
                        let shown = if rolls.is_empty() { "(none)".to_owned() } else { rolls.join(", ") };
                        write(&text, &format!("Shared rolls: {shown}."))
                    }
                    Err(e) => fail(e.join("; ")),
                };
            }
            let Some(found) = found else {
                let names: Vec<&str> = choices.iter().map(|c| c.name.as_str()).collect();
                return fail(format!("There is no roll called {name:?}. Rolls: {}.", names.join(", ")));
            };
            let mut rolls = cfg.brain.rolls.clone();
            let present = rolls.iter().any(|r| r.to_lowercase() == found.name.to_lowercase());
            let changed = if sub == "add" {
                if present {
                    if let Source::Custom(id) = found.source {
                        let _ = store.bind_roll_grant(&found.name, id);
                    }
                    println!("{} is already shared with agents.", found.name);
                    return 0;
                }
                rolls.push(found.name.clone());
                if let Source::Custom(id) = found.source {
                    let _ = store.bind_roll_grant(&found.name, id);
                }
                true
            } else if present {
                rolls.retain(|r| r.to_lowercase() != found.name.to_lowercase());
                let _ = store.remove_roll_grant(&found.name);
                true
            } else {
                println!("{} is not shared with agents.", found.name);
                false
            };
            if !changed {
                return 0;
            }
            let text = match keystore::read_config_text(db) {
                Ok(t) => t,
                Err(e) => return fail(e),
            };
            let updated = if sub == "add" {
                config::confirm_brain_consent(&text, None, Some(&rolls))
            } else {
                config::set_brain_rolls(&text, &rolls)
            };
            match updated {
                Ok(text) => {
                    let shown = if rolls.is_empty() { "(none)".to_owned() } else { rolls.join(", ") };
                    let extra = if sub == "remove" && !rolls.is_empty() && cfg.brain.legacy_consent_pending() {
                        " Remaining legacy rolls stay paused until `pasteroll brain confirm` or `pasteroll brain clear-rolls`."
                    } else {
                        ""
                    };
                    write(&text, &format!("Shared rolls: {shown}.{extra}"))
                }
                Err(e) => fail(e.join("; ")),
            }
        }
        other => fail(format!(
            "usage: pasteroll brain [status|on|off|confirm|clear-rolls|clear-handoff|add ROLL|remove ROLL] (got {other:?})"
        )),
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// Prints verified local STDIO MCP setup entries for supported clients with this executable's path.
pub fn mcp_config(db: &Path) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return fail(format!("could not find this program's path: {e}")),
    };
    let default_db = keystore::default_db().unwrap_or_default();
    let custom_db = db != default_db;

    println!("Pasteroll local MCP server (read-only over stdio)");
    println!("1. Enable local Agent access (grants zero clips by itself):");
    println!("   pasteroll brain on");
    println!("   (Or turn it on in Settings -> Agent access.)");
    println!();
    println!("2. Share only the clips you choose:");
    println!("   Open Pasteroll, select clip(s) or a saved Batch, and choose \"Share with agent...\" (Ctrl+Shift+A).");
    println!("   Nothing else in your clipboard history is readable by MCP tools.");
    println!();
    println!("3. Add the server once to your client:");
    println!();
    for client in SetupClient::ALL {
        println!("{}:", client.label());
        for line in setup_snippet(client, &exe, db, custom_db).lines() {
            println!("   {line}");
        }
        println!();
    }
    println!("Restart your client after adding its entry: MCP servers are loaded at startup.");
    println!("Privacy note: Pasteroll makes no network connection for MCP, but any connected client may send read clips to its model provider.");
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn setup_snippets_quote_windows_paths_propagate_custom_db_and_never_add_main() {
        let exe = PathBuf::from(r"C:\Program Files\Pasteroll Beta\pasteroll.exe");
        let db = PathBuf::from(r"D:\My Profile\Pasteroll\history.db");
        for client in SetupClient::ALL {
            let def = setup_snippet(client, &exe, &db, false);
            assert!(def.contains("pasteroll.exe"), "{client:?}: {def}");
            assert!(def.contains("mcp"), "{client:?}: {def}");
            assert!(!def.contains("--db"), "default profile should omit --db ({client:?}): {def}");
            assert!(!def.contains("brain add Main"), "must never recommend exposing Main: {def}");

            let custom = setup_snippet(client, &exe, &db, true);
            assert!(custom.contains("--db"), "custom db must propagate ({client:?}): {custom}");
            assert!(custom.contains("My Profile"), "custom db path present ({client:?}): {custom}");
            assert!(!custom.contains("brain add Main"), "{custom}");
        }
        let chatgpt = setup_snippet(SetupClient::ChatGptDesktop, &exe, &db, true);
        assert!(chatgpt.contains("STDIO") && chatgpt.contains("MCP servers"), "{chatgpt}");
    }
}
