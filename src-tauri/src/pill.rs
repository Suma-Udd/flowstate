//! The recording pill. Drawn by hand into a small see-through window instead
//! of a web page, so dictating needs no browser at all. The window only exists
//! while something is shown.
//!
//! Sizes and colours follow `src/renderer/styles/tokens.css`. The pill is
//! black in both themes, so it always looks like the same object.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Once;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AddFontMemResourceEx, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetMonitorInfoW, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CALCRECT, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, FW_NORMAL, HBITMAP, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetCursorPos, PeekMessageW, ShowWindow, SystemParametersInfoW,
    UpdateLayeredWindow, MSG, PM_REMOVE, SPI_GETCLIENTAREAANIMATION, SW_SHOWNOACTIVATE, ULW_ALPHA, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::mic;
use crate::system::wide;

#[derive(Clone, PartialEq, Debug)]
pub enum Show {
    Nothing,
    /// The shortcut is held but no sound arrives yet.
    Arming,
    Listening,
    Working,
    Pasted,
    Problem(String),
}

const FRAME: Duration = Duration::from_micros(16_600);
const ENTER: f32 = 0.525;
const LEAVE: f32 = 0.18;
const POP: f32 = 0.35;

/// The window. The pill is smaller; the rest is room for it to come up from.
const WINDOW: (f32, f32) = (440.0, 112.0);
const BELOW: f32 = 16.0;
const HEIGHT: f32 = 60.0;
const PADDING: f32 = 25.0;
const GAP: f32 = 15.0;
const ABOVE_TASKBAR: f32 = 80.0;
const RISE: f32 = 64.0;
const START_SIZE: f32 = 0.6;

const DOT: f32 = 9.0;
const LOAD_DOT: f32 = 7.0;
const LOAD_GAP: f32 = 6.0;
const ICON: f32 = 22.0;
const TIME_WIDTH: f32 = 52.0;

const BARS: usize = 28;
const BAR: f32 = 3.0;
const BAR_HEIGHT: f32 = 28.0;
const WAVE: f32 = (BARS * 2 - 1) as f32 * BAR;
/// A silent bar is still a bar: a quiet line, not an empty pill.
const FLOOR: f32 = 0.06;
const SMOOTH: f32 = 0.038;
const SLOT: f32 = 0.016;

type Rgb = [f32; 3];
const BLACK: Rgb = [0.0, 0.0, 0.0];
const EDGE: Rgb = rgb(0x37, 0x37, 0x3b);
const WHITE: Rgb = rgb(0xf5, 0xf5, 0xf7);
const GREY: Rgb = rgb(0x5a, 0x5a, 0x5e);
const RED: Rgb = rgb(0xff, 0x3b, 0x30);
const DANGER: Rgb = rgb(0xff, 0x45, 0x3a);

const fn rgb(red: u8, green: u8, blue: u8) -> Rgb {
    [red as f32 / 255.0, green as f32 / 255.0, blue as f32 / 255.0]
}

type Line = [f32; 4];
const CHECK: &[Line] = &[[5.0, 13.0, 9.0, 17.0], [9.0, 17.0, 19.0, 7.0]];
const ALERT: &[Line] = &[
    [12.0, 4.0, 2.0, 20.0],
    [2.0, 20.0, 22.0, 20.0],
    [22.0, 20.0, 12.0, 4.0],
    [12.0, 10.0, 12.0, 15.0],
    [12.0, 18.0, 12.01, 18.0],
];

const TEXT_FONT: &str = "Flowstate Text";
const DOTS_FONT: &str = "Flowstate Dots";

pub fn load_fonts() -> bool {
    static LOADED: Once = Once::new();
    let mut found = true;
    LOADED.call_once(|| {
        for font in [
            &include_bytes!("../fonts/pill-text.ttf")[..],
            &include_bytes!("../fonts/pill-dots.ttf")[..],
        ] {
            let mut count = 0;
            let handle = unsafe {
                AddFontMemResourceEx(font.as_ptr().cast(), font.len() as u32, std::ptr::null(), &raw mut count)
            };
            found &= !handle.is_null() && count > 0;
        }
    });
    found
}

/// Quick at first, then it settles.
fn ease(part: f32) -> f32 {
    if part >= 1.0 { 1.0 } else { 1.0 - 2f32.powf(-10.0 * part) }
}

/// There and back, once every two `half` seconds.
fn swing(time: f32, half: f32) -> f32 {
    0.5 - 0.5 * (time / half * std::f32::consts::PI).cos()
}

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
            Some(Self { width, height, dc, bitmap, pixels: pixels as *mut u32 })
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
        let mix = |shift: u32, value: f32| {
            let old = (*pixel >> shift & 0xff) as f32;
            ((old * (1.0 - cover) + value * 255.0 * cover).round() as u32).min(255) << shift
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

    /// Lines with round ends, drawn in a box of 24 by 24 that is `size` big.
    fn icon(&mut self, lines: &[Line], x: f32, y: f32, size: f32, color: Rgb, alpha: f32) {
        let unit = size / 24.0;
        for row in y.floor() as i32..=(y + size).ceil() as i32 {
            for column in x.floor() as i32..=(x + size).ceil() as i32 {
                let (px, py) = ((column as f32 + 0.5 - x) / unit, (row as f32 + 0.5 - y) / unit);
                let distance = lines
                    .iter()
                    .map(|[ax, ay, bx, by]| {
                        let (dx, dy) = (bx - ax, by - ay);
                        let along = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                        (px - ax - along * dx).hypot(py - ay - along * dy)
                    })
                    .fold(f32::MAX, f32::min);
                self.blend(column, row, color, (0.5 - (distance - 1.0) * unit).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    fn text(&mut self, text: &Text, x: f32, middle: f32, color: Rgb, alpha: f32) {
        let (left, top) = (x.round() as i32, (middle - text.height as f32 / 2.0).round() as i32);
        for (index, cover) in text.cover.iter().enumerate() {
            let (row, column) = (index as i32 / text.width, index as i32 % text.width);
            self.blend(left + column, top + row, color, f32::from(*cover) / 255.0 * alpha);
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

/// How much of each pixel a line of text covers.
#[derive(Clone)]
struct Text {
    width: i32,
    height: i32,
    cover: Vec<u8>,
}

impl Text {
    fn new(text: &str, face: &str, size: f32, widest: f32) -> Option<Self> {
        let mut letters: Vec<u16> = text.encode_utf16().collect();
        let face = wide(face);
        let format = DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
        unsafe {
            let font = CreateFontW(
                -size.round() as i32,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                face.as_ptr(),
            );
            let mut write = |canvas: &Canvas, area: &mut RECT, format| {
                let old = SelectObject(canvas.dc, font);
                SetBkMode(canvas.dc, TRANSPARENT as i32);
                SetTextColor(canvas.dc, 0x00ff_ffff);
                DrawTextW(canvas.dc, letters.as_mut_ptr(), letters.len() as i32, area, format);
                SelectObject(canvas.dc, old);
            };
            let mut area = RECT { left: 0, top: 0, right: widest as i32, bottom: 0 };
            write(&Canvas::new(1, 1)?, &mut area, format | DT_CALCRECT);
            area.right = area.right.min(widest as i32);
            let mut canvas = Canvas::new(area.right.max(1), area.bottom.max(1))?;
            write(&canvas, &mut area, format);
            DeleteObject(font);
            let cover = canvas.pixels().iter().map(|pixel| *pixel as u8).collect();
            Some(Self { width: canvas.width, height: canvas.height, cover })
        }
    }
}

/// The last half second of the voice, one bar for every 16 ms.
struct Wave {
    bars: [f32; BARS],
    level: f32,
    rest: f32,
}

impl Wave {
    fn new() -> Self {
        Self { bars: [FLOOR; BARS], level: FLOOR, rest: 0.0 }
    }

    fn advance(&mut self, seconds: f32, loudness: f32, calm: bool) {
        // Loudness is not linear: this lifts normal talking off the floor.
        let target = FLOOR + (1.0 - FLOOR) * loudness.clamp(0.0, 1.0).powf(0.65);
        self.level += (target - self.level) * if calm { 1.0 } else { 1.0 - (-seconds / SMOOTH).exp() };
        self.rest += seconds.min(0.1);
        while self.rest >= SLOT {
            self.rest -= SLOT;
            self.bars.rotate_left(1);
            self.bars[BARS - 1] = self.level;
        }
    }
}

struct Window {
    handle: HWND,
    /// The pill as it looks at full size, and what is really on screen.
    drawing: Canvas,
    screen: Canvas,
    label: Option<Text>,
    clock: Option<(u64, Text)>,
    scale: f32,
    x: i32,
    y: i32,
}

impl Window {
    /// Bottom centre of the screen the mouse is on, above the taskbar.
    fn new() -> Option<Self> {
        load_fonts();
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
            let (width, height) = ((WINDOW.0 * scale) as i32, (WINDOW.1 * scale) as i32);
            let (drawing, screen) = (Canvas::new(width, height)?, Canvas::new(width, height)?);
            let area = info.rcWork;
            let (x, y) = (
                (area.left + area.right - width) / 2,
                area.bottom - ((ABOVE_TASKBAR - BELOW) * scale) as i32 - height,
            );
            let class = wide("STATIC");
            let handle = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                x,
                y,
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
            ShowWindow(handle, SW_SHOWNOACTIVATE);
            Some(Self { handle, drawing, screen, label: None, clock: None, scale, x, y })
        }
    }

    fn set_label(&mut self, show: &Show) {
        let text = match show {
            Show::Arming => "Get ready",
            Show::Working => "Cleaning up",
            Show::Pasted => "Pasted",
            Show::Problem(reason) => reason,
            Show::Listening | Show::Nothing => {
                self.label = None;
                return;
            }
        };
        let widest = WINDOW.0 - 2.0 * (BELOW + PADDING) - ICON - GAP;
        self.label = Text::new(text, TEXT_FONT, 15.0 * self.scale, widest * self.scale);
    }

    fn set_clock(&mut self, seconds: u64) {
        if self.clock.as_ref().is_none_or(|(shown, _)| *shown != seconds) {
            let text = format!("{}:{:02}", seconds / 60, seconds % 60);
            self.clock = Text::new(&text, DOTS_FONT, 22.0 * self.scale, 200.0 * self.scale).map(|text| (seconds, text));
        }
    }

    /// The pill at its full size, in the middle of the drawing. `age` is how
    /// long this state has been on, in seconds.
    fn draw_pill(&mut self, show: &Show, age: f32, wave: &Wave, calm: bool) {
        let s = self.scale;
        let time_width = self.clock.as_ref().map_or(0.0, |(_, text)| text.width as f32 / s).max(TIME_WIDTH);
        let label_width = self.label.as_ref().map_or(0.0, |text| text.width as f32 / s);
        let content = match show {
            Show::Listening => DOT + GAP + WAVE + GAP + time_width,
            Show::Working => 3.0 * LOAD_DOT + 2.0 * LOAD_GAP + GAP + label_width,
            Show::Pasted | Show::Problem(_) => ICON + GAP + label_width,
            Show::Arming | Show::Nothing => DOT + GAP + label_width,
        };
        let width = content + 2.0 * PADDING;
        let left = ((WINDOW.0 - width) / 2.0 * s).round();
        let top = ((WINDOW.1 - BELOW - HEIGHT) * s).round();
        let middle = top + HEIGHT * s / 2.0;
        let edge = s.round().max(1.0);
        // A part that appears pops in.
        let pop = if calm { 1.0 } else { ease(age / POP) };
        let grow = 0.8 + 0.2 * pop;

        let canvas = &mut self.drawing;
        canvas.pixels().fill(0);
        canvas.capsule(left, top, width * s, HEIGHT * s, EDGE, 1.0);
        canvas.capsule(left + edge, top + edge, width * s - 2.0 * edge, HEIGHT * s - 2.0 * edge, BLACK, 1.0);

        let mut dot = |x: f32, size: f32, color: Rgb, alpha: f32| {
            let size = size * s;
            canvas.capsule(left + x * s - size / 2.0, middle - size / 2.0, size, size, color, alpha * pop);
        };
        let start = PADDING;
        let text_at = match show {
            Show::Arming | Show::Nothing => {
                dot(start + DOT / 2.0, DOT * grow, GREY, 1.0);
                start + DOT + GAP
            }
            Show::Listening => {
                let beat = if calm { 0.0 } else { swing(age, 0.98) };
                dot(start + DOT / 2.0, DOT * grow * (1.0 + 0.35 * beat), RED, 1.0 - 0.45 * beat);
                for (index, level) in wave.bars.iter().enumerate() {
                    let height = BAR_HEIGHT * s * level;
                    let x = left + (start + DOT + GAP + index as f32 * 2.0 * BAR) * s;
                    canvas.capsule(x, middle - height / 2.0, BAR * s, height, WHITE, pop);
                }
                if let Some((_, text)) = &self.clock {
                    let right = left + (width - PADDING) * s;
                    canvas.text(text, right - text.width as f32, middle, WHITE, pop);
                }
                return;
            }
            Show::Working => {
                for index in 0..3 {
                    let late = age - index as f32 * 0.15;
                    let part = if calm || late < 0.0 { 1.0 } else { swing(late, 0.525) };
                    let x = start + LOAD_DOT / 2.0 + index as f32 * (LOAD_DOT + LOAD_GAP);
                    dot(x, LOAD_DOT * (0.6 + 0.4 * part), WHITE, 0.2 + 0.8 * part);
                }
                start + 3.0 * LOAD_DOT + 2.0 * LOAD_GAP + GAP
            }
            Show::Pasted | Show::Problem(_) => {
                let (lines, color) = if *show == Show::Pasted { (CHECK, WHITE) } else { (ALERT, DANGER) };
                let size = ICON * grow * s;
                let x = left + (start + ICON / 2.0) * s - size / 2.0;
                canvas.icon(lines, x, middle - size / 2.0, size, color, pop);
                start + ICON + GAP
            }
        };
        if let Some(text) = &self.label {
            canvas.text(text, left + text_at * s, middle, WHITE, pop);
        }
    }

    /// Puts the drawing on screen. `there` goes from 0 (gone) to 1.
    fn present(&mut self, there: f32, opacity: f32) {
        let size = START_SIZE + (1.0 - START_SIZE) * there;
        let drop = (1.0 - there) * RISE * self.scale;
        let (width, height) = (self.drawing.width, self.drawing.height);
        let source = self.drawing.pixels().to_vec();
        if size > 0.999 {
            self.screen.pixels().copy_from_slice(&source);
        } else {
            // Made smaller around the middle of the pill, then moved down.
            let (cx, cy) = (width as f32 / 2.0, height as f32 - (BELOW + HEIGHT / 2.0) * self.scale);
            let at = |x: i32, y: i32| {
                if x < 0 || y < 0 || x >= width || y >= height { 0 } else { source[(y * width + x) as usize] }
            };
            for (index, pixel) in self.screen.pixels().iter_mut().enumerate() {
                let (column, row) = (index as i32 % width, index as i32 / width);
                let x = (column as f32 + 0.5 - cx) / size + cx - 0.5;
                let y = (row as f32 + 0.5 - drop - cy) / size + cy - 0.5;
                let (left, top) = (x.floor(), y.floor());
                let (part_x, part_y) = (x - left, y - top);
                let (left, top) = (left as i32, top as i32);
                let corners = [at(left, top), at(left + 1, top), at(left, top + 1), at(left + 1, top + 1)];
                if corners == [0; 4] {
                    *pixel = 0;
                    continue;
                }
                let weights = [
                    (1.0 - part_x) * (1.0 - part_y),
                    part_x * (1.0 - part_y),
                    (1.0 - part_x) * part_y,
                    part_x * part_y,
                ];
                *pixel = [0, 8, 16, 24].into_iter().fold(0, |all, shift| {
                    let value: f32 =
                        corners.iter().zip(weights).map(|(c, weight)| (c >> shift & 0xff) as f32 * weight).sum();
                    all | (value.round() as u32).min(255) << shift
                });
            }
        }

        let place = POINT { x: self.x, y: self.y };
        let size = SIZE { cx: width, cy: height };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (opacity * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                self.handle,
                std::ptr::null_mut(),
                &place,
                &size,
                self.screen.dc,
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

/// Windows' own switch for "show animations" is off.
fn wants_calm() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on == 0
}

pub fn run(shows: Receiver<Show>) {
    // Nothing on screen: wait without any timer, so it costs nothing.
    while let Ok(first) = shows.recv() {
        if first != Show::Nothing {
            if let Some(window) = Window::new() {
                play(window, first, &shows);
            }
        }
    }
}

/// Until the pill has gone again.
fn play(mut window: Window, mut show: Show, shows: &Receiver<Show>) {
    let calm = wants_calm();
    let mut wave = Wave::new();
    let mut since = Instant::now();
    let mut last = since;
    let mut leaving = false;
    // How far in the pill is, and where it was when it began to move.
    let (mut there, mut from, mut moved) = (0.0f32, 0.0f32, since);
    window.set_label(&show);
    loop {
        let now = Instant::now();
        let took = (now - last).as_secs_f32();
        last = now;
        loop {
            match shows.try_recv() {
                Ok(Show::Nothing) => {
                    if !leaving {
                        (leaving, from, moved) = (true, there, now);
                    }
                }
                Ok(next) => {
                    if leaving {
                        (leaving, from, moved) = (false, there, now);
                    }
                    if next != show {
                        (show, since) = (next, now);
                        wave = Wave::new();
                        window.set_label(&show);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        let time = (now - moved).as_secs_f32();
        let part = if calm { 1.0 } else { ease(time / if leaving { LEAVE } else { ENTER }) };
        there = if leaving { from * (1.0 - part) } else { from + (1.0 - from) * part };
        if leaving && (part >= 1.0 || there < 0.01) {
            return;
        }
        let age = (now - since).as_secs_f32();
        if show == Show::Listening {
            wave.advance(took, mic::level(), calm);
            window.set_clock(age as u64);
        }
        window.draw_pill(&show, age, &wave, calm);
        // It is solid well before it stops moving.
        window.present(there, if leaving { there } else { (there * 1.5).min(1.0) });
        std::thread::sleep(FRAME.saturating_sub(now.elapsed()));
    }
}
