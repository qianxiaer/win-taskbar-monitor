use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, IDC_HAND,
    LoadCursorW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SW_HIDE,
    SW_SHOWNORMAL, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING,
    SWP_NOSIZE, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NULL, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    GWLP_USERDATA, CREATESTRUCTW,
};

use crate::config::{
    AppConfig, DockSide, LayoutMode, get_autostart_enabled, save_config, set_autostart,
};
use crate::metrics::{MetricsSnapshot, start_metrics_thread};
use crate::renderer::TaskbarRenderer;
use crate::taskbar::{
    compute_target_rect, is_above_window, is_taskbar_flyout_active, query_taskbar_state,
    read_system_light_theme,
};

pub const WM_APP_METRICS: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 150;
const HIDE_DEBOUNCE: Duration = Duration::from_millis(450);
const THEME_POLL_INTERVAL: Duration = Duration::from_secs(5);
const TASKMGR_DEBOUNCE: Duration = Duration::from_millis(500);

const CMD_OPEN_TASKMGR: usize = 1000;
const CMD_LAYOUT_COMPACT: usize = 1001;
const CMD_LAYOUT_SINGLE: usize = 1002;
const CMD_TOGGLE_NETWORK: usize = 1003;
const CMD_DOCK_LEFT: usize = 1004;
const CMD_DOCK_RIGHT: usize = 1005;
const CMD_RATE_1000: usize = 1011;
const CMD_RATE_2000: usize = 1012;
const CMD_RATE_5000: usize = 1013;
const CMD_OFFSET_LEFT: usize = 1021;
const CMD_OFFSET_RIGHT: usize = 1022;
const CMD_OFFSET_RESET: usize = 1023;
const CMD_AUTOSTART: usize = 1030;
const CMD_AUTO_UPDATE: usize = 1040;
const CMD_CHECK_UPDATE: usize = 1041;
const CMD_EXIT: usize = 1099;

struct AppState {
    config: AppConfig,
    refresh_ms_atomic: Arc<AtomicU64>,
    shared_metrics: Arc<RwLock<MetricsSnapshot>>,
    renderer: TaskbarRenderer,
    hovered: bool,
    tracking_leave: bool,
    lbutton_down: bool,
    last_open_taskmgr: Option<Instant>,
    is_light_theme: bool,
    last_theme_check: Instant,
    hide_since: Option<Instant>,
    menu_open: bool,
    visible: bool,
    last_rect: RECT,
    taskbar_created_msg: u32,
}

impl AppState {
    fn refresh_theme(&mut self, force: bool) -> bool {
        if !force && self.last_theme_check.elapsed() < THEME_POLL_INTERVAL {
            return false;
        }
        self.last_theme_check = Instant::now();
        let latest = read_system_light_theme();
        if latest != self.is_light_theme {
            self.is_light_theme = latest;
            true
        } else {
            false
        }
    }

    fn handle_hidden_tick(&mut self, hwnd: HWND) {
        if !self.visible {
            return;
        }
        let since = *self.hide_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= HIDE_DEBOUNCE {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    fn sync_position_and_render(&mut self, hwnd: HWND, force_redraw: bool) {
        let Some(tb) = query_taskbar_state(hwnd) else {
            self.handle_hidden_tick(hwnd);
            return;
        };

        if !tb.should_show {
            self.handle_hidden_tick(hwnd);
            return;
        }
        self.hide_since = None;

        let theme_changed = self.refresh_theme(false);
        let (w_px, h_px) =
            TaskbarRenderer::physical_size(self.config.layout, self.config.show_network, tb.dpi);
        let target_rect = compute_target_rect(
            &tb,
            self.config.dock_side,
            w_px,
            h_px,
            self.config.offset_x,
        );
        let rect_changed = target_rect.left != self.last_rect.left
            || target_rect.top != self.last_rect.top
            || target_rect.right != self.last_rect.right
            || target_rect.bottom != self.last_rect.bottom;

        if force_redraw || rect_changed || theme_changed || !self.visible {
            let snap = self
                .shared_metrics
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
            if self
                .renderer
                .render_and_present(
                    hwnd,
                    target_rect,
                    tb.dpi,
                    self.is_light_theme,
                    self.hovered,
                    self.config.layout,
                    self.config.show_network,
                    &snap,
                )
                .is_ok()
            {
                self.last_rect = target_rect;
            }
        }

        unsafe {
            if !self.visible {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
            if !self.menu_open
                && !is_taskbar_flyout_active()
                && !is_above_window(hwnd, tb.tray_hwnd)
            {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
    }

    fn show_context_menu(&mut self, hwnd: HWND) {
        if self.menu_open {
            return;
        }
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            self.menu_open = true;

            let snap = self
                .shared_metrics
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();

            let summary = match &snap.gpu_name {
                Some(gpu) => format!("{}  |  {:.1} GB RAM", gpu, snap.mem_total_gb),
                None => format!("系统监控  |  {:.1} GB RAM", snap.mem_total_gb),
            };
            append_item(menu, 0, &summary, MF_GRAYED.0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            append_item(menu, CMD_OPEN_TASKMGR, "打开任务管理器", MF_STRING.0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            append_item(
                menu,
                CMD_LAYOUT_COMPACT,
                "双行紧凑模式",
                if self.config.layout == LayoutMode::Compact {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_LAYOUT_SINGLE,
                "单行精简模式",
                if self.config.layout == LayoutMode::Single {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_TOGGLE_NETWORK,
                "显示网络速度",
                if self.config.show_network {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            append_item(
                menu,
                CMD_DOCK_LEFT,
                "停靠位置: 左下侧",
                if self.config.dock_side == DockSide::Left {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_DOCK_RIGHT,
                "停靠位置: 右下侧",
                if self.config.dock_side == DockSide::Right {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            append_item(
                menu,
                CMD_RATE_1000,
                "刷新频率: 1 秒",
                if self.config.refresh_ms == 1000 {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_RATE_2000,
                "刷新频率: 2 秒",
                if self.config.refresh_ms == 2000 {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_RATE_5000,
                "刷新频率: 5 秒",
                if self.config.refresh_ms == 5000 {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            append_item(menu, CMD_OFFSET_LEFT, "位置微调: 向左移 10px", MF_STRING.0);
            append_item(menu, CMD_OFFSET_RIGHT, "位置微调: 向右移 10px", MF_STRING.0);
            if self.config.offset_x != 0 {
                append_item(
                    menu,
                    CMD_OFFSET_RESET,
                    &format!("重置水平偏移 (当前 {}px)", self.config.offset_x),
                    MF_STRING.0,
                );
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let autostart_on = get_autostart_enabled();
            append_item(
                menu,
                CMD_AUTOSTART,
                "开机自启动",
                if autostart_on {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_AUTO_UPDATE,
                "自动检查更新",
                if self.config.auto_check_update {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
            append_item(
                menu,
                CMD_CHECK_UPDATE,
                &format!("检查更新（当前 v{}）", env!("CARGO_PKG_VERSION")),
                MF_STRING.0,
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_item(menu, CMD_EXIT, "退出状态栏监控", MF_STRING.0);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            );
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            self.menu_open = false;

            if cmd.0 != 0 {
                self.handle_menu_cmd(hwnd, cmd.0 as usize);
            }
        }
    }

    fn trigger_open_task_manager(&mut self) {
        let now = Instant::now();
        if let Some(prev) = self.last_open_taskmgr {
            if now.duration_since(prev) < TASKMGR_DEBOUNCE {
                return;
            }
        }
        self.last_open_taskmgr = Some(now);
        open_task_manager();
    }

    fn handle_menu_cmd(&mut self, hwnd: HWND, cmd: usize) {
        match cmd {
            CMD_OPEN_TASKMGR => {
                self.trigger_open_task_manager();
            }
            CMD_LAYOUT_COMPACT => {
                self.config.layout = LayoutMode::Compact;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_LAYOUT_SINGLE => {
                self.config.layout = LayoutMode::Single;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_TOGGLE_NETWORK => {
                self.config.show_network = !self.config.show_network;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_DOCK_LEFT => {
                self.config.dock_side = DockSide::Left;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_DOCK_RIGHT => {
                self.config.dock_side = DockSide::Right;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_RATE_1000 => {
                self.config.refresh_ms = 1000;
                self.refresh_ms_atomic.store(1000, Ordering::Relaxed);
                save_config(&self.config);
            }
            CMD_RATE_2000 => {
                self.config.refresh_ms = 2000;
                self.refresh_ms_atomic.store(2000, Ordering::Relaxed);
                save_config(&self.config);
            }
            CMD_RATE_5000 => {
                self.config.refresh_ms = 5000;
                self.refresh_ms_atomic.store(5000, Ordering::Relaxed);
                save_config(&self.config);
            }
            CMD_OFFSET_LEFT => {
                self.config.offset_x = (self.config.offset_x - 10).clamp(-400, 500);
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_OFFSET_RIGHT => {
                self.config.offset_x = (self.config.offset_x + 10).clamp(-400, 500);
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_OFFSET_RESET => {
                self.config.offset_x = 0;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true);
            }
            CMD_AUTOSTART => {
                let target = !get_autostart_enabled();
                if set_autostart(target).is_ok() {
                    self.config.autostart_enabled = target;
                    self.config.autostart_initialized = true;
                    save_config(&self.config);
                }
            }
            CMD_AUTO_UPDATE => {
                self.config.auto_check_update = !self.config.auto_check_update;
                save_config(&self.config);
            }
            CMD_CHECK_UPDATE => {
                crate::updater::spawn_manual_check(hwnd.0 as isize);
            }
            CMD_EXIT => unsafe {
                let _ = DestroyWindow(hwnd);
            },
            _ => {}
        }
    }
}

unsafe fn append_item(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    id: usize,
    text: &str,
    flags: u32,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let _ = AppendMenuW(
        menu,
        windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS(flags),
        id,
        PCWSTR(wide.as_ptr()),
    );
}

fn open_task_manager() {
    std::thread::spawn(|| unsafe {
        let com_initialized = CoInitializeEx(
            None,
            COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
        )
        .is_ok();
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            w!("taskmgr.exe"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if com_initialized {
            CoUninitialize();
        }
    });
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    if msg == state.taskbar_created_msg && state.taskbar_created_msg != 0 {
        state.sync_position_and_render(hwnd, true);
        return LRESULT(0);
    }

    match msg {
        WM_CREATE => {
            SetTimer(hwnd, TIMER_ID, TIMER_MS, None);
            LRESULT(0)
        }
        WM_APP_METRICS => {
            state.sync_position_and_render(hwnd, true);
            LRESULT(0)
        }
        WM_TIMER => {
            state.sync_position_and_render(hwnd, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !state.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if TrackMouseEvent(&mut tme).is_ok() {
                    state.tracking_leave = true;
                }
            }
            if !state.hovered {
                state.hovered = true;
                state.sync_position_and_render(hwnd, true);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave = false;
            state.lbutton_down = false;
            if state.hovered {
                state.hovered = false;
                state.sync_position_and_render(hwnd, true);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            state.lbutton_down = true;
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.lbutton_down {
                state.lbutton_down = false;
                state.trigger_open_task_manager();
            }
            LRESULT(0)
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            state.show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if state.refresh_theme(true) {
                state.sync_position_and_render(hwnd, true);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_app(config: AppConfig) -> windows::core::Result<()> {
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("WinTaskbarMonitorClass");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_win32());
        }

        let renderer = TaskbarRenderer::new()?;
        let refresh_ms_atomic = Arc::new(AtomicU64::new(config.refresh_ms));
        let shared_metrics = Arc::new(RwLock::new(MetricsSnapshot::default()));
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

        let state_box = Box::new(AppState {
            config,
            refresh_ms_atomic: Arc::clone(&refresh_ms_atomic),
            shared_metrics: Arc::clone(&shared_metrics),
            renderer,
            hovered: false,
            tracking_leave: false,
            lbutton_down: false,
            last_open_taskmgr: None,
            is_light_theme: read_system_light_theme(),
            last_theme_check: Instant::now(),
            hide_since: None,
            menu_open: false,
            visible: false,
            last_rect: RECT::default(),
            taskbar_created_msg,
        });
        let state_ptr = Box::into_raw(state_box);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class_name,
            w!("WinTaskbarMonitor"),
            WS_POPUP,
            0,
            0,
            234,
            40,
            None,
            None,
            hinstance,
            Some(state_ptr as *const std::ffi::c_void),
        )?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker = start_metrics_thread(
            shared_metrics,
            refresh_ms_atomic,
            hwnd.0 as isize,
            WM_APP_METRICS,
            Arc::clone(&stop_flag),
        );

        // Initial positioning
        (*state_ptr).sync_position_and_render(hwnd, true);

        // 启动后后台静默检查更新（配置可关；不阻塞渲染）
        if (*state_ptr).config.auto_check_update {
            crate::updater::spawn_auto_check(hwnd.0 as isize);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        stop_flag.store(true, Ordering::Relaxed);
        let _ = worker.join();
        drop(Box::from_raw(state_ptr));
        Ok(())
    }
}
