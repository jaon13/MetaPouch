//! Windows-only STA thread hosting the Explorer selection WinEventHook,
//! fullscreen suppression check, and system tray icon (`Shell_NotifyIconW`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};

use crossbeam_channel::Sender;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IServiceProvider,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    IFolderView, IShellBrowser, IShellItemArray, IShellWindows, IWebBrowserApp, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, SID_STopLevelBrowser,
    SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH, Shell_NotifyIconW,
    ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, EVENT_OBJECT_FOCUS,
    EVENT_OBJECT_SELECTIONWITHIN, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MENUPOPUPSTART,
    FindWindowExW, FindWindowW, GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_TOPMOST, IDI_APPLICATION,
    KillTimer, LWA_COLORKEY, LoadIconW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PostMessageW, PostThreadMessageW, RegisterClassExW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_COMMAND, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_QUIT, WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{Interface, PCWSTR, VARIANT, w};

use super::AssistantEvent;

const WM_TRAYICON: u32 = WM_USER + 41;
const WM_REFRESH_STATE: u32 = WM_USER + 42;
const WM_CLEAR_SELECTION: u32 = WM_USER + 43;
const TRAY_ICON_ID: u32 = 1;
const TIMER_DEBOUNCE_ID: usize = 7;
const TIMER_POLL_ID: usize = 8;
const DEBOUNCE_MS: u32 = 80;
const FALLBACK_POLL_MS: u32 = 200;

const ID_TRAY_OPEN: usize = 1001;
const ID_TRAY_TOGGLE: usize = 1002;
const ID_TRAY_QUIT: usize = 1003;

struct HookRuntime {
    tx: Sender<AssistantEvent>,
    ctx: egui::Context,
    enabled: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    hwnd: HWND,
    own_pid: u32,
    last_paths: Vec<PathBuf>,
    timer_active: bool,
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
    thread_id_slot: Arc<AtomicU32>,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name("metapouch-win-assistant".to_owned())
        .spawn(move || {
            // SAFETY: `GetCurrentThreadId` has no preconditions and always succeeds.
            let tid = unsafe { GetCurrentThreadId() };
            thread_id_slot.store(tid, Ordering::Release);
            run_assistant_loop(tx, ctx, stop, enabled);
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

fn run_assistant_loop(
    tx: Sender<AssistantEvent>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    enabled: Arc<AtomicBool>,
) {
    let _co_guard = CoGuard::init_sta();

    let Some(hwnd) = create_message_window() else {
        return;
    };
    let _win_guard = WindowGuard { hwnd };

    let tray_added = add_tray_icon(hwnd);
    let _tray_guard = TrayGuard {
        hwnd,
        added: tray_added,
    };

    HOOK_STATE.with(|cell| {
        *cell.borrow_mut() = Some(HookRuntime {
            tx,
            ctx,
            enabled,
            stop: Arc::clone(&stop),
            hwnd,
            own_pid: std::process::id(),
            last_paths: Vec::new(),
            timer_active: false,
        });
    });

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
                }
            });
            continue;
        }
        if msg.message == WM_REFRESH_STATE {
            HOOK_STATE.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut()
                    && !rt.enabled.load(Ordering::Relaxed)
                    && !rt.last_paths.is_empty()
                {
                    rt.last_paths.clear();
                    emit_event(rt, AssistantEvent::SelectionCleared);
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

fn add_tray_icon(hwnd: HWND) -> bool {
    // SAFETY: Loading the built-in `IDI_APPLICATION` icon has no ownership leak risk.
    let Ok(hicon) = (unsafe { LoadIconW(None, IDI_APPLICATION) }) else {
        return false;
    };
    let mut tip = [0u16; 128];
    let text = "MetaPouch — 매타피 어시스턴트 (우클릭: 메뉴/종료)";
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
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool()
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
            rt.last_paths.clear();
            emit_event(rt, AssistantEvent::ContextMenuOpened);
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
    let assistant_on = HOOK_STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|b| b.as_ref().map(|rt| rt.enabled.load(Ordering::Relaxed)))
            .unwrap_or(false)
    });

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
    // SAFETY: Static UTF-16 literals are valid NUL-terminated menu item strings.
    drop(unsafe { AppendMenuW(menu, MF_STRING, ID_TRAY_OPEN, w!("메인 창 열기")) });
    // SAFETY: Appends toggle item with check state reflecting current assistant flag.
    drop(unsafe { AppendMenuW(menu, toggle_flags, ID_TRAY_TOGGLE, w!("어시스턴트 ON/OFF")) });
    // SAFETY: Appends menu separator line.
    drop(unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) });
    // SAFETY: Appends quit menu item.
    drop(unsafe { AppendMenuW(menu, MF_STRING, ID_TRAY_QUIT, w!("MetaPouch 완전 종료")) });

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
    let paths = if class == "CabinetWClass" || class == "ExploreWClass" {
        query_explorer_selected_paths(fg)
    } else if class == "Progman" || class == "WorkerW" {
        query_desktop_selected_paths()
    } else {
        if !rt.last_paths.is_empty() {
            rt.last_paths.clear();
            emit_event(rt, AssistantEvent::SelectionCleared);
        }
        return;
    };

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

fn query_explorer_selected_paths(target_hwnd: HWND) -> Vec<PathBuf> {
    // SAFETY: Called on our STA COM-initialized thread to enumerate open Shell Explorer windows.
    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return Vec::new();
    };
    // SAFETY: `shell_windows` is a valid COM interface pointer.
    let Ok(count) = (unsafe { shell_windows.Count() }) else {
        return Vec::new();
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
    let mut fallback = Vec::new();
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
            return read_browser_selection(&browser);
        }
        let sel = read_browser_selection(&browser);
        if active_tab_hwnd.is_none() && !sel.is_empty() {
            return sel;
        }
        if fallback.is_empty() && !sel.is_empty() {
            fallback = sel;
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
