//! All rectangles and tray coordinates are in signed desktop pixels.
use windows_sys::Win32::Foundation::{POINT, RECT};

const WIDTH: f32 = 390.;

pub(super) enum Anchor {
    Tray(POINT),
    Corner,
    Moved(RECT),
}

pub(super) struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

pub(super) fn fit(
    work: RECT,
    screen: RECT,
    dpi: u32,
    panel_height: f32,
    anchor: Anchor,
) -> Placement {
    let w = (work.right - work.left).max(1);
    let h = (work.bottom - work.top).max(1);
    let scale = dpi as f32 / 96.;
    let gap = ((10. * scale).round() as i32).min(w.min(h) / 4);
    let scale = scale
        .min((w - 2 * gap) as f32 / WIDTH)
        .min((h - 2 * gap) as f32 / panel_height);
    let width = ((WIDTH * scale).round() as i32).max(1);
    let height = ((panel_height * scale).round() as i32).max(1);
    let right = work.left + w - width - gap;
    let bottom = work.top + h - height - gap;
    let (x, y) = match anchor {
        Anchor::Moved(r) => (r.left, r.bottom - height),
        Anchor::Corner => (right, bottom),
        Anchor::Tray(p) => {
            // An icon in the overflow flyout can sit inside the work area.
            // Prefer a reserved edge, then the nearest edge for auto-hide.
            let edges = [
                (
                    screen.bottom > work.bottom,
                    work.bottom - p.y,
                    p.x - width / 2,
                    bottom,
                ),
                (
                    screen.top < work.top,
                    p.y - work.top,
                    p.x - width / 2,
                    work.top + gap,
                ),
                (
                    screen.right > work.right,
                    work.right - p.x,
                    right,
                    p.y - height / 2,
                ),
                (
                    screen.left < work.left,
                    p.x - work.left,
                    work.left + gap,
                    p.y - height / 2,
                ),
            ];
            let (_, _, x, y) = edges
                .into_iter()
                .min_by_key(|&(reserved, d, ..)| (!reserved, d))
                .unwrap();
            (x, y)
        }
    };
    let inset = if matches!(anchor, Anchor::Moved(_)) {
        0
    } else {
        gap
    };
    Placement {
        x: x.clamp(work.left + inset, work.left + w - width - inset),
        y: y.clamp(work.top + inset, work.top + h - height - inset),
        width,
        height,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_tracks_icon_on_a_secondary_monitor_at_150_percent() {
        let screen = RECT {
            left: -2560,
            top: -240,
            right: 0,
            bottom: 1200,
        };
        let work = RECT {
            bottom: 1128,
            ..screen
        };
        let p = fit(
            work,
            screen,
            144,
            846.,
            Anchor::Tray(POINT { x: -940, y: 1164 }),
        );
        assert_eq!((p.width, p.height), (585, 1269));
        assert_eq!(p.x + p.width / 2, -940);
        assert_eq!(p.y + p.height, 1113);
    }

    #[test]
    fn overflow_icon_uses_top_or_side_taskbar_even_near_a_corner() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let top = fit(
            RECT { top: 40, ..screen },
            screen,
            96,
            670.,
            Anchor::Tray(POINT { x: 1900, y: 140 }),
        );
        assert_eq!((top.x, top.y), (1520, 50));
        let side = fit(
            RECT { left: 72, ..screen },
            screen,
            96,
            670.,
            Anchor::Tray(POINT { x: 36, y: 460 }),
        );
        assert_eq!((side.x, side.y), (82, 125));
    }

    #[test]
    fn short_work_area_can_shrink_below_half_scale_without_clipping() {
        let work = RECT {
            left: 640,
            top: -320,
            right: 1440,
            bottom: 0,
        };
        let p = fit(work, work, 120, 846., Anchor::Corner);
        assert!(p.scale < 0.5);
        assert_eq!(p.y, -307);
        assert_eq!(p.y + p.height, -13);
        assert_eq!(p.x + p.width, 1427);
    }

    #[test]
    fn changing_pages_preserves_dragged_position_until_work_area_edge() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 900,
        };
        let current = RECT {
            left: 0,
            top: 90,
            right: 390,
            bottom: 760,
        };
        let p = fit(work, work, 96, 758., Anchor::Moved(current));
        assert_eq!((p.x, p.y), (0, 2));
        let p = fit(work, work, 96, 846., Anchor::Moved(current));
        assert_eq!((p.x, p.y), (0, 0));
    }
}
