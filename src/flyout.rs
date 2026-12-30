use std::collections::VecDeque;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_RECT_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1CreateFactory,
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1LinearGradientBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
    IDWriteTypography,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, LoadCursorW, PostMessageW, RegisterClassExW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CONTEXTMENU, WM_MOUSEACTIVATE, WM_NCCREATE,
    WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::metrics::MetricsSnapshot;
use crate::renderer::{
    Surface, create_tabular_typography, create_text_format, create_text_format_named,
    create_vertical_gradient_brush, draw_text, draw_text_tabular, fmt_speed, fmt_temp,
};

pub const FLYOUT_CLASS_NAME: PCWSTR = w!("WinTaskbarMonitorFlyoutClass");

pub const CARD_W: f32 = 284.0;
pub const CARD_H: f32 = 290.0;
pub const SHADOW_PAD: f32 = 10.0;
const CANVAS_W: f32 = CARD_W + SHADOW_PAD * 2.0;
const CANVAS_H: f32 = CARD_H + SHADOW_PAD * 2.0;
const R_OUTER: f32 = 16.0;
const R_INNER: f32 = 8.0;
const GAP_DIP: f32 = 8.0;
const EDGE_MARGIN_DIP: f32 = 8.0;
const HISTORY_CAP: usize = 36;
const MA_NOACTIVATE: isize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlyoutPlacement {
    pub window_rect: RECT,
    pub card_rect: RECT,
    pub flipped_below: bool,
}

pub fn pt_in_rect(pt: POINT, r: RECT) -> bool {
    pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
}

pub fn compute_flyout_placement(bar_rect: RECT, monitor_rect: RECT, dpi: u32) -> FlyoutPlacement {
    let scale = dpi.max(96) as f32 / 96.0;
    let card_w_px = (CARD_W * scale).round() as i32;
    let card_h_px = (CARD_H * scale).round() as i32;
    let shadow_px = (SHADOW_PAD * scale).round() as i32;
    let gap_px = (GAP_DIP * scale).round() as i32;
    let edge_px = (EDGE_MARGIN_DIP * scale).round() as i32;

    let bar_center_x = (bar_rect.left + bar_rect.right) / 2;
    let desired_left = bar_center_x - card_w_px / 2;
    let min_left = monitor_rect.left + edge_px;
    let max_left = (monitor_rect.right - edge_px - card_w_px).max(monitor_rect.left);
    let card_left = if min_left <= max_left {
        desired_left.clamp(min_left, max_left)
    } else {
        monitor_rect.left
    };

    let above_top = bar_rect.top - gap_px - card_h_px;
    let (card_top, flipped_below) = if above_top >= monitor_rect.top + edge_px {
        (above_top, false)
    } else {
        let below_top = bar_rect.bottom + gap_px;
        let max_top = (monitor_rect.bottom - edge_px - card_h_px).max(monitor_rect.top);
        (below_top.min(max_top), true)
    };

    let card_rect = RECT {
        left: card_left,
        top: card_top,
        right: card_left + card_w_px,
        bottom: card_top + card_h_px,
    };
    let window_rect = RECT {
        left: card_rect.left - shadow_px,
        top: card_rect.top - shadow_px,
        right: card_rect.right + shadow_px,
        bottom: card_rect.bottom + shadow_px,
    };

    FlyoutPlacement {
        window_rect,
        card_rect,
        flipped_below,
    }
}

pub fn is_cursor_in_hover_zone(pt: POINT, bar_rect: RECT, card_rect: Option<RECT>) -> bool {
    if pt_in_rect(pt, bar_rect) {
        return true;
    }
    let Some(cr) = card_rect else {
        return false;
    };
    if pt_in_rect(pt, cr) {
        return true;
    }
    // 任务栏条与悬浮卡片之间的垂直缝隙桥接带，防止斜向滑入时意外收起
    let (gap_top, gap_bottom) = if cr.bottom <= bar_rect.top {
        (cr.bottom, bar_rect.top)
    } else if cr.top >= bar_rect.bottom {
        (bar_rect.bottom, cr.top)
    } else {
        return false;
    };
    let bridge = RECT {
        left: bar_rect.left.min(cr.left),
        top: gap_top,
        right: bar_rect.right.max(cr.right),
        bottom: gap_bottom,
    };
    pt_in_rect(pt, bridge)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

pub fn short_gpu_name(raw: &str) -> String {
    let mut s = raw.trim();
    for prefix in [
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon(TM) ",
        "AMD Radeon ",
        "Intel(R) ",
        "Intel ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                s = trimmed;
                break;
            }
        }
    }
    s.to_string()
}

pub struct MetricsHistory {
    pub cpu: VecDeque<f32>,
    pub gpu: VecDeque<f32>,
}

impl MetricsHistory {
    pub fn new() -> Self {
        Self {
            cpu: VecDeque::with_capacity(HISTORY_CAP),
            gpu: VecDeque::with_capacity(HISTORY_CAP),
        }
    }

    pub fn push(&mut self, snap: &MetricsSnapshot) {
        push_bounded(&mut self.cpu, snap.cpu_usage.clamp(0.0, 100.0));
        if let Some(gpu) = snap.gpu_usage {
            push_bounded(&mut self.gpu, gpu.clamp(0.0, 100.0));
        }
    }
}

fn push_bounded(buf: &mut VecDeque<f32>, val: f32) {
    if buf.len() >= HISTORY_CAP {
        buf.pop_front();
    }
    buf.push_back(val);
}

struct FlyoutPalette {
    is_light: bool,
    card_bg: D2D1_COLOR_F,
    card_sheen_top: D2D1_COLOR_F,
    card_border_top: D2D1_COLOR_F,
    card_border_bottom: D2D1_COLOR_F,
    bento_bg: D2D1_COLOR_F,
    bento_border: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    pill_bg: D2D1_COLOR_F,
    track_bg: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    subtext: D2D1_COLOR_F,
    muted: D2D1_COLOR_F,
    cpu: D2D1_COLOR_F,
    mem: D2D1_COLOR_F,
    mem_soft: D2D1_COLOR_F,
    gpu: D2D1_COLOR_F,
    warn: D2D1_COLOR_F,
    crit: D2D1_COLOR_F,
}

impl FlyoutPalette {
    fn for_theme(is_light: bool) -> Self {
        if is_light {
            Self {
                is_light: true,
                card_bg: D2D1_COLOR_F { r: 0.969, g: 0.976, b: 0.988, a: 0.97 },
                card_sheen_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.55 },
                card_border_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.90 },
                card_border_bottom: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.14 },
                bento_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.88 },
                bento_border: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.075 },
                divider: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.10 },
                pill_bg: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.055 },
                track_bg: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.09 },
                text: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.96 },
                subtext: D2D1_COLOR_F { r: 0.278, g: 0.333, b: 0.412, a: 0.92 },
                muted: D2D1_COLOR_F { r: 0.420, g: 0.478, b: 0.557, a: 0.86 },
                cpu: D2D1_COLOR_F { r: 0.008, g: 0.518, b: 0.780, a: 1.0 },
                mem: D2D1_COLOR_F { r: 0.020, g: 0.588, b: 0.412, a: 1.0 },
                mem_soft: D2D1_COLOR_F { r: 0.204, g: 0.827, b: 0.600, a: 1.0 },
                gpu: D2D1_COLOR_F { r: 0.008, g: 0.518, b: 0.780, a: 1.0 },
                warn: D2D1_COLOR_F { r: 0.851, g: 0.467, b: 0.024, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.863, g: 0.149, b: 0.149, a: 1.0 },
            }
        } else {
            Self {
                is_light: false,
                card_bg: D2D1_COLOR_F { r: 0.086, g: 0.098, b: 0.125, a: 0.95 },
                card_sheen_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.06 },
                card_border_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.20 },
                card_border_bottom: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.055 },
                bento_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.045 },
                bento_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.075 },
                divider: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                pill_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.07 },
                track_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                text: D2D1_COLOR_F { r: 0.953, g: 0.965, b: 0.984, a: 0.98 },
                subtext: D2D1_COLOR_F { r: 0.620, g: 0.675, b: 0.753, a: 0.94 },
                muted: D2D1_COLOR_F { r: 0.486, g: 0.541, b: 0.624, a: 0.86 },
                cpu: D2D1_COLOR_F { r: 0.298, g: 0.761, b: 1.0, a: 1.0 },
                mem: D2D1_COLOR_F { r: 0.204, g: 0.827, b: 0.600, a: 1.0 },
                mem_soft: D2D1_COLOR_F { r: 0.431, g: 0.906, b: 0.718, a: 1.0 },
                gpu: D2D1_COLOR_F { r: 0.298, g: 0.761, b: 1.0, a: 1.0 },
                warn: D2D1_COLOR_F { r: 0.984, g: 0.749, b: 0.141, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.973, g: 0.443, b: 0.443, a: 1.0 },
            }
        }
    }
}

struct FlyoutHook {
    owner_hwnd: HWND,
    context_menu_msg: u32,
}

unsafe extern "system" fn flyout_wnd_proc(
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

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlyoutHook;
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            if !ptr.is_null() {
                let hook = &*ptr;
                let _ = PostMessageW(hook.owner_hwnd, hook.context_menu_msg, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_NCDESTROY => {
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct FlyoutWindow {
    hwnd: HWND,
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    typography: IDWriteTypography,
    stroke_round: ID2D1StrokeStyle,
    fmt_header: IDWriteTextFormat,
    fmt_pill: IDWriteTextFormat,
    fmt_card_title: IDWriteTextFormat,
    fmt_card_meta: IDWriteTextFormat,
    fmt_hero_num: IDWriteTextFormat,
    fmt_gpu_num: IDWriteTextFormat,
    fmt_net_val: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,
    surface: Option<Surface>,
}

impl FlyoutWindow {
    pub fn new(owner_hwnd: HWND, context_menu_msg: u32) -> windows::core::Result<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(flyout_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: FLYOUT_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);

            let hook_ptr = Box::into_raw(Box::new(FlyoutHook {
                owner_hwnd,
                context_menu_msg,
            }));

            let hwnd = match CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                FLYOUT_CLASS_NAME,
                w!("WinTaskbarMonitorFlyout"),
                WS_POPUP,
                0,
                0,
                304,
                310,
                None,
                None,
                hinstance,
                Some(hook_ptr as *const std::ffi::c_void),
            ) {
                Ok(h) => h,
                Err(e) => {
                    drop(Box::from_raw(hook_ptr));
                    return Err(e);
                }
            };

            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let typography = create_tabular_typography(&dwrite_factory)?;
            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_round = d2d_factory.CreateStrokeStyle(&stroke_props, None)?;

            let fmt_header = create_text_format(
                &dwrite_factory,
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_pill = create_text_format(
                &dwrite_factory,
                9.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_card_title = create_text_format(
                &dwrite_factory,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_card_meta = create_text_format(
                &dwrite_factory,
                9.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_hero_num = create_text_format_named(
                &dwrite_factory,
                w!("Segoe UI Variable Display"),
                21.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_gpu_num = create_text_format_named(
                &dwrite_factory,
                w!("Segoe UI Variable Display"),
                17.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_net_val = create_text_format_named(
                &dwrite_factory,
                w!("Segoe UI Variable Display"),
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_footer = create_text_format(
                &dwrite_factory,
                9.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;

            Ok(Self {
                hwnd,
                d2d_factory,
                dwrite_factory,
                typography,
                stroke_round,
                fmt_header,
                fmt_pill,
                fmt_card_title,
                fmt_card_meta,
                fmt_hero_num,
                fmt_gpu_num,
                fmt_net_val,
                fmt_footer,
                surface: None,
            })
        }
    }

    pub fn set_owner(&self, owner: HWND) {
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut FlyoutHook;
            if !ptr.is_null() {
                (*ptr).owner_hwnd = owner;
            }
        }
    }

    pub fn show_no_activate(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn ensure_topmost(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
        }
    }

    pub fn destroy(&mut self) {
        self.surface = None;
        unsafe {
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
                self.hwnd = HWND::default();
            }
        }
    }

    pub fn present_at(&self, pt_dst: POINT, alpha: u8) -> windows::core::Result<()> {
        if let Some(ref s) = self.surface {
            s.present(self.hwnd, pt_dst, alpha)
        } else {
            Ok(())
        }
    }

    pub fn render_surface(
        &mut self,
        dpi: u32,
        is_light_theme: bool,
        refresh_ms: u64,
        snap: &MetricsSnapshot,
        history: &MetricsHistory,
    ) -> windows::core::Result<()> {
        let scale = dpi.max(96) as f32 / 96.0;
        let width_px = (CANVAS_W * scale).round() as i32;
        let height_px = (CANVAS_H * scale).round() as i32;
        Surface::ensure(&self.d2d_factory, &mut self.surface, width_px, height_px, dpi)?;

        let pal = FlyoutPalette::for_theme(is_light_theme);
        let surface = self.surface.as_ref().unwrap();
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: width_px,
            bottom: height_px,
        };

        unsafe {
            let rt = &surface.dc_target;
            rt.BindDC(surface.mem_dc, &bind_rect)?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let cx = SHADOW_PAD;
            let cy = SHADOW_PAD;
            let cw = CARD_W;
            let ch = CARD_H;

            self.draw_card_chrome(rt, &pal, cx, cy, cw, ch)?;
            self.draw_header(rt, &pal, cx, cy, cw, refresh_ms, snap)?;

            // Row 1: CPU & Memory Hero 2-col Bento
            let inner_x = cx + 8.0;
            let col_w = 130.0;
            let col_gap = 8.0;
            let row1_y = cy + 38.0;
            let row1_h = 96.0;
            self.draw_cpu_card(rt, &pal, inner_x, row1_y, col_w, row1_h, snap, &history.cpu)?;
            self.draw_mem_card(
                rt,
                &pal,
                inner_x + col_w + col_gap,
                row1_y,
                col_w,
                row1_h,
                snap,
            )?;

            // Row 2: GPU & VRAM Bento wide card
            let row2_y = row1_y + row1_h + 8.0;
            let row2_h = 74.0;
            let full_w = col_w * 2.0 + col_gap;
            self.draw_gpu_card(rt, &pal, inner_x, row2_y, full_w, row2_h, snap, &history.gpu)?;

            // Row 3: Upload & Download Bento row
            let row3_y = row2_y + row2_h + 8.0;
            let row3_h = 38.0;
            self.draw_net_row(rt, &pal, inner_x, row3_y, col_w, col_gap, row3_h, snap)?;

            // Footer hint
            let muted_brush = rt.CreateSolidColorBrush(&pal.muted, None)?;
            draw_text(
                rt,
                "左键状态栏打开任务管理器 · 右键设置",
                &self.fmt_footer,
                cx + 10.0,
                cy + ch - 22.0,
                cx + cw - 10.0,
                cy + ch - 6.0,
                &muted_brush,
            );

            rt.EndDraw(None, None)?;
        }

        Ok(())
    }

    unsafe fn draw_card_chrome(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        cx: f32,
        cy: f32,
        cw: f32,
        ch: f32,
    ) -> windows::core::Result<()> {
        let shadow_layers: [(f32, f32, f32); 4] = if pal.is_light {
            [(6.0, 2.5, 0.025), (4.0, 2.0, 0.040), (2.5, 1.5, 0.055), (1.0, 1.0, 0.070)]
        } else {
            [(6.5, 2.5, 0.045), (4.5, 2.0, 0.075), (2.5, 1.5, 0.110), (1.0, 1.0, 0.145)]
        };
        for (expand, y_shift, alpha) in shadow_layers {
            let shadow_color = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: alpha,
            };
            let brush = rt.CreateSolidColorBrush(&shadow_color, None)?;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - expand,
                    top: cy - expand + y_shift,
                    right: cx + cw + expand,
                    bottom: cy + ch + expand + y_shift,
                },
                radiusX: R_OUTER + expand * 0.6,
                radiusY: R_OUTER + expand * 0.6,
            };
            rt.FillRoundedRectangle(&rr, &brush);
        }

        let card_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + 0.5,
                top: cy + 0.5,
                right: cx + cw - 0.5,
                bottom: cy + ch - 0.5,
            },
            radiusX: R_OUTER,
            radiusY: R_OUTER,
        };
        let bg_brush = rt.CreateSolidColorBrush(&pal.card_bg, None)?;
        rt.FillRoundedRectangle(&card_rr, &bg_brush);

        let sheen_brush = create_vertical_gradient_brush(
            rt,
            cy + 0.5,
            cy + 72.0,
            pal.card_sheen_top,
            D2D1_COLOR_F {
                r: pal.card_sheen_top.r,
                g: pal.card_sheen_top.g,
                b: pal.card_sheen_top.b,
                a: 0.0,
            },
        )?;
        rt.FillRoundedRectangle(&card_rr, &sheen_brush);

        let border_brush = create_vertical_gradient_brush(
            rt,
            cy + 0.5,
            cy + ch - 0.5,
            pal.card_border_top,
            pal.card_border_bottom,
        )?;
        rt.DrawRoundedRectangle(&card_rr, &border_brush, 1.0, None);
        Ok(())
    }

    unsafe fn draw_header(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        cx: f32,
        cy: f32,
        cw: f32,
        refresh_ms: u64,
        snap: &MetricsSnapshot,
    ) -> windows::core::Result<()> {
        let dot_color = pick_status_color(
            snap.cpu_usage.max(snap.mem_usage),
            snap.cpu_temp,
            pal.mem,
            pal.warn,
            pal.crit,
        );
        let halo_color = D2D1_COLOR_F {
            a: 0.22,
            ..dot_color
        };
        let halo_brush = rt.CreateSolidColorBrush(&halo_color, None)?;
        let dot_brush = rt.CreateSolidColorBrush(&dot_color, None)?;
        let dot_pt = D2D_POINT_2F {
            x: cx + 18.0,
            y: cy + 20.0,
        };
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: dot_pt,
                radiusX: 5.5,
                radiusY: 5.5,
            },
            &halo_brush,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: dot_pt,
                radiusX: 2.8,
                radiusY: 2.8,
            },
            &dot_brush,
        );

        let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
        draw_text(
            rt,
            "系统状态",
            &self.fmt_header,
            cx + 28.0,
            cy + 10.0,
            cx + 150.0,
            cy + 30.0,
            &text_brush,
        );

        let sec_label = if refresh_ms % 1000 == 0 {
            format!("{}s", refresh_ms / 1000)
        } else {
            format!("{:.1}s", refresh_ms as f32 / 1000.0)
        };
        let badge_text = format!("{} · {}", sec_label, snap.thermal_source);
        let pill_w = 78.0;
        let pill_rect = D2D_RECT_F {
            left: cx + cw - 10.0 - pill_w,
            top: cy + 11.5,
            right: cx + cw - 10.0,
            bottom: cy + 28.5,
        };
        let pill_brush = rt.CreateSolidColorBrush(&pal.pill_bg, None)?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: 8.5,
                radiusY: 8.5,
            },
            &pill_brush,
        );
        let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &badge_text,
            &self.fmt_pill,
            pill_rect.left + 4.0,
            pill_rect.top,
            pill_rect.right - 4.0,
            pill_rect.bottom,
            &sub_brush,
            true,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_bento_box(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> windows::core::Result<()> {
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + 0.5,
                top: y + 0.5,
                right: x + w - 0.5,
                bottom: y + h - 0.5,
            },
            radiusX: R_INNER,
            radiusY: R_INNER,
        };
        let bg = rt.CreateSolidColorBrush(&pal.bento_bg, None)?;
        let border = rt.CreateSolidColorBrush(&pal.bento_border, None)?;
        rt.FillRoundedRectangle(&rr, &bg);
        rt.DrawRoundedRectangle(&rr, &border, 1.0, None);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_cpu_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        snap: &MetricsSnapshot,
        history: &VecDeque<f32>,
    ) -> windows::core::Result<()> {
        self.draw_bento_box(rt, pal, x, y, w, h)?;

        let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
        let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
        let warn_brush = rt.CreateSolidColorBrush(&pal.warn, None)?;
        let crit_brush = rt.CreateSolidColorBrush(&pal.crit, None)?;

        draw_text(
            rt,
            "CPU",
            &self.fmt_card_title,
            x + 10.0,
            y + 8.0,
            x + 62.0,
            y + 24.0,
            &sub_brush,
        );
        self.draw_temp_pill(rt, pal, x + w - 50.0, y + 7.5, 40.0, 17.0, snap.cpu_temp)?;

        let cpu_str = format!("{:.0}%", snap.cpu_usage.round());
        let val_brush = if snap.cpu_usage >= 95.0 {
            &crit_brush
        } else if snap.cpu_usage >= 85.0 {
            &warn_brush
        } else {
            &text_brush
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &cpu_str,
            &self.fmt_hero_num,
            x + 10.0,
            y + 26.0,
            x + w - 10.0,
            y + 56.0,
            val_brush,
            false,
        );

        let spark_rect = D2D_RECT_F {
            left: x + 10.0,
            top: y + 60.0,
            right: x + w - 10.0,
            bottom: y + h - 10.0,
        };
        self.draw_sparkline(rt, history, spark_rect, pal.cpu)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_mem_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        snap: &MetricsSnapshot,
    ) -> windows::core::Result<()> {
        self.draw_bento_box(rt, pal, x, y, w, h)?;

        let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
        let muted_brush = rt.CreateSolidColorBrush(&pal.muted, None)?;
        let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
        let warn_brush = rt.CreateSolidColorBrush(&pal.warn, None)?;
        let crit_brush = rt.CreateSolidColorBrush(&pal.crit, None)?;

        draw_text(
            rt,
            "内存",
            &self.fmt_card_title,
            x + 10.0,
            y + 8.0,
            x + 48.0,
            y + 24.0,
            &sub_brush,
        );
        let mem_cap = format!("{:.1}/{:.0}G", snap.mem_used_gb, snap.mem_total_gb);
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &mem_cap,
            &self.fmt_card_meta,
            x + 48.0,
            y + 8.0,
            x + w - 10.0,
            y + 24.0,
            &muted_brush,
            false,
        );

        let mem_str = format!("{:.0}%", snap.mem_usage.round());
        let val_brush = if snap.mem_usage >= 95.0 {
            &crit_brush
        } else if snap.mem_usage >= 85.0 {
            &warn_brush
        } else {
            &text_brush
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &mem_str,
            &self.fmt_hero_num,
            x + 10.0,
            y + 26.0,
            x + w - 10.0,
            y + 56.0,
            val_brush,
            false,
        );

        let bar_rect = D2D_RECT_F {
            left: x + 10.0,
            top: y + 63.0,
            right: x + w - 10.0,
            bottom: y + 70.0,
        };
        let (c0, c1) = if snap.mem_usage >= 95.0 {
            (pal.crit, pal.crit)
        } else if snap.mem_usage >= 85.0 {
            (pal.warn, pal.warn)
        } else {
            (pal.mem, pal.mem_soft)
        };
        draw_progress_bar(rt, pal.track_bg, bar_rect, snap.mem_usage / 100.0, c0, c1)?;

        let avail = (snap.mem_total_gb - snap.mem_used_gb).max(0.0);
        draw_text(
            rt,
            "可用",
            &self.fmt_card_title,
            x + 10.0,
            y + 74.0,
            x + 46.0,
            y + h - 8.0,
            &muted_brush,
        );
        let avail_str = format!("{:.1} GB", avail);
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &avail_str,
            &self.fmt_card_meta,
            x + 46.0,
            y + 74.0,
            x + w - 10.0,
            y + h - 8.0,
            &sub_brush,
            false,
        );

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_gpu_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        snap: &MetricsSnapshot,
        history: &VecDeque<f32>,
    ) -> windows::core::Result<()> {
        self.draw_bento_box(rt, pal, x, y, w, h)?;

        let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
        let muted_brush = rt.CreateSolidColorBrush(&pal.muted, None)?;
        let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
        let warn_brush = rt.CreateSolidColorBrush(&pal.warn, None)?;
        let crit_brush = rt.CreateSolidColorBrush(&pal.crit, None)?;
        let div_brush = rt.CreateSolidColorBrush(&pal.divider, None)?;

        let title = match &snap.gpu_name {
            Some(name) => format!("GPU · {}", short_gpu_name(name)),
            None => "GPU · 图形处理器".to_string(),
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &title,
            &self.fmt_card_title,
            x + 10.0,
            y + 8.0,
            x + w - 58.0,
            y + 24.0,
            &sub_brush,
            true,
        );
        self.draw_temp_pill(rt, pal, x + w - 50.0, y + 7.5, 40.0, 17.0, snap.gpu_temp)?;

        let gpu_pct = match snap.gpu_usage {
            Some(u) => format!("{:.0}%", u.round()),
            None => "--".to_string(),
        };
        let gpu_val_brush = match snap.gpu_usage {
            Some(u) if u >= 95.0 => &crit_brush,
            Some(u) if u >= 85.0 => &warn_brush,
            Some(_) => &text_brush,
            None => &muted_brush,
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &gpu_pct,
            &self.fmt_gpu_num,
            x + 10.0,
            y + 29.0,
            x + 68.0,
            y + h - 10.0,
            gpu_val_brush,
            false,
        );

        if let (Some(used), Some(total)) = (snap.gpu_vram_used_gb, snap.gpu_vram_total_gb) {
            let split_x = x + 138.0;
            self.draw_sparkline(
                rt,
                history,
                D2D_RECT_F {
                    left: x + 68.0,
                    top: y + 34.0,
                    right: split_x - 10.0,
                    bottom: y + h - 12.0,
                },
                pal.gpu,
            )?;

            rt.DrawLine(
                D2D_POINT_2F { x: split_x, y: y + 32.0 },
                D2D_POINT_2F { x: split_x, y: y + h - 10.0 },
                &div_brush,
                1.0,
                None,
            );

            let rx = split_x + 10.0;
            draw_text(
                rt,
                "显存",
                &self.fmt_card_title,
                rx,
                y + 30.0,
                rx + 36.0,
                y + 46.0,
                &sub_brush,
            );
            let vram_str = format!("{:.1}/{:.0}G", used, total);
            draw_text_tabular(
                rt,
                &self.dwrite_factory,
                &self.typography,
                &vram_str,
                &self.fmt_card_meta,
                rx + 36.0,
                y + 30.0,
                x + w - 10.0,
                y + 46.0,
                &text_brush,
                false,
            );
            let ratio = if total > 0.0 { used / total } else { 0.0 };
            draw_progress_bar(
                rt,
                pal.track_bg,
                D2D_RECT_F {
                    left: rx,
                    top: y + 52.0,
                    right: x + w - 10.0,
                    bottom: y + 59.0,
                },
                ratio,
                pal.mem,
                pal.mem_soft,
            )?;
        } else {
            self.draw_sparkline(
                rt,
                history,
                D2D_RECT_F {
                    left: x + 72.0,
                    top: y + 32.0,
                    right: x + w - 10.0,
                    bottom: y + h - 10.0,
                },
                pal.gpu,
            )?;
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_net_row(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        col_w: f32,
        col_gap: f32,
        h: f32,
        snap: &MetricsSnapshot,
    ) -> windows::core::Result<()> {
        let up_accent = rt.CreateSolidColorBrush(&pal.mem, None)?;
        let down_accent = rt.CreateSolidColorBrush(&pal.cpu, None)?;
        let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
        let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;

        // Upload Bento
        self.draw_bento_box(rt, pal, x, y, col_w, h)?;
        draw_text(rt, "↑", &self.fmt_card_title, x + 10.0, y, x + 22.0, y + h, &up_accent);
        draw_text(rt, "上传", &self.fmt_card_title, x + 22.0, y, x + 52.0, y + h, &sub_brush);
        let up_str = fmt_speed(snap.net_up_bps);
        let up_brush = if snap.net_up_bps >= 1024.0 {
            &text_brush
        } else {
            &sub_brush
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &up_str,
            &self.fmt_net_val,
            x + 52.0,
            y,
            x + col_w - 10.0,
            y + h,
            up_brush,
            false,
        );

        // Download Bento
        let dx = x + col_w + col_gap;
        self.draw_bento_box(rt, pal, dx, y, col_w, h)?;
        draw_text(rt, "↓", &self.fmt_card_title, dx + 10.0, y, dx + 22.0, y + h, &down_accent);
        draw_text(rt, "下载", &self.fmt_card_title, dx + 22.0, y, dx + 52.0, y + h, &sub_brush);
        let down_str = fmt_speed(snap.net_down_bps);
        let down_brush = if snap.net_down_bps >= 1024.0 {
            &text_brush
        } else {
            &sub_brush
        };
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &down_str,
            &self.fmt_net_val,
            dx + 52.0,
            y,
            dx + col_w - 10.0,
            y + h,
            down_brush,
            false,
        );

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_temp_pill(
        &self,
        rt: &ID2D1DCRenderTarget,
        pal: &FlyoutPalette,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        temp: Option<f32>,
    ) -> windows::core::Result<()> {
        let fg_color = match temp {
            Some(t) if t >= 85.0 => pal.crit,
            Some(t) if t >= 75.0 => pal.warn,
            Some(_) => pal.subtext,
            None => pal.muted,
        };
        let bg_color = match temp {
            Some(t) if t >= 75.0 => D2D1_COLOR_F { a: 0.16, ..fg_color },
            _ => pal.pill_bg,
        };
        let bg_brush = rt.CreateSolidColorBrush(&bg_color, None)?;
        let fg_brush = rt.CreateSolidColorBrush(&fg_color, None)?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: h * 0.5,
                radiusY: h * 0.5,
            },
            &bg_brush,
        );
        let text = fmt_temp(temp);
        draw_text_tabular(
            rt,
            &self.dwrite_factory,
            &self.typography,
            &text,
            &self.fmt_pill,
            x + 2.0,
            y,
            x + w - 2.0,
            y + h,
            &fg_brush,
            false,
        );
        Ok(())
    }

    unsafe fn draw_sparkline(
        &self,
        rt: &ID2D1DCRenderTarget,
        samples: &VecDeque<f32>,
        rect: D2D_RECT_F,
        accent: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);

        if samples.len() < 2 {
            let base_color = D2D1_COLOR_F { a: 0.25, ..accent };
            let base_brush = rt.CreateSolidColorBrush(&base_color, None)?;
            let y = rect.bottom - 2.0;
            rt.DrawLine(
                D2D_POINT_2F { x: rect.left, y },
                D2D_POINT_2F { x: rect.right, y },
                &base_brush,
                1.2,
                Some(&self.stroke_round),
            );
            return Ok(());
        }

        let count = samples.len();
        let step_x = w / (count - 1) as f32;
        let pts: Vec<D2D_POINT_2F> = samples
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let norm = (val / 100.0).clamp(0.0, 1.0);
                D2D_POINT_2F {
                    x: rect.left + i as f32 * step_x,
                    y: rect.bottom - 2.0 - norm * (h - 5.0),
                }
            })
            .collect();

        // 1. 面积渐变填充
        let fill_geo = self.d2d_factory.CreatePathGeometry()?;
        let fill_sink = fill_geo.Open()?;
        fill_sink.BeginFigure(
            D2D_POINT_2F {
                x: pts[0].x,
                y: rect.bottom,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        fill_sink.AddLine(pts[0]);
        add_smooth_curve(&fill_sink, &pts);
        fill_sink.AddLine(D2D_POINT_2F {
            x: pts[pts.len() - 1].x,
            y: rect.bottom,
        });
        fill_sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        fill_sink.Close()?;

        let area_brush = create_vertical_gradient_brush(
            rt,
            rect.top,
            rect.bottom,
            D2D1_COLOR_F { a: 0.28, ..accent },
            D2D1_COLOR_F { a: 0.0, ..accent },
        )?;
        rt.FillGeometry(&fill_geo, &area_brush, None);

        // 2. 平滑折线描边
        let line_geo = self.d2d_factory.CreatePathGeometry()?;
        let line_sink = line_geo.Open()?;
        line_sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        add_smooth_curve(&line_sink, &pts);
        line_sink.EndFigure(D2D1_FIGURE_END_OPEN);
        line_sink.Close()?;

        let line_brush = rt.CreateSolidColorBrush(&accent, None)?;
        rt.DrawGeometry(&line_geo, &line_brush, 1.6, Some(&self.stroke_round));

        // 3. 末点发光节点
        let last = pts[pts.len() - 1];
        let glow_brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { a: 0.28, ..accent }, None)?;
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: last,
                radiusX: 4.0,
                radiusY: 4.0,
            },
            &glow_brush,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: last,
                radiusX: 2.0,
                radiusY: 2.0,
            },
            &line_brush,
        );

        Ok(())
    }
}

unsafe fn add_smooth_curve(
    sink: &windows::Win32::Graphics::Direct2D::ID2D1GeometrySink,
    pts: &[D2D_POINT_2F],
) {
    for pair in pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let mid_x = (p0.x + p1.x) * 0.5;
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: mid_x, y: p0.y },
            point2: D2D_POINT_2F { x: mid_x, y: p1.y },
            point3: p1,
        });
    }
}

unsafe fn draw_progress_bar(
    rt: &ID2D1DCRenderTarget,
    track_bg: D2D1_COLOR_F,
    rect: D2D_RECT_F,
    ratio: f32,
    start_color: D2D1_COLOR_F,
    end_color: D2D1_COLOR_F,
) -> windows::core::Result<()> {
    let radius = (rect.bottom - rect.top) * 0.5;
    let track_brush = rt.CreateSolidColorBrush(&track_bg, None)?;
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        },
        &track_brush,
    );

    let clamped = ratio.clamp(0.0, 1.0);
    let fill_w = (rect.right - rect.left) * clamped;
    if fill_w >= 2.0 {
        let fill_rect = D2D_RECT_F {
            left: rect.left,
            top: rect.top,
            right: (rect.left + fill_w).min(rect.right),
            bottom: rect.bottom,
        };
        let fill_brush = create_horizontal_gradient_brush(
            rt,
            fill_rect.left,
            fill_rect.right,
            start_color,
            end_color,
        )?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: fill_rect,
                radiusX: radius,
                radiusY: radius,
            },
            &fill_brush,
        );
    }
    Ok(())
}

unsafe fn create_horizontal_gradient_brush(
    rt: &ID2D1DCRenderTarget,
    left_x: f32,
    right_x: f32,
    left_color: D2D1_COLOR_F,
    right_color: D2D1_COLOR_F,
) -> windows::core::Result<ID2D1LinearGradientBrush> {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: left_color,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: right_color,
        },
    ];
    let collection =
        rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F { x: left_x, y: 0.0 },
        endPoint: D2D_POINT_2F { x: right_x, y: 0.0 },
    };
    rt.CreateLinearGradientBrush(&props, None, &collection)
}

fn pick_status_color(
    max_usage: f32,
    temp: Option<f32>,
    normal: D2D1_COLOR_F,
    warn: D2D1_COLOR_F,
    crit: D2D1_COLOR_F,
) -> D2D1_COLOR_F {
    if max_usage >= 95.0 || matches!(temp, Some(t) if t >= 85.0) {
        crit
    } else if max_usage >= 85.0 || matches!(temp, Some(t) if t >= 75.0) {
        warn
    } else {
        normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flyout_placement_centered_and_clamped() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // 居中任务栏条：正常居正上方
        let center_bar = RECT {
            left: 900,
            top: 1036,
            right: 992,
            bottom: 1076,
        };
        let p_center = compute_flyout_placement(center_bar, monitor, 96);
        assert!(!p_center.flipped_below);
        assert_eq!(p_center.card_rect.right - p_center.card_rect.left, 284);
        assert_eq!(p_center.card_rect.bottom - p_center.card_rect.top, 290);
        assert_eq!(p_center.card_rect.bottom, center_bar.top - 8);
        assert_eq!(p_center.card_rect.left, 946 - 142);

        // 紧靠左边缘：左边界夹紧到 monitor.left + 8
        let left_bar = RECT {
            left: 8,
            top: 1036,
            right: 100,
            bottom: 1076,
        };
        let p_left = compute_flyout_placement(left_bar, monitor, 96);
        assert_eq!(p_left.card_rect.left, 8);

        // 紧靠右边缘：右边界夹紧到 monitor.right - 8
        let right_bar = RECT {
            left: 1500,
            top: 1036,
            right: 1592,
            bottom: 1076,
        };
        let p_right = compute_flyout_placement(right_bar, monitor, 96);
        assert_eq!(p_right.card_rect.right, 1592 + 96); // 1688 < 1912 无需夹紧
        let far_right_bar = RECT {
            left: 1800,
            top: 1036,
            right: 1892,
            bottom: 1076,
        };
        let p_far_right = compute_flyout_placement(far_right_bar, monitor, 96);
        assert_eq!(p_far_right.card_rect.right, 1920 - 8);
    }

    #[test]
    fn test_flyout_flips_below_when_top_space_insufficient() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let top_bar = RECT {
            left: 800,
            top: 4,
            right: 892,
            bottom: 44,
        };
        let p = compute_flyout_placement(top_bar, monitor, 96);
        assert!(p.flipped_below);
        assert_eq!(p.card_rect.top, top_bar.bottom + 8);
    }

    #[test]
    fn test_hover_zone_includes_bar_card_and_bridge() {
        let bar = RECT {
            left: 1500,
            top: 1036,
            right: 1592,
            bottom: 1076,
        };
        let card = RECT {
            left: 1404,
            top: 738,
            right: 1688,
            bottom: 1028,
        };
        // 任务栏条内
        assert!(is_cursor_in_hover_zone(POINT { x: 1520, y: 1050 }, bar, Some(card)));
        // 缝隙桥接带内（y = 1032 介于 1028..1036）
        assert!(is_cursor_in_hover_zone(POINT { x: 1450, y: 1032 }, bar, Some(card)));
        // 悬浮卡片内
        assert!(is_cursor_in_hover_zone(POINT { x: 1420, y: 800 }, bar, Some(card)));
        // 外侧：不应命中
        assert!(!is_cursor_in_hover_zone(POINT { x: 1390, y: 800 }, bar, Some(card)));
        assert!(!is_cursor_in_hover_zone(POINT { x: 1450, y: 1050 }, bar, Some(card)));
    }

    #[test]
    fn test_ease_out_and_short_gpu_name() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert_eq!(short_gpu_name("NVIDIA GeForce GTX 1660 Ti"), "GTX 1660 Ti");
        assert_eq!(short_gpu_name("AMD Radeon RX 7800 XT"), "RX 7800 XT");
        assert_eq!(short_gpu_name("NVIDIA"), "NVIDIA");
    }
}
