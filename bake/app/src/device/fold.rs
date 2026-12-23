use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::thread::LocalKey;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::NSRect;
use rune::{DisplayFeature, DisplayFeatureOcclusion, DisplayFeatureOrientation, DisplayFeatureState};

const ACTIVE_ONLY: usize = 0;
const INCLUDE_INACTIVE: usize = 1;
const FLEXIBLE_SIZE: usize = 1 << 1 | 1 << 4;

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static WATCHING_SETTINGS: Cell<bool> = const { Cell::new(false) };
    static WATCHING_CALL: Cell<bool> = const { Cell::new(false) };
    static FOUND: RefCell<Vec<(*const AnyObject, Vec<DisplayFeature>)>> = const { RefCell::new(Vec::new()) };
}

pub fn watch() {
    add(&WATCHING, page);
}

pub fn watch_settings() {
    add(&WATCHING_SETTINGS, super::over::settings_view);
}

pub fn watch_call() {
    add(&WATCHING_CALL, super::over::call_view);
}

fn add(watching: &'static LocalKey<Cell<bool>>, page: fn() -> Option<Retained<AnyObject>>) {
    if watching.get() {
        return;
    }
    if AnyClass::get(c"UIViewReservedRegionKind").is_none() {
        watching.set(true);
        return;
    }
    let Some(page) = page() else { return };
    watching.set(true);
    unsafe {
        let bounds: NSRect = msg_send![&*page, bounds];
        let made: *mut AnyObject = msg_send![view_class(), alloc];
        let Some(watcher): Option<Retained<AnyObject>> = Retained::from_raw(msg_send![made, initWithFrame: bounds]) else { return };
        let _: () = msg_send![&*watcher, setUserInteractionEnabled: false];
        let _: () = msg_send![&*watcher, setAutoresizingMask: FLEXIBLE_SIZE];
        let _: () = msg_send![&*page, addSubview: &*watcher];
    }
}

pub(super) fn page() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![&*controller()?, view] }
}

pub(super) fn controller() -> Option<Retained<AnyObject>> {
    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(UIApplication), sharedApplication];
        let windows: Option<Retained<AnyObject>> = msg_send![&*app?, windows];
        let window: Option<Retained<AnyObject>> = msg_send![&*windows?, firstObject];
        msg_send![&*window?, rootViewController]
    }
}

fn view_class() -> &'static AnyClass {
    let name = c"AgenthailFoldWatcher";
    AnyClass::get(name).unwrap_or_else(|| {
        let mut made = ClassBuilder::new(name, class!(UIView)).expect("the fold watcher is registered once");
        unsafe {
            made.add_method(sel!(layoutSubviews), layout as unsafe extern "C-unwind" fn(_, _));
            made.add_method(sel!(tellFold), tell as unsafe extern "C-unwind" fn(_, _));
        }
        made.register()
    })
}

/// UIKit lays this view out again when a reserved region changes, because it reads them here.
unsafe extern "C-unwind" fn layout(this: &AnyObject, _: Sel) {
    let found = unsafe {
        let _: () = msg_send![super(this, class!(UIView)), layoutSubviews];
        folds(this)
    };
    let at: *const AnyObject = this;
    let changed = FOUND.with_borrow_mut(|all| match all.iter_mut().find(|(view, _)| *view == at) {
        Some((_, kept)) => std::mem::replace(kept, found.clone()) != found,
        None => {
            all.push((at, found.clone()));
            !found.is_empty()
        }
    });
    if changed {
        let none: Option<&AnyObject> = None;
        let _: () = unsafe { msg_send![this, performSelector: sel!(tellFold), withObject: none, afterDelay: 0.0f64] };
    }
}

unsafe extern "C-unwind" fn tell(this: &AnyObject, _: Sel) {
    let page: *mut c_void = unsafe {
        let page: *mut AnyObject = msg_send![this, superview];
        page.cast()
    };
    let at: *const AnyObject = this;
    let found = FOUND.with_borrow(|all| all.iter().find(|(view, _)| *view == at).map(|(_, found)| found.clone())).unwrap_or_default();
    unsafe { rune::ios::set_display_features(page, &found) };
}

unsafe fn folds(view: &AnyObject) -> Vec<DisplayFeature> {
    #[cfg(debug_assertions)]
    if let Ok(preview) = std::env::var(rune::DISPLAY_FEATURES_ENV)
        && !preview.is_empty()
    {
        return DisplayFeature::parse_env(&preview);
    }
    let Some(kinds) = AnyClass::get(c"UIViewReservedRegionKind") else { return Vec::new() };
    unsafe {
        let divided = regions(view, msg_send![kinds, divisionRegionKind], INCLUDE_INACTIVE).into_iter().map(|(bounds, active)| feature(bounds, active));
        let covered = regions(view, msg_send![kinds, occlusionRegionKind], ACTIVE_ONLY).into_iter().map(|(bounds, _)| feature(bounds, false).with_occlusion(DisplayFeatureOcclusion::Full));
        divided.chain(covered).collect()
    }
}

unsafe fn regions(view: &AnyObject, kind: Option<Retained<AnyObject>>, options: usize) -> Vec<([f32; 4], bool)> {
    let Some(kind) = kind else { return Vec::new() };
    unsafe {
        let regions: Option<Retained<AnyObject>> = msg_send![view, reservedRegionsOfKind: &*kind, options: options];
        let Some(regions) = regions else { return Vec::new() };
        let count: usize = msg_send![&*regions, count];
        (0..count)
            .map(|i| {
                let region: Retained<AnyObject> = msg_send![&*regions, objectAtIndex: i];
                let frame: NSRect = msg_send![&*region, frame];
                let active: bool = msg_send![&*region, isActive];
                ([frame.origin.x as f32, frame.origin.y as f32, frame.size.width as f32, frame.size.height as f32], active)
            })
            .collect()
    }
}

fn feature(bounds: [f32; 4], active: bool) -> DisplayFeature {
    let way = if bounds[3] >= bounds[2] { DisplayFeatureOrientation::Vertical } else { DisplayFeatureOrientation::Horizontal };
    DisplayFeature::fold(bounds, way, if active { DisplayFeatureState::HalfOpened } else { DisplayFeatureState::Flat }).with_occlusion(DisplayFeatureOcclusion::None)
}
