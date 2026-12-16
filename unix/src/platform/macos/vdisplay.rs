//! The work screen: a virtual display made with CoreGraphics' private
//! CGVirtualDisplay classes, as trycua/cua's cua-driver does (MIT, Copyright
//! (c) 2025 Cua AI, Inc.). Every class and selector is checked before use so a
//! macOS release without them returns an error instead of raising.
use crate::util::*;
use objc2::{
    msg_send, msg_send_id,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Sel},
    sel,
};
use objc2_foundation::{NSArray, NSPoint, NSSize, NSString};
use std::ffi::c_void;

unsafe extern "C" {
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

pub struct VirtualDisplay {
    handle: Retained<AnyObject>,
    pub id: u32,
    pub width: u32,
    pub height: u32,
}

unsafe impl Send for VirtualDisplay {}

fn class(name: &str, sels: &[Sel]) -> R<&'static AnyClass> {
    let c = AnyClass::get(name).ok_or_else(|| fail("work_display_unavailable", format!("{name} is not available on this macOS")))?;
    match sels.iter().find(|s| !c.responds_to(**s)) {
        Some(s) => Err(fail("work_display_unavailable", format!("{name} lacks {}", s.name()))),
        None => Ok(c),
    }
}

impl VirtualDisplay {
    pub fn create(width: u32, height: u32, serial: u32) -> R<Self> {
        let descriptor_class = class(
            "CGVirtualDisplayDescriptor",
            &[sel!(setName:), sel!(setMaxPixelsWide:), sel!(setMaxPixelsHigh:), sel!(setSizeInMillimeters:), sel!(setVendorID:), sel!(setProductID:), sel!(setSerialNum:), sel!(setQueue:)],
        )?;
        let settings_class = class("CGVirtualDisplaySettings", &[sel!(setHiDPI:), sel!(setModes:)])?;
        let mode_class = class("CGVirtualDisplayMode", &[sel!(initWithWidth:height:refreshRate:)])?;
        let display_class = class("CGVirtualDisplay", &[sel!(initWithDescriptor:), sel!(applySettings:), sel!(displayID)])?;
        unsafe {
            let d: Retained<AnyObject> = msg_send_id![descriptor_class, new];
            let name = NSString::from_str("LiteCUA Work Screen");
            let queue = dispatch_get_global_queue(2, 0) as *mut AnyObject;
            let mm = NSSize::new(25.4 * width as f64 / 110.0, 25.4 * height as f64 / 110.0);
            let _: () = msg_send![&*d, setName: &*name];
            let _: () = msg_send![&*d, setMaxPixelsWide: width];
            let _: () = msg_send![&*d, setMaxPixelsHigh: height];
            let _: () = msg_send![&*d, setSizeInMillimeters: mm];
            if descriptor_class.responds_to(sel!(setWhitePoint:)) {
                let _: () = msg_send![&*d, setWhitePoint: NSPoint::new(0.3125, 0.3291)];
                let _: () = msg_send![&*d, setBluePrimary: NSPoint::new(0.1494, 0.0557)];
                let _: () = msg_send![&*d, setGreenPrimary: NSPoint::new(0.2559, 0.6983)];
                let _: () = msg_send![&*d, setRedPrimary: NSPoint::new(0.6797, 0.3203)];
            }
            let _: () = msg_send![&*d, setVendorID: 0x0505u32];
            let _: () = msg_send![&*d, setProductID: 0x5678u32];
            let _: () = msg_send![&*d, setSerialNum: serial];
            let _: () = msg_send![&*d, setQueue: queue];
            let display: Option<Retained<AnyObject>> = msg_send_id![msg_send_id![display_class, alloc], initWithDescriptor: &*d];
            let display = display.ok_or_else(|| fail("work_display_unavailable", "CGVirtualDisplay could not be created"))?;
            let settings: Retained<AnyObject> = msg_send_id![settings_class, new];
            let _: () = msg_send![&*settings, setHiDPI: 0u32];
            let mode: Retained<AnyObject> = msg_send_id![msg_send_id![mode_class, alloc], initWithWidth: width, height: height, refreshRate: 60.0f64];
            let modes = NSArray::from_vec(vec![mode]);
            let _: () = msg_send![&*settings, setModes: &*modes];
            let ok: bool = msg_send![&*display, applySettings: &*settings];
            if !ok {
                return Err(fail("work_display_unavailable", "CGVirtualDisplay refused its settings"));
            }
            let id: u32 = msg_send![&*display, displayID];
            Ok(Self { handle: display, id, width, height })
        }
    }

    pub fn bounds(&self) -> Rect {
        let b = core_graphics::display::CGDisplay::new(self.id).bounds();
        Rect { x: b.origin.x as i32, y: b.origin.y as i32, w: b.size.width as i32, h: b.size.height as i32 }
    }
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        // Releasing the CGVirtualDisplay removes the display.
        let _ = &self.handle;
    }
}
