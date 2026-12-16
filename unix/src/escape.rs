//! `lite-control watch-escape`: wait until the user presses Esc on the real
//! keyboard, then exit. Lite runs it while the agent controls the user's own
//! screen, the way its Windows build watches with a low-level keyboard hook,
//! and stops the agent when it exits. Keys the agent sends do not count.
use crate::util::*;

#[cfg(target_os = "linux")]
pub fn wait() -> R<()> {
    use std::collections::HashMap;
    use x11rb::{
        connection::Connection,
        protocol::{
            Event,
            xinput::{self, ConnectionExt as _},
            xproto::ConnectionExt as _,
        },
    };
    let x = |e: &dyn std::fmt::Display| fail("display_unavailable", e.to_string());
    let (conn, screen) = x11rb::connect(None).map_err(|e| x(&e))?;
    let root = conn.setup().roots[screen].root;
    conn.xinput_xi_query_version(2, 2)
        .map_err(|e| x(&e))?
        .reply()
        .map_err(|_| fail("xinput_unavailable", "XInput2 is not available"))?;
    // Every keycode that types Escape in the current map.
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1).map_err(|e| x(&e))?.reply().map_err(|e| x(&e))?;
    let per = map.keysyms_per_keycode.max(1) as usize;
    let escape: Vec<u32> = map
        .keysyms
        .chunks(per)
        .enumerate()
        .filter(|(_, syms)| syms.contains(&0xff1b))
        .map(|(i, _)| min as u32 + i as u32)
        .collect();
    // Raw events reach the root window whatever has a grab, and name the slave
    // device that produced them. XTEST devices are synthetic input (ours or
    // anyone's), so only real keyboards count.
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![xinput::XIEventMask::RAW_KEY_PRESS] }],
    )
    .map_err(|e| x(&e))?
    .check()
    .map_err(|e| x(&e))?;
    conn.flush().map_err(|e| x(&e))?;
    let mut synthetic: HashMap<u16, bool> = HashMap::new();
    loop {
        let ev = conn.wait_for_event().map_err(|e| x(&e))?;
        let Event::XinputRawKeyPress(k) = ev else { continue };
        if !escape.contains(&k.detail) {
            continue;
        }
        let fake = *synthetic.entry(k.sourceid).or_insert_with(|| {
            conn.xinput_xi_query_device(k.sourceid)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.infos.first().map(|i| String::from_utf8_lossy(&i.name).contains("XTEST")))
                .unwrap_or(true)
        });
        if !fake {
            return Ok(());
        }
    }
}

#[cfg(target_os = "macos")]
pub fn wait() -> R<()> {
    use std::ffi::c_void;
    type Tap = *mut c_void;
    type Callback = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> *mut c_void;
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, callback: Callback, info: *mut c_void) -> Tap;
        fn CGEventTapEnable(tap: Tap, enable: bool);
        fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
        fn CGEventGetFlags(event: *mut c_void) -> u64;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFMachPortCreateRunLoopSource(alloc: *const c_void, port: Tap, order: isize) -> *mut c_void;
        fn CFRunLoopGetCurrent() -> *mut c_void;
        fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
        fn CFRunLoopRun();
        static kCFRunLoopCommonModes: *const c_void;
    }
    const KEY_DOWN: u32 = 10;
    const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const FIELD_KEYCODE: u32 = 9; // kCGKeyboardEventKeycode
    const FIELD_AUTOREPEAT: u32 = 8; // kCGKeyboardEventAutorepeat
    const FIELD_SOURCE_PID: u32 = 41; // kCGEventSourceUnixProcessID
    const ESCAPE: i64 = 53;
    // Command, Option and Control: Cmd+Esc and friends are other shortcuts.
    const MODIFIERS: u64 = 0x0010_0000 | 0x0008_0000 | 0x0004_0000;
    static mut TAP: Tap = std::ptr::null_mut();

    unsafe extern "C" fn callback(_proxy: *mut c_void, kind: u32, event: *mut c_void, _info: *mut c_void) -> *mut c_void {
        unsafe {
            if kind == TAP_DISABLED_BY_TIMEOUT {
                CGEventTapEnable(TAP, true);
                return event;
            }
            if kind == KEY_DOWN
                && CGEventGetIntegerValueField(event, FIELD_KEYCODE) == ESCAPE
                && CGEventGetIntegerValueField(event, FIELD_AUTOREPEAT) == 0
                && CGEventGetFlags(event) & MODIFIERS == 0
            {
                // Hardware events carry no posting process; events another
                // program posted carry its pid.
                let pid = CGEventGetIntegerValueField(event, FIELD_SOURCE_PID);
                if pid == 0 {
                    println!("{}", serde_json::json!({"ok":true,"key":"escape"}));
                    std::process::exit(0);
                }
            }
            event
        }
    }
    unsafe {
        // kCGHIDEventTap, head insert, listen only, key-down events. The agent
        // posts its input straight to apps, so it never passes this tap.
        let tap = CGEventTapCreate(0, 0, 1, 1 << KEY_DOWN, callback, std::ptr::null_mut());
        if tap.is_null() {
            return Err(fail(
                "input_monitoring_denied",
                "macOS did not allow watching the keyboard. Turn on Hermes Lite in System Settings > Privacy & Security > Input Monitoring.",
            ));
        }
        TAP = tap;
        let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        CFRunLoopRun();
    }
    Err(fail("watch_ended", "The keyboard watch ended."))
}
