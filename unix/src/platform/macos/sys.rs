//! Accessibility, SkyLight and window-list calls.
//!
//! The background input recipe follows trycua/cua's cua-driver (MIT,
//! Copyright (c) 2025 Cua AI, Inc.): events are posted to the app's process
//! with SkyLight's SLEventPostToPid and the public CGEventPostToPid, carry the
//! window-local point and the window number, and a keyboard event carries an
//! authentication message where macOS 15 offers one.
#![allow(non_upper_case_globals, non_snake_case, clippy::missing_safety_doc)]
use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    dictionary::CFDictionary,
    number::CFNumber,
    string::{CFString, CFStringRef},
};
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use std::{
    ffi::{c_char, c_int, c_void},
    sync::OnceLock,
};

pub type AXUIElementRef = *const c_void;
pub type AXError = i32;
pub const kAXErrorSuccess: AXError = 0;
pub const kAXErrorAPIDisabled: AXError = -25211;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: c_int) -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(e: AXUIElementRef, attr: CFStringRef, out: *mut CFTypeRef) -> AXError;
    fn AXUIElementSetAttributeValue(e: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXUIElementIsAttributeSettable(e: AXUIElementRef, attr: CFStringRef, out: *mut u8) -> AXError;
    fn AXUIElementPerformAction(e: AXUIElementRef, action: CFStringRef) -> AXError;
    fn AXUIElementCopyActionNames(e: AXUIElementRef, out: *mut CFArrayRef) -> AXError;
    fn AXUIElementSetMessagingTimeout(e: AXUIElementRef, seconds: f32) -> AXError;
    fn AXValueGetValue(v: CFTypeRef, kind: u32, out: *mut c_void) -> u8;
    fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
    fn AXIsProcessTrusted() -> u8;
}

const kAXValueCGPointType: u32 = 1;
const kAXValueCGSizeType: u32 = 2;

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// An Accessibility element, released on drop.
#[derive(Clone)]
pub struct Ax(pub CFType);

unsafe impl Send for Ax {}

impl Ax {
    pub fn app(pid: u32) -> Option<Ax> {
        let r = unsafe { AXUIElementCreateApplication(pid as c_int) };
        if r.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(r, 1.5) };
        Some(Ax(unsafe { CFType::wrap_under_create_rule(r) }))
    }
    fn ptr(&self) -> AXUIElementRef {
        self.0.as_CFTypeRef()
    }
    pub fn attr(&self, name: &str) -> Result<CFType, AXError> {
        let mut out: CFTypeRef = std::ptr::null();
        let key = CFString::new(name);
        let e = unsafe { AXUIElementCopyAttributeValue(self.ptr(), key.as_concrete_TypeRef(), &mut out) };
        if e != kAXErrorSuccess || out.is_null() {
            return Err(e);
        }
        Ok(unsafe { CFType::wrap_under_create_rule(out) })
    }
    pub fn string(&self, name: &str) -> Option<String> {
        self.attr(name).ok()?.downcast::<CFString>().map(|s| s.to_string()).filter(|s| !s.is_empty())
    }
    pub fn element(&self, name: &str) -> Option<Ax> {
        self.attr(name).ok().map(Ax)
    }
    pub fn elements(&self, name: &str) -> Vec<Ax> {
        let Ok(v) = self.attr(name) else { return vec![] };
        let Some(arr) = v.downcast::<CFArray>() else { return vec![] };
        arr.iter()
            .filter(|p| !p.is_null())
            .map(|p| Ax(unsafe { CFType::wrap_under_get_rule(*p) }))
            .collect()
    }
    pub fn point(&self, name: &str) -> Option<CGPoint> {
        let v = self.attr(name).ok()?;
        let mut p = CGPoint::new(0., 0.);
        (unsafe { AXValueGetValue(v.as_CFTypeRef(), kAXValueCGPointType, &mut p as *mut _ as *mut c_void) } != 0).then_some(p)
    }
    pub fn size(&self, name: &str) -> Option<CGSize> {
        let v = self.attr(name).ok()?;
        let mut s = CGSize::new(0., 0.);
        (unsafe { AXValueGetValue(v.as_CFTypeRef(), kAXValueCGSizeType, &mut s as *mut _ as *mut c_void) } != 0).then_some(s)
    }
    pub fn frame(&self) -> Option<CGRect> {
        Some(CGRect::new(&self.point("AXPosition")?, &self.size("AXSize")?))
    }
    pub fn set(&self, name: &str, value: &CFType) -> AXError {
        let key = CFString::new(name);
        unsafe { AXUIElementSetAttributeValue(self.ptr(), key.as_concrete_TypeRef(), value.as_CFTypeRef()) }
    }
    pub fn set_point(&self, name: &str, p: CGPoint) -> AXError {
        let v = unsafe { AXValueCreate(kAXValueCGPointType, &p as *const _ as *const c_void) };
        if v.is_null() {
            return -1;
        }
        let v = unsafe { CFType::wrap_under_create_rule(v) };
        self.set(name, &v)
    }
    pub fn set_size(&self, name: &str, s: CGSize) -> AXError {
        let v = unsafe { AXValueCreate(kAXValueCGSizeType, &s as *const _ as *const c_void) };
        if v.is_null() {
            return -1;
        }
        let v = unsafe { CFType::wrap_under_create_rule(v) };
        self.set(name, &v)
    }
    pub fn settable(&self, name: &str) -> bool {
        let key = CFString::new(name);
        let mut b = 0u8;
        unsafe { AXUIElementIsAttributeSettable(self.ptr(), key.as_concrete_TypeRef(), &mut b) == kAXErrorSuccess && b != 0 }
    }
    pub fn perform(&self, action: &str) -> AXError {
        let key = CFString::new(action);
        unsafe { AXUIElementPerformAction(self.ptr(), key.as_concrete_TypeRef()) }
    }
    pub fn actions(&self) -> Vec<String> {
        let mut out: CFArrayRef = std::ptr::null();
        if unsafe { AXUIElementCopyActionNames(self.ptr(), &mut out) } != kAXErrorSuccess || out.is_null() {
            return vec![];
        }
        let arr: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(out) };
        arr.iter().map(|s| s.to_string()).collect()
    }
    /// The CGWindowID of a window element.
    pub fn window_id(&self) -> Option<u32> {
        type F = unsafe extern "C" fn(AXUIElementRef, *mut u32) -> AXError;
        static SYM: OnceLock<Option<F>> = OnceLock::new();
        let f = (*SYM.get_or_init(|| sym(b"_AXUIElementGetWindow\0").map(|p| unsafe { std::mem::transmute::<*mut c_void, F>(p) })))?;
        let mut id = 0u32;
        (unsafe { f(self.ptr(), &mut id) } == kAXErrorSuccess && id != 0).then_some(id)
    }
}

pub fn cf_bool(b: bool) -> CFType {
    if b { CFBoolean::true_value().as_CFType() } else { CFBoolean::false_value().as_CFType() }
}

pub fn cf_string(s: &str) -> CFType {
    CFString::new(s).as_CFType()
}

/// Find an app's window element by CGWindowID.
pub fn ax_window(pid: u32, id: u32) -> Option<Ax> {
    Ax::app(pid)?.elements("AXWindows").into_iter().find(|w| w.window_id() == Some(id))
}

// ── SkyLight ──────────────────────────────────────────────────────────────

fn sym(name: &[u8]) -> Option<*mut c_void> {
    static LOADED: OnceLock<()> = OnceLock::new();
    LOADED.get_or_init(|| unsafe {
        for p in [
            c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
            c"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices",
        ] {
            libc::dlopen(p.as_ptr(), libc::RTLD_LAZY | libc::RTLD_GLOBAL);
        }
    });
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr() as *const c_char) };
    (!p.is_null()).then_some(p)
}

macro_rules! spi {
    ($name:ident, $sym:literal, $ty:ty) => {
        fn $name() -> Option<$ty> {
            static SYM: OnceLock<Option<$ty>> = OnceLock::new();
            *SYM.get_or_init(|| sym($sym).map(|p| unsafe { std::mem::transmute_copy::<*mut c_void, $ty>(&p) }))
        }
    };
}

spi!(post_to_pid_fn, b"SLEventPostToPid\0", unsafe extern "C" fn(c_int, *mut c_void));
spi!(set_window_location_fn, b"CGEventSetWindowLocation\0", unsafe extern "C" fn(*mut c_void, f64, f64));
spi!(set_int_field_fn, b"SLEventSetIntegerValueField\0", unsafe extern "C" fn(*mut c_void, u32, i64));
spi!(set_auth_fn, b"SLEventSetAuthenticationMessage\0", unsafe extern "C" fn(*mut c_void, *mut c_void));

pub fn skylight() -> bool {
    post_to_pid_fn().is_some()
}

pub unsafe fn set_window_location(ev: *mut c_void, x: f64, y: f64) {
    if let Some(f) = set_window_location_fn() {
        unsafe { f(ev, x, y) }
    }
}

pub unsafe fn set_field(ev: *mut c_void, field: u32, value: i64) {
    if let Some(f) = set_int_field_fn() {
        unsafe { f(ev, field, value) }
    } else {
        unsafe extern "C" {
            fn CGEventSetIntegerValueField(e: *mut c_void, field: u32, value: i64);
        }
        unsafe { CGEventSetIntegerValueField(ev, field, value) }
    }
}

/// Attach SkyLight's authentication message (macOS 15+) so Chromium-class
/// apps accept a keyboard event posted to their process.
unsafe fn attach_auth(ev: *mut c_void, pid: c_int) {
    use objc2::runtime::{AnyClass, AnyObject};
    let Some(set_auth) = set_auth_fn() else { return };
    let Some(cls) = AnyClass::get("SLSEventAuthenticationMessage") else { return };
    let sel = objc2::sel!(messageWithEventRecord:pid:version:);
    if !cls.responds_to(sel) {
        return;
    }
    // __CGEvent is {CFRuntimeBase, uint32_t, SLSEventRecord *}.
    let mut record: *mut c_void = std::ptr::null_mut();
    for off in [24usize, 32, 16] {
        let p = unsafe { std::ptr::read_unaligned((ev as *const u8).add(off).cast::<*mut c_void>()) };
        if !p.is_null() {
            record = p;
            break;
        }
    }
    if record.is_null() {
        return;
    }
    let msg: *mut AnyObject = unsafe { objc2::msg_send![cls, messageWithEventRecord: record, pid: pid, version: 0u32] };
    if !msg.is_null() {
        unsafe { set_auth(ev, msg as *mut c_void) };
    }
}

/// Post to a process through SkyLight and the public route.
pub unsafe fn post(ev: &core_graphics::event::CGEvent, pid: u32, keyboard: bool) {
    use foreign_types::ForeignType;
    let ptr = ev.as_ptr() as *mut c_void;
    if let Some(f) = post_to_pid_fn() {
        if keyboard {
            unsafe { attach_auth(ptr, pid as c_int) };
            unsafe { f(pid as c_int, ptr) };
            return;
        }
        unsafe { f(pid as c_int, ptr) };
    }
    ev.post_to_pid(pid as libc::pid_t);
}

// ── Window list ───────────────────────────────────────────────────────────

pub struct CgWindow {
    pub id: u32,
    pub pid: u32,
    pub owner: String,
    pub title: String,
    pub bounds: CGRect,
    pub layer: i64,
    pub on_screen: bool,
}

fn dict_get(d: &CFDictionary<CFString, CFType>, k: &'static str) -> Option<CFType> {
    d.find(CFString::from_static_string(k)).map(|v| (*v).clone())
}

pub fn window_list() -> Vec<CgWindow> {
    use core_graphics::window::*;
    let Some(arr) = copy_window_info(kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID) else { return vec![] };
    let mut out = vec![];
    for p in arr.iter() {
        let d: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(*p as _) };
        let num = |k: &'static str| dict_get(&d, k).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
        let s = |k: &'static str| dict_get(&d, k).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        let bounds = dict_get(&d, "kCGWindowBounds")
            .and_then(|v| v.downcast::<CFDictionary>())
            .and_then(|b| CGRect::from_dict_representation(&b));
        let on = dict_get(&d, "kCGWindowIsOnscreen").and_then(|v| v.downcast::<CFBoolean>()).map(bool::from).unwrap_or(false);
        let (Some(id), Some(pid), Some(bounds)) = (num("kCGWindowNumber"), num("kCGWindowOwnerPID"), bounds) else { continue };
        out.push(CgWindow {
            id: id as u32,
            pid: pid as u32,
            owner: s("kCGWindowOwnerName"),
            title: s("kCGWindowName"),
            bounds,
            layer: num("kCGWindowLayer").unwrap_or(0),
            on_screen: on,
        });
    }
    out
}
