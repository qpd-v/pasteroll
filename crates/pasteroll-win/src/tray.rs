//! The notification-area icon and its menu: pause or resume recording, the Complete / No Bloat
//! mode, settings, the data folder and quit. The icon is drawn in code, so there is no resource file to ship.

use crate::{about, agent_settings, app, installui, settings, update, updatewin};
use pasteroll_core::config::UiMode;
use pasteroll_core::update::Version;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 240;
const ID_PAUSE: usize = 1;
const ID_SETTINGS: usize = 2;
const ID_FOLDER: usize = 3;
const ID_QUIT: usize = 4;
const ID_ABOUT: usize = 5;
const ID_COMPLETE: usize = 6;
const ID_NO_BLOAT: usize = 7;
const ID_CHECK_UPDATE: usize = 8;
const ID_OPEN_UPDATE: usize = 9;
const ID_INSTALL_UPDATE: usize = 10;
const ID_SEARCH_SHARED: usize = 11;
const ID_AGENT_ACCESS: usize = 12;
const ID_CLEAR_SHARED: usize = 13;
/// The shell's message for a click on a notification balloon.
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const ICON_ID: u32 = 1;
const CLICK_TIMER: usize = 1;

#[derive(Default)]
struct ClickState {
    pending: Option<(i32, i32)>,
    ignore_up: bool,
}

impl ClickState {
    fn released(&mut self, at: (i32, i32)) -> bool {
        if self.ignore_up {
            self.ignore_up = false;
            return false;
        }
        self.pending = Some(at);
        true
    }

    fn double_clicked(&mut self) {
        self.pending = None;
        self.ignore_up = true;
    }

    fn cancel(&mut self) {
        self.pending = None;
        self.ignore_up = false;
    }
}

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The balloon on screen announces a newer version, so a click on it opens that release's page.
static BALLOON_OPENS_RELEASE: AtomicBool = AtomicBool::new(false);

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    icon_paused: HICON,
    // Stable per-window storage; only the UI thread touches it through GWLP_USERDATA.
    _clicks: Box<UnsafeCell<ClickState>>,
}

/// The logo as a 32x32 icon (premultiplied BGRA, the form Windows wants), normal or paused.
fn make_icon(paused: bool) -> Result<HICON> {
    let n = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let rgba = pasteroll_core::logo::rgba(n as u32, paused);
    let mut px = vec![0u8; rgba.len()];
    for (o, i) in px.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = u32::from(i[3]);
        o[0] = (u32::from(i[2]) * a / 255) as u8;
        o[1] = (u32::from(i[1]) * a / 255) as u8;
        o[2] = (u32::from(i[0]) * a / 255) as u8;
        o[3] = i[3];
    }
    unsafe {
        let color = CreateBitmap(n, n, 1, 32, Some(px.as_ptr() as *const _));
        let mask = CreateBitmap(n, n, 1, 1, None);
        let info = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn tip(paused: bool, shared: Option<&str>) -> [u16; 128] {
    let state = if paused { "Recording paused" } else { "Recording" };
    let text = match shared.filter(|s| !s.is_empty()) {
        Some(s) => format!("Pasteroll {} - {state} | {s}", env!("CARGO_PKG_VERSION")),
        None => format!("Pasteroll {} - {state}", env!("CARGO_PKG_VERSION")),
    };
    let mut out = [0u16; 128];
    for (i, u) in text.encode_utf16().take(127).enumerate() {
        out[i] = u;
    }
    out
}

fn data(hwnd: HWND, icon: HICON, paused: bool, shared: Option<&str>) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        szTip: tip(paused, shared),
        ..Default::default()
    }
}

impl Tray {
    pub fn create(paused: bool) -> Result<Tray> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(tray_proc),
                hInstance: hinst.into(),
                lpszClassName: w!("PasterollTray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
            // a real (never shown) top-level window: the shell sends the icon's messages to it
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("PasterollTray"),
                w!("Pasteroll"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            let icon = make_icon(false)?;
            let icon_paused = make_icon(true)?;
            let clicks = Box::new(UnsafeCell::new(ClickState::default()));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, clicks.get() as isize);
            let nid = data(hwnd, if paused { icon_paused } else { icon }, paused, None);
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = DestroyWindow(hwnd);
                let _ = DestroyIcon(icon);
                let _ = DestroyIcon(icon_paused);
                return Err(windows::core::Error::new(E_FAIL, "could not add the notification icon"));
            }
            Ok(Tray { hwnd, icon, icon_paused, _clicks: clicks })
        }
    }

    /// The window that receives the icon's messages (also the update check's results).
    pub fn window(&self) -> HWND {
        self.hwnd
    }

    /// Refreshes the tooltip after recording was paused/resumed or handoff state changed.
    pub fn update(&self, paused: bool, shared: Option<&str>) {
        unsafe {
            let nid = data(self.hwnd, if paused { self.icon_paused } else { self.icon }, paused, shared);
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CLICK_TIMER);
            let nid = data(self.hwnd, self.icon, false, None);
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyWindow(self.hwnd);
            let _ = DestroyIcon(self.icon);
            let _ = DestroyIcon(self.icon_paused);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A balloon (a toast on current Windows) from the notification icon.
fn balloon(hwnd: HWND, title: &str, text: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    for (to, from) in [(&mut nid.szInfoTitle[..], title), (&mut nid.szInfo[..], text)] {
        for (i, u) in from.encode_utf16().take(to.len() - 1).enumerate() {
            to[i] = u;
        }
    }
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Opens the release page of the newer version in the browser (the address is built from a version
/// that was parsed strictly, never copied from the server's answer).
fn open_release_page() {
    let Some(v) = update::newer() else { return };
    let url = wide(&v.release_page());
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOW);
    }
}

/// Starts the confirmation for installing the newer version that a check found.
fn offer_install(hwnd: HWND) {
    if let Some(v) = update::newer() {
        updatewin::open_offer(hwnd.0 as isize, app::db_path(), v);
    }
}

/// What the program itself must do about an update. Progress and failures are in the update window,
/// not in notifications: only start-up findings and "updated to ..." are told here.
unsafe fn show_install_events(hwnd: HWND) {
    for event in installui::take_events() {
        match event {
            // Setup closes this program and starts the new one by itself
            installui::Event::SetupStarted => {}
            installui::Event::Replaced(exe) => app::restart_to(Some(&exe)),
            installui::Event::Failed(text) => {
                BALLOON_OPENS_RELEASE.store(false, Ordering::Relaxed);
                balloon(hwnd, "Pasteroll update", &text);
            }
            installui::Event::Info(text) => {
                BALLOON_OPENS_RELEASE.store(false, Ordering::Relaxed);
                balloon(hwnd, "Pasteroll updated", &text);
            }
        }
    }
}

/// Announces what a finished automatic check found, once per new version. (A check the person asks
/// for is shown in the update window.)
unsafe fn show_update_results(hwnd: HWND) {
    let current = Version::current();
    for d in update::take_deliveries() {
        match d.outcome {
            update::Outcome::Newer(found) => {
                let v = &found.version;
                balloon(
                    hwnd,
                    "Pasteroll update available",
                    &if installui::installable() {
                        format!("Pasteroll {v} is out; you have {current}. Click to install it or read about it.")
                    } else {
                        format!("Pasteroll {v} is out; you have {current}. Click to read about it.")
                    },
                );
                BALLOON_OPENS_RELEASE.store(true, Ordering::Relaxed);
                update::set_newer(found);
            }
            _ => {}
        }
    }
}

/// The right-click menu for the current recording state and mode. The caller destroys it.
/// `newer` is a newer version that a check has found, offered at the top.
unsafe fn build_menu(paused: bool, mode: UiMode, newer: Option<&Version>, installable: bool, has_shared: bool) -> Option<HMENU> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        if let Some(v) = newer {
            let text = wide(&format!("Update available: {v} (open release page)"));
            let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_UPDATE, PCWSTR(text.as_ptr()));
            if installable {
                let install_text = wide(&format!("Download and install {v}..."));
                let _ = AppendMenuW(menu, MF_STRING, ID_INSTALL_UPDATE, PCWSTR(install_text.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let pause = wide(if paused { "Resume recording" } else { "Pause recording" });
        let complete = wide(UiMode::Complete.label());
        let no_bloat = wide(UiMode::NoBloat.label());
        let search_shared = wide("Search shared items...");
        let clear_shared = wide("Clear shared items");
        let agent_t = wide("Agent access...");
        let settings_t = wide("Settings...");
        let folder = wide("Open data folder");
        let about_t = wide("About Pasteroll...");
        let check_t = wide("Check for updates now");
        let quit = wide("Quit Pasteroll");
        let _ = AppendMenuW(menu, MF_STRING, ID_PAUSE, PCWSTR(pause.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_COMPLETE, PCWSTR(complete.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_NO_BLOAT, PCWSTR(no_bloat.as_ptr()));
        let current = if mode == UiMode::NoBloat { ID_NO_BLOAT } else { ID_COMPLETE };
        let _ = CheckMenuRadioItem(menu, ID_COMPLETE as u32, ID_NO_BLOAT as u32, current as u32, MF_BYCOMMAND.0);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_SEARCH_SHARED, PCWSTR(search_shared.as_ptr()));
        if has_shared {
            let _ = AppendMenuW(menu, MF_STRING, ID_CLEAR_SHARED, PCWSTR(clear_shared.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_STRING, ID_AGENT_ACCESS, PCWSTR(agent_t.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, PCWSTR(settings_t.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_FOLDER, PCWSTR(folder.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_ABOUT, PCWSTR(about_t.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_CHECK_UPDATE, PCWSTR(check_t.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, PCWSTR(quit.as_ptr()));
        Some(menu)
    }
}

unsafe fn show_menu(hwnd: HWND) {
    unsafe {
        let prev_fg = crate::shared_search::capture_previous_foreground();
        let newer = update::newer();
        let has_shared = app::has_active_handoff();
        let Some(menu) = build_menu(app::is_paused(), app::ui_mode(), newer.as_ref(), installui::installable(), has_shared) else { return };
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // the menu only closes when clicking elsewhere if its owner is the foreground window
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, at.x, at.y, Some(0), hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 as usize {
            ID_PAUSE => app::toggle_pause(),
            ID_COMPLETE => app::set_ui_mode(UiMode::Complete),
            ID_NO_BLOAT => app::set_ui_mode(UiMode::NoBloat),
            ID_SEARCH_SHARED => app::open_shared_search(prev_fg),
            ID_CLEAR_SHARED => app::clear_shared_handoff(),
            ID_AGENT_ACCESS => agent_settings::open(),
            ID_SETTINGS => settings::open(),
            ID_FOLDER => app::open_data_folder(),
            ID_ABOUT => about::show(Some(hwnd)),
            ID_CHECK_UPDATE => updatewin::open_check(hwnd.0 as isize, app::db_path()),
            ID_OPEN_UPDATE => open_release_page(),
            ID_INSTALL_UPDATE => offer_install(hwnd),
            ID_QUIT => app::quit(),
            _ => {}
        }
    }
}

fn icon_anchor(hwnd: HWND) -> (i32, i32) {
    unsafe {
        let id = NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd, uID: ICON_ID, ..Default::default() };
        if let Ok(rect) = Shell_NotifyIconGetRect(&id) {
            return ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        (point.x, point.y)
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let clicks = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClickState;
        if msg == WM_TRAY {
            match (lparam.0 & 0xFFFF) as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let _ = KillTimer(Some(hwnd), CLICK_TIMER);
                    if !clicks.is_null() { (*clicks).cancel(); }
                    show_menu(hwnd);
                }
                WM_LBUTTONUP => {
                    let at = icon_anchor(hwnd);
                    if !clicks.is_null() && (*clicks).released(at) {
                        // Wait for the shell's double-click notification before committing
                        // to a single click. The pointer may move while this timer runs.
                        SetTimer(Some(hwnd), CLICK_TIMER, GetDoubleClickTime().max(10), None);
                    }
                }
                WM_LBUTTONDBLCLK => {
                    let _ = KillTimer(Some(hwnd), CLICK_TIMER);
                    if !clicks.is_null() { (*clicks).double_clicked(); }
                    settings::open();
                }
                NIN_BALLOONUSERCLICK => {
                    if BALLOON_OPENS_RELEASE.load(Ordering::Relaxed) {
                        // an update that this copy can install is offered for installation
                        if installui::installable() {
                            offer_install(hwnd);
                        } else {
                            open_release_page();
                        }
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        if msg == installui::WM_INSTALL_EVENT {
            show_install_events(hwnd);
            return LRESULT(0);
        }
        if msg == update::WM_UPDATE_RESULT {
            show_update_results(hwnd);
            return LRESULT(0);
        }
        if msg == WM_TIMER && wparam.0 == CLICK_TIMER {
            let _ = KillTimer(Some(hwnd), CLICK_TIMER);
            let at = if clicks.is_null() { None } else { (*clicks).pending.take() };
            if let Some(at) = at { app::browse_from_tray(at); }
            return LRESULT(0);
        }
        if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) {
            let _ = KillTimer(Some(hwnd), CLICK_TIMER);
            if !clicks.is_null() { (*clicks).cancel(); }
            // Explorer restarted: its notification area is empty again
            app::readd_tray();
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

impl Tray {
    /// Puts the icon back (Explorer was restarted).
    pub fn readd(&self, paused: bool, shared: Option<&str>) {
        unsafe {
            let nid = data(self.hwnd, if paused { self.icon_paused } else { self.icon }, paused, shared);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_callback_waits_for_timer_and_double_click_cancels_queued_activation() {
        use std::time::{Duration, Instant};
        struct Window(HWND);
        impl Drop for Window {
            fn drop(&mut self) {
                unsafe {
                    let _ = KillTimer(Some(self.0), CLICK_TIMER);
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        unsafe {
            // Hidden fixture only: no notification-area icon, capture, hooks,
            // history, settings instance or live application Runtime is created.
            let clicks = Box::new(UnsafeCell::new(ClickState::default()));
            let instance = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tray_proc), hInstance: instance.into(),
                lpszClassName: w!("PasterollTrayCallbackFixture"), ..Default::default() });
            let window = Window(CreateWindowExW(WS_EX_TOOLWINDOW, w!("PasterollTrayCallbackFixture"),
                w!("Tray callback fixture"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None).unwrap());
            SetWindowLongPtrW(window.0, GWLP_USERDATA, clicks.get() as isize);
            SendMessageW(window.0, WM_TRAY, Some(WPARAM(0)), Some(LPARAM(WM_LBUTTONUP as isize)));
            assert!((*clicks.get()).pending.is_some(), "single click must wait, not open immediately");
            let deadline = Instant::now() + Duration::from_millis(GetDoubleClickTime() as u64 + 500);
            while (*clicks.get()).pending.is_some() && Instant::now() < deadline {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, Some(window.0), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!((*clicks.get()).pending.is_none(), "native timer must consume the single click");
            SendMessageW(window.0, WM_TRAY, Some(WPARAM(0)), Some(LPARAM(WM_LBUTTONUP as isize)));
            SendMessageW(window.0, WM_TRAY, Some(WPARAM(0)), Some(LPARAM(WM_LBUTTONDBLCLK as isize)));
            SendMessageW(window.0, WM_TRAY, Some(WPARAM(0)), Some(LPARAM(WM_LBUTTONUP as isize)));
            SendMessageW(window.0, WM_TIMER, Some(WPARAM(CLICK_TIMER)), Some(LPARAM(0)));
            assert!((*clicks.get()).pending.is_none(), "double click and final release must not reopen history");
        }
    }

    #[test]
    fn single_click_keeps_the_icon_anchor_until_its_timer_fires() {
        let mut state = ClickState::default();
        assert!(state.released((1800, 1040)));
        assert_eq!(state.pending.take(), Some((1800, 1040)));
        assert_eq!(state.pending.take(), None);
    }

    #[test]
    fn double_click_cancels_single_and_swallows_its_final_release() {
        let mut state = ClickState::default();
        assert!(state.released((10, 20)));
        state.double_clicked();
        assert_eq!(state.pending.take(), None, "even a queued timer cannot open history");
        assert!(!state.released((10, 20)));
        assert_eq!(state.pending.take(), None);
        assert!(state.released((30, 40)), "a later single click works normally");
    }

    #[test]
    fn context_menu_or_explorer_reset_cancels_pending_single_click() {
        let mut state = ClickState::default();
        state.released((10, 20));
        state.cancel();
        assert_eq!(state.pending.take(), None);
        assert!(state.released((30, 40)));
    }

    #[test]
    fn the_menu_offers_both_modes_with_the_current_one_marked() {
        unsafe {
            for (mode, on, off) in [(UiMode::Complete, ID_COMPLETE, ID_NO_BLOAT), (UiMode::NoBloat, ID_NO_BLOAT, ID_COMPLETE)] {
                let menu = build_menu(false, mode, None, false, false).expect("menu");
                let checked = |id: usize| GetMenuState(menu, id as u32, MF_BYCOMMAND) & MF_CHECKED.0 != 0;
                assert!(checked(on), "{mode:?} is marked");
                assert!(!checked(off), "the other mode is not");
                // the order the person sees: recording, the two modes, agent/shared, the rest, quit last
                let ids: Vec<u32> = (0..GetMenuItemCount(Some(menu)) as u32).map(|i| GetMenuItemID(menu, i as i32)).collect();
                const SEPARATOR: u32 = 0; // what GetMenuItemID reports for a separator
                let item = |id: usize| id as u32;
                assert_eq!(
                    ids,
                    [
                        item(ID_PAUSE),
                        SEPARATOR,
                        item(ID_COMPLETE),
                        item(ID_NO_BLOAT),
                        SEPARATOR,
                        item(ID_SEARCH_SHARED),
                        item(ID_AGENT_ACCESS),
                        SEPARATOR,
                        item(ID_SETTINGS),
                        item(ID_FOLDER),
                        item(ID_ABOUT),
                        item(ID_CHECK_UPDATE),
                        SEPARATOR,
                        item(ID_QUIT)
                    ]
                );
                let _ = DestroyMenu(menu);
            }
            // When a temporary handoff is active, Clear shared items appears in the menu.
            let menu = build_menu(false, UiMode::Complete, None, false, true).expect("menu");
            let ids: Vec<u32> = (0..GetMenuItemCount(Some(menu)) as u32).map(|i| GetMenuItemID(menu, i as i32)).collect();
            assert!(ids.contains(&(ID_CLEAR_SHARED as u32)));
            let _ = DestroyMenu(menu);
        }
    }

    #[test]
    fn a_found_update_is_offered_first_and_only_then() {
        unsafe {
            let first = |newer: Option<&Version>| {
                let menu = build_menu(false, UiMode::Complete, newer, false, false).expect("menu");
                let n = GetMenuItemCount(Some(menu)) as u32;
                let ids: Vec<u32> = (0..n).map(|i| GetMenuItemID(menu, i as i32)).collect();
                let _ = DestroyMenu(menu);
                ids
            };
            let plain = first(None);
            assert!(!plain.contains(&(ID_OPEN_UPDATE as u32)), "nothing to offer yet");
            let found = Version::parse("99.0.0").unwrap();
            let with = first(Some(&found));
            assert_eq!(with[0], ID_OPEN_UPDATE as u32, "the news comes first");
            assert_eq!(with[1], 0, "and is set apart");
            assert_eq!(&with[2..], &plain[..], "the rest of the menu is unchanged");
            assert!(plain.contains(&(ID_CHECK_UPDATE as u32)), "a check by hand is always there");
            // a copy that can install the update gets its own entry, right after the news
            let menu = build_menu(false, UiMode::Complete, Some(&found), true, false).expect("menu");
            let n = GetMenuItemCount(Some(menu)) as u32;
            let ids: Vec<u32> = (0..n).map(|i| GetMenuItemID(menu, i as i32)).collect();
            let _ = DestroyMenu(menu);
            assert_eq!(&ids[..3], &[ID_OPEN_UPDATE as u32, ID_INSTALL_UPDATE as u32, 0]);
            assert_eq!(&ids[3..], &plain[..]);
        }
    }

    #[test]
    fn tooltip_identifies_version_and_recording_state_with_a_terminator() {
        for paused in [false, true] {
            let tip = tip(paused, None);
            let end = tip.iter().position(|c| *c == 0).unwrap();
            let text = String::from_utf16(&tip[..end]).unwrap();
            assert!(text.contains(env!("CARGO_PKG_VERSION")));
            assert!(text.ends_with(if paused { "Recording paused" } else { "Recording" }));
            assert!(tip[end..].iter().all(|c| *c == 0));
        }
        let shared = tip(false, Some("Shared: 2 · 29m"));
        let end = shared.iter().position(|c| *c == 0).unwrap();
        let text = String::from_utf16(&shared[..end]).unwrap();
        assert!(text.contains("Shared: 2 · 29m"), "{text}");
    }
}
