//! Where the window opens. A saved place is only used while enough of the
//! title bar would be on a screen to drag it.

use serde_json::{json, Value};

pub const MIN_WIDTH: i64 = 900;
pub const MIN_HEIGHT: i64 = 640;
const WIDTH: i64 = 1280;
const HEIGHT: i64 = 800;
const MIN_VISIBLE_WIDTH: i64 = 120;
const MIN_VISIBLE_HEIGHT: i64 = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[derive(Debug, PartialEq)]
pub struct Bounds {
    pub width: i64,
    pub height: i64,
    /// `None` means in the middle of the screen.
    pub place: Option<(i64, i64)>,
    pub maximised: bool,
}

/// `None` when nothing of the window would be on this screen.
fn visible(window: Area, screen: Area) -> Option<i64> {
    let width = (window.x + window.width).min(screen.x + screen.width) - window.x.max(screen.x);
    let height = (window.y + window.height).min(screen.y + screen.height) - window.y.max(screen.y);
    (width >= MIN_VISIBLE_WIDTH && height >= MIN_VISIBLE_HEIGHT).then(|| width * height)
}

pub fn restore(saved: &Value, screens: &[Area]) -> Bounds {
    let number = |name: &str| saved[name].as_f64().map(|value| value.round() as i64);
    let maximised = saved["maximised"] == true;
    let (width, height) = match (number("width"), number("height")) {
        (Some(width), Some(height)) if width > 0 && height > 0 => (width.max(MIN_WIDTH), height.max(MIN_HEIGHT)),
        _ => {
            return Bounds { width: WIDTH, height: HEIGHT, place: None, maximised: false };
        }
    };
    let centred = Bounds { width, height, place: None, maximised };
    let (Some(x), Some(y)) = (number("x"), number("y")) else {
        return centred;
    };
    let window = Area { x, y, width, height };
    let Some((_, screen)) = screens
        .iter()
        .filter_map(|screen| visible(window, *screen).map(|size| (size, screen)))
        .max_by_key(|(size, _)| *size)
    else {
        return centred;
    };
    let width = width.min(screen.width).max(MIN_WIDTH);
    let height = height.min(screen.height).max(MIN_HEIGHT);
    let within = |at: i64, from: i64, room: i64| at.max(from).min(from + room.max(0));
    Bounds {
        width,
        height,
        place: Some((
            within(x, screen.x, screen.width - width),
            within(y, screen.y, screen.height - height),
        )),
        maximised,
    }
}

/// `normal` is the size without maximising, or there would be nothing to go
/// back to.
pub fn save(normal: Area, maximised: bool) -> Value {
    json!({
        "x": normal.x,
        "y": normal.y,
        "width": normal.width,
        "height": normal.height,
        "maximised": maximised,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { x: 0, y: 0, width: 1920, height: 1040 };

    #[test]
    fn starts_in_the_middle() {
        for saved in [Value::Null, json!({ "width": "900", "height": 700 }), json!({ "width": -4, "height": 700 })] {
            assert_eq!(restore(&saved, &[SCREEN]), Bounds { width: 1280, height: 800, place: None, maximised: false });
        }
    }

    #[test]
    fn comes_back_where_it_was() {
        let area = Area { x: 100, y: 50, width: 1000, height: 700 };
        let back = restore(&save(area, true), &[SCREEN]);
        assert_eq!(back, Bounds { width: 1000, height: 700, place: Some((100, 50)), maximised: true });
    }

    #[test]
    fn never_opens_where_nobody_can_reach_it() {
        let gone = Area { x: 2500, y: 100, width: 1000, height: 700 };
        assert_eq!(restore(&save(gone, false), &[SCREEN]).place, None);
        let edge = Area { x: 1700, y: -20, width: 1000, height: 400 };
        let back = restore(&save(edge, false), &[SCREEN]);
        assert_eq!((back.height, back.place), (640, Some((920, 0))));
        let small = Area { x: 0, y: 0, width: 800, height: 600 };
        let back = restore(&save(gone, false), &[small, Area { x: 2400, ..small }]);
        assert_eq!((back.width, back.place), (900, Some((2400, 0))));
    }
}
