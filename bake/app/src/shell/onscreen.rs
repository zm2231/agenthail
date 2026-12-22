use std::cell::RefCell;

use rune::WindowHandle;

pub const MIN_SIZE: (f32, f32) = (900.0, 600.0);

pub type Frame = ((f64, f64), (f64, f64));

thread_local! {
    static MAIN: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
}

pub fn watch(window: &WindowHandle) {
    MAIN.set(Some(window.clone()));
    keep(window);
}

pub fn refit() {
    MAIN.with_borrow(|w| {
        if let Some(w) = w {
            keep(w);
        }
    });
}

fn keep(window: &WindowHandle) {
    let Some(p) = window.placement() else { return };
    if p.maximized || p.minimized || p.full_screen {
        return;
    }
    let (Some(((wx, wy), (ww, wh))), Some((ow, oh))) = (p.work_area, window.outer_size()) else { return };
    let s = p.scale.max(0.1);
    let points = |v: i32| v as f64 / s;
    let frame = ((points(p.position.0), points(p.position.1)), (ow as f64, oh as f64));
    let work = ((points(wx), points(wy)), (ww as f64 / s, wh as f64 / s));
    if let Some(((x, y), (w, h))) = inside(frame, work) {
        window.set_outer_frame((x, y), (w as f32, h as f32));
    }
}

pub fn inside(frame: Frame, work: Frame) -> Option<Frame> {
    let ((x, y), (w, h)) = frame;
    let ((wx, wy), (ww, wh)) = work;
    let (fw, fh) = (w.min(ww), h.min(wh));
    let fx = x.clamp(wx, wx + ww - fw);
    let fy = y.clamp(wy, wy + wh - fh);
    let moved = (fx - x).abs() > 0.5 || (fy - y).abs() > 0.5 || (fw - w).abs() > 0.5 || (fh - h).abs() > 0.5;
    moved.then_some(((fx, fy), (fw, fh)))
}
