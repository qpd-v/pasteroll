//! Settings -> Agent access window (local read-only MCP and temporary handoff controls).
//!
//! Runs on its own thread with a standard Win32 dialog message loop (`IsDialogMessageW`), reusing
//! `settingsui` light/dark styling and per-monitor DPI scaling. Never edits client config files
//! automatically; generates exact copy-pasteable setup instructions for the chosen client.

use crate::brain_cli::{self, SetupClient};
use crate::{app, clipboard, keystore, rollkeys, settingsui, shared_search};
use pasteroll_core::brain::{self, AccessState};
use pasteroll_core::config::{self, BrainSettings, BRAIN_CONSENT_VERSION};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const WIN_W: i32 = 884;
const WIN_H: i32 = 650;
const MARGIN: i32 = 16;
const GAP: i32 = 12;
const COL_W: i32 = 420;
const PAD: i32 = 16;
const CARD_H: i32 = 570;
const TIMER_REFRESH: usize = 81;

const ID_SAVE: i32 = 1;
const ID_CLOSE: i32 = 2;
const ID_STATUS: i32 = 150;

// Muted labels inside cards (160..=169 per settingsui::is_muted)
const ID_M_ENABLE_NOTE: i32 = 160;
const ID_M_REVOKE_NOTE: i32 = 161;
const ID_M_CLIENT_NOTE: i32 = 162;
const ID_M_LIMIT_NOTE: i32 = 163;
const ID_M_PLATFORM_NOTE: i32 = 164;

// Controls on cards (200..299)
const ID_ENABLED: i32 = 201;
const ID_LEGACY_TEXT: i32 = 202;
const ID_LEGACY_CLEAR: i32 = 203;
const ID_LEGACY_CONFIRM: i32 = 204;
const ID_SUMMARY: i32 = 205;
const ID_CLEAR_HANDOFF: i32 = 206;
const ID_OPEN_SEARCH: i32 = 207;
const ID_REDACT: i32 = 208;
const ID_OCR: i32 = 209;
const ID_IMAGES: i32 = 210;
const ID_PATHS: i32 = 211;
const ID_SOURCE_APP: i32 = 212;
const ID_MAX_CLIPS: i32 = 213;
const ID_MAX_CHARS: i32 = 214;
const ID_MAX_RESP: i32 = 215;
const ID_MAX_IMG_KB: i32 = 216;
const ID_HANDOFF_MIN: i32 = 217;
const ID_SEARCH_HK: i32 = 218;
const ID_SEARCH_HK_CLEAR: i32 = 219;
const ID_CLIENT_BASE: i32 = 220; // 220..=223
const ID_SNIPPET: i32 = 225;
const ID_COPY_SNIPPET: i32 = 226;

const SS_CENTERIMAGE_: u32 = 0x0200;
const SS_NOPREFIX_: u32 = 0x0080;

static OPEN_HWND: AtomicIsize = AtomicIsize::new(0);

struct State {
    font: HFONT,
    font_bold: HFONT,
    font_mono: HFONT,
    db: PathBuf,
    brain: BrainSettings,
    selected_client: usize,
    enabled: HWND,
    legacy_text: HWND,
    legacy_clear: HWND,
    legacy_confirm: HWND,
    summary: HWND,
    clear_btn: HWND,
    redact: HWND,
    ocr: HWND,
    images: HWND,
    paths: HWND,
    source_app: HWND,
    max_clips: HWND,
    max_chars: HWND,
    max_resp: HWND,
    max_img_kb: HWND,
    handoff_min: HWND,
    search_hk: HWND,
    snippet: HWND,
    status: HWND,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn s(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

fn set_text(h: HWND, text: &str) {
    let w = wide(text);
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
    }
}

fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(h, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got.min(n)])
    }
}

fn is_checked(h: HWND) -> bool {
    unsafe { SendMessageW(h, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1 }
}

fn set_checked(h: HWND, on: bool) {
    unsafe {
        SendMessageW(h, BM_SETCHECK, Some(WPARAM(usize::from(on))), Some(LPARAM(0)));
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Opens (or raises) the Agent access Settings window for the running profile.
pub fn open() {
    let existing = OPEN_HWND.load(Ordering::Relaxed);
    if existing != 0 {
        let hwnd = HWND(existing as *mut _);
        unsafe {
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                return;
            }
        }
        OPEN_HWND.store(0, Ordering::Relaxed);
    }
    let Some(db) = app::db_path() else { return };
    let _ = std::thread::Builder::new()
        .name("pasteroll-agent-settings".into())
        .spawn(move || {
            let _ = run_window(db);
        });
}

fn summary_text(db: &Path, brain: &BrainSettings) -> (String, bool) {
    let state = brain::access_state(brain);
    let mut lines = Vec::new();
    let mut has_handoff = false;
    match state {
        AccessState::Disabled => {
            lines.push("Status: Agent access is OFF (0 clips shared).".into());
        }
        AccessState::ConsentRequired => {
            lines.push(format!(
                "Status: PAUSED for legacy consent ({}).",
                brain.rolls.join(", ")
            ));
            lines.push("Clear or confirm legacy rolls before clients can read.".into());
        }
        AccessState::Active => {
            if let Ok(store) = keystore::open_store(db) {
                let now = now_secs();
                match store.handoff_items_meta(now) {
                    Ok(Some((h, items))) => {
                        has_handoff = true;
                        let mins = (h.remaining_secs(now) + 59) / 60;
                        lines.push(format!(
                            "Active handoff {}: {} item(s), ~{}m remaining.",
                            h.handoff_id, h.item_count, mins
                        ));
                        let mut perm_list = vec!["text/names"];
                        if h.permissions.include_paths {
                            perm_list.push("paths");
                        }
                        if h.permissions.include_ocr {
                            perm_list.push("OCR");
                        }
                        if h.permissions.include_images {
                            perm_list.push("pictures");
                        }
                        if h.permissions.include_source_app {
                            perm_list.push("app");
                        }
                        lines.push(format!("Permitted: {}", perm_list.join(", ")));
                        for it in items.iter().take(6) {
                            let kind = match it.kind {
                                pasteroll_core::Kind::Text => "Text",
                                pasteroll_core::Kind::Files => "Files",
                                pasteroll_core::Kind::Image => "Picture",
                            };
                            let preview = if it.secret_reason.is_some() {
                                "[withheld]"
                            } else if !it.preview.is_empty() {
                                it.preview.lines().next().unwrap_or("")
                            } else {
                                "(no preview)"
                            };
                            lines.push(format!("  {} · {} · {}", it.handle, kind, preview));
                        }
                        if items.len() > 6 {
                            lines.push(format!("  ... and {} more", items.len() - 6));
                        }
                    }
                    _ => {
                        lines.push("Active handoff: none (0 clips shared via handoff).".into());
                        lines.push("Select clips in the carousel and press Ctrl+Shift+A or right-click -> Share with agent...".into());
                    }
                }
            } else {
                lines.push("Active handoff: could not inspect history right now.".into());
            }
            if !brain.rolls.is_empty() {
                lines.push(format!("Confirmed legacy rolls: {}", brain.rolls.join(", ")));
            }
        }
    }
    (to_crlf(&lines.join("\n")), has_handoff)
}

fn current_snippet(db: &Path, client_idx: usize) -> String {
    let client = SetupClient::ALL.get(client_idx).copied().unwrap_or(SetupClient::Codex);
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pasteroll.exe"));
    let custom_db = keystore::default_db().ok().is_some_and(|def| def != db);
    to_crlf(&brain_cli::setup_snippet(client, &exe, db, custom_db))
}

fn refresh_live() {
    ST.with(|cell| {
        let Ok(mut g) = cell.try_borrow_mut() else { return };
        let Some(st) = g.as_mut() else { return };
        if let Ok(cfg) = keystore::load_config(&st.db) {
            st.brain.rolls = cfg.brain.rolls;
            st.brain.consent_version = cfg.brain.consent_version;
        }
        let pending = st.brain.legacy_consent_pending();
        unsafe {
            let _ = EnableWindow(st.legacy_clear, pending);
            let _ = EnableWindow(st.legacy_confirm, pending);
        }
        let legacy_msg = if pending {
            format!("Legacy rolls awaiting review: {}", st.brain.rolls.join(", "))
        } else if st.brain.rolls.is_empty() {
            "Legacy rolls: none (recommended; use temporary handoffs).".to_owned()
        } else {
            format!("Confirmed legacy rolls: {}", st.brain.rolls.join(", "))
        };
        set_text(st.legacy_text, &legacy_msg);
        let mut live_brain = st.brain.clone();
        live_brain.enabled = is_checked(st.enabled);
        let (summary, has_handoff) = summary_text(&st.db, &live_brain);
        set_text(st.summary, &summary);
        unsafe {
            let _ = EnableWindow(st.clear_btn, has_handoff);
        }
    });
}

fn set_status(msg: &str) {
    ST.with(|cell| {
        if let Ok(g) = cell.try_borrow() {
            if let Some(st) = g.as_ref() {
                set_text(st.status, msg);
            }
        }
    });
}

fn parse_u32_field(h: HWND, name: &str, min: u32, max: u32) -> Result<u32, String> {
    let raw = get_text(h);
    let val = raw
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("{name} must be a whole number ({min}..={max})."))?;
    if val < min || val > max {
        return Err(format!("{name} must be between {min} and {max}."));
    }
    Ok(val)
}

fn save_settings() {
    let collected = ST.with(|cell| {
        let Ok(mut g) = cell.try_borrow_mut() else { return None };
        let st = g.as_mut()?;
        let mut next = st.brain.clone();
        next.enabled = is_checked(st.enabled);
        next.redact_secrets = is_checked(st.redact);
        next.include_ocr = is_checked(st.ocr);
        next.include_images = is_checked(st.images);
        next.include_paths = is_checked(st.paths);
        next.include_source_app = is_checked(st.source_app);

        let max_clips = match parse_u32_field(
            st.max_clips,
            "Max clips",
            config::BRAIN_CLIPS_MIN as u32,
            config::BRAIN_CLIPS_MAX as u32,
        ) {
            Ok(v) => v as usize,
            Err(e) => return Some(Err(e)),
        };
        let max_chars = match parse_u32_field(
            st.max_chars,
            "Max clip chars",
            config::BRAIN_CHARS_MIN as u32,
            config::BRAIN_CHARS_MAX as u32,
        ) {
            Ok(v) => v as usize,
            Err(e) => return Some(Err(e)),
        };
        let max_resp = match parse_u32_field(
            st.max_resp,
            "Max response chars",
            config::BRAIN_RESPONSE_CHARS_MIN as u32,
            config::BRAIN_RESPONSE_CHARS_MAX as u32,
        ) {
            Ok(v) => v as usize,
            Err(e) => return Some(Err(e)),
        };
        let max_img_kb = match parse_u32_field(
            st.max_img_kb,
            "Max image KB",
            config::BRAIN_IMAGE_KB_MIN as u32,
            config::BRAIN_IMAGE_KB_MAX as u32,
        ) {
            Ok(v) => v as usize,
            Err(e) => return Some(Err(e)),
        };
        let handoff_min = match parse_u32_field(
            st.handoff_min,
            "Handoff expiry (min)",
            config::BRAIN_HANDOFF_MINUTES_MIN,
            config::BRAIN_HANDOFF_MINUTES_MAX,
        ) {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let raw_hk = unsafe { SendMessageW(st.search_hk, HKM_GETHOTKEY, None, None) }.0 as u16;
        let hk_combo = match rollkeys::combo_of((raw_hk & 0xFF) as u8, (raw_hk >> 8) as u8) {
            Ok(c) => c,
            Err(e) => return Some(Err(format!("Shared-items hotkey: {e}"))),
        };

        next.max_clips = max_clips;
        next.max_clip_chars = max_chars;
        next.max_response_chars = max_resp;
        next.max_image_kb = max_img_kb;
        next.handoff_minutes = handoff_min;
        next.search_window_key = hk_combo;

        let db = st.db.clone();
        match keystore::edit_config(&db, |text| {
            config::set_brain_settings(text, &next).map_err(|e| e.join("; "))
        }) {
            Ok(()) => {
                if !next.enabled {
                    if let Ok(mut store) = keystore::open_store(&db) {
                        let _ = store.clear_handoff();
                    }
                }
                st.brain = next;
                Some(Ok(()))
            }
            Err(e) => Some(Err(e)),
        }
    });

    match collected {
        Some(Ok(())) => {
            app::notify_agent_changed();
            refresh_live();
            set_status("Saved Agent access settings. Restart running MCP clients if needed.");
        }
        Some(Err(e)) => set_status(&e),
        None => {}
    }
}

fn handle_legacy(clear: bool) {
    let res = ST.with(|cell| {
        let Ok(mut g) = cell.try_borrow_mut() else { return None };
        let st = g.as_mut()?;
        let db = st.db.clone();
        let rolls: Vec<String> = if clear { Vec::new() } else { st.brain.rolls.clone() };
        let edit_res = keystore::edit_config(&db, |text| {
            config::confirm_brain_consent(text, None, Some(&rolls)).map_err(|e| e.join("; "))
        });
        match edit_res {
            Ok(()) => {
                if let Ok(store) = keystore::open_store(&db) {
                    let _ = store.clear_roll_grants();
                    if !clear {
                        if let Ok(existing) = store.rolls() {
                            for name in &rolls {
                                if let Some(r) = existing.iter().find(|r| r.name.eq_ignore_ascii_case(name)) {
                                    let _ = store.bind_roll_grant(&r.name, r.id);
                                }
                            }
                        }
                    }
                }
                st.brain.rolls = rolls;
                st.brain.consent_version = BRAIN_CONSENT_VERSION;
                Some(Ok(()))
            }
            Err(e) => Some(Err(e)),
        }
    });
    match res {
        Some(Ok(())) => {
            app::notify_agent_changed();
            refresh_live();
            set_status(if clear {
                "Cleared legacy rolls (recommended). Temporary handoffs are ready."
            } else {
                "Confirmed legacy rolls for versioned consent."
            });
        }
        Some(Err(e)) => set_status(&e),
        None => {}
    }
}

fn clear_handoff_now() {
    let cleared = ST.with(|cell| {
        let Ok(g) = cell.try_borrow() else { return None };
        let st = g.as_ref()?;
        keystore::open_store(&st.db).ok().and_then(|mut s| s.clear_handoff().ok())
    });
    app::notify_agent_changed();
    refresh_live();
    set_status(match cleared {
        Some(true) => "Cleared shared items. Revocation stops future reads only; history unchanged.",
        Some(false) => "No active shared items to clear.",
        None => "Could not access history to clear shared items.",
    });
}

fn copy_snippet_now(hwnd: HWND) {
    let text = ST.with(|cell| {
        let Ok(g) = cell.try_borrow() else { return None };
        let st = g.as_ref()?;
        let client = SetupClient::ALL
            .get(st.selected_client)
            .copied()
            .unwrap_or(SetupClient::Codex);
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pasteroll.exe"));
        let custom_db = keystore::default_db().ok().is_some_and(|def| def != st.db);
        Some((client.label(), brain_cli::setup_snippet(client, &exe, &st.db, custom_db)))
    });
    if let Some((label, snippet)) = text {
        let formats = clipboard::Formats::register();
        match clipboard::set_text(hwnd, &formats, &snippet) {
            Ok(()) => set_status(&format!("Copied {label} setup instructions to clipboard.")),
            Err(e) => set_status(&format!("Could not copy setup instructions: {e}")),
        }
    }
}

fn run_window(db: PathBuf) -> windows::core::Result<()> {
    let cfg = keystore::load_config(&db).unwrap_or_default();
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH::default(),
            hIcon: LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16)).unwrap_or_default(),
            lpszClassName: w!("PasterollAgentSettings"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("PasterollAgentSettings"),
            w!("Pasteroll — Agent access"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        OPEN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let make_font = |name: PCWSTR, tenths: i32, weight: i32| {
            CreateFontW(
                -((tenths * dpi as i32) / 720),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                name,
            )
        };
        let font = make_font(w!("Segoe UI"), 90, 400);
        let font_bold = make_font(w!("Segoe UI"), 100, 600);
        let font_mono = make_font(w!("Consolas"), 85, 400);

        let theme = settingsui::Theme::current();
        settingsui::apply_title_bar(hwnd, theme.dark);
        let mut look = settingsui::Look::new(theme, font);
        look.dpi = dpi;
        let left_x = MARGIN;
        let right_x = MARGIN + COL_W + GAP;
        look.cards.push([left_x, MARGIN, COL_W, CARD_H]);
        look.cards.push([right_x, MARGIN, COL_W, CARD_H]);

        let child = |class: PCWSTR, text: &str, st: u32, r: [i32; 4], id: i32, f: HFONT| -> HWND {
            let t = wide(text);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR(t.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(st),
                s(r[0], dpi),
                s(r[1], dpi),
                s(r[2], dpi),
                s(r[3], dpi),
                Some(hwnd),
                Some(HMENU(id as usize as *mut _)),
                Some(hinst.into()),
                None,
            )
            .unwrap_or_default();
            SendMessageW(h, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            h
        };

        let cw = COL_W - 2 * PAD;
        // ---- Left card: Permissions & Active Handoff ----
        let lx = left_x + PAD;
        child(w!("STATIC"), "Agent access (local MCP)", SS_NOPREFIX_, [lx, MARGIN + 14, cw, 22], 250, font_bold);
        let enabled = child(
            w!("BUTTON"),
            "Enable local Agent access (MCP)",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 40, cw, 22],
            ID_ENABLED,
            font,
        );
        set_checked(enabled, cfg.brain.enabled);
        child(
            w!("STATIC"),
            "Enabling alone shares 0 clips. Any connected local MCP client on this profile can read shared items.",
            SS_NOPREFIX_,
            [lx, MARGIN + 64, cw, 32],
            ID_M_ENABLE_NOTE,
            font,
        );
        let legacy_text = child(w!("STATIC"), "", SS_NOPREFIX_, [lx, MARGIN + 100, cw, 20], ID_LEGACY_TEXT, font);
        let legacy_clear = child(
            w!("BUTTON"),
            "Clear legacy rolls",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 122, 136, 26],
            ID_LEGACY_CLEAR,
            font,
        );
        let legacy_confirm = child(
            w!("BUTTON"),
            "Confirm legacy rolls",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [lx + 144, MARGIN + 122, 148, 26],
            ID_LEGACY_CONFIRM,
            font,
        );
        look.fields.push([lx, MARGIN + 156, cw, 102]);
        let summary = child(
            w!("EDIT"),
            "",
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            [lx + 6, MARGIN + 160, cw - 12, 94],
            ID_SUMMARY,
            font,
        );
        settingsui::theme_control(summary, theme.dark);
        let clear_btn = child(
            w!("BUTTON"),
            "Clear shared items",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 266, 142, 28],
            ID_CLEAR_HANDOFF,
            font,
        );
        child(
            w!("BUTTON"),
            "Search shared items...",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [lx + 150, MARGIN + 266, 158, 28],
            ID_OPEN_SEARCH,
            font,
        );
        child(
            w!("STATIC"),
            "Clearing stops future reads only; prior agent answers are not recalled. History stays intact.",
            SS_NOPREFIX_,
            [lx, MARGIN + 298, cw, 36],
            ID_M_REVOKE_NOTE,
            font,
        );

        let redact = child(
            w!("BUTTON"),
            "Withhold likely credentials / secrets (imperfect; check screenshots)",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 340, cw, 22],
            ID_REDACT,
            font,
        );
        set_checked(redact, cfg.brain.redact_secrets);
        let ocr = child(
            w!("BUTTON"),
            "Allow local OCR text in legacy rolls (never triggers scans)",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 364, cw, 22],
            ID_OCR,
            font,
        );
        set_checked(ocr, cfg.brain.include_ocr);
        let images = child(
            w!("BUTTON"),
            "Allow full pictures (screenshots may show secrets OCR misses)",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 388, cw, 22],
            ID_IMAGES,
            font,
        );
        set_checked(images, cfg.brain.include_images);
        let paths = child(
            w!("BUTTON"),
            "Allow full file paths (Pasteroll never shares file contents)",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 412, cw, 22],
            ID_PATHS,
            font,
        );
        set_checked(paths, cfg.brain.include_paths);
        let source_app = child(
            w!("BUTTON"),
            "Allow source app metadata",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            [lx, MARGIN + 436, cw, 22],
            ID_SOURCE_APP,
            font,
        );
        set_checked(source_app, cfg.brain.include_source_app);

        // Request limits row 1 & 2
        let mut num_field = |lbl: &str, val: String, x: i32, y: i32, id: i32| -> HWND {
            child(w!("STATIC"), lbl, SS_NOPREFIX_ | SS_CENTERIMAGE_, [x, y, 76, 22], 251, font);
            look.fields.push([x + 78, y - 1, 50, 24]);
            let e = child(
                w!("EDIT"),
                &val,
                (ES_NUMBER | ES_AUTOHSCROLL) as u32 | WS_TABSTOP.0,
                [x + 82, y + 2, 42, 18],
                id,
                font,
            );
            SendMessageW(e, EM_SETLIMITTEXT, Some(WPARAM(6)), Some(LPARAM(0)));
            e
        };
        let max_clips = num_field("Max clips:", cfg.brain.max_clips.to_string(), lx, MARGIN + 466, ID_MAX_CLIPS);
        let max_chars = num_field("Clip chars:", cfg.brain.max_clip_chars.to_string(), lx + 132, MARGIN + 466, ID_MAX_CHARS);
        let max_resp = num_field("Resp chars:", cfg.brain.max_response_chars.to_string(), lx + 264, MARGIN + 466, ID_MAX_RESP);
        let max_img_kb = num_field("Image KB:", cfg.brain.max_image_kb.to_string(), lx, MARGIN + 496, ID_MAX_IMG_KB);
        let handoff_min = num_field("Expiry (m):", cfg.brain.handoff_minutes.to_string(), lx + 132, MARGIN + 496, ID_HANDOFF_MIN);
        child(
            w!("STATIC"),
            "Per-request limits.",
            SS_NOPREFIX_ | SS_CENTERIMAGE_,
            [lx + 264, MARGIN + 496, 126, 22],
            ID_M_LIMIT_NOTE,
            font,
        );

        // Optional Windows hotkey for Phase 4 shared-items search window
        child(
            w!("STATIC"),
            "Shared-items hotkey:",
            SS_NOPREFIX_ | SS_CENTERIMAGE_,
            [lx, MARGIN + 528, 126, 24],
            252,
            font,
        );
        let search_hk = child(
            w!("msctls_hotkey32"),
            "",
            WS_TABSTOP.0,
            [lx + 130, MARGIN + 527, 184, 26],
            ID_SEARCH_HK,
            font,
        );
        SendMessageW(
            search_hk,
            HKM_SETRULES,
            Some(WPARAM((HKCOMB_NONE | HKCOMB_S) as usize)),
            Some(LPARAM((HOTKEYF_CONTROL | HOTKEYF_ALT) as isize)),
        );
        if let Some(c) = cfg.brain.search_window_key {
            let (vk, mods) = rollkeys::hotkey_of(&c);
            let ext = if matches!(c.key, pasteroll_core::bindings::ComboKey::Char(_) | pasteroll_core::bindings::ComboKey::F(_)) {
                0
            } else {
                HOTKEYF_EXT as u16
            };
            SendMessageW(
                search_hk,
                HKM_SETHOTKEY,
                Some(WPARAM(usize::from(vk) | (usize::from(u16::from(mods) | ext) << 8))),
                Some(LPARAM(0)),
            );
        }
        child(
            w!("BUTTON"),
            "None",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [lx + 322, MARGIN + 527, 62, 26],
            ID_SEARCH_HK_CLEAR,
            font,
        );

        // ---- Right card: Client Setup ----
        let rx = right_x + PAD;
        child(w!("STATIC"), "Connect a local MCP client", SS_NOPREFIX_, [rx, MARGIN + 14, cw, 22], 253, font_bold);
        child(
            w!("STATIC"),
            "Runs locally via pasteroll mcp over stdio. Connected clients may send shared results to their model provider.",
            SS_NOPREFIX_,
            [rx, MARGIN + 40, cw, 32],
            ID_M_CLIENT_NOTE,
            font,
        );
        for (i, client) in SetupClient::ALL.iter().enumerate() {
            let col = (i % 2) as i32;
            let row = (i / 2) as i32;
            let extra = if i == 0 { WS_GROUP.0 | WS_TABSTOP.0 } else { 0 };
            let short_label = match client {
                SetupClient::Codex => "Codex (config.toml)",
                SetupClient::ClaudeCode => "Claude Code (CLI)",
                SetupClient::OpenCode => "OpenCode (JSON)",
                SetupClient::ChatGptDesktop => "ChatGPT desktop (STDIO)",
            };
            let r = child(
                w!("BUTTON"),
                short_label,
                BS_AUTORADIOBUTTON as u32 | extra,
                [rx + col * 194, MARGIN + 78 + row * 24, 188, 22],
                ID_CLIENT_BASE + i as i32,
                font,
            );
            if i == 0 {
                set_checked(r, true);
            }
        }
        look.fields.push([rx, MARGIN + 132, cw, 330]);
        let snippet = child(
            w!("EDIT"),
            &current_snippet(&db, 0),
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_AUTOHSCROLL) as u32
                | WS_VSCROLL.0
                | WS_HSCROLL.0
                | WS_TABSTOP.0,
            [rx + 6, MARGIN + 136, cw - 12, 322],
            ID_SNIPPET,
            font_mono,
        );
        settingsui::theme_control(snippet, theme.dark);
        child(
            w!("BUTTON"),
            "Copy setup instructions",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [rx, MARGIN + 470, 176, 30],
            ID_COPY_SNIPPET,
            font,
        );
        child(
            w!("STATIC"),
            "Windows local stdio MCP. Pasteroll never modifies client config files automatically. For desktop-control tools, use Tray -> Search shared items or set the hotkey on the left.",
            SS_NOPREFIX_,
            [rx, MARGIN + 508, cw, 50],
            ID_M_PLATFORM_NOTE,
            font,
        );

        // ---- Bottom bar ----
        let by = MARGIN + CARD_H + 14;
        let status = child(w!("STATIC"), "", SS_NOPREFIX_ | SS_CENTERIMAGE_, [MARGIN, by, WIN_W - 2 * MARGIN - 190, 32], ID_STATUS, font);
        child(w!("BUTTON"), "Close", BS_PUSHBUTTON as u32 | WS_TABSTOP.0, [WIN_W - MARGIN - 176, by, 84, 32], ID_CLOSE, font);
        child(w!("BUTTON"), "Save", BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0, [WIN_W - MARGIN - 84, by, 84, 32], ID_SAVE, font);

        settingsui::install(look);
        ST.with(|cell| {
            *cell.borrow_mut() = Some(State {
                font,
                font_bold,
                font_mono,
                db,
                brain: cfg.brain,
                selected_client: 0,
                enabled,
                legacy_text,
                legacy_clear,
                legacy_confirm,
                summary,
                clear_btn,
                redact,
                ocr,
                images,
                paths,
                source_app,
                max_clips,
                max_chars,
                max_resp,
                max_img_kb,
                handoff_min,
                search_hk,
                snippet,
                status,
            });
        });
        refresh_live();
        SetTimer(Some(hwnd), TIMER_REFRESH, 1500, None);

        let mut r = RECT { left: 0, top: 0, right: s(WIN_W, dpi), bottom: s(WIN_H, dpi) };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let mut work = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let x = work.left + ((work.right - work.left) - ww) / 2;
        let y = work.top + ((work.bottom - work.top) - wh) / 3;
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), x.max(work.left), y.max(work.top), ww, wh, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        OPEN_HWND.store(0, Ordering::Relaxed);
        ST.with(|cell| {
            if let Some(st) = cell.borrow_mut().take() {
                let _ = DeleteObject(st.font.into());
                let _ = DeleteObject(st.font_bold.into());
                let _ = DeleteObject(st.font_mono.into());
            }
        });
        settingsui::remove();
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let painted = settingsui::with(|l| settingsui::paint_background(hwnd, HDC(wparam.0 as *mut _), l));
                if painted.is_some() { LRESULT(1) } else { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let id = GetDlgCtrlID(HWND(lparam.0 as *mut _));
                let kind = if msg == WM_CTLCOLORSTATIC && id != ID_SUMMARY && id != ID_SNIPPET {
                    settingsui::ControlKind::Label
                } else {
                    settingsui::ControlKind::Field
                };
                settingsui::control_colors(HDC(wparam.0 as *mut _), id, kind)
                    .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
            }
            WM_NOTIFY => settingsui::custom_draw(hwnd, lparam).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam)),
            WM_TIMER if wparam.0 == TIMER_REFRESH => {
                refresh_live();
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if code == BN_CLICKED {
                    match id {
                        ID_SAVE => save_settings(),
                        ID_CLOSE => {
                            let _ = DestroyWindow(hwnd);
                        }
                        ID_ENABLED => refresh_live(),
                        ID_LEGACY_CLEAR => handle_legacy(true),
                        ID_LEGACY_CONFIRM => handle_legacy(false),
                        ID_CLEAR_HANDOFF => clear_handoff_now(),
                        ID_OPEN_SEARCH => {
                            let db = ST.with(|c| c.try_borrow().ok().and_then(|g| g.as_ref().map(|s| s.db.clone())));
                            if let Some(db) = db {
                                shared_search::open(db, None);
                            }
                        }
                        ID_SEARCH_HK_CLEAR => {
                            ST.with(|c| {
                                if let Ok(g) = c.try_borrow() {
                                    if let Some(st) = g.as_ref() {
                                        SendMessageW(st.search_hk, HKM_SETHOTKEY, Some(WPARAM(0)), Some(LPARAM(0)));
                                    }
                                }
                            });
                        }
                        ID_COPY_SNIPPET => copy_snippet_now(hwnd),
                        x if (ID_CLIENT_BASE..ID_CLIENT_BASE + SetupClient::ALL.len() as i32).contains(&x) => {
                            let idx = (x - ID_CLIENT_BASE) as usize;
                            ST.with(|c| {
                                if let Ok(mut g) = c.try_borrow_mut() {
                                    if let Some(st) = g.as_mut() {
                                        st.selected_client = idx;
                                        let text = current_snippet(&st.db, idx);
                                        set_text(st.snippet, &text);
                                    }
                                }
                            });
                        }
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                let name = if lparam.0 == 0 {
                    String::new()
                } else {
                    PCWSTR(lparam.0 as *const u16).to_string().unwrap_or_default()
                };
                if name == "ImmersiveColorSet" {
                    let theme = settingsui::Theme::current();
                    settingsui::with(|l| l.retheme(theme));
                    settingsui::apply_title_bar(hwnd, theme.dark);
                    let edits = ST.with(|c| c.try_borrow().ok().and_then(|g| g.as_ref().map(|s| [s.summary, s.snippet])));
                    for e in edits.into_iter().flatten() {
                        settingsui::theme_control(e, theme.dark);
                    }
                    let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
