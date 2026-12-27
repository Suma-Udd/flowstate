//! The recording pill. Drawn by hand into a small see-through window instead
//! of a web page, so dictating needs no browser at all. The window only exists
//! while something is shown.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetMonitorInfoW,
    MonitorFromPoint, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, DT_CALCRECT, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetCursorPos, PeekMessageW, ShowWindow,
    UpdateLayeredWindow, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::mic;

#[derive(Clone, PartialEq, Debug)]
pub enum Show {
    Nothing,
    /// The shortcut is held but no sound arrives yet.
    Opening,
    Listening,
    Working,
    Problem(String),
    /// Stays until something else is shown.
    Note(String),
}

const FRAME: Duration = Duration::from_millis(16);
const MOVE: f32 = 0.18;
const PROBLEM_TIME: Duration = Duration::from_secs(4);
const WIDTH: f32 = 224.0;
const HEIGHT: f32 = 56.0;
const LIFT: f32 = 12.0;
const GAP: f32 = 80.0;
const BARS: usize = 25;

type Rgb = [f32; 3];
const BLACK: Rgb = [0.0, 0.0, 0.0];
const EDGE: Rgb = [0.17, 0.17, 0.18];
const WHITE: Rgb = [0.96, 0.96, 0.97];
const GREY: Rgb = [0.6, 0.6, 0.62];
const RED: Rgb = [1.0, 0.27, 0.23];

struct Canvas {
    width: i32,
    height: i32,
    dc: HDC,
    bitmap: HBITMAP,
    pixels: *mut u32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut pixels = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, std::ptr::null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            SelectObject(dc, bitmap);
            Some(Self {
                width,
                height,
                dc,
                bitmap,
                pixels: pixels as *mut u32,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize) }
    }

    fn blend(&mut self, x: i32, y: i32, color: Rgb, cover: f32) {
        if cover <= 0.0 || x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let at = (y * self.width + x) as usize;
        let pixel = &mut self.pixels()[at];
        let keep = 1.0 - cover;
        let mix = |shift: u32, value: f32| {
            let old = (*pixel >> shift & 0xff) as f32;
            ((old * keep + value * 255.0 * cover).round() as u32).min(255) << shift
        };
        *pixel = mix(24, 1.0) | mix(16, color[0]) | mix(8, color[1]) | mix(0, color[2]);
    }

    /// A rounded box with smooth edges; a circle when it is as wide as high.
    fn capsule(&mut self, x: f32, y: f32, width: f32, height: f32, color: Rgb, alpha: f32) {
        let radius = width.min(height) / 2.0;
        let (middle_x, middle_y) = (x + width / 2.0, y + height / 2.0);
        for row in (y.floor() as i32 - 1)..=(y + height).ceil() as i32 {
            for column in (x.floor() as i32 - 1)..=(x + width).ceil() as i32 {
                let dx = ((column as f32 + 0.5 - middle_x).abs() - (width / 2.0 - radius)).max(0.0);
                let dy = ((row as f32 + 0.5 - middle_y).abs() - (height / 2.0 - radius)).max(0.0);
                let distance = (dx * dx + dy * dy).sqrt() - radius;
                self.blend(column, row, color, (0.5 - distance).clamp(0.0, 1.0) * alpha);
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

/// White text on black, used as how much of each pixel is covered.
fn draw_text(text: &str, scale: f32) -> Option<Canvas> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    unsafe {
        let font = CreateFontW(
            -(14.0 * scale).round() as i32,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let measure = Canvas::new(1, 1)?;
        let old = SelectObject(measure.dc, font);
        let mut area = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let format = DT_LEFT | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(
            measure.dc,
            wide.as_mut_ptr(),
            wide.len() as i32,
            &mut area,
            format | DT_CALCRECT,
        );
        SelectObject(measure.dc, old);

        let canvas = Canvas::new(area.right.max(1), area.bottom.max(1))?;
        let old = SelectObject(canvas.dc, font);
        SetBkMode(canvas.dc, TRANSPARENT as i32);
        SetTextColor(canvas.dc, 0x00ff_ffff);
        DrawTextW(
            canvas.dc,
            wide.as_mut_ptr(),
            wide.len() as i32,
            &mut area,
            format | DT_VCENTER,
        );
        SelectObject(canvas.dc, old);
        DeleteObject(font);
        Some(canvas)
    }
}

struct Window {
    handle: HWND,
    canvas: Canvas,
    label: Option<Canvas>,
    scale: f32,
    x: i32,
    y: i32,
}

impl Window {
    /// Bottom centre of the screen the mouse is on, above the taskbar.
    fn new(text: Option<&str>) -> Option<Self> {
        unsafe {
            let mut cursor = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            let (mut dpi, mut dpi_y) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            let scale = dpi as f32 / 96.0;

            let label = text.and_then(|text| draw_text(text, scale));
            let body = label.as_ref().map_or(WIDTH * scale, |label| {
                (label.width as f32 + 60.0 * scale).max(WIDTH * scale)
            });
            let area = info.rcWork;
            let width = (body.ceil() as i32 + 2).min(area.right - area.left);
            let height = ((HEIGHT + LIFT) * scale).ceil() as i32 + 2;
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let handle = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                width,
                height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if handle.is_null() {
                return None;
            }
            let window = Self {
                handle,
                canvas: Canvas::new(width, height)?,
                label,
                scale,
                x: (area.left + area.right - width) / 2,
                y: area.bottom - (GAP * scale) as i32 - height,
            };
            ShowWindow(handle, SW_SHOWNOACTIVATE);
            Some(window)
        }
    }

    /// `shown` goes from 0 (gone) to 1 (fully there).
    fn draw(&mut self, show: &Show, shown: f32, time: f32, levels: &[f32; BARS]) {
        let s = self.scale;
        let ease = 1.0 - (1.0 - shown).powi(3);
        let top = 1.0 + (1.0 - ease) * LIFT * s;
        let (width, height) = (self.canvas.width as f32 - 2.0, HEIGHT * s);
        let middle = top + height / 2.0;
        self.canvas.pixels().fill(0);
        self.canvas.capsule(1.0, top, width, height, EDGE, 1.0);
        self.canvas
            .capsule(1.0 + s, top + s, width - 2.0 * s, height - 2.0 * s, BLACK, 1.0);

        let dot = |canvas: &mut Canvas, x: f32, size: f32, color: Rgb, alpha: f32| {
            canvas.capsule(
                1.0 + (x - size / 2.0) * s,
                middle - size / 2.0 * s,
                size * s,
                size * s,
                color,
                alpha,
            );
        };
        match show {
            Show::Opening => dot(&mut self.canvas, 24.0, 8.0, GREY, 0.6),
            Show::Listening => {
                let pulse = 0.75 + 0.25 * (time * 4.0).cos();
                dot(&mut self.canvas, 24.0, 8.0, RED, pulse);
                for (index, level) in levels.iter().enumerate() {
                    let bar = (3.0 + 21.0 * level) * s;
                    let x = 1.0 + (44.0 + index as f32 * 6.4) * s;
                    self.canvas
                        .capsule(x, middle - bar / 2.0, 3.0 * s, bar, WHITE, 1.0);
                }
            }
            Show::Working => {
                for index in 0..3 {
                    let wave = 0.5 + 0.5 * (time * 6.0 - index as f32 * 0.9).sin();
                    let x = width / s / 2.0 + (index as f32 - 1.0) * 14.0;
                    dot(&mut self.canvas, x, 6.0, WHITE, 0.25 + 0.75 * wave);
                }
            }
            Show::Problem(_) | Show::Note(_) => dot(&mut self.canvas, 24.0, 8.0, RED, 1.0),
            Show::Nothing => {}
        }
        if let Some(label) = &mut self.label {
            let (columns, rows) = (label.width, label.height);
            let left = 1 + (40.0 * s) as i32;
            let up = (middle - rows as f32 / 2.0) as i32;
            let cover = label.pixels().to_vec();
            for row in 0..rows {
                for column in 0..columns {
                    let value = (cover[(row * columns + column) as usize] & 0xff) as f32 / 255.0;
                    self.canvas.blend(left + column, up + row, WHITE, value);
                }
            }
        }

        let place = POINT { x: self.x, y: self.y };
        let size = SIZE {
            cx: self.canvas.width,
            cy: self.canvas.height,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (ease * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                self.handle,
                std::ptr::null_mut(),
                &place,
                &size,
                self.canvas.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.handle) };
    }
}

fn label(show: &Show) -> Option<&str> {
    match show {
        Show::Problem(text) | Show::Note(text) => Some(text),
        _ => None,
    }
}

pub fn run(shows: Receiver<Show>) {
    // Nothing on screen: wait without any timer, so it costs nothing.
    while let Ok(first) = shows.recv() {
        if first == Show::Nothing {
            continue;
        }
        let Some(mut window) = Window::new(label(&first)) else {
            continue;
        };
        let mut show = first;
        let mut since = Instant::now();
        let mut shown = 0.0f32;
        let mut leaving = false;
        let mut levels = [0.0f32; BARS];
        let started = Instant::now();
        let mut frame = 0u32;
        loop {
            match shows.recv_timeout(FRAME) {
                Ok(Show::Nothing) => leaving = true,
                Ok(next) => {
                    if label(&next) != label(&show) {
                        if let Some(fresh) = Window::new(label(&next)) {
                            window = fresh;
                        }
                    }
                    (show, since, leaving) = (next, Instant::now(), false);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if matches!(show, Show::Problem(_)) && since.elapsed() > PROBLEM_TIME {
                leaving = true;
            }
            let step = FRAME.as_secs_f32() / MOVE;
            shown = if leaving { shown - step } else { shown + step }.clamp(0.0, 1.0);
            if leaving && shown == 0.0 {
                break;
            }
            frame += 1;
            if frame.is_multiple_of(3) {
                levels.rotate_left(1);
                levels[BARS - 1] = f32::from_bits(mic::LEVEL.load(Ordering::Relaxed));
            }
            window.draw(&show, shown, started.elapsed().as_secs_f32(), &levels);
        }
    }
}
