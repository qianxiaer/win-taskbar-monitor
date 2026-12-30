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
    AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    HWND_TOPMOST, IDC_HAND, KillTimer, LoadCursorW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SW_HIDE, SW_SHOWNORMAL, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NULL, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{
    AppConfig, DockSide, LayoutMode, get_autostart_enabled, save_config, set_autostart,
};
use crate::flyout::{
    FlyoutPlacement, FlyoutWindow, MetricsHistory, compute_flyout_placement, ease_out_cubic,
    is_cursor_in_hover_zone, pt_in_rect,
};
use crate::metrics::{MetricsSnapshot, start_metrics_thread};
use crate::renderer::TaskbarRenderer;
use crate::taskbar::{
    compute_target_rect, is_above_window, is_taskbar_flyout_active, query_taskbar_state,
    read_system_light_theme,
};

pub const WM_APP_METRICS: u32 = WM_APP + 1;
const WM_APP_FLYOUT_MENU: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 150;
const HOVER_TIMER_ID: usize = 2;
const HOVER_POLL_MS: u32 = 50;
const ANIM_FRAME_MS: u32 = 16;
const SHOW_DELAY: Duration = Duration::from_millis(120);
const HIDE_GRACE: Duration = Duration::from_millis(260);
const OPEN_ANIM_DUR: Duration = Duration::from_millis(140);
const CLOSE_ANIM_DUR: Duration = Duration::from_millis(100);
const SLIDE_OFFSET_DIP: f32 = 6.0;
const HIDE_DEBOUNCE: Duration = Duration::from_millis(450);
const THEME_POLL_INTERVAL: Duration = Duration::from_secs(5);
const TASKMGR_DEBOUNCE: Duration = Duration::from_millis(500);

const CMD_OPEN_TASKMGR: usize = 1000;
const CMD_LAYOUT_COMPACT: usize = 1001;
const CMD_LAYOUT_SINGLE: usize = 1002;
const CMD_TOGGLE_NETWORK: usize = 1003;
const CMD_DOCK_LEFT: usize = 1004;
const CMD_DOCK_RIGHT: usize = 1005;
const CMD_LAYOUT_MINI: usize = 1006;
const CMD_TOGGLE_FLYOUT: usize = 1007;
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

#[derive(Debug, Clone, Copy)]
enum FlyoutPhase {
    Closed,
    PendingOpen(Instant),
    Opening { started: Instant },
    Open { leave_since: Option<Instant> },
    Closing { started: Instant, from_alpha: u8 },
}

struct AppState {
    config: AppConfig,
    refresh_ms_atomic: Arc<AtomicU64>,
    shared_metrics: Arc<RwLock<MetricsSnapshot>>,
    history: MetricsHistory,
    renderer: TaskbarRenderer,
    flyout: FlyoutWindow,
    flyout_phase: FlyoutPhase,
    hover_timer_ms: Option<u32>,
    flyout_placement: Option<FlyoutPlacement>,
    last_tb_dpi: u32,
    last_monitor_rect: RECT,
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
        self.force_hide_flyout(hwnd);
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

    fn set_hover_timer(&mut self, hwnd: HWND, interval_ms: Option<u32>) {
        if self.hover_timer_ms == interval_ms {
            return;
        }
        unsafe {
            if self.hover_timer_ms.is_some() {
                let _ = KillTimer(hwnd, HOVER_TIMER_ID);
            }
            if let Some(ms) = interval_ms {
                SetTimer(hwnd, HOVER_TIMER_ID, ms, None);
            }
        }
        self.hover_timer_ms = interval_ms;
    }

    fn force_hide_flyout(&mut self, hwnd: HWND) {
        if !matches!(self.flyout_phase, FlyoutPhase::Closed) {
            self.flyout.hide();
            self.flyout_phase = FlyoutPhase::Closed;
            self.flyout_placement = None;
        }
        self.set_hover_timer(hwnd, None);
    }

    fn compute_anim_state(&self, now: Instant) -> (u8, i32) {
        let scale = self.last_tb_dpi.max(96) as f32 / 96.0;
        let max_slide = (SLIDE_OFFSET_DIP * scale).round() as i32;
        let sign = if self.flyout_placement.map(|p| p.flipped_below).unwrap_or(false) {
            -1
        } else {
            1
        };

        match self.flyout_phase {
            FlyoutPhase::Opening { started } => {
                let raw = (now.duration_since(started).as_secs_f32()
                    / OPEN_ANIM_DUR.as_secs_f32())
                .clamp(0.0, 1.0);
                let eased = ease_out_cubic(raw);
                let alpha = (eased * 255.0).round() as u8;
                let offset = ((1.0 - eased) * max_slide as f32).round() as i32 * sign;
                (alpha, offset)
            }
            FlyoutPhase::Open { .. } => (255, 0),
            FlyoutPhase::Closing {
                started,
                from_alpha,
            } => {
                let raw = (now.duration_since(started).as_secs_f32()
                    / CLOSE_ANIM_DUR.as_secs_f32())
                .clamp(0.0, 1.0);
                let alpha = ((1.0 - raw) * from_alpha as f32).round() as u8;
                let offset = (raw * (max_slide / 2) as f32).round() as i32 * sign;
                (alpha, offset)
            }
            FlyoutPhase::Closed | FlyoutPhase::PendingOpen(_) => (0, 0),
        }
    }

    fn present_flyout_frame(&self, now: Instant) {
        if let Some(placement) = self.flyout_placement {
            let (alpha, dy) = self.compute_anim_state(now);
            let pt = POINT {
                x: placement.window_rect.left,
                y: placement.window_rect.top + dy,
            };
            let _ = self.flyout.present_at(pt, alpha);
        }
    }

    fn refresh_flyout_content(&mut self, snap: &MetricsSnapshot) {
        if !matches!(
            self.flyout_phase,
            FlyoutPhase::Opening { .. } | FlyoutPhase::Open { .. } | FlyoutPhase::Closing { .. }
        ) {
            return;
        }
        let placement = compute_flyout_placement(
            self.last_rect,
            self.last_monitor_rect,
            self.last_tb_dpi,
        );
        self.flyout_placement = Some(placement);
        if self
            .flyout
            .render_surface(
                self.last_tb_dpi,
                self.is_light_theme,
                self.config.refresh_ms,
                snap,
                &self.history,
            )
            .is_ok()
        {
            self.present_flyout_frame(Instant::now());
        }
    }

    fn open_flyout(&mut self, hwnd: HWND, now: Instant) {
        let snap = self
            .shared_metrics
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let placement = compute_flyout_placement(
            self.last_rect,
            self.last_monitor_rect,
            self.last_tb_dpi,
        );
        self.flyout_placement = Some(placement);
        if self
            .flyout
            .render_surface(
                self.last_tb_dpi,
                self.is_light_theme,
                self.config.refresh_ms,
                &snap,
                &self.history,
            )
            .is_ok()
        {
            self.flyout_phase = FlyoutPhase::Opening { started: now };
            self.present_flyout_frame(now);
            self.flyout.show_no_activate();
            self.flyout.ensure_topmost();
            self.set_hover_timer(hwnd, Some(ANIM_FRAME_MS));
        }
    }

    fn tick_hover_and_flyout(&mut self, hwnd: HWND) {
        if !self.visible
            || self.menu_open
            || !self.config.show_hover_flyout
            || is_taskbar_flyout_active()
        {
            self.force_hide_flyout(hwnd);
            return;
        }

        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }

        let now = Instant::now();
        let in_bar = pt_in_rect(pt, self.last_rect);
        if in_bar != self.hovered {
            self.hovered = in_bar;
            self.sync_position_and_render(hwnd, true, false);
        }

        let active_card = match self.flyout_phase {
            FlyoutPhase::Opening { .. }
            | FlyoutPhase::Open { .. }
            | FlyoutPhase::Closing { .. } => self.flyout_placement.map(|p| p.card_rect),
            _ => None,
        };
        let in_zone = is_cursor_in_hover_zone(pt, self.last_rect, active_card);

        match self.flyout_phase {
            FlyoutPhase::Closed => {
                if in_bar {
                    self.flyout_phase = FlyoutPhase::PendingOpen(now);
                    self.set_hover_timer(hwnd, Some(HOVER_POLL_MS));
                } else {
                    self.set_hover_timer(hwnd, None);
                }
            }
            FlyoutPhase::PendingOpen(since) => {
                if !in_bar {
                    self.flyout_phase = FlyoutPhase::Closed;
                    self.set_hover_timer(hwnd, None);
                } else if now.duration_since(since) >= SHOW_DELAY {
                    self.open_flyout(hwnd, now);
                }
            }
            FlyoutPhase::Opening { started } => {
                if !in_zone {
                    let (cur_alpha, _) = self.compute_anim_state(now);
                    self.flyout_phase = FlyoutPhase::Closing {
                        started: now,
                        from_alpha: cur_alpha.max(1),
                    };
                    self.present_flyout_frame(now);
                    self.set_hover_timer(hwnd, Some(ANIM_FRAME_MS));
                } else if now.duration_since(started) >= OPEN_ANIM_DUR {
                    self.flyout_phase = FlyoutPhase::Open { leave_since: None };
                    self.present_flyout_frame(now);
                    self.set_hover_timer(hwnd, Some(HOVER_POLL_MS));
                } else {
                    self.present_flyout_frame(now);
                }
            }
            FlyoutPhase::Open { leave_since } => {
                if in_zone {
                    if leave_since.is_some() {
                        self.flyout_phase = FlyoutPhase::Open { leave_since: None };
                    }
                } else {
                    match leave_since {
                        None => {
                            self.flyout_phase = FlyoutPhase::Open {
                                leave_since: Some(now),
                            };
                        }
                        Some(since) if now.duration_since(since) >= HIDE_GRACE => {
                            self.flyout_phase = FlyoutPhase::Closing {
                                started: now,
                                from_alpha: 255,
                            };
                            self.present_flyout_frame(now);
                            self.set_hover_timer(hwnd, Some(ANIM_FRAME_MS));
                        }
                        _ => {}
                    }
                }
            }
            FlyoutPhase::Closing { started, .. } => {
                if in_zone {
                    self.flyout_phase = FlyoutPhase::Opening { started: now };
                    self.present_flyout_frame(now);
                    self.set_hover_timer(hwnd, Some(ANIM_FRAME_MS));
                } else if now.duration_since(started) >= CLOSE_ANIM_DUR {
                    self.force_hide_flyout(hwnd);
                } else {
                    self.present_flyout_frame(now);
                }
            }
        }
    }

    fn sync_position_and_render(&mut self, hwnd: HWND, force_redraw: bool, push_history: bool) {
        let Some(tb) = query_taskbar_state(hwnd) else {
            self.handle_hidden_tick(hwnd);
            return;
        };

        if !tb.should_show {
            self.handle_hidden_tick(hwnd);
            return;
        }
        self.hide_since = None;
        self.last_tb_dpi = tb.dpi;
        self.last_monitor_rect = tb.monitor_rect;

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

        let need_snap = push_history || force_redraw || rect_changed || theme_changed || !self.visible;
        let snap = if need_snap {
            let s = self
                .shared_metrics
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
            if push_history {
                self.history.push(&s);
            }
            Some(s)
        } else {
            None
        };

        if let Some(ref snap) = snap {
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
                    snap,
                )
                .is_ok()
            {
                self.last_rect = target_rect;
            }
            self.refresh_flyout_content(snap);
        }

        unsafe {
            if !self.visible {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
            if !self.menu_open && !is_taskbar_flyout_active() {
                if !is_above_window(hwnd, tb.tray_hwnd) {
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
                if !matches!(
                    self.flyout_phase,
                    FlyoutPhase::Closed | FlyoutPhase::PendingOpen(_)
                ) {
                    self.flyout.ensure_topmost();
                }
            }
        }
    }

    fn show_context_menu(&mut self, hwnd: HWND) {
        if self.menu_open {
            return;
        }
        self.force_hide_flyout(hwnd);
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
                CMD_LAYOUT_MINI,
                "极简模式（内存 + CPU温度）",
                if self.config.layout == LayoutMode::Mini {
                    MF_CHECKED.0
                } else {
                    MF_UNCHECKED.0
                },
            );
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
            let net_checked = if self.config.show_network {
                MF_CHECKED.0
            } else {
                MF_UNCHECKED.0
            };
            let net_flags = if self.config.layout == LayoutMode::Mini {
                net_checked | MF_GRAYED.0
            } else {
                net_checked
            };
            append_item(menu, CMD_TOGGLE_NETWORK, "显示网络速度（完整模式）", net_flags);
            append_item(
                menu,
                CMD_TOGGLE_FLYOUT,
                "悬停显示详情框",
                if self.config.show_hover_flyout {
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
            CMD_LAYOUT_MINI => {
                self.force_hide_flyout(hwnd);
                self.config.layout = LayoutMode::Mini;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_LAYOUT_COMPACT => {
                self.force_hide_flyout(hwnd);
                self.config.layout = LayoutMode::Compact;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_LAYOUT_SINGLE => {
                self.force_hide_flyout(hwnd);
                self.config.layout = LayoutMode::Single;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_TOGGLE_NETWORK => {
                self.config.show_network = !self.config.show_network;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_TOGGLE_FLYOUT => {
                self.config.show_hover_flyout = !self.config.show_hover_flyout;
                if !self.config.show_hover_flyout {
                    self.force_hide_flyout(hwnd);
                }
                save_config(&self.config);
            }
            CMD_DOCK_LEFT => {
                self.force_hide_flyout(hwnd);
                self.config.dock_side = DockSide::Left;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_DOCK_RIGHT => {
                self.force_hide_flyout(hwnd);
                self.config.dock_side = DockSide::Right;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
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
                self.force_hide_flyout(hwnd);
                self.config.offset_x = (self.config.offset_x - 10).clamp(-400, 500);
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_OFFSET_RIGHT => {
                self.force_hide_flyout(hwnd);
                self.config.offset_x = (self.config.offset_x + 10).clamp(-400, 500);
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
            }
            CMD_OFFSET_RESET => {
                self.force_hide_flyout(hwnd);
                self.config.offset_x = 0;
                save_config(&self.config);
                self.sync_position_and_render(hwnd, true, false);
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
        state.force_hide_flyout(hwnd);
        state.sync_position_and_render(hwnd, true, false);
        return LRESULT(0);
    }

    match msg {
        WM_CREATE => {
            SetTimer(hwnd, TIMER_ID, TIMER_MS, None);
            LRESULT(0)
        }
        WM_APP_METRICS => {
            state.sync_position_and_render(hwnd, true, true);
            LRESULT(0)
        }
        WM_APP_FLYOUT_MENU => {
            state.show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == HOVER_TIMER_ID {
                state.tick_hover_and_flyout(hwnd);
            } else {
                state.sync_position_and_render(hwnd, false, false);
            }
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
                state.sync_position_and_render(hwnd, true, false);
            }
            if state.config.show_hover_flyout && matches!(state.flyout_phase, FlyoutPhase::Closed) {
                state.flyout_phase = FlyoutPhase::PendingOpen(Instant::now());
                state.set_hover_timer(hwnd, Some(HOVER_POLL_MS));
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave = false;
            state.lbutton_down = false;
            if state.hovered {
                state.hovered = false;
                state.sync_position_and_render(hwnd, true, false);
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
                state.force_hide_flyout(hwnd);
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
                state.sync_position_and_render(hwnd, true, false);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_ID);
            state.force_hide_flyout(hwnd);
            state.flyout.destroy();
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
            history: MetricsHistory::new(),
            renderer,
            flyout: FlyoutWindow::new(HWND::default(), WM_APP_FLYOUT_MENU)?,
            flyout_phase: FlyoutPhase::Closed,
            hover_timer_ms: None,
            flyout_placement: None,
            last_tb_dpi: 96,
            last_monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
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
            92,
            40,
            None,
            None,
            hinstance,
            Some(state_ptr as *const std::ffi::c_void),
        )?;
        (*state_ptr).flyout.set_owner(hwnd);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker = start_metrics_thread(
            shared_metrics,
            refresh_ms_atomic,
            hwnd.0 as isize,
            WM_APP_METRICS,
            Arc::clone(&stop_flag),
        );

        // Initial positioning
        (*state_ptr).sync_position_and_render(hwnd, true, true);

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
