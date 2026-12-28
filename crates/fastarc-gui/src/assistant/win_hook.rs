//! Windows-only STA thread hosting the Explorer selection WinEventHook,
//! fullscreen suppression check, and system tray icon (`Shell_NotifyIconW`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use windows::Win32::Foundation::{
    APPMODEL_ERROR_NO_PACKAGE, COLORREF, CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IServiceProvider,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyW, RegDeleteTreeW,
    RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, IFolderView, IShellBrowser, IShellItemArray,
    IShellWindows, IWebBrowserApp, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHFILEOPSTRUCTW, SHFileOperationW,
    SHQueryUserNotificationState, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_SELECTION,
    SWC_DESKTOP, SWFO_NEEDDISPATCH, Shell_NotifyIconW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CallNextHookEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    EVENT_OBJECT_FOCUS, EVENT_OBJECT_SELECTIONWITHIN, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MENUPOPUPSTART, FindWindowExW, FindWindowW, GWL_EXSTYLE, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, HHOOK, HICON, HWND_TOPMOST, IDI_APPLICATION,
    IMAGE_ICON, KillTimer, LR_LOADFROMFILE, LWA_COLORKEY, LoadIconW, LoadImageW, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PostMessageW, PostThreadMessageW, RegisterClassExW,
    SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW,
    ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    UnhookWindowsHookEx, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_COMMAND,
    WM_CONTEXTMENU, WM_COPYDATA, WM_DESTROY, WM_LBUTTONDBLCLK, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{Interface, PCWSTR, PWSTR, VARIANT, w};

use super::{AssistantEvent, ContextCommand};

const WM_TRAYICON: u32 = WM_USER + 41;
const WM_REFRESH_STATE: u32 = WM_USER + 42;
const WM_CLEAR_SELECTION: u32 = WM_USER + 43;
const WM_SHOW_MAIN: u32 = WM_USER + 44;
const WM_RIGHT_CLICK_DISMISS: u32 = WM_USER + 45;
const WM_SUPPRESS_CURRENT: u32 = WM_USER + 46;
const COPYDATA_OPEN_PATH: usize = 0x4D50_4348;
const COPYDATA_CTX_COMMAND: usize = 0x4D50_4358;
const RIGHT_CLICK_SUPPRESS_MS: u64 = 750;
static HOOK_MSG_HWND: AtomicIsize = AtomicIsize::new(0);
const TRAY_ICON_ID: u32 = 1;
const TIMER_DEBOUNCE_ID: usize = 7;
const TIMER_POLL_ID: usize = 8;
const DEBOUNCE_MS: u32 = 80;
const FALLBACK_POLL_MS: u32 = 350;

const ID_TRAY_OPEN: usize = 1001;
const ID_TRAY_TOGGLE: usize = 1002;
const ID_TRAY_QUIT: usize = 1003;

/// RAII handle keeping the process-wide single-instance mutex alive.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: `self.handle` was returned by `CreateMutexW` and is closed exactly once.
            drop(unsafe { CloseHandle(self.handle) });
        }
    }
}

/// Ensure only one `metapouch-gui` process runs at a time.
///
/// If another instance is already running, wakes it (or forwards `open_path` via `WM_COPYDATA`)
/// and returns `None` so this duplicate process can exit immediately.
pub fn acquire_single_instance(
    open_path: Option<&Path>,
    ctx_cmd: Option<&ContextCommand>,
    tray_only: bool,
) -> Option<SingleInstanceGuard> {
    // SAFETY: Creates/opens a named per-session mutex with static NUL-terminated UTF-16 name.
    let Ok(handle) =
        (unsafe { CreateMutexW(None, false, w!("Local\\MetaPouch_SingleInstance_v1")) })
    else {
        return None;
    };
    // SAFETY: Called immediately after `CreateMutexW` on the same thread.
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        // Retry briefly so simultaneous multi-file Explorer context-menu invocations wait
        // until the first instance finishes creating its hidden message window.
        let mut target_hwnd = HWND::default();
        for _ in 0..20 {
            // SAFETY: Looks up the existing instance's hidden message window by class name.
            if let Ok(hwnd) = unsafe { FindWindowW(w!("MetaPouchAssistantMsgWin"), PCWSTR::null()) }
                && !hwnd.is_invalid()
            {
                target_hwnd = hwnd;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        if !target_hwnd.is_invalid() {
            if let Some(cmd) = ctx_cmd {
                send_copydata_utf16(target_hwnd, COPYDATA_CTX_COMMAND, &cmd.encode());
            } else if let Some(path) = open_path {
                send_copydata_utf16(target_hwnd, COPYDATA_OPEN_PATH, &path.to_string_lossy());
            } else if !tray_only {
                // SAFETY: Posts wake message to the existing instance's message window.
                drop(unsafe { PostMessageW(target_hwnd, WM_SHOW_MAIN, WPARAM(0), LPARAM(0)) });
            }
        }
        // SAFETY: Closes duplicate mutex handle before returning `None`.
        drop(unsafe { CloseHandle(handle) });
        return None;
    }
    Some(SingleInstanceGuard { handle })
}

fn send_copydata_utf16(hwnd: HWND, dw_data: usize, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let cds = COPYDATASTRUCT {
        dwData: dw_data,
        cbData: (wide.len() * std::mem::size_of::<u16>()) as u32,
        lpData: wide.as_ptr().cast_mut().cast(),
    };
    // SAFETY: `cds` and `wide` stay alive on the stack throughout synchronous `SendMessageW`.
    let _sent = unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const cds as isize),
        )
    };
}

struct HookRuntime {
    tx: Sender<AssistantEvent>,
    ctx: egui::Context,
    enabled: Arc<AtomicBool>,
    lang: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    hwnd: HWND,
    own_pid: u32,
    last_paths: Vec<PathBuf>,
    last_fg_hwnd: isize,
    last_folder_key: String,
    suppress_until: Option<Instant>,
    timer_active: bool,
}

struct MouseHookGuard {
    hook: HHOOK,
}

impl Drop for MouseHookGuard {
    fn drop(&mut self) {
        HOOK_MSG_HWND.store(0, Ordering::Release);
        if !self.hook.is_invalid() {
            // SAFETY: `self.hook` was returned by `SetWindowsHookExW` on this thread and unhooked once.
            drop(unsafe { UnhookWindowsHookEx(self.hook) });
        }
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 && (wparam.0 as u32) == WM_RBUTTONDOWN {
        let raw = HOOK_MSG_HWND.load(Ordering::Acquire);
        if raw != 0 {
            let hwnd = HWND(raw as *mut core::ffi::c_void);
            // SAFETY: Asynchronous post avoids blocking the low-level mouse hook callback.
            drop(unsafe { PostMessageW(hwnd, WM_RIGHT_CLICK_DISMISS, WPARAM(0), LPARAM(0)) });
        }
    }
    // SAFETY: Always forwards mouse input immediately to the next hook in chain.
    unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookRuntime>> = const { RefCell::new(None) };
}

struct CoGuard {
    initialized: bool,
}

impl CoGuard {
    fn init_sta() -> Self {
        // SAFETY: Called once at the start of a dedicated background thread with null reserved arg.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for CoGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: Balances the successful `CoInitializeEx` call on the same STA thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct WinEventGuard {
    hooks: Vec<HWINEVENTHOOK>,
}

impl Drop for WinEventGuard {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            if !hook.is_invalid() {
                // SAFETY: `hook` was returned by `SetWinEventHook` on this same thread and is unhooked once.
                let _unhooked = unsafe { UnhookWinEvent(hook) };
            }
        }
    }
}

struct TrayGuard {
    hwnd: HWND,
    added: bool,
    hicon: HICON,
    owns_icon: bool,
}

impl Drop for TrayGuard {
    fn drop(&mut self) {
        if self.added && !self.hwnd.is_invalid() {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            // SAFETY: `nid` is fully initialized with matching `cbSize`, valid `hwnd`, and tray icon ID.
            let _deleted = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.added = false;
        }
        if self.owns_icon && !self.hicon.is_invalid() {
            // SAFETY: `self.hicon` was loaded from file via `LoadImageW` and is destroyed once.
            drop(unsafe { DestroyIcon(self.hicon) });
            self.hicon = HICON::default();
            self.owns_icon = false;
        }
    }
}

struct WindowGuard {
    hwnd: HWND,
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            // SAFETY: `hwnd` is owned by this thread and destroyed once at thread exit.
            drop(unsafe { DestroyWindow(self.hwnd) });
        }
    }
}

pub fn spawn_assistant_thread(
    tx: Sender<AssistantEvent>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    lang: Arc<AtomicU8>,
    thread_id_slot: Arc<AtomicU32>,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("metapouch-win-assistant".to_owned())
        .spawn(move || {
            // SAFETY: `GetCurrentThreadId` has no preconditions and always succeeds.
            let tid = unsafe { GetCurrentThreadId() };
            thread_id_slot.store(tid, Ordering::Release);
            run_assistant_loop(tx, ctx, stop, enabled, lang);
            thread_id_slot.store(0, Ordering::Release);
        })
        .ok()
}

pub fn post_quit(thread_id_slot: &AtomicU32) {
    let tid = thread_id_slot.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: Posting `WM_QUIT` to a live thread's queue terminates its `GetMessageW` loop safely.
        drop(unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) });
    }
}

pub fn notify_state_change(thread_id_slot: &AtomicU32) {
    let tid = thread_id_slot.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: Posting a custom `WM_USER`-based message wakes the assistant thread safely.
        drop(unsafe { PostThreadMessageW(tid, WM_REFRESH_STATE, WPARAM(0), LPARAM(0)) });
    }
}

pub fn clear_last_selection(thread_id_slot: &AtomicU32) {
    let tid = thread_id_slot.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: Posting a custom `WM_USER`-based message wakes the assistant thread safely.
        drop(unsafe { PostThreadMessageW(tid, WM_CLEAR_SELECTION, WPARAM(0), LPARAM(0)) });
    }
}

pub fn suppress_current_selection(thread_id_slot: &AtomicU32) {
    let tid = thread_id_slot.load(Ordering::Acquire);
    if tid != 0 {
        // SAFETY: Posting a custom `WM_USER`-based message wakes the assistant thread safely.
        drop(unsafe { PostThreadMessageW(tid, WM_SUPPRESS_CURRENT, WPARAM(0), LPARAM(0)) });
    }
}

pub fn apply_overlay_noactivate(title: &str) -> bool {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    // SAFETY: `hwnd` is a valid top-level window handle belonging to our process.
    let cur = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let desired = cur
        | (WS_EX_TOOLWINDOW.0 as isize)
        | (WS_EX_NOACTIVATE.0 as isize)
        | (WS_EX_LAYERED.0 as isize);
    if desired != cur {
        // SAFETY: Updating extended window styles on our own overlay window preserves invariants.
        let _ = unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired) };
    }
    // SAFETY: `hwnd` belongs to our process and has `WS_EX_LAYERED`; pure `#000000` pixels become
    // visually transparent and mouse click-through without WGL/DWM alpha-buffer quirks.
    let layered_res = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_COLORKEY) };
    // SAFETY: Keeps the overlay topmost without activating or moving/resizing it, applying style changes.
    drop(unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
    });
    layered_res.is_ok()
}

/// Apply native Windows 11 rounded corners (`DWMWCP_ROUND`) to the frameless main window.
pub fn apply_main_window_chrome(title: &str) -> bool {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    let pref = DWMWCP_ROUND;
    // SAFETY: `hwnd` is a valid top-level window handle belonging to our process,
    // and `pref` lives on the stack with exact size `size_of::<DWM_WINDOW_CORNER_PREFERENCE>()`.
    let _res = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const pref).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    true
}

/// Park the main window off-screen as a hidden toolwindow (no taskbar/Alt-Tab entry)
/// without calling `SW_HIDE` permanently, so `eframe` keeps rendering the Explorer overlay.
pub fn park_main_window_to_tray(title: &str) -> Option<(i32, i32, i32, i32)> {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }) else {
        return None;
    };
    if hwnd.is_invalid() {
        return None;
    }

    let mut rect = RECT::default();
    // SAFETY: Queries current outer window rectangle into valid stack variable `rect`.
    let saved = if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() && rect.left > -20_000 {
        Some((
            rect.left,
            rect.top,
            (rect.right - rect.left).max(840),
            (rect.bottom - rect.top).max(560),
        ))
    } else {
        None
    };

    // Hide briefly before toggling taskbar-related extended styles so Windows updates the taskbar.
    // SAFETY: Standard Win32 style transition on our own top-level window.
    unsafe {
        let _was_visible = ShowWindow(hwnd, SW_HIDE).as_bool();
        drop(SetWindowPos(
            hwnd,
            HWND::default(),
            -32_000,
            -32_000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        ));
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let desired = (cur & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_NOACTIVATE.0 as isize);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
        let _shown = ShowWindow(hwnd, SW_SHOWNOACTIVATE).as_bool();
    }
    saved
}

/// Restore the main window from off-screen tray park back onto the desktop and taskbar.
pub fn unpark_main_window_from_tray(title: &str, saved: Option<(i32, i32, i32, i32)>) -> bool {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
    let Ok(hwnd) = (unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }) else {
        return false;
    };
    if hwnd.is_invalid() {
        return false;
    }
    let (x, y, w, h) = saved.unwrap_or((120, 90, 1120, 720));
    // SAFETY: Restores extended window styles, position, visibility, and foreground focus on our HWND.
    unsafe {
        let _was_visible = ShowWindow(hwnd, SW_HIDE).as_bool();
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let desired = (cur & !((WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize)))
            | (WS_EX_APPWINDOW.0 as isize);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);
        drop(SetWindowPos(
            hwnd,
            HWND::default(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_FRAMECHANGED,
        ));
        let _shown = ShowWindow(hwnd, SW_SHOW).as_bool();
        let _focused = SetForegroundWindow(hwnd).as_bool();
    }
    apply_main_window_chrome(title)
}

/// Returns `true` when running inside a packaged MSIX / Microsoft Store container.
///
/// Packaged apps declare file associations natively in `AppxManifest.xml` and should
/// avoid writing unmanaged `HKCU\Software\Classes` registry entries at runtime.
pub fn is_packaged_msix() -> bool {
    let mut len = 0u32;
    // SAFETY: Passing null buffer with `len = 0` queries whether the process has package identity.
    let err = unsafe { GetCurrentPackageFullName(&mut len, PWSTR::null()) };
    err != APPMODEL_ERROR_NO_PACKAGE
}

/// Register `.mpch` file association and custom Metapy pouch icon under `HKCU\Software\Classes`
/// (no administrator privileges required) and notify Explorer to refresh icons immediately.
///
/// No-op when running inside an MSIX / Microsoft Store package (`AppxManifest.xml` owns it).
pub fn register_mpch_association() -> Result<(), String> {
    if is_packaged_msix() {
        return Ok(());
    }
    let (app_ico, mpch_ico) =
        crate::icon_gen::ensure_icon_files().ok_or_else(|| "아이콘 파일 생성 실패".to_owned())?;
    let exe = std::env::current_exe().map_err(|e| format!("실행 경로 조회 실패: {e}"))?;

    let mpch_icon_val = format!("{},0", mpch_ico.display());
    let app_icon_val = format!("{},0", app_ico.display());
    let cmd_val = format!("\"{}\" \"%1\"", exe.display());

    reg_set_sz(r"Software\Classes\.mpch", None, "MetaPouch.Archive")?;
    reg_set_sz(
        r"Software\Classes\.mpch",
        Some("Content Type"),
        "application/x-metapouch",
    )?;
    let os_strings = crate::i18n::tr(crate::i18n::UiLanguage::detect_os());
    reg_set_sz(
        r"Software\Classes\MetaPouch.Archive",
        None,
        os_strings.mpch_file_type_name,
    )?;
    reg_set_sz(
        r"Software\Classes\MetaPouch.Archive\DefaultIcon",
        None,
        &mpch_icon_val,
    )?;
    reg_set_sz(
        r"Software\Classes\MetaPouch.Archive\shell\open",
        None,
        os_strings.mpch_open_verb,
    )?;
    reg_set_sz(
        r"Software\Classes\MetaPouch.Archive\shell\open",
        Some("Icon"),
        &app_icon_val,
    )?;
    reg_set_sz(
        r"Software\Classes\MetaPouch.Archive\shell\open\command",
        None,
        &cmd_val,
    )?;

    // Register cascading Explorer right-click menus (files, directories, background, desktop).
    let exe_str = exe.display().to_string();
    register_shell_cascade(
        r"Software\Classes\*\shell\MetaPouch",
        &app_icon_val,
        &[
            (
                "01_open",
                os_strings.ctx_open,
                format!("\"{exe_str}\" \"%1\""),
            ),
            (
                "02_extract_folder",
                os_strings.ctx_extract_folder,
                format!("\"{exe_str}\" --ctx-extract-folder \"%1\""),
            ),
            (
                "03_extract_here",
                os_strings.ctx_extract_here,
                format!("\"{exe_str}\" --ctx-extract-here \"%1\""),
            ),
            (
                "04_compress_mpch",
                os_strings.ctx_compress_mpch,
                format!("\"{exe_str}\" --ctx-compress-mpch \"%1\""),
            ),
            (
                "05_compress_zip",
                os_strings.ctx_compress_zip,
                format!("\"{exe_str}\" --ctx-compress-zip \"%1\""),
            ),
            (
                "06_pocket_in",
                os_strings.ctx_pocket_in,
                format!("\"{exe_str}\" --ctx-pocket-in \"%1\""),
            ),
        ],
    )?;
    register_shell_cascade(
        r"Software\Classes\Directory\shell\MetaPouch",
        &app_icon_val,
        &[
            (
                "01_compress_mpch",
                os_strings.ctx_compress_mpch,
                format!("\"{exe_str}\" --ctx-compress-mpch \"%1\""),
            ),
            (
                "02_compress_zip",
                os_strings.ctx_compress_zip,
                format!("\"{exe_str}\" --ctx-compress-zip \"%1\""),
            ),
            (
                "03_pocket_in",
                os_strings.ctx_pocket_in,
                format!("\"{exe_str}\" --ctx-pocket-in \"%1\""),
            ),
        ],
    )?;
    let bg_entries = [
        (
            "01_pocket_out_copy",
            os_strings.ctx_pocket_out_copy,
            format!("\"{exe_str}\" --ctx-pocket-out-copy \"%V\""),
        ),
        (
            "02_pocket_out_move",
            os_strings.ctx_pocket_out_move,
            format!("\"{exe_str}\" --ctx-pocket-out-move \"%V\""),
        ),
        (
            "03_pocket_compress",
            os_strings.ctx_pocket_compress,
            format!("\"{exe_str}\" --ctx-pocket-compress \"%V\""),
        ),
        (
            "04_pocket_clear",
            os_strings.ctx_pocket_clear,
            format!("\"{exe_str}\" --ctx-pocket-clear"),
        ),
        (
            "05_open_app",
            os_strings.ctx_open_app,
            format!("\"{exe_str}\""),
        ),
    ];
    register_shell_cascade(
        r"Software\Classes\Directory\Background\shell\MetaPouch",
        &app_icon_val,
        &bg_entries,
    )?;
    register_shell_cascade(
        r"Software\Classes\DesktopBackground\Shell\MetaPouch",
        &app_icon_val,
        &bg_entries,
    )?;

    // SAFETY: Notifies Windows Shell that file-type associations and icons changed.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    Ok(())
}

fn register_shell_cascade(
    base_key: &str,
    icon_val: &str,
    items: &[(&str, &str, String)],
) -> Result<(), String> {
    reg_delete_tree(base_key);
    reg_set_sz(base_key, Some("MUIVerb"), "Meta-Pouch")?;
    reg_set_sz(base_key, Some("Icon"), icon_val)?;
    reg_set_sz(base_key, Some("SubCommands"), "")?;
    for (id, label, command) in items {
        let item_key = format!(r"{base_key}\shell\{id}");
        reg_set_sz(&item_key, Some("MUIVerb"), label)?;
        reg_set_sz(&item_key, Some("Icon"), icon_val)?;
        let cmd_key = format!(r"{item_key}\command");
        reg_set_sz(&cmd_key, None, command)?;
    }
    Ok(())
}

/// Remove `.mpch` file association keys and context menu trees under `HKCU\Software\Classes`.
pub fn unregister_mpch_association() -> Result<(), String> {
    if is_packaged_msix() {
        return Ok(());
    }
    reg_delete_tree(r"Software\Classes\.mpch");
    reg_delete_tree(r"Software\Classes\MetaPouch.Archive");
    reg_delete_tree(r"Software\Classes\*\shell\MetaPouch");
    reg_delete_tree(r"Software\Classes\Directory\shell\MetaPouch");
    reg_delete_tree(r"Software\Classes\Directory\Background\shell\MetaPouch");
    reg_delete_tree(r"Software\Classes\DesktopBackground\Shell\MetaPouch");
    // SAFETY: Notifies Windows Shell to refresh Explorer icon cache.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    Ok(())
}

/// Move the selected files/directories into the Windows Recycle Bin (`FO_DELETE | FOF_ALLOWUNDO`).
/// Confirmation is shown by the caller beforehand, so `FOF_NOCONFIRMATION` avoids a duplicate prompt.
pub fn move_paths_to_recycle_bin(paths: &[PathBuf]) -> Result<usize, String> {
    if paths.is_empty() {
        return Ok(0);
    }
    let from_buf = build_double_nul_utf16_list(paths);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from_buf.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION).0 as u16,
        ..Default::default()
    };
    // SAFETY: `from_buf` is a valid double-NUL-terminated UTF-16 list kept alive for the
    // synchronous duration of `SHFileOperationW`.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(format!("휴지통 이동 실패 (오류 코드 0x{code:X})"));
    }
    if op.fAnyOperationsAborted.as_bool() {
        return Err("휴지통 이동이 취소되었습니다.".to_owned());
    }
    Ok(paths.len())
}

fn build_double_nul_utf16_list(paths: &[PathBuf]) -> Vec<u16> {
    let mut out = Vec::new();
    for path in paths {
        let raw = path.to_string_lossy();
        // `SHFileOperationW` rejects `\\?\` verbatim prefixes on standard drive paths.
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        out.extend(clean.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

fn reg_set_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<(), String> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Option<Vec<u16>> =
        value_name.map(|s| s.encode_utf16().chain(std::iter::once(0)).collect());
    let data_w: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `data_w` is an aligned, initialized slice of `u16` reinterpreted as bytes for `REG_SZ`.
    let data_bytes = unsafe {
        std::slice::from_raw_parts(
            data_w.as_ptr().cast::<u8>(),
            data_w.len() * std::mem::size_of::<u16>(),
        )
    };
    let mut hkey = Default::default();
    // SAFETY: Creates/opens a key under `HKEY_CURRENT_USER` using a NUL-terminated UTF-16 subkey.
    let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey_w.as_ptr()), &mut hkey) };
    if status.is_err() {
        return Err(format!("레지스트리 키 생성 실패: {subkey} ({status:?})"));
    }
    let name_ptr = val_w
        .as_ref()
        .map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
    // SAFETY: Writes a NUL-terminated UTF-16 `REG_SZ` value and closes the handle.
    let set_status = unsafe { RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(data_bytes)) };
    // SAFETY: Closes the key returned by `RegCreateKeyW`.
    let _close_err = unsafe { windows::Win32::System::Registry::RegCloseKey(hkey) };
    if set_status.is_err() {
        return Err(format!(
            "레지스트리 값 쓰기 실패: {subkey} ({set_status:?})"
        ));
    }
    Ok(())
}

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "Meta-Pouch";

/// Ask Windows to trim unused pages from this process working set when parked in tray.
pub fn trim_working_set() {
    // SAFETY: Passing `usize::MAX` for both min and max instructs Windows to trim the current
    // process working set without releasing valid committed memory.
    let _trimmed = unsafe {
        SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        )
    };
}

/// Returns `true` if Windows per-user startup Run entry for Meta-Pouch is present.
pub fn is_autostart_enabled() -> bool {
    if is_packaged_msix() {
        return false;
    }
    let subkey_w: Vec<u16> = RUN_SUBKEY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val_w: Vec<u16> = RUN_VALUE_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey = Default::default();
    // SAFETY: Opens `HKCU\...\Run` read-only with NUL-terminated UTF-16 subkey.
    let open_res = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if open_res.is_err() {
        return false;
    }
    let mut size: u32 = 0;
    // SAFETY: Queries presence/size of value `Meta-Pouch` before closing `hkey`.
    let q_res = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
    };
    // SAFETY: Closes key returned by `RegOpenKeyExW`.
    let _close = unsafe { RegCloseKey(hkey) };
    q_res.is_ok() && size > 0
}

/// Enable or disable starting Meta-Pouch minimized to the system tray on Windows sign-in.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    if is_packaged_msix() {
        return Err(
            "Microsoft Store 앱은 Windows 설정 > 앱 > 시작프로그램에서 변경해 주세요.".to_owned(),
        );
    }
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("실행 경로 조회 실패: {e}"))?;
        let cmd = format!("\"{}\" --tray", exe.display());
        reg_set_sz(RUN_SUBKEY, Some(RUN_VALUE_NAME), &cmd)
    } else {
        let subkey_w: Vec<u16> = RUN_SUBKEY
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let val_w: Vec<u16> = RUN_VALUE_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut hkey = Default::default();
        // SAFETY: Opens `HKCU\...\Run` with `KEY_SET_VALUE` permission.
        let open_res = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if open_res == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if open_res.is_err() {
            return Err(format!("자동 실행 레지스트리 열기 실패 ({open_res:?})"));
        }
        // SAFETY: Deletes app-owned value `"Meta-Pouch"` and closes `hkey`.
        let del_res = unsafe { RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr())) };
        // SAFETY: Closes key returned by `RegOpenKeyExW`.
        let _close = unsafe { RegCloseKey(hkey) };
        if del_res.is_err() && del_res != ERROR_FILE_NOT_FOUND {
            return Err(format!("자동 실행 해제 실패 ({del_res:?})"));
        }
        Ok(())
    }
}

fn reg_delete_tree(subkey: &str) {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Deletes our app-owned subkey under `HKEY_CURRENT_USER` if present.
    let _status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(subkey_w.as_ptr())) };
}

fn run_assistant_loop(
    tx: Sender<AssistantEvent>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
    lang: Arc<AtomicU8>,
) {
    let _co_guard = CoGuard::init_sta();

    let Some(hwnd) = create_message_window() else {
        return;
    };
    let _win_guard = WindowGuard { hwnd };

    let initial_lang = crate::i18n::UiLanguage::from_u8(lang.load(Ordering::Relaxed));
    let (tray_added, tray_hicon, tray_owns_icon) = add_tray_icon(hwnd, initial_lang);
    let _tray_guard = TrayGuard {
        hwnd,
        added: tray_added,
        hicon: tray_hicon,
        owns_icon: tray_owns_icon,
    };

    HOOK_STATE.with(|cell| {
        *cell.borrow_mut() = Some(HookRuntime {
            tx,
            ctx,
            enabled,
            lang,
            stop: Arc::clone(&stop),
            hwnd,
            own_pid: std::process::id(),
            last_paths: Vec::new(),
            last_fg_hwnd: 0,
            last_folder_key: String::new(),
            suppress_until: None,
            timer_active: false,
        });
    });

    HOOK_MSG_HWND.store(hwnd.0 as isize, Ordering::Release);
    // SAFETY: Installs a low-level mouse hook on this thread's active message loop to detect
    // right-clicks even for Windows 11 XAML Explorer context menus.
    let mouse_hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0) }
        .unwrap_or_default();
    let _mouse_guard = MouseHookGuard { hook: mouse_hook };

    let hooks = install_win_event_hooks();
    let _hooks_guard = WinEventGuard { hooks };
    // Lightweight fallback poll only runs COM queries when Explorer or Desktop is foreground.
    // SAFETY: Starts a periodic timer on our thread's hidden message window.
    let _poll_timer = unsafe { SetTimer(hwnd, TIMER_POLL_ID, FALLBACK_POLL_MS, None) };

    let mut msg = MSG::default();
    // SAFETY: `msg` points to a valid stack `MSG` structure on this thread's message queue.
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.as_bool() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if msg.message == WM_CLEAR_SELECTION {
            HOOK_STATE.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut() {
                    rt.last_paths.clear();
                    rt.suppress_until = None;
                }
            });
            continue;
        }
        if msg.message == WM_SUPPRESS_CURRENT {
            HOOK_STATE.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut() {
                    rt.suppress_until =
                        Some(Instant::now() + Duration::from_millis(RIGHT_CLICK_SUPPRESS_MS));
                    if rt.timer_active {
                        // SAFETY: Stops any pending selection debounce timer on our message window.
                        drop(unsafe { KillTimer(rt.hwnd, TIMER_DEBOUNCE_ID) });
                        rt.timer_active = false;
                    }
                }
            });
            continue;
        }
        if msg.message == WM_REFRESH_STATE {
            HOOK_STATE.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut() {
                    let cur_lang =
                        crate::i18n::UiLanguage::from_u8(rt.lang.load(Ordering::Relaxed));
                    update_tray_tip(rt.hwnd, cur_lang);
                    if !rt.enabled.load(Ordering::Relaxed) && !rt.last_paths.is_empty() {
                        rt.last_paths.clear();
                        emit_event(rt, AssistantEvent::SelectionCleared);
                    }
                }
            });
            continue;
        }
        // SAFETY: `msg` was just filled by `GetMessageW` on this thread.
        let _translated = unsafe { TranslateMessage(&msg) };
        // SAFETY: Dispatches the translated message to `wnd_proc` on this thread.
        let _dispatched = unsafe { DispatchMessageW(&msg) };
    }

    HOOK_STATE.with(|cell| {
        let _ = cell.borrow_mut().take();
    });
    // SAFETY: Stops the periodic fallback timer before destroying the message window.
    drop(unsafe { KillTimer(hwnd, TIMER_POLL_ID) });
}

fn create_message_window() -> Option<HWND> {
    let class_name = w!("MetaPouchAssistantMsgWin");
    // SAFETY: Passing `None` returns the current executable's module handle.
    let hmod = unsafe { GetModuleHandleW(None) }.ok()?;
    let hinstance = hmod.into();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: `wc` has valid `cbSize`, static class name, and `extern "system"` window procedure.
    let _atom = unsafe { RegisterClassExW(&wc) };

    // SAFETY: Creates a hidden top-level message window owned by this STA thread.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("MetaPouchAssistant"),
            WS_OVERLAPPED,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            HWND::default(),
            None,
            hinstance,
            None,
        )
    }
    .ok()?;
    if hwnd.is_invalid() { None } else { Some(hwnd) }
}

fn add_tray_icon(hwnd: HWND, lang: crate::i18n::UiLanguage) -> (bool, HICON, bool) {
    let mut owns_icon = false;
    let hicon = load_metapy_tray_icon()
        .inspect(|_| {
            owns_icon = true;
        })
        // SAFETY: Loading the built-in `IDI_APPLICATION` icon has no ownership leak risk.
        .or_else(|| unsafe { LoadIconW(None, IDI_APPLICATION) }.ok())
        .unwrap_or_default();
    if hicon.is_invalid() {
        return (false, HICON::default(), false);
    }

    let mut tip = [0u16; 128];
    let text = crate::i18n::tr(lang).tray_tooltip;
    for (dst, ch) in tip.iter_mut().zip(text.encode_utf16()) {
        *dst = ch;
    }
    if let Some(last) = tip.last_mut() {
        *last = 0;
    }

    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAYICON,
        hIcon: hicon,
        szTip: tip,
        ..Default::default()
    };
    // SAFETY: `nid` is initialized with valid `cbSize`, `hwnd`, icon, callback message, and UTF-16 tip.
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
    (added, hicon, owns_icon)
}

fn update_tray_tip(hwnd: HWND, lang: crate::i18n::UiLanguage) {
    if hwnd.is_invalid() {
        return;
    }
    let mut tip = [0u16; 128];
    let text = crate::i18n::tr(lang).tray_tooltip;
    for (dst, ch) in tip.iter_mut().zip(text.encode_utf16()) {
        *dst = ch;
    }
    if let Some(last) = tip.last_mut() {
        *last = 0;
    }
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_TIP,
        szTip: tip,
        ..Default::default()
    };
    // SAFETY: Updates only the tooltip text on our registered tray icon.
    let _updated = unsafe { Shell_NotifyIconW(windows::Win32::UI::Shell::NIM_MODIFY, &nid) };
}

fn load_metapy_tray_icon() -> Option<HICON> {
    let (app_ico, _mpch_ico) = crate::icon_gen::ensure_icon_files()?;
    let wide: Vec<u16> = app_ico
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `GetSystemMetrics` has no preconditions and returns small icon pixel dimensions.
    let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    // SAFETY: Same as above.
    let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 path; returned handle is owned and freed in `TrayGuard::drop`.
    let handle = unsafe {
        LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            cx,
            cy,
            LR_LOADFROMFILE,
        )
    }
    .ok()?;
    if handle.is_invalid() {
        None
    } else {
        Some(HICON(handle.0))
    }
}

fn install_win_event_hooks() -> Vec<HWINEVENTHOOK> {
    let mut hooks = Vec::new();
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    // Hook FOCUS..=SELECTIONWITHIN (0x8005..=0x8009) so single/multi/shift-clicks all trigger.
    // SAFETY: Out-of-context WinEventHooks invoke `win_event_proc` on this thread's message loop.
    let sel_hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_FOCUS,
            EVENT_OBJECT_SELECTIONWITHIN,
            None,
            Some(win_event_proc),
            0,
            0,
            flags,
        )
    };
    if !sel_hook.is_invalid() {
        hooks.push(sel_hook);
    }

    // Hook foreground window changes so switching into Explorer checks its selection immediately.
    // SAFETY: Out-of-context WinEventHook runs on this thread's message loop.
    let fg_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            flags,
        )
    };
    if !fg_hook.is_invalid() {
        hooks.push(fg_hook);
    }

    // SAFETY: Out-of-context WinEventHook notifies when a context menu popup starts.
    let menu_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MENUPOPUPSTART,
            EVENT_SYSTEM_MENUPOPUPSTART,
            None,
            Some(win_event_proc),
            0,
            0,
            flags,
        )
    };
    if !menu_hook.is_invalid() {
        hooks.push(menu_hook);
    }
    hooks
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    HOOK_STATE.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return;
        };
        let Some(rt) = borrow.as_mut() else {
            return;
        };
        if rt.stop.load(Ordering::Relaxed) || !rt.enabled.load(Ordering::Relaxed) {
            return;
        }
        if event == EVENT_SYSTEM_MENUPOPUPSTART {
            dismiss_for_right_click(rt);
            return;
        }
        if (EVENT_OBJECT_FOCUS..=EVENT_OBJECT_SELECTIONWITHIN).contains(&event)
            || event == EVENT_SYSTEM_FOREGROUND
        {
            // SAFETY: Resets/starts a one-shot debounce timer on our hidden message window.
            let _timer = unsafe { SetTimer(rt.hwnd, TIMER_DEBOUNCE_ID, DEBOUNCE_MS, None) };
            rt.timer_active = true;
        }
    });
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == TIMER_DEBOUNCE_ID => {
            // SAFETY: Stops the debounce timer on our message window before polling COM.
            drop(unsafe { KillTimer(hwnd, TIMER_DEBOUNCE_ID) });
            HOOK_STATE.with(|cell| {
                let Ok(mut borrow) = cell.try_borrow_mut() else {
                    return;
                };
                if let Some(rt) = borrow.as_mut() {
                    rt.timer_active = false;
                    poll_explorer_selection(rt);
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_POLL_ID => {
            HOOK_STATE.with(|cell| {
                let Ok(mut borrow) = cell.try_borrow_mut() else {
                    return;
                };
                if let Some(rt) = borrow.as_mut() {
                    poll_explorer_selection(rt);
                }
            });
            LRESULT(0)
        }
        WM_TRAYICON => {
            let icon_msg = (lparam.0 & 0xFFFF) as u32;
            if icon_msg == WM_RBUTTONUP || icon_msg == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            } else if icon_msg == WM_LBUTTONDBLCLK {
                HOOK_STATE.with(|cell| {
                    if let Ok(borrow) = cell.try_borrow()
                        && let Some(rt) = borrow.as_ref()
                    {
                        emit_event(rt, AssistantEvent::TrayOpenMain);
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            handle_tray_command(cmd);
            LRESULT(0)
        }
        WM_RIGHT_CLICK_DISMISS => {
            HOOK_STATE.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut()
                    && let Some(rt) = borrow.as_mut()
                {
                    dismiss_for_right_click(rt);
                }
            });
            LRESULT(0)
        }
        WM_SHOW_MAIN => {
            HOOK_STATE.with(|cell| {
                if let Ok(borrow) = cell.try_borrow()
                    && let Some(rt) = borrow.as_ref()
                {
                    emit_event(rt, AssistantEvent::TrayOpenMain);
                }
            });
            LRESULT(0)
        }
        WM_COPYDATA => {
            if lparam.0 != 0 {
                // SAFETY: Valid only during synchronous `WM_COPYDATA` dispatch from `acquire_single_instance`.
                let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
                if (cds.dwData == COPYDATA_OPEN_PATH || cds.dwData == COPYDATA_CTX_COMMAND)
                    && !cds.lpData.is_null()
                    && cds.cbData >= 2
                {
                    let units = (cds.cbData as usize) / std::mem::size_of::<u16>();
                    // SAFETY: Caller guarantees `lpData` points to `units` readable `u16` code units.
                    let slice =
                        unsafe { std::slice::from_raw_parts(cds.lpData.cast::<u16>(), units) };
                    let trimmed = slice.split(|&u| u == 0).next().unwrap_or(slice);
                    let text = String::from_utf16_lossy(trimmed);
                    if !text.is_empty() {
                        HOOK_STATE.with(|cell| {
                            if let Ok(borrow) = cell.try_borrow()
                                && let Some(rt) = borrow.as_ref()
                            {
                                if cds.dwData == COPYDATA_CTX_COMMAND {
                                    if let Some(cmd) = ContextCommand::decode(&text) {
                                        emit_event(rt, AssistantEvent::ContextCommand(cmd));
                                    }
                                } else {
                                    emit_event(
                                        rt,
                                        AssistantEvent::OpenExternalPath(PathBuf::from(text)),
                                    );
                                }
                            }
                        });
                    }
                }
            }
            LRESULT(1)
        }
        WM_DESTROY => LRESULT(0),
        // SAFETY: Delegates all unhandled window messages to the default Win32 window proc.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn handle_tray_command(cmd: usize) {
    HOOK_STATE.with(|cell| {
        let Ok(borrow) = cell.try_borrow() else {
            return;
        };
        let Some(rt) = borrow.as_ref() else {
            return;
        };
        match cmd {
            ID_TRAY_OPEN => emit_event(rt, AssistantEvent::TrayOpenMain),
            ID_TRAY_TOGGLE => emit_event(rt, AssistantEvent::TrayToggleAssistant),
            ID_TRAY_QUIT => emit_event(rt, AssistantEvent::TrayQuit),
            _ => {}
        }
    });
}

fn show_tray_menu(hwnd: HWND) {
    let (assistant_on, active_lang) = HOOK_STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|b| {
                b.as_ref().map(|rt| {
                    (
                        rt.enabled.load(Ordering::Relaxed),
                        crate::i18n::UiLanguage::from_u8(rt.lang.load(Ordering::Relaxed)),
                    )
                })
            })
            .unwrap_or((false, crate::i18n::UiLanguage::detect_os()))
    });
    let s = crate::i18n::tr(active_lang);
    let open_w: Vec<u16> = s
        .tray_open
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let toggle_w: Vec<u16> = s
        .tray_toggle
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let quit_w: Vec<u16> = s
        .tray_quit
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: Creates a temporary popup menu destroyed before returning.
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let toggle_flags = MF_STRING
        | if assistant_on {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
    // SAFETY: Local UTF-16 buffers are NUL-terminated and live through `AppendMenuW`.
    drop(unsafe { AppendMenuW(menu, MF_STRING, ID_TRAY_OPEN, PCWSTR(open_w.as_ptr())) });
    // SAFETY: Appends toggle item with check state reflecting current assistant flag.
    drop(unsafe {
        AppendMenuW(
            menu,
            toggle_flags,
            ID_TRAY_TOGGLE,
            PCWSTR(toggle_w.as_ptr()),
        )
    });
    // SAFETY: Appends menu separator line.
    drop(unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) });
    // SAFETY: Appends quit menu item.
    drop(unsafe { AppendMenuW(menu, MF_STRING, ID_TRAY_QUIT, PCWSTR(quit_w.as_ptr())) });

    let mut pt = POINT::default();
    // SAFETY: Reads the current cursor screen coordinates into `pt`.
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        // SAFETY: Standard Win32 shell requirement so clicking outside dismisses the tray menu.
        let _focused = unsafe { SetForegroundWindow(hwnd) };
        // SAFETY: Displays the popup menu synchronously and returns the selected command ID.
        let cmd = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            )
        };
        if cmd.0 > 0 {
            // SAFETY: Posts the chosen tray command ID to our hidden window's `WM_COMMAND` handler.
            drop(unsafe { PostMessageW(hwnd, WM_COMMAND, WPARAM(cmd.0 as usize), LPARAM(0)) });
        }
    }
    // SAFETY: Frees the temporary popup menu created above.
    drop(unsafe { DestroyMenu(menu) });
}

fn emit_event(rt: &HookRuntime, event: AssistantEvent) {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "GUI receiver may disconnect during shutdown"
    )]
    let _ = rt.tx.send(event);
    rt.ctx.request_repaint();
}

fn is_fullscreen_busy() -> bool {
    // SAFETY: `SHQueryUserNotificationState` has no preconditions and returns the shell notification state.
    let Ok(state) = (unsafe { SHQueryUserNotificationState() }) else {
        return false;
    };
    state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a valid writable UTF-16 buffer with length passed explicitly.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: Writes the owning process ID into valid stack variable `pid`.
    let _tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn monitor_work_area_for(pt: POINT) -> (f32, f32, f32, f32) {
    // SAFETY: Queries the monitor containing `pt` (falling back to nearest).
    let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is properly initialized with matching `cbSize`.
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        (
            info.rcWork.left as f32,
            info.rcWork.top as f32,
            info.rcWork.right as f32,
            info.rcWork.bottom as f32,
        )
    } else {
        (0.0, 0.0, 1920.0, 1080.0)
    }
}

fn dismiss_for_right_click(rt: &mut HookRuntime) {
    // Keep `rt.last_paths` intact so the 200ms fallback poll never immediately re-opens
    // the overlay on top of the context menu or after right-click dismissal.
    rt.suppress_until = Some(Instant::now() + Duration::from_millis(RIGHT_CLICK_SUPPRESS_MS));
    if rt.timer_active {
        // SAFETY: Cancels any pending selection debounce timer on our hidden message window.
        drop(unsafe { KillTimer(rt.hwnd, TIMER_DEBOUNCE_ID) });
        rt.timer_active = false;
    }
    emit_event(rt, AssistantEvent::ContextMenuOpened);
}

fn poll_explorer_selection(rt: &mut HookRuntime) {
    if !rt.enabled.load(Ordering::Relaxed) {
        if !rt.last_paths.is_empty() {
            rt.last_paths.clear();
            emit_event(rt, AssistantEvent::SelectionCleared);
        }
        return;
    }

    // SAFETY: Queries the current foreground window handle without altering focus.
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return;
    }
    // Ignore our own app/overlay windows so clicking radial icons doesn't clear selection.
    if window_pid(fg) == rt.own_pid {
        return;
    }

    let class = window_class_name(fg);
    let fg_raw = fg.0 as isize;
    let (folder_key, paths) = if class == "CabinetWClass" || class == "ExploreWClass" {
        query_explorer_context(fg)
    } else if class == "Progman" || class == "WorkerW" {
        ("desktop".to_owned(), query_desktop_selected_paths())
    } else {
        rt.last_fg_hwnd = 0;
        rt.last_folder_key.clear();
        if !rt.last_paths.is_empty() {
            rt.last_paths.clear();
            emit_event(rt, AssistantEvent::SelectionCleared);
        }
        return;
    };

    // Entering a folder, switching tabs, or just focusing Explorer often carries a default
    // item selection. Sync it silently as the baseline so no popup fires automatically.
    if fg_raw != rt.last_fg_hwnd || folder_key != rt.last_folder_key {
        rt.last_fg_hwnd = fg_raw;
        rt.last_folder_key = folder_key;
        rt.last_paths = paths;
        emit_event(rt, AssistantEvent::SelectionCleared);
        return;
    }

    // After a right-click / context menu dismissal, silently absorb any selection change
    // caused by right-clicking an unselected item so the overlay never covers the menu.
    if let Some(until) = rt.suppress_until {
        if Instant::now() < until {
            rt.last_paths = paths;
            return;
        }
        rt.suppress_until = None;
    }

    if paths.is_empty() {
        if !rt.last_paths.is_empty() {
            rt.last_paths.clear();
            emit_event(rt, AssistantEvent::SelectionCleared);
        }
        return;
    }
    if paths != rt.last_paths {
        rt.last_paths.clone_from(&paths);
        let mut pt = POINT::default();
        // SAFETY: Reads the current mouse position in physical screen coordinates.
        drop(unsafe { GetCursorPos(&mut pt) });
        let work_area = monitor_work_area_for(pt);
        let anchor = (pt.x as f32, pt.y as f32);
        let is_fullscreen = is_fullscreen_busy();
        emit_event(
            rt,
            AssistantEvent::SelectionChanged {
                paths,
                anchor,
                work_area,
                is_fullscreen,
            },
        );
    }
}

fn read_browser_selection(browser: &IShellBrowser) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // SAFETY: Retrieves the active tab's `IShellView`.
    let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
        return out;
    };
    let Ok(folder_view) = view.cast::<IFolderView>() else {
        return out;
    };
    // SAFETY: Requests the currently selected items as an `IShellItemArray`.
    let Ok(items) = (unsafe { folder_view.Items::<IShellItemArray>(SVGIO_SELECTION) }) else {
        return out;
    };
    // SAFETY: Queries the number of selected shell items.
    let Ok(sel_count) = (unsafe { items.GetCount() }) else {
        return out;
    };
    for j in 0..sel_count {
        // SAFETY: `j` is within `0..sel_count`.
        let Ok(item) = (unsafe { items.GetItemAt(j) }) else {
            continue;
        };
        // SAFETY: Requests a filesystem path allocated via the COM task allocator.
        let Ok(pwstr) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else {
            continue;
        };
        if !pwstr.is_null() {
            // SAFETY: `pwstr` is a valid NUL-terminated UTF-16 string owned until `CoTaskMemFree`.
            if let Ok(path_str) = unsafe { pwstr.to_string() }
                && !path_str.is_empty()
            {
                out.push(PathBuf::from(path_str));
            }
            // SAFETY: Balances the allocation returned by `IShellItem::GetDisplayName`.
            unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
        }
    }
    out
}

fn query_explorer_context(target_hwnd: HWND) -> (String, Vec<PathBuf>) {
    // SAFETY: Called on our STA COM-initialized thread to enumerate open Shell Explorer windows.
    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return (String::new(), Vec::new());
    };
    // SAFETY: `shell_windows` is a valid COM interface pointer.
    let Ok(count) = (unsafe { shell_windows.Count() }) else {
        return (String::new(), Vec::new());
    };

    // Windows 11 tabbed Explorer places the active tab's `ShellTabWindowClass` first in Z-order.
    // SAFETY: Searches direct child windows of the foreground Explorer window.
    let active_tab_hwnd = unsafe {
        FindWindowExW(
            target_hwnd,
            HWND::default(),
            w!("ShellTabWindowClass"),
            None,
        )
    }
    .ok()
    .filter(|h| !h.is_invalid());

    let target_raw = target_hwnd.0 as isize;
    let mut fallback = (String::new(), Vec::new());
    for i in 0..count {
        let idx = VARIANT::from(i);
        // SAFETY: `idx` is a valid VT_I4 `VARIANT` indexing `0..count`.
        let Ok(disp) = (unsafe { shell_windows.Item(&idx) }) else {
            continue;
        };
        let Ok(web_app) = disp.cast::<IWebBrowserApp>() else {
            continue;
        };
        // SAFETY: Retrieves the top-level Explorer window handle for this shell browser.
        let Ok(hwnd_ptr) = (unsafe { web_app.HWND() }) else {
            continue;
        };
        if hwnd_ptr.0 != target_raw {
            continue;
        }
        // SAFETY: Reads the tab's current folder URL as a `BSTR`.
        let loc_url = unsafe { web_app.LocationURL() }
            .map(|b| b.to_string())
            .unwrap_or_default();
        let Ok(sp) = web_app.cast::<IServiceProvider>() else {
            continue;
        };
        // SAFETY: Queries the `IShellBrowser` service for this tab/window.
        let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
        else {
            continue;
        };
        if let Some(active_tab) = active_tab_hwnd
            // SAFETY: `IShellBrowser` inherits `IOleWindow::GetWindow`, returning the tab HWND.
            && let Ok(tab_hwnd) = (unsafe { browser.GetWindow() })
            && tab_hwnd == active_tab
        {
            return (loc_url, read_browser_selection(&browser));
        }
        let sel = read_browser_selection(&browser);
        if active_tab_hwnd.is_none() && !sel.is_empty() {
            return (loc_url, sel);
        }
        if fallback.1.is_empty() && !sel.is_empty() {
            fallback = (loc_url, sel);
        }
    }
    fallback
}

fn query_desktop_selected_paths() -> Vec<PathBuf> {
    // SAFETY: Called on our STA COM-initialized thread to query the Shell Desktop view.
    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return Vec::new();
    };
    let empty = VARIANT::default();
    let mut hwnd_int = 0i32;
    // SAFETY: Queries the desktop shell browser window via `SWC_DESKTOP | SWFO_NEEDDISPATCH`.
    let Ok(disp) = (unsafe {
        shell_windows.FindWindowSW(
            &empty,
            &empty,
            SWC_DESKTOP,
            &mut hwnd_int,
            SWFO_NEEDDISPATCH,
        )
    }) else {
        return Vec::new();
    };
    let Ok(sp) = disp.cast::<IServiceProvider>() else {
        return Vec::new();
    };
    // SAFETY: Queries the desktop `IShellBrowser` service.
    let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }) else {
        return Vec::new();
    };
    read_browser_selection(&browser)
}

/// Read-only diagnostic enumerating all open Shell Explorer windows/tabs and Desktop selection.
pub fn probe_all_explorer_selections() -> Vec<(String, Vec<PathBuf>)> {
    let _co_guard = CoGuard::init_sta();
    let mut results = Vec::new();
    // SAFETY: Called on our COM-initialized thread for read-only inspection.
    let shell_windows_opt =
        unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) }.ok();
    if let Some(shell_windows) = shell_windows_opt {
        // SAFETY: `shell_windows` is a valid COM interface pointer.
        let count = unsafe { shell_windows.Count() }.unwrap_or(0);
        for i in 0..count {
            let idx = VARIANT::from(i);
            // SAFETY: `idx` is a valid VT_I4 `VARIANT` within `0..count`.
            let Ok(disp) = (unsafe { shell_windows.Item(&idx) }) else {
                continue;
            };
            let Ok(web_app) = disp.cast::<IWebBrowserApp>() else {
                continue;
            };
            // SAFETY: Queries the Explorer top-level HWND and active selection.
            let hwnd_val = unsafe { web_app.HWND() }.map(|h| h.0).unwrap_or(0);
            let Ok(sp) = web_app.cast::<IServiceProvider>() else {
                continue;
            };
            // SAFETY: Queries `IShellBrowser` for this Explorer tab.
            let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
            else {
                continue;
            };
            let sel = read_browser_selection(&browser);
            results.push((format!("Explorer HWND={hwnd_val}"), sel));
        }
    }
    let desk = query_desktop_selected_paths();
    results.push(("Desktop".to_owned(), desk));
    results
}
