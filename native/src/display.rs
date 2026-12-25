use super::*;
use windows_sys::Win32::Devices::{DeviceAndDriverInstallation::*, Display::*};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
pub const KEY: &str = r"SOFTWARE\HermesDesktopLite\WorkDisplay";
pub const CURRENT: &str = "9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066";
pub const LEGACY: &str = "F93E7CE3D640C83C419B1B72D2C83B2D8E34D83E8B7BA11F3328A40D2DA82FA4";
pub fn registration() -> Option<String> {
    let reg = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(KEY).ok()?;
    let digest: String = reg.get_value("Package").ok()?;
    if !matches!(digest.as_str(), CURRENT | LEGACY) {
        return None;
    }
    reg.get_value("Instance").ok()
}
/// Read the driver bound to the registered device. The downloaded package and the
/// core executable can have different versions from the installed driver.
#[cfg(not(litedisplay))]
pub fn installed_driver_version(instance: &str) -> Option<String> {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let device = machine.open_subkey(format!(r"SYSTEM\CurrentControlSet\Enum\{instance}")).ok()?;
    let key: String = device.get_value("Driver").ok()?;
    let driver = machine.open_subkey(format!(r"SYSTEM\CurrentControlSet\Control\Class\{key}")).ok()?;
    let version: String = driver.get_value("DriverVersion").ok()?;
    (!version.is_empty() && version.len() <= 64 && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(version)
}
#[derive(Clone)]
pub struct Screen {
    pub name: String,
    pub b: Rect,
    pub area: Rect,
    pub primary: bool,
}
impl Screen {
    pub fn data(&self, ours: &str) -> V {
        json!({"id":self.name,"primary":self.primary,"owned_virtual":self.name==ours,"bounds":self.b.json(),"working_area":self.area.json()})
    }
}
fn name(b: &[u16]) -> String {
    string(b).trim_start_matches(r"\\.\").to_owned()
}
unsafe fn screen(m: HMONITOR) -> Screen {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of_val(&mi) as _;
    GetMonitorInfoW(m, &mut mi.monitorInfo);
    Screen {
        name: name(&mi.szDevice),
        b: mi.monitorInfo.rcMonitor.into(),
        area: mi.monitorInfo.rcWork.into(),
        primary: mi.monitorInfo.dwFlags & 1 != 0,
    }
}
pub fn at(h: H) -> String {
    unsafe { screen(MonitorFromWindow(h as HWND, MONITOR_DEFAULTTONEAREST)).name }
}
pub fn dpi(r: Rect) -> u32 {
    let (mut x, mut y) = (96, 96);
    let p = POINT { x: r.x + r.w / 2, y: r.y + r.h / 2 };
    unsafe { GetDpiForMonitor(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    x
}
// Someone else's window is on the work screen. The host application's own notices
// follow the pointer there and must not keep the screen from opening or closing.
#[cfg(not(litedisplay))]
fn occupies(h: H) -> bool {
    let shown = unsafe { IsIconic(h as HWND) == 0 };
    let host = env::var("LITE_CONTROL_PARENT").ok().and_then(|p| p.parse().ok());
    shown && !title(h).is_empty() && host != Some(pid(h))
}
/// Turn off a work screen whose worker died, if nothing of the user's is on it.
#[cfg(not(litedisplay))]
pub fn sweep() {
    let Some(id) = registration() else { return };
    let Some(name) = query(2).unwrap_or_default().0.iter().find(|p| ours(p, &id)).map(gdi) else {
        return;
    };
    if !windows().iter().any(|&h| at(h) == name && occupies(h)) {
        let _ = close();
    }
}
#[cfg(litedisplay)]
pub fn sweep() {}
pub fn screens() -> Vec<Screen> {
    unsafe {
        unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> i32 {
            (*(l as *mut Vec<Screen>)).push(screen(m));
            1
        }
        let mut v = vec![];
        EnumDisplayMonitors(null_mut(), null(), Some(add), &mut v as *mut _ as _);
        v
    }
}
type Path = DISPLAYCONFIG_PATH_INFO;
type Mode = DISPLAYCONFIG_MODE_INFO;
fn query(f: u32) -> R<(Vec<Path>, Vec<Mode>)> {
    unsafe {
        for _ in 0..5 {
            let (mut n, mut k) = (0, 0);
            let rc = GetDisplayConfigBufferSizes(f, &mut n, &mut k);
            if rc != 0 {
                return Err(sys(io::Error::from_raw_os_error(rc as _)));
            }
            let mut p = vec![Path::default(); n as usize];
            let mut m = vec![Mode::default(); k as usize];
            let rc = QueryDisplayConfig(
                f,
                &mut n,
                p.as_mut_ptr(),
                &mut k,
                m.as_mut_ptr(),
                null_mut(),
            );
            if rc == 122 {
                continue;
            }
            if rc != 0 {
                return Err(sys(io::Error::from_raw_os_error(rc as _)));
            }
            p.truncate(n as _);
            m.truncate(k as _);
            return Ok((p, m));
        }
        Err(err("topology_busy"))
    }
}
fn header<T>(kind: i32, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}
fn gdi(p: &Path) -> String {
    unsafe {
        let mut d = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        d.header =
            header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(1, p.sourceInfo.adapterId, p.sourceInfo.id);
        if DisplayConfigGetDeviceInfo(&mut d.header) != 0 {
            return String::new();
        }
        name(&d.viewGdiDeviceName)
    }
}
fn device(b: &[u16]) -> String {
    let s = string(b);
    let Some(s) = s.get(4..) else {
        return String::new();
    };
    s.split('#').take(3).collect::<Vec<_>>().join("\\")
}
fn ours(p: &Path, id: &str) -> bool {
    unsafe {
        if id.is_empty() {
            return false;
        }
        let t = p.targetInfo;
        let mut d = DISPLAYCONFIG_ADAPTER_NAME::default();
        d.header = header::<DISPLAYCONFIG_ADAPTER_NAME>(4, t.adapterId, 0);
        if DisplayConfigGetDeviceInfo(&mut d.header) == 0
            && device(&d.adapterDevicePath).eq_ignore_ascii_case(id)
        {
            return true;
        }
        let mut mon = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        mon.header = header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(2, t.adapterId, t.id);
        if DisplayConfigGetDeviceInfo(&mut mon.header) != 0 {
            return false;
        }
        let mut child = 0;
        let mut parent = 0;
        let mut b = [0; 256];
        let inst = device(&mon.monitorDevicePath);
        !inst.is_empty()
            && CM_Locate_DevNodeW(&mut child, wide(&inst).as_ptr(), 0) == 0
            && CM_Get_Parent(&mut parent, child, 0) == 0
            && CM_Get_Device_IDW(parent, b.as_mut_ptr(), 256, 0) == 0
            && string(&b).eq_ignore_ascii_case(id)
    }
}
fn key(a: LUID, id: u32) -> (i32, u32, u32) {
    (a.HighPart, a.LowPart, id)
}
fn used(p: &Path, active: &[Path]) -> bool {
    let s = p.sourceInfo;
    active
        .iter()
        .any(|x| key(x.sourceInfo.adapterId, x.sourceInfo.id) == key(s.adapterId, s.id))
}
pub fn diagnose() -> V {
    #[cfg(litedisplay)]
    { backend::diagnose() }
    #[cfg(not(litedisplay))]
    { driver_diagnosis() }
}
#[cfg(not(litedisplay))]
fn driver_diagnosis() -> V {
    let inst = registration();
    let id = inst.as_deref().unwrap_or_default();
    let mut node = 0;
    let mut problem = 0;
    let mut bits = 0;
    let present = !id.is_empty()
        && unsafe {
            CM_Locate_DevNodeW(&mut node, wide(id).as_ptr(), 0) == 0
                && CM_Get_DevNode_Status(&mut bits, &mut problem, node, 0) == 0
        };
    let build = driver::build();
    let legacy = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(KEY)
        .and_then(|r| r.get_value::<String, _>("Package"))
        .is_ok_and(|p| p == LEGACY);
    let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    let Ok((paths, _)) = query(1) else {
        return json!({"state":"query_failed","build":build,"remote":remote,"instance":inst,"can_restart":false,"paths":[]});
    };
    let original: Vec<_> = paths
        .iter()
        .copied()
        .filter(|p| p.flags & 1 != 0 && !ours(p, id))
        .collect();
    let mut matches = 0;
    let mut active = false;
    let mut available = 0;
    let mut eligible = 0;
    let mut samples = vec![];
    let mut targets = std::collections::HashSet::new();
    let key_name = |a: LUID, i: u32| format!("{:08x}{:08x}/{i}", a.HighPart, a.LowPart);
    for p in &paths {
        let owned = ours(p, id);
        let busy = used(p, &original);
        let t = p.targetInfo;
        let s = p.sourceInfo;
        let open = p.flags & 1 != 0;
        let online = t.targetAvailable != 0;
        if owned {
            matches += 1;
            active |= open;
            if online || open {
                targets.insert(key(t.adapterId, t.id));
            }
            if online {
                available += 1;
                if !busy {
                    eligible += 1
                }
            }
        }
        if owned || open || online {
            samples.push(json!({"source":key_name(s.adapterId,s.id),"target":key_name(t.adapterId,t.id),"technology":t.outputTechnology,"active":open,"available":online,"match":if owned{"adapter"}else{"none"},"source_busy":busy,"candidate":owned&&online&&!busy}))
        }
    }
    samples.sort_by_key(|p| {
        (
            p["candidate"] != true,
            p["active"] != true,
            p["match"] == "none",
        )
    });
    samples.truncate(16);
    let started = bits & 8 != 0;
    let state = if inst.is_none() {
        "driver_required"
    } else if targets.len() > 1 {
        "display_ambiguous"
    } else if active {
        "active"
    } else if !present {
        "device_missing"
    } else if !started || problem != 0 {
        "device_problem"
    } else if matches == 0 {
        "no_output"
    } else if available == 0 {
        "target_offline"
    } else if eligible == 0 || original.is_empty() {
        "source_busy"
    } else {
        "ready"
    };
    let can = !active && !remote && present && !original.is_empty();
    let hint = match state {
        "ready" => "Start a work session to activate the display.",
        "active" => "The display is active.",
        "driver_required" => "Install the work display driver from Settings.",
        _ => "Check the display device and layout on the Windows console.",
    };
    json!({"state":state,"instance":inst,"remote":remote,"build":build,"path_count":paths.len(),"paths":samples,"version":"2.0.23","driver_version":if inst.is_none(){None}else if legacy{Some("24.12.24")}else{Some("26.12.3")},"problem_code":present.then_some(problem),"started":started,"can_restart":can,"can_repair":can&&build<22000&&!legacy,"hint":hint,"summary":format!("{state}; Windows {build}; matched={matches}, available={available}, eligible={eligible}. {hint}")})
}
pub fn idle() -> R {
    if cfg!(litedisplay) { return Ok(json!({"ok":true,"closed":false})); }
    if !ipc::busy()
        && unsafe { GetSystemMetrics(SM_REMOTESESSION) == 0 }
        && RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(KEY)
            .and_then(|k| k.get_value::<String, _>("Package"))
            .is_ok_and(|p| p == LEGACY)
    {
        if let Some(id) = registration() {
            if let Some(p) = query(2)?.0.iter().find(|p| ours(p, &id)) {
                let name = gdi(p);
                if !name.is_empty()
                    && !windows()
                        .iter()
                        .any(|&w| at(w) == name && !title(w).is_empty())
                {
                    close()?
                }
            }
        }
    }
    Ok(json!({"ok":true}))
}
fn apply(p: &[Path], m: &[Mode], save: bool) -> R<()> {
    unsafe {
        for step in [0x40, if save { 0x280 } else { 0x80 }] {
            let rc = SetDisplayConfig(
                p.len() as _,
                p.as_ptr(),
                m.len() as _,
                m.as_ptr(),
                0x420 | step,
            );
            if rc != 0 {
                return Err(sys(io::Error::from_raw_os_error(rc as _)));
            }
        }
        Ok(())
    }
}
fn set(id: &str, on: bool) -> R<()> {
    let (active, modes) = query(2)?;
    let (owned, mut keep): (Vec<_>, Vec<_>) = active.into_iter().partition(|p| ours(p, id));
    if keep.is_empty() || owned.len() > 1 {
        return Err(err("display_ambiguous"));
    }
    if let Some(p) = owned.first() {
        let name = gdi(p);
        if used(p, &keep) || !screens().iter().any(|s| s.name == name && !s.primary) {
            return Err(err("display_primary"));
        }
        if on {
            return Ok(());
        }
    } else if !on {
        return Ok(());
    }
    let mut out = vec![];
    let mut copied = HashMap::new();
    for p in &mut keep {
        unsafe {
            for index in [
                &mut p.sourceInfo.Anonymous.modeInfoIdx,
                &mut p.targetInfo.Anonymous.modeInfoIdx,
            ] {
                if *index != u32::MAX {
                    let m = *modes
                        .get(*index as usize)
                        .ok_or_else(|| err("display_changed"))?;
                    *index = *copied.entry(*index).or_insert_with(|| {
                        out.push(m);
                        (out.len() - 1) as u32
                    });
                }
            }
        }
    }
    if !on {
        return apply(&keep, &out, true);
    }
    let candidates: Vec<_> = query(1)?
        .0
        .into_iter()
        .filter(|p| p.targetInfo.targetAvailable != 0 && ours(p, id) && !used(p, &keep))
        .collect();
    let t = candidates
        .first()
        .ok_or_else(|| err("display_not_ready"))?
        .targetInfo;
    if candidates
        .iter()
        .any(|p| key(p.targetInfo.adapterId, p.targetInfo.id) != key(t.adapterId, t.id))
    {
        return Err(err("display_ambiguous"));
    }
    let right = screens()
        .iter()
        .map(|s| s.b.x + s.b.w)
        .max()
        .ok_or_else(|| err("display_missing"))?;
    for (width, height) in [(1920, 1080), (1280, 720)] {
        for mut p in candidates.iter().copied() {
            p.flags = 1;
            p.sourceInfo.statusFlags = 0;
            p.sourceInfo.Anonymous.modeInfoIdx = out.len() as u32;
            let t = &mut p.targetInfo;
            t.Anonymous.modeInfoIdx = u32::MAX;
            t.rotation = 1;
            t.scaling = 128;
            t.refreshRate = Default::default();
            t.scanLineOrdering = 0;
            t.statusFlags = 0;
            let mut m = Mode {
                infoType: 1,
                id: p.sourceInfo.id,
                adapterId: p.sourceInfo.adapterId,
                ..Default::default()
            };
            m.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
                width,
                height,
                pixelFormat: 4,
                position: POINTL { x: right, y: 0 },
            };
            keep.push(p);
            out.push(m);
            if unsafe {
                SetDisplayConfig(
                    keep.len() as _,
                    keep.as_ptr(),
                    out.len() as _,
                    out.as_ptr(),
                    0x460,
                )
            } == 0
            {
                return apply(&keep, &out, false);
            }
            keep.pop();
            out.pop();
        }
    }
    Err(err("display_not_ready"))
}
#[cfg(not(litedisplay))]
pub fn open() -> R<Screen> {
    if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
        return Err(err("remote_session"));
    }
    let id = registration().ok_or_else(|| err("driver_missing"))?;
    let existed = query(2)?.0.iter().any(|p| ours(p, &id));
    set(&id, true)?;
    let mut last = None;
    for attempt in 0..32 {
        sleep(180);
        if let Some(name) = query(2)
            .unwrap_or_default()
            .0
            .iter()
            .find(|p| ours(p, &id))
            .map(gdi)
        {
            if let Some(s) = screens().into_iter().find(|s| !s.primary && s.name == name) {
                let strip = Rect {
                    x: s.b.x,
                    y: s.b.y + s.b.h / 2,
                    w: s.b.w,
                    h: 1,
                };
                if !Image::pixels(0, strip).is_ok_and(|v| {
                    attempt >= 15 || v.data.chunks_exact(4).any(|p| p[..3] != [0, 0, 0])
                }) {
                    last = None;
                    continue;
                }
                if last != Some(s.b) {
                    last = Some(s.b);
                    continue;
                }
                if existed
                    && windows().iter().any(|&h| at(h) == s.name && occupies(h))
                {
                    return Err(err("display_busy"));
                }
                return Ok(s);
            }
        }
    }
    if !existed {
        let _ = set(&id, false);
    }
    Err(err("display_not_ready"))
}
pub fn close() -> R<()> {
    if let Some(id) = registration() {
        set(&id, false)?
    }
    Ok(())
}
