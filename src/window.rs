use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
        MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
        ScreenToClient,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClientRect, GetWindowPlacement, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
            HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsIconic, IsZoomed,
            SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SetWindowPlacement, WINDOWPLACEMENT, WM_NCDESTROY,
            WM_NCHITTEST, WPF_RESTORETOMAXIMIZED,
        },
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

pub struct NativeWindow(HWND);

const PLACEMENT_KEY: &str = "lacrima_window_placement";
thread_local! { static UI_ZOOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) }; }

pub fn set_ui_zoom(zoom: f32) {
    UI_ZOOM.set(zoom);
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Placement {
    display: String,
    // Position relative to the monitor work area, and normal size, in units of 96 DPI.
    bounds: [f32; 4],
    maximized: bool,
}

struct Display {
    name: String,
    bounds: RECT,
    work: RECT,
    scale: f32,
}

fn display(monitor: HMONITOR) -> Option<Display> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) } == 0 {
        return None;
    }
    let name_end = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let (mut dpi_x, mut dpi_y) = (96, 96);
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    Some(Display {
        name: String::from_utf16_lossy(&info.szDevice[..name_end]),
        bounds: info.monitorInfo.rcMonitor,
        work: info.monitorInfo.rcWork,
        scale: dpi_x.max(96) as f32 / 96.,
    })
}

fn screens() -> Vec<Display> {
    unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        if let Some(screen) = display(m) {
            unsafe { (&mut *(data as *mut Vec<Display>)).push(screen) };
        }
        1
    }
    let mut screens = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut screens as *mut _ as LPARAM,
        )
    };
    screens
}

fn normal_bounds(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut pos = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    (unsafe { GetWindowPlacement(hwnd, &mut pos) } != 0).then_some(pos)
}

impl NativeWindow {
    fn placement(&self) -> Option<Placement> {
        let screen = display(unsafe { MonitorFromWindow(self.0, MONITOR_DEFAULTTONEAREST) })?;
        let pos = normal_bounds(self.0)?;
        // WINDOWPLACEMENT uses workspace coordinates. Its origin excludes any top/left taskbar.
        let r = pos.rcNormalPosition;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        Some(Placement {
            display: screen.name,
            bounds: [
                (r.left - screen.bounds.left) as f32,
                (r.top - screen.bounds.top) as f32,
                (r.right - r.left) as f32,
                (r.bottom - r.top) as f32,
            ]
            .map(|v| v / screen.scale),
            maximized: pos.showCmd == SW_SHOWMAXIMIZED as u32
                || (unsafe { IsIconic(self.0) } != 0 && pos.flags & WPF_RESTORETOMAXIMIZED != 0),
        })
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if let Some(placement) = self.placement() {
            eframe::set_value(storage, PLACEMENT_KEY, &placement);
        }
    }

    fn restore(&self, saved: &Placement) {
        if !saved.bounds.iter().all(|v| v.is_finite())
            || saved.bounds[2] <= 0.
            || saved.bounds[3] <= 0.
        {
            return;
        }
        let found = screens().into_iter().find(|s| s.name == saved.display);
        let missing = found.is_none();
        let Some(screen) = found.or_else(|| {
            display(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })
        }) else {
            return;
        };
        let Some(mut pos) = normal_bounds(self.0) else {
            return;
        };
        let [x, y, w, h] = saved.bounds.map(|v| (v * screen.scale).round() as i32);
        let width = screen.work.right - screen.work.left;
        let height = screen.work.bottom - screen.work.top;
        let w = w.clamp(1, width);
        let h = h.clamp(1, height);
        // Allow a window to straddle displays while keeping its title bar on its own screen.
        let left = if missing {
            (width - w) / 2
        } else {
            x.clamp(-w / 2 + 1, width - w / 2)
        };
        let top = if missing {
            (height - h) / 2
        } else {
            y.clamp(0, (height - 48).max(0))
        };
        let left = left + screen.bounds.left;
        let top = top + screen.bounds.top;
        pos.rcNormalPosition = RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        pos.showCmd = if saved.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        } as u32;
        pos.flags = 0;
        unsafe { SetWindowPlacement(self.0, &pos) };
    }
}

// Older versions saved absolute pixels and a logical size. Select the screen with the
// largest intersection, including the candidate screen's DPI when converting that size.
#[derive(serde::Deserialize)]
struct LegacyPlacement {
    outer_position_pixels: Option<eframe::egui::Pos2>,
    inner_size_points: Option<eframe::egui::Vec2>,
    maximized: bool,
}

impl LegacyPlacement {
    fn migrate(self, zoom: f32) -> Option<Placement> {
        let pos = self.outer_position_pixels?;
        let size = self.inner_size_points? * zoom;
        if !pos.is_finite()
            || !size.is_finite()
            || size.x < MIN_SIZE[0]
            || size.y < MIN_SIZE[1]
            || (pos.x == 0. && pos.y == 0. && size == MIN_SIZE.into())
        {
            return None;
        }
        let screen = screens()
            .into_iter()
            .filter_map(|screen| {
                let r = screen.bounds;
                let w =
                    (pos.x + size.x * screen.scale).min(r.right as f32) - pos.x.max(r.left as f32);
                let h =
                    (pos.y + size.y * screen.scale).min(r.bottom as f32) - pos.y.max(r.top as f32);
                (w > 0. && h > 0.).then_some((w * h, screen))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        let mut bounds = [
            (pos.x - screen.work.left as f32) / screen.scale,
            (pos.y - screen.work.top as f32) / screen.scale,
            size.x,
            size.y,
        ];
        if self.maximized {
            // eframe did not save a maximized window's normal bounds.
            let [w, h] = DEFAULT_SIZE;
            bounds = [
                ((screen.work.right - screen.work.left) as f32 / screen.scale - w) / 2.,
                ((screen.work.bottom - screen.work.top) as f32 / screen.scale - h) / 2.,
                w,
                h,
            ];
        }
        Some(Placement {
            display: screen.name,
            bounds,
            maximized: self.maximized,
        })
    }
}

pub fn install(creation: &eframe::CreationContext<'_>) -> crate::vpk::Result<NativeWindow> {
    let RawWindowHandle::Win32(handle) = creation.window_handle()?.as_raw() else {
        return Err("lacrima requires a Windows window.".into());
    };
    let hwnd = handle.hwnd.get() as HWND;
    if unsafe { SetWindowSubclass(hwnd, Some(hit_test), 0, 0) } == 0 {
        return Err(io::Error::other("Windows could not set up the window header.").into());
    }
    let native = NativeWindow(hwnd);
    if let Some(storage) = creation.storage {
        let saved = eframe::get_value(storage, PLACEMENT_KEY).or_else(|| {
            eframe::get_value::<LegacyPlacement>(storage, "window")?
                .migrate(creation.egui_ctx.zoom_factor())
        });
        if let Some(saved) = saved {
            native.restore(&saved);
        }
    }
    Ok(native)
}

fn region(x: f32, y: f32, width: f32, height: f32, zoom: f32, maximized: bool) -> u32 {
    if !maximized {
        let margin = RESIZE_MARGIN;
        match (
            x < margin,
            x >= width - margin,
            y < margin,
            y >= height - margin,
        ) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, true, _, _) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => (),
        }
    }
    if y < CAPTION_BOTTOM * zoom && x < width - (CONTROL_INSET + 3. * CONTROL_WIDTH) * zoom {
        HTCAPTION
    } else {
        HTCLIENT
    }
}

unsafe extern "system" fn hit_test(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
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
        let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
        region(
            cursor.x as f32 / dpi,
            cursor.y as f32 / dpi,
            client.right as f32 / dpi,
            client.bottom as f32 / dpi,
            UI_ZOOM.get(),
            IsZoomed(hwnd) != 0,
        ) as LRESULT
    }
}
