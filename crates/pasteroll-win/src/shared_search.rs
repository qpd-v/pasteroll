//! Normal, focusable, accessible "Shared items" search window for Windows.
//!
//! Because release-mode carousel hooks intentionally ignore injected input (preserving Pasteroll's
//! input-spoofing protection), desktop-control tools (such as ChatGPT Skydive) and accessibility
//! workflows that cannot drive low-level-hook overlays can open this ordinary Win32 window from the
//! tray menu or an optional Windows hotkey (`brain.search_window_key`).
//!
//! Strictly reads ONLY items authorized by `pasteroll_core::brain` (active temporary handoff or
//! explicitly confirmed legacy rolls, with secret redaction enforced). Pressing Copy or Escape
//! closes the window and restores focus to the previous foreground window without typing into it.
//! Note: a focused view is a convenience, not a security boundary for software with desktop control.

use crate::{app, clipboard, keystore, settingsui};
use pasteroll_core::brain::{self, AccessState, ItemRef, ListEntry, QueryFilter, Scope};
use pasteroll_core::store::Kind;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

const WIN_W: i32 = 620;
const WIN_H: i32 = 520;
const MARGIN: i32 = 16;
const PAD: i32 = 14;
const CARD_W: i32 = WIN_W - 2 * MARGIN;
const CARD_H: i32 = 436;

const ID_COPY: i32 = 1;
const ID_CLOSE: i32 = 2;
const ID_STATUS: i32 = 150;
const ID_NOTE: i32 = 160;
const ID_HEADER: i32 = 201;
const ID_SEARCH: i32 = 202;
const ID_LIST: i32 = 203;
const ID_PREVIEW: i32 = 204;
const ID_CLEAR: i32 = 1002;

const SS_CENTERIMAGE_: u32 = 0x0200;
const SS_NOPREFIX_: u32 = 0x0080;

static OPEN_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedRow {
    pub handle: String,
    pub kind: Kind,
    pub label: String,
    pub preview: String,
    pub secret_withheld: bool,
}

struct State {
    prev_fg: Option<HWND>,
    font: HFONT,
    font_bold: HFONT,
    db: PathBuf,
    rows: Vec<SharedRow>,
    header: HWND,
    search: HWND,
    list: HWND,
    preview: HWND,
    copy_btn: HWND,
    clear_btn: HWND,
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

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn to_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Captures the current foreground window if it is a real external window (not our own process).
pub fn capture_previous_foreground() -> Option<HWND> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || !IsWindow(Some(fg)).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
        Some(fg)
    }
}

/// Restores focus cleanly to `prev_fg` when the search window closes without typing anything.
fn restore_focus(prev_fg: Option<HWND>) {
    if let Some(target) = prev_fg {
        unsafe {
            if IsWindow(Some(target)).as_bool() && IsWindowVisible(target).as_bool() {
                let _ = SetForegroundWindow(target);
            }
        }
    }
}

/// Loads authorized shared items for the current query using the unified `pasteroll_core::brain` policy.
pub fn query_shared_rows(
    db: &Path,
    query: &str,
    now: i64,
) -> (String, Vec<SharedRow>, bool) {
    let cfg = match keystore::load_config(db) {
        Ok(c) => c,
        Err(_) => return ("Could not read Pasteroll configuration.".into(), Vec::new(), false),
    };
    match brain::access_state(&cfg.brain) {
        AccessState::Disabled => {
            return (
                "Agent access is OFF. Use Share with agent... (Ctrl+Shift+A) or Settings -> Agent access.".into(),
                Vec::new(),
                false,
            );
        }
        AccessState::ConsentRequired => {
            return (
                "Legacy roll sharing is paused for consent. Review in Settings -> Agent access.".into(),
                Vec::new(),
                false,
            );
        }
        AccessState::Active => {}
    }
    let store = match keystore::open_store(db) {
        Ok(s) => s,
        Err(_) => return ("Could not open Pasteroll history.".into(), Vec::new(), false),
    };
    let active_handoff = store.active_handoff(now).ok().flatten();
    let has_handoff = active_handoff.is_some();
    let scope = if has_handoff { Scope::Handoff } else { Scope::All };
    let filter = QueryFilter {
        scope,
        roll: None,
        query: (!query.trim().is_empty()).then(|| query.to_owned()),
        since_minutes: None,
        kind: None,
        source_app: None,
        favorites_only: false,
        limit: Some(cfg.brain.max_clips),
        include_preview: true,
        include_images: None,
    };
    let Ok(listed) = brain::list(&store, &cfg.brain, &filter, now) else {
        return ("Could not read shared items.".into(), Vec::new(), has_handoff);
    };
    let header = if let Some(h) = active_handoff {
        let mins = (h.remaining_secs(now) + 59) / 60;
        format!("Active handoff {}: {} item(s), ~{}m left", h.handoff_id, h.item_count, mins)
    } else if !cfg.brain.rolls.is_empty() {
        format!("Confirmed legacy rolls: {}", cfg.brain.rolls.join(", "))
    } else {
        "No shared items right now. Use Share with agent... (Ctrl+Shift+A) in the carousel.".into()
    };
    let rows = listed.entries.into_iter().map(entry_to_row).collect();
    (header, rows, has_handoff)
}

fn entry_to_row(e: ListEntry) -> SharedRow {
    let kind_label = match e.kind {
        Kind::Text => "Text",
        Kind::Files => "Files",
        Kind::Image => "Picture",
    };
    let secret_withheld = e.withheld_reason.is_some();
    let summary = if let Some(reason) = &e.withheld_reason {
        format!("[withheld: {reason}]")
    } else if let Some(p) = &e.preview {
        p.lines().next().unwrap_or("").chars().take(72).collect()
    } else {
        "(no preview)".into()
    };
    let label = format!("{} · {} · {}", e.handle, kind_label, summary);
    let mut detail = Vec::new();
    detail.push(format!("ID: {} ({kind_label})", e.handle));
    if let Some(app) = &e.source_app {
        detail.push(format!("App: {app}"));
    }
    if !e.representations.is_empty() {
        detail.push(format!("Available: {}", e.representations.join(", ")));
    }
    if let Some(reason) = &e.withheld_reason {
        detail.push(format!("Withheld by secret protection ({reason})."));
    } else if let Some(p) = &e.preview {
        detail.push(String::new());
        detail.push(p.clone());
    }
    SharedRow {
        handle: e.handle.clone(),
        kind: e.kind,
        label,
        preview: detail.join("\n"),
        secret_withheld,
    }
}

/// Opens (or focuses) the accessible Shared items search window.
pub fn open(db: PathBuf, prev_fg: Option<HWND>) {
    let prev_raw = prev_fg.map(|h| h.0 as isize).unwrap_or(0);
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
    let _ = std::thread::Builder::new()
        .name("pasteroll-shared-search".into())
        .spawn(move || {
            let prev = (prev_raw != 0).then_some(HWND(prev_raw as *mut _));
            let _ = run_window(db, prev);
        });
}

fn reload_list() {
    ST.with(|cell| {
        let Ok(mut g) = cell.try_borrow_mut() else { return };
        let Some(st) = g.as_mut() else { return };
        let q = get_text(st.search);
        let (header, rows, has_handoff) = query_shared_rows(&st.db, &q, now_secs());
        set_text(st.header, &header);
        unsafe {
            SendMessageW(st.list, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for row in &rows {
                let w = wide(&row.label);
                SendMessageW(st.list, LB_ADDSTRING, Some(WPARAM(0)), Some(LPARAM(w.as_ptr() as isize)));
            }
            if !rows.is_empty() {
                SendMessageW(st.list, LB_SETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)));
            }
            let _ = EnableWindow(st.copy_btn, !rows.is_empty());
            let _ = EnableWindow(st.clear_btn, has_handoff);
        }
        st.rows = rows;
    });
    update_preview();
}

fn update_preview() {
    ST.with(|cell| {
        let Ok(g) = cell.try_borrow() else { return };
        let Some(st) = g.as_ref() else { return };
        let sel = unsafe { SendMessageW(st.list, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))) }.0;
        let text = if sel >= 0 {
            st.rows
                .get(sel as usize)
                .map(|r| to_crlf(&r.preview))
                .unwrap_or_default()
        } else if st.rows.is_empty() {
            "No matching shared items.".into()
        } else {
            String::new()
        };
        set_text(st.preview, &text);
    });
}

fn copy_selected_and_close(hwnd: HWND) {
    let target = ST.with(|cell| {
        let Ok(g) = cell.try_borrow() else { return None };
        let st = g.as_ref()?;
        let sel = unsafe { SendMessageW(st.list, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))) }.0;
        if sel < 0 {
            return None;
        }
        let row = st.rows.get(sel as usize)?;
        Some((st.db.clone(), row.handle.clone(), row.secret_withheld, st.prev_fg))
    });
    let Some((db, handle, secret_withheld, prev_fg)) = target else { return };
    if secret_withheld {
        ST.with(|c| {
            if let Ok(g) = c.try_borrow() {
                if let Some(st) = g.as_ref() {
                    set_text(st.status, "This item is withheld by secret protection.");
                }
            }
        });
        return;
    }
    let cfg = match keystore::load_config(&db) {
        Ok(c) => c,
        Err(_) => return,
    };
    let store = match keystore::open_store(&db) {
        Ok(s) => s,
        Err(_) => return,
    };
    let Some(item_ref) = ItemRef::parse_str(&handle) else { return };
    let Ok(res) = brain::get_many(&store, &cfg.brain, &[item_ref], true, now_secs()) else {
        return;
    };
    let Some(item) = res.clips.into_iter().next() else {
        ST.with(|c| {
            if let Ok(g) = c.try_borrow() {
                if let Some(st) = g.as_ref() {
                    set_text(st.status, "Item is no longer shared or expired.");
                }
            }
        });
        reload_list();
        return;
    };
    let formats = clipboard::Formats::register();
    let write_res: Result<(), String> = if let Some(png) = &item.image_png {
        match pasteroll_core::image::decode_png(png) {
            Some(rgba) => clipboard::set_image(hwnd, &formats, png, &rgba).map_err(|e| e.to_string()),
            None => Err("Could not decode image.".into()),
        }
    } else if item.paths_allowed && !item.files.is_empty() {
        clipboard::set_files(hwnd, &formats, &item.files).map_err(|e| e.to_string())
    } else if let Some(text) = &item.text {
        clipboard::set_text(hwnd, &formats, text).map_err(|e| e.to_string())
    } else if let Some(ocr) = &item.ocr_text {
        clipboard::set_text(hwnd, &formats, ocr).map_err(|e| e.to_string())
    } else if !item.file_names.is_empty() {
        clipboard::set_text(hwnd, &formats, &item.file_names.join("\r\n")).map_err(|e| e.to_string())
    } else {
        Err("Nothing copyable is permitted for this item (e.g., pictures/OCR off).".into())
    };
    match write_res {
        Ok(()) => unsafe {
            let _ = DestroyWindow(hwnd);
            restore_focus(prev_fg);
        },
        Err(e) => {
            ST.with(|c| {
                if let Ok(g) = c.try_borrow() {
                    if let Some(st) = g.as_ref() {
                        set_text(st.status, &e);
                    }
                }
            });
        }
    }
}

fn close_and_restore(hwnd: HWND) {
    let prev_fg = ST.with(|c| c.try_borrow().ok().and_then(|g| g.as_ref().and_then(|s| s.prev_fg)));
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    restore_focus(prev_fg);
}

fn run_window(db: PathBuf, prev_fg: Option<HWND>) -> windows::core::Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH::default(),
            hIcon: LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16)).unwrap_or_default(),
            lpszClassName: w!("PasterollSharedSearch"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("PasterollSharedSearch"),
            w!("Pasteroll — Shared items"),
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
        let make_font = |tenths: i32, weight: i32| {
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
                w!("Segoe UI"),
            )
        };
        let font = make_font(90, 400);
        let font_bold = make_font(100, 600);
        let theme = settingsui::Theme::current();
        settingsui::apply_title_bar(hwnd, theme.dark);
        let mut look = settingsui::Look::new(theme, font);
        look.dpi = dpi;
        look.cards.push([MARGIN, MARGIN, CARD_W, CARD_H]);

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

        let ix = MARGIN + PAD;
        let iw = CARD_W - 2 * PAD;
        let header = child(w!("STATIC"), "", SS_NOPREFIX_, [ix, MARGIN + 12, iw, 22], ID_HEADER, font_bold);
        look.fields.push([ix, MARGIN + 40, iw, 28]);
        let search = child(
            w!("EDIT"),
            "",
            ES_AUTOHSCROLL as u32 | WS_TABSTOP.0,
            [ix + 6, MARGIN + 45, iw - 12, 18],
            ID_SEARCH,
            font,
        );
        SendMessageW(
            search,
            windows::Win32::UI::Controls::EM_SETCUEBANNER,
            Some(WPARAM(0)),
            Some(LPARAM(w!("Search shared items (multi-word)...").as_ptr() as isize)),
        );
        look.fields.push([ix, MARGIN + 78, iw, 168]);
        let list = child(
            w!("LISTBOX"),
            "",
            (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            [ix + 4, MARGIN + 82, iw - 8, 160],
            ID_LIST,
            font,
        );
        settingsui::theme_control(list, theme.dark);
        look.fields.push([ix, MARGIN + 256, iw, 134]);
        let preview = child(
            w!("EDIT"),
            "",
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0 | WS_TABSTOP.0,
            [ix + 6, MARGIN + 260, iw - 12, 126],
            ID_PREVIEW,
            font,
        );
        settingsui::theme_control(preview, theme.dark);
        child(
            w!("STATIC"),
            "Shared items only. Convenience view — not a security boundary for software with desktop control.",
            SS_NOPREFIX_,
            [ix, MARGIN + 398, iw, 30],
            ID_NOTE,
            font,
        );

        let by = MARGIN + CARD_H + 14;
        let clear_btn = child(
            w!("BUTTON"),
            "Clear shared",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [MARGIN, by, 108, 32],
            ID_CLEAR,
            font,
        );
        let status = child(
            w!("STATIC"),
            "",
            SS_NOPREFIX_ | SS_CENTERIMAGE_,
            [MARGIN + 116, by, WIN_W - 2 * MARGIN - 304, 32],
            ID_STATUS,
            font,
        );
        child(
            w!("BUTTON"),
            "Close",
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            [WIN_W - MARGIN - 176, by, 84, 32],
            ID_CLOSE,
            font,
        );
        let copy_btn = child(
            w!("BUTTON"),
            "Copy",
            BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0,
            [WIN_W - MARGIN - 84, by, 84, 32],
            ID_COPY,
            font,
        );

        settingsui::install(look);
        ST.with(|cell| {
            *cell.borrow_mut() = Some(State {
                prev_fg,
                font,
                font_bold,
                db,
                rows: Vec::new(),
                header,
                search,
                list,
                preview,
                copy_btn,
                clear_btn,
                status,
            });
        });
        reload_list();

        let mut r = RECT { left: 0, top: 0, right: s(WIN_W, dpi), bottom: s(WIN_H, dpi) };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let mut work = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let x = work.left + ((work.right - work.left) - ww) / 2;
        let y = work.top + ((work.bottom - work.top) - wh) / 3;
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), x.max(work.left), y.max(work.top), ww, wh, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(search));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_KEYDOWN && msg.wParam.0 == 0x28 {
                // Down arrow from search box moves focus into results list for effortless keyboard/automation use.
                ST.with(|c| {
                    if let Ok(g) = c.try_borrow() {
                        if let Some(st) = g.as_ref() {
                            if msg.hwnd == st.search {
                                let _ = SetFocus(Some(st.list));
                            }
                        }
                    }
                });
            }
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
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let id = GetDlgCtrlID(HWND(lparam.0 as *mut _));
                let kind = if msg == WM_CTLCOLORSTATIC && id != ID_PREVIEW {
                    settingsui::ControlKind::Label
                } else {
                    settingsui::ControlKind::Field
                };
                settingsui::control_colors(HDC(wparam.0 as *mut _), id, kind)
                    .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
            }
            WM_NOTIFY => settingsui::custom_draw(hwnd, lparam).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam)),
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                match (id, code) {
                    (ID_SEARCH, EN_CHANGE) => reload_list(),
                    (ID_LIST, LBN_SELCHANGE) => update_preview(),
                    (ID_LIST, LBN_DBLCLK) | (ID_COPY, BN_CLICKED) => copy_selected_and_close(hwnd),
                    (ID_CLOSE, BN_CLICKED) => close_and_restore(hwnd),
                    (ID_CLEAR, BN_CLICKED) => {
                        ST.with(|c| {
                            if let Ok(g) = c.try_borrow() {
                                if let Some(st) = g.as_ref() {
                                    if let Ok(mut store) = keystore::open_store(&st.db) {
                                        let _ = store.clear_handoff();
                                    }
                                    set_text(st.status, "Cleared shared items.");
                                }
                            }
                        });
                        app::notify_agent_changed();
                        reload_list();
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                close_and_restore(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pasteroll_core::config;
    use pasteroll_core::store::HandoffPermissions;

    fn temp_db(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pasteroll-shared-search-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("history.db")
    }

    #[test]
    fn shared_search_shows_only_authorized_handoff_items_and_filters_multi_word() {
        let db = temp_db("filter");
        keystore::write_config_text(&db, &config::set_brain_enabled(config::TEMPLATE, true).unwrap()).unwrap();
        let mut store = keystore::open_store(&db).unwrap();
        let _priv_id = store.add_text("private salary note alpha", 1_000).unwrap();
        let err_id = store.add_text("TypeError: undefined property beta in parser", 1_001).unwrap();
        let sec_id = store.add_text("token = ghp_1234567890abcdefghijklmnopQRSTUV", 1_002).unwrap();
        let draft = brain::prepare_handoff_draft(&store, &[err_id, sec_id], true);
        brain::commit_handoff(&mut store, &draft.items, HandoffPermissions::default(), 1_005, 30).unwrap();
        drop(store);

        let (hdr, all_rows, has_handoff) = query_shared_rows(&db, "", 1_010);
        assert!(has_handoff);
        assert!(hdr.contains("Active handoff"), "{hdr}");
        assert_eq!(all_rows.len(), 2);
        assert!(!all_rows.iter().any(|r| r.preview.contains("salary")), "private clip must never appear");
        assert!(!all_rows.iter().any(|r| r.preview.contains("ghp_1234567890")), "secret must never appear");
        assert!(all_rows.iter().any(|r| r.secret_withheld), "secret row is flagged withheld");

        let (_hdr, matched, _) = query_shared_rows(&db, "parser TypeError", 1_010);
        assert_eq!(matched.len(), 1);
        assert!(matched[0].preview.contains("TypeError"));

        let (_hdr, priv_match, _) = query_shared_rows(&db, "salary", 1_010);
        assert!(priv_match.is_empty());

        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }
}
