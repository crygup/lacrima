use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{GetClientRect, HTCAPTION, HTCLIENT, WM_NCDESTROY, WM_NCHITTEST},
    },
};

pub const CONTROL_WIDTH: f32 = 39.0;
pub const CONTROL_HEIGHT: f32 = 31.0;
pub const CONTROL_INSET: f32 = 6.0;
pub const RESIZE_MARGIN: f32 = 5.0;
const CAPTION_BOTTOM: f32 = CONTROL_INSET + CONTROL_HEIGHT;

pub const DEFAULT_SIZE: [f32; 2] = [1060., 650.];
pub const MIN_SIZE: [f32; 2] = [740., 450.];

pub fn zoom_preview(ctx: &eframe::egui::Context) {
    use eframe::egui::{self, Key, vec2};
    let id = egui::Id::new("zoom preview");
    let (now, key) = ctx.input(|i| (i.time, i.modifiers.command &&
        [Key::Plus, Key::Equals, Key::Minus, Key::Num0].iter().any(|k| i.key_pressed(*k))));
    if key {
        ctx.data_mut(|d| d.insert_temp(id, now));
        ctx.request_repaint();
        return; // egui applies the new scale on the next frame.
    }
    let Some(start) = ctx.data(|d| d.get_temp::<f64>(id)) else { return };
    let left = 1.5 - (now - start);
    if left <= 0. {
        ctx.data_mut(|d| d.remove::<f64>(id));
        return;
    }
    let p = crate::palette(ctx);
    let opacity = (left / 0.25).min(1.) as f32;
    let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
    let center = ctx.content_rect().right_top() - vec2(65., -55.);
    let rect = egui::Rect::from_center_size(center, vec2(78., 32.));
    paint.rect_filled(rect, 6, p.panel.gamma_multiply(opacity));
    paint.rect_stroke(rect, 6, egui::Stroke::new(1.0_f32, p.line.gamma_multiply(opacity)), egui::StrokeKind::Inside);
    paint.text(center, egui::Align2::CENTER_CENTER, format!("{:.0}%", ctx.zoom_factor() * 100.),
        egui::FontId::proportional(16.), p.text.gamma_multiply(opacity));
    ctx.request_repaint_after_secs((left - 0.25).max(0.016) as f32);
}

// eframe applies saved bounds before this hook. A minimized window can
// supply a tiny client size even when the viewport has a minimum.
pub fn restore(v: eframe::egui::ViewportBuilder) -> eframe::egui::ViewportBuilder {
    use eframe::egui::{vec2, Vec2};
    use windows_sys::Win32::UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN}};
    let size = v.inner_size.unwrap_or_default();
    let valid = size.is_finite() && size.x >= MIN_SIZE[0] && size.y >= MIN_SIZE[1]
        && !(size == Vec2::from(MIN_SIZE) && v.position.is_some_and(|p| p.x == 0. && p.y == 0.));
    if valid && v.position.is_some_and(|p| p.is_finite()) {
        return v;
    }
    let screen = unsafe {
        vec2(GetSystemMetrics(SM_CXSCREEN) as f32, GetSystemMetrics(SM_CYSCREEN) as f32)
            * (96. / GetDpiForSystem().max(96) as f32)
    };
    let size = if valid { size } else { DEFAULT_SIZE.into() };
    let size = size.min(screen).max(MIN_SIZE.into());
    let pos = ((screen - size) * 0.5).max(Vec2::ZERO);
    v.with_inner_size(size).with_position([pos.x, pos.y])
}

pub fn install(window: &impl HasWindowHandle) -> crate::vpk::Result<()> {
    let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
        return Err("lacrima requires a Windows window.".into());
    };
    // eframe creates the app on the thread that owns this window.
    if unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(hit_test), 0, 0) } == 0 {
        return Err(io::Error::other("Windows could not set up the window header.").into());
    }
    Ok(())
}

fn is_caption(x: f32, y: f32, width: f32) -> bool {
    (RESIZE_MARGIN..CAPTION_BOTTOM).contains(&y)
        && (RESIZE_MARGIN..width - CONTROL_INSET - 3.0 * CONTROL_WIDTH).contains(&x)
}

unsafe extern "system" fn hit_test(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // Keep Windows in charge of moving, snapping, and restoring the window.
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(hit_test), id);
        }
        let default = DefSubclassProc(hwnd, message, wparam, lparam);
        if message != WM_NCHITTEST || default != HTCLIENT as LRESULT {
            return default;
        }

        let mut cursor = POINT {
            x: lparam as i16 as i32,
            y: (lparam >> 16) as i16 as i32,
        };
        let mut client = RECT::default();
        if ScreenToClient(hwnd, &mut cursor) == 0 || GetClientRect(hwnd, &mut client) == 0 {
            return default;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        if is_caption(
            cursor.x as f32 / scale,
            cursor.y as f32 / scale,
            client.right as f32 / scale,
        ) {
            HTCAPTION as LRESULT
        } else {
            default
        }
    }
}
