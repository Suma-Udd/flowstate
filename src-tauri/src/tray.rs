//! The icon beside the clock. Flowstate lives here while no window is open.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

use crate::dictation::Event;
use crate::flow::Flow;
use crate::screens;

const SIZE: usize = 32;

/// A white wave in a dark green circle.
fn icon() -> Vec<u8> {
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    let mut set = |x: usize, y: usize, color: [u8; 3]| {
        let at = (y * SIZE + x) * 4;
        pixels[at..at + 3].copy_from_slice(&color);
        pixels[at + 3] = 255;
    };
    let centre = (SIZE - 1) as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            if (x as f32 - centre).hypot(y as f32 - centre) <= SIZE as f32 * 0.44 {
                set(x, y, [28, 90, 84]);
            }
        }
    }
    for x in 7..=24 {
        let wave = ((x - 7) as f32 / 17.0 * std::f32::consts::PI * 4.0).sin() * 3.0;
        let middle = (centre + wave).round() as usize;
        for y in middle - 1..=middle + 1 {
            set(x, y, [255; 3]);
        }
    }
    pixels
}

pub fn build(app: &AppHandle, flow: &Arc<Flow>) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Flowstate", true, None::<&str>)?;
    let dictation = CheckMenuItem::with_id(app, "dictation", "Dictation on/off", true, true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&dictation)
        .item(&settings)
        .separator()
        .item(&quit)
        .build()?;

    let (menu_flow, click_flow) = (flow.clone(), flow.clone());
    TrayIconBuilder::with_id("flowstate")
        .icon(Image::new_owned(icon(), SIZE as u32, SIZE as u32))
        .tooltip("Flowstate")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => screens::open(&menu_flow),
            "settings" => screens::open_page(&menu_flow, screens::SETTINGS),
            "dictation" => {
                let on = dictation.is_checked().unwrap_or(true);
                menu_flow.enabled.store(on, Ordering::Relaxed);
                if !on {
                    let _ = menu_flow.events.send(Event::Cancel);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(move |_, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                screens::open(&click_flow);
            }
        })
        .build(app)?;
    Ok(())
}
