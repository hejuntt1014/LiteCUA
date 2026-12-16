//! Screen and window pictures through ScreenCaptureKit (macOS 14+), with the
//! older CGWindowList call where SCScreenshotManager is missing.
use crate::{img::Image, util::*};
use block2::RcBlock;
use core_graphics::image::CGImage;
use foreign_types::ForeignType;
use objc2::{
    msg_send, msg_send_id,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSArray, NSRect};
use std::{
    ffi::c_void,
    sync::{OnceLock, mpsc},
    time::Duration,
};

struct Sendable(*mut c_void);
unsafe impl Send for Sendable {}

fn load() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| unsafe {
        !libc::dlopen(c"/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit".as_ptr(), libc::RTLD_LAZY).is_null()
    })
}

fn class(name: &str) -> Option<&'static AnyClass> {
    load().then(|| AnyClass::get(name)).flatten()
}

pub fn available() -> bool {
    class("SCScreenshotManager").is_some()
}

unsafe extern "C" {
    fn CFRetain(p: *const c_void) -> *const c_void;
    fn CFRelease(p: *const c_void);
}

/// The current shareable content (windows and displays).
fn content() -> R<Retained<AnyObject>> {
    let cls = class("SCShareableContent").ok_or_else(|| err("screen_recording_denied"))?;
    let (tx, rx) = mpsc::channel::<Result<Sendable, String>>();
    let block = RcBlock::new(move |c: *mut AnyObject, e: *mut AnyObject| {
        if c.is_null() {
            let msg = if e.is_null() { String::new() } else { unsafe { describe(e) } };
            let _ = tx.send(Err(msg));
        } else {
            unsafe { CFRetain(c as *const c_void) };
            let _ = tx.send(Ok(Sendable(c as *mut c_void)));
        }
    });
    unsafe {
        let _: () = msg_send![cls, getShareableContentExcludingDesktopWindows: true, onScreenWindowsOnly: false, completionHandler: &*block];
    }
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(p)) => unsafe { Retained::from_raw(p.0 as *mut AnyObject) }.ok_or_else(|| err("screen_recording_denied")),
        Ok(Err(m)) => Err(fail("screen_recording_denied", format!("{} {}", text(&err("screen_recording_denied"), "message"), m))),
        Err(_) => Err(fail("capture_timeout", "ScreenCaptureKit did not answer")),
    }
}

unsafe fn describe(e: *mut AnyObject) -> String {
    let d: Option<Retained<objc2_foundation::NSString>> = unsafe { msg_send_id![e, localizedDescription] };
    d.map(|s| s.to_string()).unwrap_or_default()
}

fn find(list: &NSArray<AnyObject>, sel_id: impl Fn(&AnyObject) -> u32, id: u32) -> Option<Retained<AnyObject>> {
    let n: usize = unsafe { msg_send![list, count] };
    (0..n).find_map(|i| {
        let o: Option<Retained<AnyObject>> = unsafe { msg_send_id![list, objectAtIndex: i] };
        o.filter(|o| sel_id(o) == id)
    })
}

fn shot(filter: &AnyObject, width_pts: f64, height_pts: f64) -> R<Image> {
    let mgr = class("SCScreenshotManager").ok_or_else(|| fail("capture_unavailable", "ScreenCaptureKit needs macOS 14"))?;
    let cfg_cls = class("SCStreamConfiguration").ok_or_else(|| err("capture_unavailable"))?;
    unsafe {
        let scale: f64 = if filter.class().responds_to(objc2::sel!(pointPixelScale)) {
            let s: f32 = msg_send![filter, pointPixelScale];
            s as f64
        } else {
            2.0
        };
        let cfg: Retained<AnyObject> = msg_send_id![cfg_cls, new];
        let _: () = msg_send![&*cfg, setWidth: (width_pts * scale).round().max(1.) as usize];
        let _: () = msg_send![&*cfg, setHeight: (height_pts * scale).round().max(1.) as usize];
        let _: () = msg_send![&*cfg, setShowsCursor: false];
        if cfg.class().responds_to(objc2::sel!(setIgnoreShadowsSingleWindow:)) {
            let _: () = msg_send![&*cfg, setIgnoreShadowsSingleWindow: true];
        }
        let (tx, rx) = mpsc::channel::<Result<Sendable, String>>();
        let block = RcBlock::new(move |img: *const c_void, e: *mut AnyObject| {
            if img.is_null() {
                let _ = tx.send(Err(if e.is_null() { String::new() } else { describe(e) }));
            } else {
                CFRetain(img);
                let _ = tx.send(Ok(Sendable(img as *mut c_void)));
            }
        });
        let _: () = msg_send![mgr, captureImageWithFilter: filter, configuration: &*cfg, completionHandler: &*block];
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(p)) => Ok(from_cgimage(CGImage::from_ptr(p.0 as *mut _))),
            Ok(Err(m)) => Err(fail("capture_failed", m)),
            Err(_) => Err(fail("capture_timeout", "ScreenCaptureKit did not answer")),
        }
    }
}

pub fn from_cgimage(img: CGImage) -> Image {
    let data = img.data();
    Image::from_bgrx(img.width() as u32, img.height() as u32, img.bytes_per_row(), data.bytes())
}

pub fn window(id: u32, width_pts: f64, height_pts: f64) -> R<Image> {
    if !available() {
        return legacy_window(id);
    }
    let c = content()?;
    let windows: Retained<NSArray<AnyObject>> = unsafe { msg_send_id![&*c, windows] };
    let w = find(&windows, |o| unsafe { msg_send![o, windowID] }, id).ok_or_else(|| err("target_changed"))?;
    let fcls = class("SCContentFilter").ok_or_else(|| err("capture_unavailable"))?;
    let filter: Retained<AnyObject> = unsafe { msg_send_id![msg_send_id![fcls, alloc], initWithDesktopIndependentWindow: &*w] };
    shot(&filter, width_pts, height_pts)
}

pub fn display(id: u32, width_pts: f64, height_pts: f64) -> R<Image> {
    if !available() {
        return legacy_display(id);
    }
    let c = content()?;
    let displays: Retained<NSArray<AnyObject>> = unsafe { msg_send_id![&*c, displays] };
    let d = find(&displays, |o| unsafe { msg_send![o, displayID] }, id).ok_or_else(|| err("work_display_unavailable"))?;
    let fcls = class("SCContentFilter").ok_or_else(|| err("capture_unavailable"))?;
    let none: Retained<NSArray<AnyObject>> = NSArray::new();
    let filter: Retained<AnyObject> = unsafe { msg_send_id![msg_send_id![fcls, alloc], initWithDisplay: &*d, excludingWindows: &*none] };
    let _ = NSRect::ZERO;
    shot(&filter, width_pts, height_pts)
}

// macOS 13 and earlier.
fn legacy_window(id: u32) -> R<Image> {
    type F = unsafe extern "C" fn(core_graphics::geometry::CGRect, u32, u32, u32) -> *mut c_void;
    let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr()) };
    if f.is_null() {
        return Err(err("capture_unavailable"));
    }
    let f: F = unsafe { std::mem::transmute(f) };
    let null = core_graphics::geometry::CGRect::new(&core_graphics::geometry::CGPoint::new(f64::INFINITY, f64::INFINITY), &core_graphics::geometry::CGSize::new(0., 0.));
    // kCGWindowListOptionIncludingWindow, kCGWindowImageBoundsIgnoreFraming
    let p = unsafe { f(null, 1 << 3, id, 1 << 0) };
    if p.is_null() {
        return Err(err("screen_recording_denied"));
    }
    Ok(from_cgimage(unsafe { CGImage::from_ptr(p as *mut _) }))
}

fn legacy_display(id: u32) -> R<Image> {
    type F = unsafe extern "C" fn(u32) -> *mut c_void;
    let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGDisplayCreateImage".as_ptr()) };
    if f.is_null() {
        return Err(err("capture_unavailable"));
    }
    let f: F = unsafe { std::mem::transmute(f) };
    let p = unsafe { f(id) };
    if p.is_null() {
        return Err(err("screen_recording_denied"));
    }
    Ok(from_cgimage(unsafe { CGImage::from_ptr(p as *mut _) }))
}

#[allow(dead_code)]
fn release(p: *const c_void) {
    unsafe { CFRelease(p) }
}
