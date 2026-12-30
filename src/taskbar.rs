use std::ffi::c_void;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowExW, FindWindowW, GW_HWNDPREV, GWL_EXSTYLE,
    GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
};

use crate::config::DockSide;

#[derive(Debug, Clone, Copy)]
pub struct TaskbarState {
    pub tray_hwnd: HWND,
    pub tray_rect: RECT,
    pub notify_rect: RECT,
    pub monitor_rect: RECT,
    pub left_obstacle_right: i32,
    pub left_zone_limit: i32,
    pub dpi: u32,
    pub should_show: bool,
}

fn read_hkcu_dword(subkey: PCWSTR, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_QUERY_VALUE, &mut hkey) != ERROR_SUCCESS
        {
            return None;
        }
        let mut val: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            hkey,
            name,
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if status == ERROR_SUCCESS {
            Some(val)
        } else {
            None
        }
    }
}

pub fn read_system_light_theme() -> bool {
    read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("SystemUsesLightTheme"),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

fn window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

pub fn is_above_window(hwnd: HWND, reference: HWND) -> bool {
    if hwnd.0.is_null() || reference.0.is_null() || hwnd == reference {
        return false;
    }
    unsafe {
        let mut cur = reference;
        for _ in 0..256 {
            let Ok(prev) = GetWindow(cur, GW_HWNDPREV) else {
                break;
            };
            if prev.0.is_null() {
                break;
            }
            if prev == hwnd {
                return true;
            }
            cur = prev;
        }
    }
    false
}

fn is_fullscreen_foreground(monitor_rect: RECT, hmon: HMONITOR, tray_hwnd: HWND) -> bool {
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                return true;
            }
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == tray_hwnd || !IsWindowVisible(fg).as_bool() {
            return false;
        }

        if MonitorFromWindow(fg, MONITOR_DEFAULTTONULL) != hmon {
            return false;
        }

        let ex_style = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return false;
        }

        let cls = window_class_name(fg);
        if matches!(
            cls.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Progman"
                | "WorkerW"
                | "NotifyIconOverflowWindow"
                | "XamlExplorerHostIslandWindow"
                | "Windows.UI.Core.CoreWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "TaskListThumbnailWnd"
                | "MultitaskingViewFrame"
                | "ForegroundStaging"
                | "ApplicationManager_DesktopShellWindow"
                | "Windows.UI.Input.InputSite.WindowClass"
                | "WinTaskbarMonitorClass"
                | "WinTaskbarMonitorFlyoutClass"
        ) {
            return false;
        }

        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }

        fg_rect.left <= monitor_rect.left
            && fg_rect.top <= monitor_rect.top
            && fg_rect.right >= monitor_rect.right
            && fg_rect.bottom >= monitor_rect.bottom
    }
}

pub fn is_taskbar_flyout_active() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    let cls = window_class_name(fg);
    matches!(
        cls.as_str(),
        "Windows.UI.Core.CoreWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "NotifyIconOverflowWindow"
            | "XamlExplorerHostIslandWindow"
    )
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

fn is_system_overlay_class(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "WinTaskbarMonitorClass"
            | "WinTaskbarMonitorFlyoutClass"
            | "XamlExplorerHostIslandWindow"
            | "Windows.UI.Core.CoreWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "NotifyIconOverflowWindow"
            | "TaskListThumbnailWnd"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
            | "ApplicationManager_DesktopShellWindow"
            | "Windows.UI.Input.InputSite.WindowClass"
            | "Shell_InputSwitchTopLevelWindow"
            | "TaskSwitcherWnd"
    )
}

struct LeftObstacleScan {
    tray_hwnd: HWND,
    own_hwnd: HWND,
    tray_pid: u32,
    tray_rect: RECT,
    left_half_x: i32,
    scan_right_limit: i32,
    max_right: i32,
}

unsafe extern "system" fn enum_child_obstacle_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut LeftObstacleScan);
    if hwnd == ctx.own_hwnd || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut child_pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut child_pid));
    if child_pid == 0 || child_pid == ctx.tray_pid {
        return BOOL(1);
    }

    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return BOOL(1);
    }

    let w = r.right - r.left;
    let ht = r.bottom - r.top;
    let tray_w = (ctx.tray_rect.right - ctx.tray_rect.left).max(1);
    let tray_h = (ctx.tray_rect.bottom - ctx.tray_rect.top).max(1);

    if w >= 24
        && w <= (tray_w * 60) / 100
        && ht >= 16
        && ht <= tray_h * 2 + 16
        && r.bottom > ctx.tray_rect.top + 2
        && r.top < ctx.tray_rect.bottom - 2
        && r.left >= ctx.tray_rect.left - 8
        && r.left < ctx.left_half_x
        && r.right > ctx.tray_rect.left
        && r.right <= ctx.scan_right_limit
    {
        ctx.max_right = ctx.max_right.max(r.right);
    }

    BOOL(1)
}

unsafe extern "system" fn enum_top_obstacle_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut LeftObstacleScan);
    if hwnd == ctx.own_hwnd
        || hwnd == ctx.tray_hwnd
        || !IsWindowVisible(hwnd).as_bool()
        || IsIconic(hwnd).as_bool()
        || is_cloaked(hwnd)
    {
        return BOOL(1);
    }

    let cls = window_class_name(hwnd);
    if is_system_overlay_class(&cls) {
        return BOOL(1);
    }

    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return BOOL(1);
    }

    let w = r.right - r.left;
    let ht = r.bottom - r.top;
    let tray_w = (ctx.tray_rect.right - ctx.tray_rect.left).max(1);
    let tray_h = (ctx.tray_rect.bottom - ctx.tray_rect.top).max(1);

    if w >= 24
        && w <= (tray_w * 60) / 100
        && ht >= 16
        && ht <= tray_h * 2 + 16
        && r.bottom > ctx.tray_rect.top + 4
        && r.top < ctx.tray_rect.bottom - 4
        && r.left >= ctx.tray_rect.left - 8
        && r.left < ctx.left_half_x
        && r.right > ctx.tray_rect.left
        && r.right <= ctx.scan_right_limit
    {
        ctx.max_right = ctx.max_right.max(r.right);
    }

    BOOL(1)
}

fn detect_left_obstacle_right(
    tray_hwnd: HWND,
    own_hwnd: HWND,
    tray_rect: RECT,
    left_zone_limit: i32,
) -> i32 {
    let tray_w = (tray_rect.right - tray_rect.left).max(1);
    let mut tray_pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(tray_hwnd, Some(&mut tray_pid));
    }

    let mut scan = LeftObstacleScan {
        tray_hwnd,
        own_hwnd,
        tray_pid,
        tray_rect,
        left_half_x: tray_rect.left + tray_w / 2,
        scan_right_limit: left_zone_limit.min(tray_rect.left + (tray_w * 58) / 100),
        max_right: tray_rect.left,
    };

    unsafe {
        let ptr = &mut scan as *mut LeftObstacleScan as isize;
        let _ = EnumChildWindows(tray_hwnd, Some(enum_child_obstacle_proc), LPARAM(ptr));
        let _ = EnumWindows(Some(enum_top_obstacle_proc), LPARAM(ptr));
    }

    scan.max_right
}

pub fn query_taskbar_state(own_hwnd: HWND) -> Option<TaskbarState> {
    unsafe {
        let tray_hwnd = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        let mut tray_rect = RECT::default();
        GetWindowRect(tray_hwnd, &mut tray_rect).ok()?;

        let notify_hwnd =
            FindWindowExW(tray_hwnd, HWND::default(), w!("TrayNotifyWnd"), PCWSTR::null()).ok()?;
        let mut notify_rect = RECT::default();
        GetWindowRect(notify_hwnd, &mut notify_rect).ok()?;

        let rebar_rect = FindWindowExW(tray_hwnd, HWND::default(), w!("ReBarWindow32"), PCWSTR::null())
            .ok()
            .and_then(|rebar_hwnd| {
                let mut r = RECT::default();
                GetWindowRect(rebar_hwnd, &mut r).ok().map(|_| r)
            });

        let hmon = MonitorFromWindow(tray_hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut monitor_rect = RECT {
            left: 0,
            top: 0,
            right: tray_rect.right,
            bottom: tray_rect.bottom,
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            monitor_rect = mi.rcMonitor;
        }

        let raw_dpi = GetDpiForWindow(tray_hwnd);
        let dpi = if raw_dpi >= 96 { raw_dpi } else { 96 };
        let scale = dpi as f32 / 96.0;

        let adv_subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
        let taskbar_centered = read_hkcu_dword(adv_subkey, w!("TaskbarAl")).unwrap_or(1) != 0;
        let widgets_on = read_hkcu_dword(adv_subkey, w!("TaskbarDa")).unwrap_or(0) != 0;
        let taskview_on =
            read_hkcu_dword(adv_subkey, w!("ShowTaskViewButton")).unwrap_or(0) != 0;
        let search_mode = read_hkcu_dword(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Search"),
            w!("SearchboxTaskbarMode"),
        )
        .unwrap_or(1);

        let (base_left_obstacle, left_zone_limit) = if taskbar_centered {
            let search_dip = match search_mode {
                0 => 0.0,
                1 => 48.0,
                2 => 180.0,
                3 => 100.0,
                _ => 48.0,
            };
            let taskview_dip = if taskview_on { 48.0 } else { 0.0 };
            let extra_dip = 48.0 + search_dip + taskview_dip + 16.0;
            let limit = rebar_rect
                .map(|r| {
                    (r.left - (extra_dip * scale).round() as i32)
                        .max(tray_rect.left)
                        .min(notify_rect.left)
                })
                .unwrap_or(notify_rect.left);
            let widgets_right = if widgets_on {
                tray_rect.left + (156.0 * scale).round() as i32
            } else {
                tray_rect.left
            };
            (widgets_right, limit)
        } else {
            let start_right = rebar_rect
                .map(|r| r.right.max(tray_rect.left))
                .unwrap_or(tray_rect.left);
            (start_right, notify_rect.left)
        };

        let detected_right =
            detect_left_obstacle_right(tray_hwnd, own_hwnd, tray_rect, left_zone_limit);
        let left_obstacle_right = base_left_obstacle.max(detected_right);

        let tray_visible = IsWindowVisible(tray_hwnd).as_bool()
            && tray_rect.top < monitor_rect.bottom - 4
            && (tray_rect.bottom - tray_rect.top) >= 24;
        let should_show = tray_visible && !is_fullscreen_foreground(monitor_rect, hmon, tray_hwnd);

        Some(TaskbarState {
            tray_hwnd,
            tray_rect,
            notify_rect,
            monitor_rect,
            left_obstacle_right,
            left_zone_limit,
            dpi,
            should_show,
        })
    }
}

pub fn compute_target_rect(
    state: &TaskbarState,
    dock: DockSide,
    width_px: i32,
    height_px: i32,
    offset_x_dip: i32,
) -> RECT {
    let scale = state.dpi as f32 / 96.0;
    let left_gap_px = (8.0 * scale).round() as i32;
    let right_gap_px = (6.0 * scale).round() as i32;
    let offset_px = (offset_x_dip as f32 * scale).round() as i32;
    let min_tray_left = state.tray_rect.left + 4;
    let max_right_left = (state.notify_rect.left - width_px - 2).max(min_tray_left);

    let left = match dock {
        DockSide::Left => {
            let base_left = state.left_obstacle_right + left_gap_px;
            if base_left + width_px <= state.left_zone_limit {
                let min_left = if state.left_obstacle_right > state.tray_rect.left {
                    base_left
                } else {
                    min_tray_left
                };
                let max_left = (state.left_zone_limit - width_px).max(min_left);
                (base_left + offset_px).clamp(min_left, max_left)
            } else {
                // Fallback to right side temporarily if left side is too crowded
                (state.notify_rect.left - width_px - right_gap_px).clamp(min_tray_left, max_right_left)
            }
        }
        DockSide::Right => (state.notify_rect.left - width_px - right_gap_px + offset_px)
            .clamp(min_tray_left, max_right_left),
    };

    let tray_h = (state.tray_rect.bottom - state.tray_rect.top).max(height_px);
    let top = state.tray_rect.top + (tray_h - height_px) / 2;

    RECT {
        left,
        top,
        right: left + width_px,
        bottom: top + height_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };

    #[test]
    fn test_taskbar_position_calculation() {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let state = query_taskbar_state(HWND::default())
            .expect("Shell_TrayWnd / TrayNotifyWnd should exist on Windows desktop");
        let scale = state.dpi as f32 / 96.0;
        let w = (320.0 * scale).round() as i32;
        let h = (40.0 * scale).round() as i32;

        let target_left = compute_target_rect(&state, DockSide::Left, w, h, 0);
        let target_right = compute_target_rect(&state, DockSide::Right, w, h, 0);

        println!(
            "TaskbarState: dpi={}, tray={:?}, notify={:?}, left_obs={}, left_lim={}, target_left={:?}, target_right={:?}, light_theme={}, should_show={}",
            state.dpi,
            state.tray_rect,
            state.notify_rect,
            state.left_obstacle_right,
            state.left_zone_limit,
            target_left,
            target_right,
            read_system_light_theme(),
            state.should_show
        );

        assert!(target_left.left >= state.tray_rect.left);
        assert!(target_left.right <= state.notify_rect.left);
        assert!(target_left.top >= state.tray_rect.top && target_left.bottom <= state.tray_rect.bottom);
        assert!(target_right.right <= state.notify_rect.left, "Right dock must stay left of TrayNotifyWnd");
        assert!(target_right.left >= state.tray_rect.left, "Right dock must stay within Shell_TrayWnd");
    }

    #[test]
    fn test_left_dock_avoids_music_widget_and_falls_back_when_crowded() {
        let base_state = TaskbarState {
            tray_hwnd: HWND::default(),
            tray_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            notify_rect: RECT {
                left: 1608,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            left_obstacle_right: 0,
            left_zone_limit: 720,
            dpi: 96,
            should_show: true,
        };

        // 1. 无障碍物：紧贴左下角
        let clean = compute_target_rect(&base_state, DockSide::Left, 320, 40, 0);
        assert_eq!(clean.left, 8);
        assert_eq!(clean.right, 328);

        // 2. 音乐软件占用 0..280：自动顺延至其右侧并留 8px 间距，且即使负偏移也不回压覆盖
        let mut with_music = base_state;
        with_music.left_obstacle_right = 280;
        let shifted = compute_target_rect(&with_music, DockSide::Left, 320, 40, -100);
        assert_eq!(shifted.left, 288);
        assert_eq!(shifted.right, 608);
        assert!(shifted.left > 280);
        assert!(shifted.right <= with_music.left_zone_limit);

        // 3. 音乐软件过宽 (0..500) 导致左下侧放不下：自动临时回退到右下侧
        let mut crowded = base_state;
        crowded.left_obstacle_right = 500;
        let fallback = compute_target_rect(&crowded, DockSide::Left, 320, 40, 0);
        assert_eq!(fallback.right, 1608 - 6);
        assert_eq!(fallback.left, 1608 - 6 - 320);
    }
}
