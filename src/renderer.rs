use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat,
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
    hover_border: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    label: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    subtext: D2D1_COLOR_F,
    warn: D2D1_COLOR_F,
    crit: D2D1_COLOR_F,
}

impl Palette {
    fn for_theme(is_light: bool) -> Self {
        if is_light {
            Self {
                hit_bg: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.005 },
                hover_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.58 },
                hover_border: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.08 },
                divider: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.14 },
                label: D2D1_COLOR_F { r: 0.25, g: 0.28, b: 0.34, a: 0.90 },
                text: D2D1_COLOR_F { r: 0.08, g: 0.09, b: 0.12, a: 0.96 },
                subtext: D2D1_COLOR_F { r: 0.24, g: 0.27, b: 0.33, a: 0.92 },
                warn: D2D1_COLOR_F { r: 0.78, g: 0.42, b: 0.0, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.82, g: 0.16, b: 0.16, a: 1.0 },
            }
        } else {
            Self {
                hit_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.005 },
                hover_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.09 },
                hover_border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.13 },
                divider: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.16 },
                label: D2D1_COLOR_F { r: 0.68, g: 0.73, b: 0.80, a: 0.92 },
                text: D2D1_COLOR_F { r: 0.96, g: 0.97, b: 0.99, a: 0.98 },
                subtext: D2D1_COLOR_F { r: 0.80, g: 0.84, b: 0.90, a: 0.92 },
                warn: D2D1_COLOR_F { r: 0.98, g: 0.72, b: 0.24, a: 1.0 },
                crit: D2D1_COLOR_F { r: 0.99, g: 0.38, b: 0.38, a: 1.0 },
            }
        }
    }
}

struct Surface {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    dc_target: ID2D1DCRenderTarget,
    width_px: i32,
    height_px: i32,
    dpi: u32,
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
    fmt_label: IDWriteTextFormat,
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

            let fmt_label = create_text_format(
                &dwrite_factory,
                10.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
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
                fmt_label,
                fmt_val_right,
                fmt_sub_right,
                fmt_single_left,
                surface: None,
            })
        }
    }

    pub fn logical_size(layout: LayoutMode, show_network: bool) -> (f32, f32) {
        match (layout, show_network) {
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
        let needs_rebuild = match &self.surface {
            Some(s) => s.width_px != width_px || s.height_px != height_px || s.dpi != dpi,
            None => true,
        };
        if !needs_rebuild {
            return Ok(());
        }

        // Drop old surface before allocating new GDI resources
        self.surface = None;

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

            let dc_target = self.d2d_factory.CreateDCRenderTarget(&props)?;
            dc_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            self.surface = Some(Surface {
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
                radiusX: 6.0,
                radiusY: 6.0,
            };

            let fill_brush = rt.CreateSolidColorBrush(
                if hovered { &pal.hover_bg } else { &pal.hit_bg },
                None,
            )?;
            rt.FillRoundedRectangle(&bg_rect, &fill_brush);

            if hovered {
                let border_brush = rt.CreateSolidColorBrush(&pal.hover_border, None)?;
                rt.DrawRoundedRectangle(&bg_rect, &border_brush, 1.0, None);
            }

            let label_brush = rt.CreateSolidColorBrush(&pal.label, None)?;
            let text_brush = rt.CreateSolidColorBrush(&pal.text, None)?;
            let sub_brush = rt.CreateSolidColorBrush(&pal.subtext, None)?;
            let warn_brush = rt.CreateSolidColorBrush(&pal.warn, None)?;
            let crit_brush = rt.CreateSolidColorBrush(&pal.crit, None)?;
            let div_brush = rt.CreateSolidColorBrush(&pal.divider, None)?;

            match layout {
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

            let pt_dst = POINT {
                x: target_rect.left,
                y: target_rect.top,
            };
            let size_dst = SIZE {
                cx: width_px,
                cy: height_px,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size_dst),
                surface.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
        }

        Ok(())
    }
}

fn fmt_temp(t: Option<f32>) -> String {
    match t {
        Some(v) => format!("{:.0}°C", v.round()),
        None => "--°C".to_string(),
    }
}

fn fmt_speed(bytes_per_sec: f64) -> String {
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

unsafe fn create_text_format(
    factory: &IDWriteFactory,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = factory.CreateTextFormat(
        w!("Segoe UI Variable Text"),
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

unsafe fn draw_text(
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

#[cfg(test)]
mod tests {
    use super::fmt_speed;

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
