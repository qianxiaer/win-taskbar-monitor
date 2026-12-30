use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1LinearGradientBrush, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTypography,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP,
    HDC, HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

use crate::config::LayoutMode;
use crate::metrics::MetricsSnapshot;

struct Palette {
    hit_bg: D2D1_COLOR_F,
    hover_bg: D2D1_COLOR_F,
    hover_border_top: D2D1_COLOR_F,
    hover_border_bottom: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    label: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    subtext: D2D1_COLOR_F,
    cpu_accent: D2D1_COLOR_F,
    mem_accent: D2D1_COLOR_F,
    warn: D2D1_COLOR_F,
    crit: D2D1_COLOR_F,
}

impl Palette {
    fn for_theme(is_light: bool) -> Self {
        if is_light {
            Self {
                hit_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.005 },
                hover_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.68 },
                hover_border_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.85 },
                hover_border_bottom: D2D1_COLOR_F { r: 0.06, g: 0.09, b: 0.16, a: 0.14 },
                divider: D2D1_COLOR_F { r: 0.06, g: 0.09, b: 0.16, a: 0.14 },
                label: D2D1_COLOR_F { r: 0.25, g: 0.28, b: 0.34, a: 0.90 },
                text: D2D1_COLOR_F { r: 0.06, g: 0.09, b: 0.16, a: 0.96 },
                subtext: D2D1_COLOR_F { r: 0.28, g: 0.33, b: 0.41, a: 0.92 },
                cpu_accent: D2D1_COLOR_F { r: 0.008, g: 0.518, b: 0.780, a: 1.0 },
                mem_accent: D2D1_COLOR_F { r: 0.020, g: 0.588, b: 0.412, a: 1.0 },
                warn: D2D1_COLOR_F { r: 0.851, g: 0.467, b: 0.024, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.863, g: 0.149, b: 0.149, a: 1.0 },
            }
        } else {
            Self {
                hit_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.005 },
                hover_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.10 },
                hover_border_top: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.24 },
                hover_border_bottom: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.06 },
                divider: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.16 },
                label: D2D1_COLOR_F { r: 0.58, g: 0.64, b: 0.72, a: 0.94 },
                text: D2D1_COLOR_F { r: 0.95, g: 0.96, b: 0.98, a: 0.98 },
                subtext: D2D1_COLOR_F { r: 0.75, g: 0.80, b: 0.88, a: 0.92 },
                cpu_accent: D2D1_COLOR_F { r: 0.298, g: 0.761, b: 1.0, a: 1.0 },
                mem_accent: D2D1_COLOR_F { r: 0.204, g: 0.827, b: 0.600, a: 1.0 },
                warn: D2D1_COLOR_F { r: 0.984, g: 0.749, b: 0.141, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.973, g: 0.443, b: 0.443, a: 1.0 },
            }
        }
    }
}

pub(crate) struct Surface {
    pub(crate) mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    pub(crate) dc_target: ID2D1DCRenderTarget,
    pub(crate) width_px: i32,
    pub(crate) height_px: i32,
    pub(crate) dpi: u32,
}

impl Surface {
    pub(crate) fn ensure(
        d2d_factory: &ID2D1Factory,
        slot: &mut Option<Surface>,
        width_px: i32,
        height_px: i32,
        dpi: u32,
    ) -> windows::core::Result<()> {
        let needs_rebuild = match slot.as_ref() {
            Some(s) => s.width_px != width_px || s.height_px != height_px || s.dpi != dpi,
            None => true,
        };
        if !needs_rebuild {
            return Ok(());
        }

        // Drop old surface before allocating new GDI resources
        *slot = None;

        unsafe {
            let mem_dc = CreateCompatibleDC(HDC::default());
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width_px,
                biHeight: -height_px, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };

            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old_obj = SelectObject(mem_dc, dib);

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi as f32,
                dpiY: dpi as f32,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };

            let dc_target = d2d_factory.CreateDCRenderTarget(&props)?;
            dc_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            *slot = Some(Surface {
                mem_dc,
                dib,
                old_obj,
                dc_target,
                width_px,
                height_px,
                dpi,
            });
        }
        Ok(())
    }

    pub(crate) fn present(&self, hwnd: HWND, pt_dst: POINT, alpha: u8) -> windows::core::Result<()> {
        let size_dst = SIZE {
            cx: self.width_px,
            cy: self.height_px,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size_dst),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.dib.is_invalid() {
                    let _ = DeleteObject(self.dib);
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct TaskbarRenderer {
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    typography: IDWriteTypography,
    fmt_label: IDWriteTextFormat,
    fmt_mini_val: IDWriteTextFormat,
    fmt_val_right: IDWriteTextFormat,
    fmt_sub_right: IDWriteTextFormat,
    fmt_single_left: IDWriteTextFormat,
    surface: Option<Surface>,
}

impl TaskbarRenderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let typography = create_tabular_typography(&dwrite_factory)?;

            let fmt_label = create_text_format(
                &dwrite_factory,
                10.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_mini_val = create_text_format_named(
                &dwrite_factory,
                w!("Segoe UI Variable Display"),
                11.5,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_val_right = create_text_format(
                &dwrite_factory,
                11.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_sub_right = create_text_format(
                &dwrite_factory,
                10.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_single_left = create_text_format(
                &dwrite_factory,
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                typography,
                fmt_label,
                fmt_mini_val,
                fmt_val_right,
                fmt_sub_right,
                fmt_single_left,
                surface: None,
            })
        }
    }

    pub fn logical_size(layout: LayoutMode, show_network: bool) -> (f32, f32) {
        match (layout, show_network) {
            (LayoutMode::Mini, _) => (92.0, 40.0),
            (LayoutMode::Compact, false) => (234.0, 40.0),
            (LayoutMode::Compact, true) => (320.0, 40.0),
            (LayoutMode::Single, false) => (316.0, 34.0),
            (LayoutMode::Single, true) => (456.0, 34.0),
        }
    }

    pub fn physical_size(layout: LayoutMode, show_network: bool, dpi: u32) -> (i32, i32) {
        let (lw, lh) = Self::logical_size(layout, show_network);
        let scale = dpi as f32 / 96.0;
        ((lw * scale).round() as i32, (lh * scale).round() as i32)
    }

    fn ensure_surface(&mut self, width_px: i32, height_px: i32, dpi: u32) -> windows::core::Result<()> {
        Surface::ensure(&self.d2d_factory, &mut self.surface, width_px, height_px, dpi)
    }

    pub fn render_and_present(
        &mut self,
        hwnd: HWND,
        target_rect: RECT,
        dpi: u32,
        is_light_theme: bool,
        hovered: bool,
        layout: LayoutMode,
        show_network: bool,
        snap: &MetricsSnapshot,
    ) -> windows::core::Result<()> {
        let width_px = (target_rect.right - target_rect.left).max(1);
        let height_px = (target_rect.bottom - target_rect.top).max(1);
        self.ensure_surface(width_px, height_px, dpi)?;

        let (lw, lh) = Self::logical_size(layout, show_network);
        let pal = Palette::for_theme(is_light_theme);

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

            let bg_rect = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: lw - 0.5,
                    bottom: lh - 0.5,
                },
                radiusX: 8.0,
                radiusY: 8.0,
            };

            let fill_brush = rt.CreateSolidColorBrush(
                if hovered { &pal.hover_bg } else { &pal.hit_bg },
                None,
            )?;
            rt.FillRoundedRectangle(&bg_rect, &fill_brush);

            if hovered {
                let border_brush = create_vertical_gradient_brush(
                    rt,
                    0.5,
                    lh - 0.5,
                    pal.hover_border_top,
                    pal.hover_border_bottom,
                )?;
                rt.DrawRoundedRectangle(&bg_rect, &border_brush, 1.0, None);
            }

            let label_brush = rt.CreateSolidColorBrush(&pal.label, None)?;
            let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
            let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
            let cpu_accent_brush = rt.CreateSolidColorBrush(&pal.cpu_accent, None)?;
            let mem_accent_brush = rt.CreateSolidColorBrush(&pal.mem_accent, None)?;
            let warn_brush = rt.CreateSolidColorBrush(&pal.warn, None)?;
            let crit_brush = rt.CreateSolidColorBrush(&pal.crit, None)?;
            let div_brush = rt.CreateSolidColorBrush(&pal.divider, None)?;

            match layout {
                LayoutMode::Mini => {
                    // 第 1 行：运行内存（点 + 标签 + 等宽百分比）
                    let mem_dot_brush =
                        pick_usage_brush(snap.mem_usage, &mem_accent_brush, &warn_brush, &crit_brush);
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: 12.0, y: 11.5 },
                            radiusX: 2.4,
                            radiusY: 2.4,
                        },
                        mem_dot_brush,
                    );
                    draw_text(rt, "MEM", &self.fmt_label, 19.0, 4.0, 46.0, 19.0, &label_brush);
                    let mem_pct = format!("{:.0}%", snap.mem_usage.round());
                    let mem_val_brush =
                        pick_usage_brush(snap.mem_usage, &text_brush, &warn_brush, &crit_brush);
                    draw_text_tabular(
                        rt,
                        &self.dwrite_factory,
                        &self.typography,
                        &mem_pct,
                        &self.fmt_mini_val,
                        46.0,
                        4.0,
                        84.0,
                        19.0,
                        mem_val_brush,
                        false,
                    );

                    // 第 2 行：CPU 温度（点 + 标签 + 等宽温度）
                    let cpu_dot_brush =
                        pick_temp_brush(snap.cpu_temp, &cpu_accent_brush, &warn_brush, &crit_brush);
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: 12.0, y: 28.5 },
                            radiusX: 2.4,
                            radiusY: 2.4,
                        },
                        cpu_dot_brush,
                    );
                    draw_text(rt, "CPU", &self.fmt_label, 19.0, 21.0, 46.0, 36.0, &label_brush);
                    let cpu_t_str = fmt_temp(snap.cpu_temp);
                    let cpu_t_brush =
                        pick_temp_brush(snap.cpu_temp, &text_brush, &warn_brush, &crit_brush);
                    draw_text_tabular(
                        rt,
                        &self.dwrite_factory,
                        &self.typography,
                        &cpu_t_str,
                        &self.fmt_mini_val,
                        46.0,
                        21.0,
                        84.0,
                        36.0,
                        cpu_t_brush,
                        false,
                    );
                }
                LayoutMode::Compact => {
                    // Row 1: y = 4..19, Row 2: y = 21..36 (symmetric 4 DIP top/bottom padding)
                    // Left block: x = 8..111
                    // Divider: x = 117
                    // Right block: x = 123..226
                    draw_text(rt, "CPU", &self.fmt_label, 8.0, 4.0, 33.0, 19.0, &label_brush);
                    let cpu_pct = format!("{:>2.0}%", snap.cpu_usage.round());
                    let cpu_brush = pick_usage_brush(snap.cpu_usage, &text_brush, &warn_brush, &crit_brush);
                    draw_text(rt, &cpu_pct, &self.fmt_val_right, 33.0, 4.0, 68.0, 19.0, cpu_brush);

                    let cpu_t_str = fmt_temp(snap.cpu_temp);
                    let cpu_t_brush = pick_temp_brush(snap.cpu_temp, &sub_brush, &warn_brush, &crit_brush);
                    draw_text(rt, &cpu_t_str, &self.fmt_sub_right, 68.0, 4.0, 111.0, 19.0, cpu_t_brush);

                    draw_text(rt, "MEM", &self.fmt_label, 8.0, 21.0, 33.0, 36.0, &label_brush);
                    let mem_pct = format!("{:>2.0}%", snap.mem_usage.round());
                    let mem_brush = pick_usage_brush(snap.mem_usage, &text_brush, &warn_brush, &crit_brush);
                    draw_text(rt, &mem_pct, &self.fmt_val_right, 33.0, 21.0, 68.0, 36.0, mem_brush);
                    let mem_gb = format!("{:.1}G", snap.mem_used_gb);
                    draw_text(rt, &mem_gb, &self.fmt_sub_right, 68.0, 21.0, 111.0, 36.0, &sub_brush);

                    // Vertical divider
                    rt.DrawLine(
                        D2D_POINT_2F { x: 117.0, y: 8.0 },
                        D2D_POINT_2F { x: 117.0, y: 32.0 },
                        &div_brush,
                        1.0,
                        None,
                    );

                    // Right block
                    draw_text(rt, "GPU", &self.fmt_label, 123.0, 4.0, 149.0, 19.0, &label_brush);
                    let gpu_pct = match snap.gpu_usage {
                        Some(u) => format!("{:>2.0}%", u.round()),
                        None => "--%".to_string(),
                    };
                    let gpu_brush = match snap.gpu_usage {
                        Some(u) => pick_usage_brush(u, &text_brush, &warn_brush, &crit_brush),
                        None => &sub_brush,
                    };
                    draw_text(rt, &gpu_pct, &self.fmt_val_right, 149.0, 4.0, 183.0, 19.0, gpu_brush);

                    let gpu_t_str = fmt_temp(snap.gpu_temp);
                    let gpu_t_brush = pick_temp_brush(snap.gpu_temp, &sub_brush, &warn_brush, &crit_brush);
                    draw_text(rt, &gpu_t_str, &self.fmt_sub_right, 183.0, 4.0, 226.0, 19.0, gpu_t_brush);

                    if let (Some(used), Some(total)) = (snap.gpu_vram_used_gb, snap.gpu_vram_total_gb) {
                        draw_text(rt, "VRM", &self.fmt_label, 123.0, 21.0, 149.0, 36.0, &label_brush);
                        let vram_str = format!("{:.1}/{:.0}G", used, total);
                        draw_text(rt, &vram_str, &self.fmt_sub_right, 149.0, 21.0, 226.0, 36.0, &sub_brush);
                    } else {
                        draw_text(rt, "TMP", &self.fmt_label, 123.0, 21.0, 149.0, 36.0, &label_brush);
                        draw_text(rt, snap.thermal_source, &self.fmt_sub_right, 149.0, 21.0, 226.0, 36.0, &sub_brush);
                    }

                    if show_network {
                        rt.DrawLine(
                            D2D_POINT_2F { x: 232.0, y: 8.0 },
                            D2D_POINT_2F { x: 232.0, y: 32.0 },
                            &div_brush,
                            1.0,
                            None,
                        );

                        draw_text(rt, "↑", &self.fmt_label, 238.0, 4.0, 250.0, 19.0, &label_brush);
                        let up_str = fmt_speed(snap.net_up_bps);
                        let up_brush = if snap.net_up_bps >= 1024.0 {
                            &text_brush
                        } else {
                            &sub_brush
                        };
                        draw_text(rt, &up_str, &self.fmt_sub_right, 250.0, 4.0, 312.0, 19.0, up_brush);

                        draw_text(rt, "↓", &self.fmt_label, 238.0, 21.0, 250.0, 36.0, &label_brush);
                        let down_str = fmt_speed(snap.net_down_bps);
                        let down_brush = if snap.net_down_bps >= 1024.0 {
                            &text_brush
                        } else {
                            &sub_brush
                        };
                        draw_text(rt, &down_str, &self.fmt_sub_right, 250.0, 21.0, 312.0, 36.0, down_brush);
                    }
                }
                LayoutMode::Single => {
                    let cpu_t = fmt_temp(snap.cpu_temp);
                    let gpu_u = match snap.gpu_usage {
                        Some(u) => format!("{:.0}%", u.round()),
                        None => "--".to_string(),
                    };
                    let gpu_t = fmt_temp(snap.gpu_temp);
                    let mut line = format!(
                        "CPU {:.0}% {}  |  MEM {:.0}%  |  GPU {} {}",
                        snap.cpu_usage.round(),
                        cpu_t,
                        snap.mem_usage.round(),
                        gpu_u,
                        gpu_t
                    );
                    if show_network {
                        line.push_str(&format!(
                            "  |  ↑ {}  ↓ {}",
                            fmt_speed(snap.net_up_bps),
                            fmt_speed(snap.net_down_bps)
                        ));
                    }
                    draw_text(
                        rt,
                        &line,
                        &self.fmt_single_left,
                        10.0,
                        2.0,
                        lw - 8.0,
                        lh - 2.0,
                        &text_brush,
                    );
                }
            }

            rt.EndDraw(None, None)?;

            surface.present(
                hwnd,
                POINT {
                    x: target_rect.left,
                    y: target_rect.top,
                },
                255,
            )?;
        }

        Ok(())
    }
}

pub(crate) fn fmt_temp(t: Option<f32>) -> String {
    match t {
        Some(v) => format!("{:.0}°C", v.round()),
        None => "--°C".to_string(),
    }
}

pub(crate) fn fmt_speed(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec < 1.0 {
        return "0 B/s".to_string();
    }
    if bytes_per_sec < 1024.0 {
        if bytes_per_sec.round() >= 1024.0 {
            return "1.0 K/s".to_string();
        }
        return format!("{:.0} B/s", bytes_per_sec);
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes_per_sec < MB {
        let kb = bytes_per_sec / KB;
        if kb >= 999.5 {
            return "1.0 M/s".to_string();
        }
        if kb < 100.0 {
            return format!("{:.1} K/s", kb);
        }
        return format!("{:.0} K/s", kb);
    }
    if bytes_per_sec < GB {
        let mb = bytes_per_sec / MB;
        if mb >= 999.5 {
            return "1.00 G/s".to_string();
        }
        if mb < 100.0 {
            return format!("{:.1} M/s", mb);
        }
        return format!("{:.0} M/s", mb);
    }
    let gb = bytes_per_sec / GB;
    format!("{:.2} G/s", gb)
}

fn pick_usage_brush<'a>(
    usage: f32,
    normal: &'a ID2D1SolidColorBrush,
    warn: &'a ID2D1SolidColorBrush,
    crit: &'a ID2D1SolidColorBrush,
) -> &'a ID2D1SolidColorBrush {
    if usage >= 95.0 {
        crit
    } else if usage >= 85.0 {
        warn
    } else {
        normal
    }
}

fn pick_temp_brush<'a>(
    temp: Option<f32>,
    normal: &'a ID2D1SolidColorBrush,
    warn: &'a ID2D1SolidColorBrush,
    crit: &'a ID2D1SolidColorBrush,
) -> &'a ID2D1SolidColorBrush {
    match temp {
        Some(t) if t >= 85.0 => crit,
        Some(t) if t >= 75.0 => warn,
        _ => normal,
    }
}

pub(crate) unsafe fn create_vertical_gradient_brush(
    rt: &ID2D1DCRenderTarget,
    top_y: f32,
    bottom_y: f32,
    top_color: D2D1_COLOR_F,
    bottom_color: D2D1_COLOR_F,
) -> windows::core::Result<ID2D1LinearGradientBrush> {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: top_color,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: bottom_color,
        },
    ];
    let collection =
        rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F { x: 0.0, y: top_y },
        endPoint: D2D_POINT_2F { x: 0.0, y: bottom_y },
    };
    rt.CreateLinearGradientBrush(&props, None, &collection)
}

pub(crate) unsafe fn create_tabular_typography(
    factory: &IDWriteFactory,
) -> windows::core::Result<IDWriteTypography> {
    let typo = factory.CreateTypography()?;
    typo.AddFontFeature(DWRITE_FONT_FEATURE {
        nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
        parameter: 1,
    })?;
    Ok(typo)
}

pub(crate) unsafe fn create_text_format(
    factory: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    create_text_format_named(factory, w!("Segoe UI Variable Text"), size, weight, align)
}

pub(crate) unsafe fn create_text_format_named(
    factory: &IDWriteFactory,
    font_name: PCWSTR,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = factory.CreateTextFormat(
        font_name,
        None,
        weight,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!("zh-CN"),
    )?;
    fmt.SetTextAlignment(align)?;
    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    Ok(fmt)
}

pub(crate) unsafe fn draw_text(
    rt: &ID2D1DCRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let rect = D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    };
    rt.DrawText(
        &wide,
        fmt,
        &rect,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_text_tabular(
    rt: &ID2D1DCRenderTarget,
    dwrite_factory: &IDWriteFactory,
    typography: &IDWriteTypography,
    text: &str,
    fmt: &IDWriteTextFormat,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    brush: &ID2D1SolidColorBrush,
    ellipsis: bool,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let max_w = (right - left).max(1.0);
    let max_h = (bottom - top).max(1.0);
    if let Ok(layout) = dwrite_factory.CreateTextLayout(&wide, fmt, max_w, max_h) {
        let _ = layout.SetTypography(
            typography,
            DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            },
        );
        if ellipsis {
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(sign) = dwrite_factory.CreateEllipsisTrimmingSign(fmt) {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = layout.SetTrimming(&trimming, &sign);
            }
        }
        rt.DrawTextLayout(
            D2D_POINT_2F { x: left, y: top },
            &layout,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    } else {
        draw_text(rt, text, fmt, left, top, right, bottom, brush);
    }
}

#[cfg(test)]
mod tests {
    use super::{TaskbarRenderer, fmt_speed};
    use crate::config::LayoutMode;

    #[test]
    fn test_mini_logical_size() {
        assert_eq!(TaskbarRenderer::logical_size(LayoutMode::Mini, false), (92.0, 40.0));
        assert_eq!(TaskbarRenderer::logical_size(LayoutMode::Mini, true), (92.0, 40.0));
    }

    #[test]
    fn test_fmt_speed_ranges_and_boundaries() {
        assert_eq!(fmt_speed(0.0), "0 B/s");
        assert_eq!(fmt_speed(f64::NAN), "0 B/s");
        assert_eq!(fmt_speed(512.0), "512 B/s");
        assert_eq!(fmt_speed(1023.9), "1.0 K/s");
        assert_eq!(fmt_speed(1024.0), "1.0 K/s");
        assert_eq!(fmt_speed(15_360.0), "15.0 K/s");
        assert_eq!(fmt_speed(1_023_500.0), "1.0 M/s");
        assert_eq!(fmt_speed(15_728_640.0), "15.0 M/s");
        assert_eq!(fmt_speed(1_073_741_824.0), "1.00 G/s");
    }
}
