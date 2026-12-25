use crate::backend::store::StoreManager;
use crate::events::{HwndHandle, UiEvent, UiSender};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

type HWND = *mut c_void;
type HMONITOR = *mut c_void;
type HANDLE = *mut c_void;
type BOOL = i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MONITORINFO {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[repr(C)]
struct PROCESSENTRY32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

const MONITOR_DEFAULTTONEAREST: u32 = 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const INVALID_HANDLE_VALUE: isize = -1;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;

const TUCK_BROWSERS: &[&str] = &[
    "chrome",
    "chrome_beta",
    "chrome_dev",
    "chrome_canary",
    "msedge",
    "msedgebeta",
    "msedgedev",
    "msedgecanary",
    "brave",
    "brave_beta",
    "brave_nightly",
    "firefox",
    "firefoxdeveloperedition",
    "firefoxnightly",
    "opera",
    "opera_gx",
    "vivaldi",
    "arc",
    "phi",
    "phibrowser",
    "phi-browser",
    "zen",
    "zenbrowser",
    "zen-browser",
    "ardia",
    "ardiabrowser",
    "ardia-browser",
    "dia",
    "helium",
    "comet",
    "thorium",
    "chromium",
    "ungoogled-chromium",
    "supermium",
    "floorp",
    "librewolf",
    "waterfox",
    "mullvadbrowser",
    "tor",
    "yandex",
    "sidekick",
    "maxthon",
    "duckduckgo",
    "orion",
    "midori",
    "min",
    "falkon",
    "wavebox",
    "sigmaos",
    "centbrowser",
    "whale",
    "naverwhale",
    "coccoc",
    "ecosia",
    "palemoon",
    "basilisk",
    "seamonkey",
    "ghostbrowser",
    "srwareiron",
    "iron",
    "quark",
    "ucbrowser",
    "qqbrowser",
    "sogouexplorer",
];

const NON_BROWSER_ELECTRON_EXES: &[&str] = &[
    "code",
    "code - insiders",
    "cursor",
    "windsurf",
    "antigravity",
    "agy",
    "discord",
    "spotify",
    "slack",
    "obsidian",
    "notion",
    "figma",
    "postman",
    "whatsapp",
    "telegram",
    "ms-teams",
    "teams",
    "claude",
    "chatgpt",
    "zed",
    "windowsterminal",
    "wt",
    "explorer",
    "selabar",
    "desknotch",
    "capcut",
    "obs64",
    "steam",
    "steamwebhelper",
];

/// Universal browser detector for Shrink-Over-Browser mode:
/// matches known desktop browsers (including Phi, Ardia, Zen, Arc, Dia, Helium, Comet, Floorp, etc.),
/// Gecko/Phi window classes (`MozillaWindowClass`, `PhiClientShell`), process names containing
/// `"browser"`, and Chromium windows with browser title branding — while never misclassifying
/// non-browser Electron apps like VS Code, Antigravity, Discord, or Spotify.
pub fn is_browser_window(exe_name: &str, class_name: &str, title: &str) -> bool {
    let exe = exe_name.trim().to_ascii_lowercase();
    let cls = class_name.trim();
    let cls_low = cls.to_ascii_lowercase();
    let title_low = title.trim().to_ascii_lowercase();

    if exe.is_empty() && cls.is_empty() && title_low.is_empty() {
        return false;
    }
    if is_exam_app(&exe) || NON_BROWSER_ELECTRON_EXES.contains(&exe.as_str()) {
        return false;
    }
    if TUCK_BROWSERS.contains(&exe.as_str()) {
        return true;
    }
    if exe.contains("browser") {
        return true;
    }
    if cls_low == "mozillawindowclass" || cls_low.contains("phiclientshell") {
        return true;
    }
    if cls_low.starts_with("chrome_widgetwin_") || cls_low.starts_with("electron") {
        const TITLE_HINTS: &[&str] = &[
            " - phi browser",
            " - phi",
            "phi browser",
            " - ardia",
            "ardia browser",
            " - zen browser",
            " - zen",
            " - google chrome",
            " - microsoft edge",
            " - brave",
            " - vivaldi",
            " - opera",
            " - arc",
            " - dia",
            " - helium",
            " - comet",
            " - chromium",
            " - thorium",
            " - floorp",
            " - waterfox",
            " - librewolf",
            " - browser",
        ];
        if TITLE_HINTS.iter().any(|h| title_low.ends_with(h) || title_low == h.trim_start_matches(" - ")) {
            return true;
        }
    }
    false
}

const EXAM_APPS: [&str; 2] = ["safeexambrowser", "safeexambrowser.client"];

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> HWND;
    fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    fn MonitorFromWindow(hWnd: HWND, dwFlags: u32) -> HMONITOR;
    fn GetMonitorInfoW(hMonitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    fn GetClassNameW(hWnd: HWND, lpClassName: *mut u16, nMaxCount: i32) -> i32;
    fn GetWindowTextW(hWnd: HWND, lpString: *mut u16, nMaxCount: i32) -> i32;
    fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    fn ClientToScreen(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
    fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut u32) -> u32;
    fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
    fn IsIconic(hWnd: HWND) -> BOOL;
    fn IsWindowVisible(hWnd: HWND) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: BOOL, dwProcessId: u32) -> HANDLE;
    fn CloseHandle(hObject: HANDLE) -> BOOL;
    fn QueryFullProcessImageNameW(
        hProcess: HANDLE,
        dwFlags: u32,
        lpExeName: *mut u16,
        lpdwSize: *mut u32,
    ) -> BOOL;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> HANDLE;
    fn Process32FirstW(hSnapshot: HANDLE, lppe: *mut PROCESSENTRY32W) -> BOOL;
    fn Process32NextW(hSnapshot: HANDLE, lppe: *mut PROCESSENTRY32W) -> BOOL;
}

fn is_exam_app(exe_name: &str) -> bool {
    EXAM_APPS.contains(&exe_name)
}

fn exam_app_running() -> bool {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot as isize == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        let mut found = false;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .sz_exe_file
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let raw = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
                let name = std::path::Path::new(&raw)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if is_exam_app(&name) {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        found
    }
}

fn log_file() -> Option<std::path::PathBuf> {
    const MAX_LOG_BYTES: u64 = 256 * 1024;
    let appdata = std::env::var("APPDATA").ok()?;
    let log_path = std::path::Path::new(&appdata)
        .join("SelaBar")
        .join("notch-tuck.log");
    if let Some(dir) = log_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(meta) = std::fs::metadata(&log_path) {
        if meta.len() > MAX_LOG_BYTES {
            let _ = std::fs::write(&log_path, b"");
        }
    }
    Some(log_path)
}

fn log_transition(reason: &str, foreground: &str, tucked: bool) {
    use std::io::Write;
    let state = if tucked { "TUCKED" } else { "EXPANDED" };
    let Some(path) = log_file() else { return };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{stamp} {state} reason={reason} foreground={foreground}");
    }
}

#[derive(Clone)]
pub struct WindowWatcher {
    is_tucked: Arc<AtomicBool>,
    is_fullscreen_hidden: Arc<AtomicBool>,
}

impl WindowWatcher {
    pub fn new() -> Self {
        Self {
            is_tucked: Arc::new(AtomicBool::new(false)),
            is_fullscreen_hidden: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_tucked(&self) -> bool {
        self.is_tucked.load(Ordering::Relaxed)
    }

    pub fn start_polling(&self, hwnd: HwndHandle, store: StoreManager, ui: UiSender) {
        let is_tucked_clone = Arc::clone(&self.is_tucked);
        let is_hidden_clone = Arc::clone(&self.is_fullscreen_hidden);

        std::thread::spawn(move || {
            let mut cached_exam_open = false;
            let mut last_exam_scan = std::time::Instant::now() - Duration::from_secs(10);
            let mut last_fg_hwnd: isize = 0;
            let mut last_z_ping = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(450));

                let fg = unsafe { inspect_foreground_detail(hwnd) };
                if fg.exe == "self" {
                    continue;
                }

                let settings = store.get_settings();
                let hide_fullscreen = settings.hide_on_fullscreen;
                let tuck_browsers = settings.tuck_for_browsers;
                let fg_is_exam = is_exam_app(&fg.exe);
                if fg_is_exam {
                    cached_exam_open = true;
                    last_exam_scan = std::time::Instant::now();
                } else if last_exam_scan.elapsed() >= Duration::from_secs(5) {
                    cached_exam_open = exam_app_running();
                    last_exam_scan = std::time::Instant::now();
                }
                let exam_open = cached_exam_open || fg_is_exam;

                let hide = hide_fullscreen && fg.fullscreen && !exam_open;
                let mut need_z_sync = false;
                if hide {
                    if !is_hidden_clone.swap(true, Ordering::Relaxed) {
                        crate::backend::logfile::append(&format!(
                            "[watcher] fullscreen_hide=true exe='{}'",
                            fg.exe
                        ));
                        unsafe { ShowWindow(hwnd.0 as HWND, SW_HIDE); }
                    }
                } else {
                    let was_hidden = is_hidden_clone.swap(false, Ordering::Relaxed);
                    if was_hidden {
                        crate::backend::logfile::append(&format!(
                            "[watcher] fullscreen_hide=false exe='{}'",
                            fg.exe
                        ));
                    }
                    let raw_self = hwnd.0 as HWND;
                    let unexpected_minimized_or_hidden = hwnd.is_valid()
                        && unsafe { IsIconic(raw_self) != 0 || IsWindowVisible(raw_self) == 0 };
                    if was_hidden || unexpected_minimized_or_hidden {
                        unsafe { ShowWindow(raw_self, SW_SHOWNOACTIVATE); }
                        need_z_sync = true;
                    }
                    if fg.hwnd_raw != 0 && fg.hwnd_raw != last_fg_hwnd {
                        last_fg_hwnd = fg.hwnd_raw;
                        need_z_sync = true;
                    } else if last_z_ping.elapsed() >= Duration::from_secs(2) {
                        need_z_sync = true;
                    }
                }

                if need_z_sync && hwnd.is_valid() {
                    last_z_ping = std::time::Instant::now();
                    let _ = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(windows::Win32::Foundation::HWND(hwnd.0 as *mut _)),
                            crate::events::WM_APP_SYNC_ZORDER,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        )
                    };
                }

                let is_browser = is_browser_window(&fg.exe, &fg.class_name, &fg.title);
                let should_tuck = !hide && (exam_open || (tuck_browsers && is_browser));
                let was_tucked = is_tucked_clone.load(Ordering::Relaxed);

                if should_tuck != was_tucked {
                    is_tucked_clone.store(should_tuck, Ordering::Relaxed);
                    ui.send(UiEvent::NotchTucked(should_tuck));
                    let reason = if exam_open {
                        "SafeExamBrowser"
                    } else if is_browser {
                        "browser"
                    } else {
                        "other"
                    };
                    log_transition(reason, &fg.exe, should_tuck);
                }
            }
        });
    }
}

unsafe fn process_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let h_proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h_proc.is_null() {
        return String::new();
    }
    let mut name_buf = [0u16; 1024];
    let mut size = 1024u32;
    let mut exe_name = String::new();
    if QueryFullProcessImageNameW(h_proc, 0, name_buf.as_mut_ptr(), &mut size) != 0 {
        let full_path = String::from_utf16_lossy(&name_buf[..size as usize]);
        if let Some(file_name) = std::path::Path::new(&full_path).file_stem() {
            exe_name = file_name.to_string_lossy().to_lowercase();
        }
    }
    CloseHandle(h_proc);
    exe_name
}

struct FgDetail {
    hwnd_raw: isize,
    fullscreen: bool,
    exe: String,
    class_name: String,
    title: String,
}

pub fn is_framed_maximized_window(is_zoomed: bool, style: u32) -> bool {
    is_zoomed && (style & 0x00C4_0000) != 0
}

pub fn is_excluded_fullscreen_window(class_name: &str, exe_name: &str) -> bool {
    let class_excluded = matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "MyFinderApp"
            | "SelaBarSettingsWnd"
            | "XamlExplorerHostIslandWindow"
            | "Windows.UI.Core.CoreWindow"
            | "ForegroundStaging"
            | "MultitaskingViewFrame"
    ) || class_name.starts_with("MyDock")
        || class_name.starts_with("MyFinder")
        || class_name.to_ascii_lowercase().contains("wacos");
    let exe_low = exe_name.trim().to_ascii_lowercase();
    let exe_excluded = exe_low.starts_with("wacos")
        || matches!(
            exe_low.as_str(),
            "explorer"
                | "shellexperiencehost"
                | "startmenuexperiencehost"
                | "searchhost"
                | "searchapp"
                | "wallpaper32"
                | "wallpaper64"
                | "lively"
                | "rainmeter"
                | "seelen-ui"
                | "yasb"
                | "dock_64"
                | "dock"
                | "dockmod"
                | "dockmod64"
                | "mydockfinder"
                | "myfinder"
                | "nexus"
                | "cairodesktop"
                | "droptop"
                | "translucenttb"
                | "zebar"
                | "komorebi"
        );
    class_excluded || exe_excluded
}

unsafe fn inspect_foreground_detail(self_hwnd: HwndHandle) -> FgDetail {
    let hwnd = GetForegroundWindow();
    if hwnd.is_null() {
        return FgDetail {
            hwnd_raw: 0,
            fullscreen: false,
            exe: String::new(),
            class_name: String::new(),
            title: String::new(),
        };
    }
    let hwnd_raw = hwnd as isize;
    if self_hwnd.is_valid() && hwnd == (self_hwnd.0 as HWND) {
        return FgDetail {
            hwnd_raw,
            fullscreen: false,
            exe: "self".to_string(),
            class_name: String::new(),
            title: String::new(),
        };
    }

    let mut title_buf = [0u16; 256];
    let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), 256).max(0) as usize;
    let title = String::from_utf16_lossy(&title_buf[..title_len]);
    let mut class_buf = [0u16; 256];
    let class_len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), 256).max(0) as usize;
    let class_name = String::from_utf16_lossy(&class_buf[..class_len]);
    if title == "SelaBar"
        || title == "DeskNotch"
        || title == "SelaBar Settings"
        || class_name == "SelaBarSettingsWnd"
    {
        return FgDetail {
            hwnd_raw,
            fullscreen: false,
            exe: "self".to_string(),
            class_name,
            title,
        };
    }

    let h_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let self_same_monitor = if self_hwnd.is_valid() {
        let self_mon = MonitorFromWindow(self_hwnd.0 as HWND, MONITOR_DEFAULTTONEAREST);
        h_mon == self_mon
    } else {
        true
    };

    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cb_size = std::mem::size_of::<MONITORINFO>() as u32;

    if GetMonitorInfoW(h_mon, &mut mi) == 0 {
        return FgDetail {
            hwnd_raw,
            fullscreen: false,
            exe: String::new(),
            class_name,
            title,
        };
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let exe_name = process_name(pid);
    let excluded_fullscreen = !self_same_monitor || is_excluded_fullscreen_window(&class_name, &exe_name);

    let mut rect: RECT = std::mem::zeroed();
    let mut is_fullscreen = false;

    if !excluded_fullscreen {
        if let Ok(qstate) =
            windows::Win32::UI::Shell::SHQueryUserNotificationState()
        {
            if qstate == windows::Win32::UI::Shell::QUNS_PRESENTATION_MODE
                || (self_same_monitor
                    && qstate == windows::Win32::UI::Shell::QUNS_RUNNING_D3D_FULL_SCREEN)
            {
                is_fullscreen = true;
            }
        }
    }

    // Normal maximized windows under themes that remove the Windows taskbar (e.g. WaCOS)
    // cover the entire monitor rectangle; distinguish them via WS_CAPTION | WS_THICKFRAME + IsZoomed
    // so only borderless / exclusive fullscreen apps hide SelaBar.
    let framed_maximized = if !excluded_fullscreen && !is_fullscreen {
        let win_hwnd = windows::Win32::Foundation::HWND(hwnd);
        let zoomed = windows::Win32::UI::WindowsAndMessaging::IsZoomed(win_hwnd).as_bool();
        let style = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            win_hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        ) as u32;
        is_framed_maximized_window(zoomed, style)
    } else {
        false
    };

    if !excluded_fullscreen && !is_fullscreen && !framed_maximized && GetWindowRect(hwnd, &mut rect) != 0 {
        is_fullscreen = rect.left <= mi.rc_monitor.left + 2
            && rect.top <= mi.rc_monitor.top + 2
            && rect.right >= mi.rc_monitor.right - 2
            && rect.bottom >= mi.rc_monitor.bottom - 2;
    }

    if !is_fullscreen && !excluded_fullscreen && !framed_maximized {
        let mut cr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut origin = POINT { x: 0, y: 0 };
        if GetClientRect(hwnd, &mut cr) != 0 && ClientToScreen(hwnd, &mut origin) != 0 {
            let cl = origin.x;
            let ct = origin.y;
            let cr_r = origin.x + (cr.right - cr.left);
            let cr_b = origin.y + (cr.bottom - cr.top);
            if cl <= mi.rc_monitor.left + 2
                && ct <= mi.rc_monitor.top + 2
                && cr_r >= mi.rc_monitor.right - 2
                && cr_b >= mi.rc_monitor.bottom - 2
            {
                is_fullscreen = true;
            }
        }
    }

    if exe_name.is_empty() && title.to_lowercase().contains("safe exam browser") {
        return FgDetail {
            hwnd_raw,
            fullscreen: is_fullscreen,
            exe: EXAM_APPS[0].to_string(),
            class_name,
            title,
        };
    }

    FgDetail {
        hwnd_raw,
        fullscreen: is_fullscreen,
        exe: exe_name,
        class_name,
        title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_and_shell_hosts_are_excluded_from_fullscreen_hiding() {
        assert!(is_excluded_fullscreen_window("WorkerW", "explorer"));
        assert!(is_excluded_fullscreen_window("Progman", "explorer"));
        assert!(is_excluded_fullscreen_window("SelaBarSettingsWnd", "selabar"));
        assert!(is_excluded_fullscreen_window("Windows.UI.Core.CoreWindow", "startmenuexperiencehost"));
        assert!(is_excluded_fullscreen_window("SDL_app", "wallpaper64"));
        assert!(is_excluded_fullscreen_window("UnityWndClass", "lively"));
        assert!(is_excluded_fullscreen_window("Qt6Widget", "WacOSShell"));
        assert!(is_excluded_fullscreen_window("Chrome_WidgetWin_1", "WacOSFinder"));
        assert!(is_excluded_fullscreen_window("WacOSBarWnd", "unknown"));
        assert!(is_excluded_fullscreen_window("ZebarWindow", "zebar"));
        assert!(!is_excluded_fullscreen_window("Chrome_WidgetWin_1", "chrome"));
        assert!(!is_excluded_fullscreen_window("Qt5152QWindowIcon", "vlc"));
    }

    #[test]
    fn framed_maximized_windows_are_not_treated_as_fullscreen() {
        // WS_CAPTION (0x00C0_0000) | WS_THICKFRAME (0x0004_0000) zoomed => maximized desktop window, not fullscreen.
        assert!(is_framed_maximized_window(true, 0x16CF_0000));
        assert!(is_framed_maximized_window(true, 0x0004_0000));
        // Borderless fullscreen (WS_POPUP = 0x8000_0000, no caption/thickframe) => treat as fullscreen.
        assert!(!is_framed_maximized_window(true, 0x8000_0000));
        assert!(!is_framed_maximized_window(false, 0x16CF_0000));
    }

    #[test]
    fn universal_browser_detection_covers_phi_ardia_zen_and_rejects_electron_apps() {
        assert!(is_browser_window("phi", "PhiClientShell", "Phi Browser"));
        assert!(is_browser_window("Phi", "Chrome_WidgetWin_1", "YouTube - Phi Browser"));
        assert!(is_browser_window("unknown", "PhiClientShell", "New Tab"));
        assert!(is_browser_window("ardia", "Chrome_WidgetWin_1", "Home - Ardia"));
        assert!(is_browser_window("zen", "MozillaWindowClass", "GitHub - Zen Browser"));
        assert!(is_browser_window("customfork", "MozillaWindowClass", "Docs"));
        assert!(is_browser_window("mynewbrowser", "Chrome_WidgetWin_1", "Start"));
        assert!(is_browser_window("chrome", "Chrome_WidgetWin_1", "Google"));
        assert!(is_browser_window("msedge", "Chrome_WidgetWin_1", "Microsoft Edge"));
        assert!(is_browser_window("brave", "Chrome_WidgetWin_1", "Brave"));
        assert!(is_browser_window("customapp", "Chrome_WidgetWin_1", "News - Comet"));

        // Non-browser Electron/desktop apps must NEVER trigger shrink-over-browser
        assert!(!is_browser_window("antigravity", "Chrome_WidgetWin_1", "pet widget"));
        assert!(!is_browser_window("code", "Chrome_WidgetWin_1", "main.rs - Visual Studio Code"));
        assert!(!is_browser_window("discord", "Chrome_WidgetWin_1", "Discord"));
        assert!(!is_browser_window("spotify", "Chrome_WidgetWin_1", "Spotify"));
        assert!(!is_browser_window("safeexambrowser", "Chrome_WidgetWin_1", "Safe Exam Browser"));
    }
}
