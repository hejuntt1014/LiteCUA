use super::*;
use display::{CURRENT, KEY, LEGACY, registration};
use sha2::{Digest, Sha256};
use std::{
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use windows_sys::{
    Win32::{Devices::DeviceAndDriverInstallation::*, UI::Shell::*},
    core::GUID,
};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
const CLASS: GUID = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);
const DEVICE: &str = r"Root\MttVDD";
const DIR: &str = r"C:\VirtualDisplayDriver";
const FILES: [&str; 4] = ["MttVDD.inf", "MttVDD.dll", "MttVDD.cat", "vdd_settings.xml"];
fn check(b: i32) -> R<()> {
    if b == 0 {
        Err(sys(io::Error::last_os_error()))
    } else {
        Ok(())
    }
}
pub fn build() -> u32 {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}
fn system() -> PathBuf {
    let mut s = [0; 1024];
    unsafe {
        GetSystemDirectoryW(s.as_mut_ptr(), 1024);
    }
    PathBuf::from(string(&s))
}
fn files(digest: &str) -> R<Vec<Vec<u8>>> {
    let bytes: &[u8] = match digest {
        CURRENT => include_bytes!("../../cache/VirtualDisplayDriver-x64.Driver.Only.zip"),
        LEGACY => include_bytes!("../../cache/Signed-Driver-v24.12.24-x64.zip"),
        _ => return Err(err("driver_mismatch")),
    };
    if format!("{:X}", Sha256::digest(bytes)) != digest {
        return Err(err("driver_mismatch"));
    }
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes)).map_err(sys)?;
    FILES
        .iter()
        .map(|n| {
            let idx = zip
                .file_names()
                .position(|p| p.is_ok_and(|v| v.eq_ignore_ascii_case(n)))
                .ok_or_else(|| err("driver_mismatch"))?;
            let mut buf = vec![];
            zip.by_index(idx)
                .map_err(sys)?
                .read_to_end(&mut buf)
                .map_err(sys)?;
            Ok(buf)
        })
        .collect()
}
fn count() -> R<usize> {
    Ok(fs::read_dir(system().join("DriverStore/FileRepository"))
        .map_err(sys)?
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("mttvdd.inf_")
        })
        .count())
}
struct Set(HDEVINFO);
impl Set {
    unsafe fn new() -> R<Self> {
        let h = SetupDiCreateDeviceInfoList(&CLASS, null_mut());
        if h == (-1isize) as HDEVINFO {
            return Err(sys(io::Error::last_os_error()));
        }
        Ok(Self(h))
    }
}
impl Drop for Set {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
fn delete(inf: &str) -> R<()> {
    unsafe {
        for i in 0..5 {
            let mut reboot = 0;
            if DiUninstallDriverW(null_mut(), wide(inf).as_ptr(), 0, &mut reboot) != 0 {
                return if reboot != 0 {
                    Err(err("reboot_required"))
                } else {
                    Ok(())
                };
            }
            let e = io::Error::last_os_error();
            if count()? == 0 {
                return Ok(());
            }
            if i == 4 {
                return Err(sys(e));
            }
            sleep(650)
        }
        Err(err("driver_busy"))
    }
}
unsafe fn register(inf: &str, published: &str, digest: &str) -> R<()> {
    let set = Set::new()?;
    let mut d = SP_DEVINFO_DATA::default();
    d.cbSize = size_of_val(&d) as _;
    check(SetupDiCreateDeviceInfoW(
        set.0,
        wide("Display").as_ptr(),
        &CLASS,
        null(),
        null_mut(),
        1,
        &mut d,
    ))?;
    let ids = wide(&format!("{DEVICE}\0"));
    check(SetupDiSetDeviceRegistryPropertyW(
        set.0,
        &mut d,
        1,
        ids.as_ptr().cast(),
        (ids.len() * 2) as _,
    ))?;
    check(SetupDiCallClassInstaller(0x19, set.0, &d))?;
    let r = (|| {
        let mut reboot = 0;
        check(UpdateDriverForPlugAndPlayDevicesW(
            null_mut(),
            wide(DEVICE).as_ptr(),
            wide(inf).as_ptr(),
            0,
            &mut reboot,
        ))?;
        if reboot != 0 {
            return Err(err("reboot_required"));
        }
        let mut id = [0; 512];
        check(SetupDiGetDeviceInstanceIdW(
            set.0,
            &d,
            id.as_mut_ptr(),
            512,
            null_mut(),
        ))?;
        let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
            .create_subkey(KEY)
            .map_err(sys)?;
        key.set_value("Inf", &published.rsplit('\\').next().unwrap_or_default())
            .map_err(sys)?;
        key.set_value("Package", &digest).map_err(sys)?;
        key.set_value("Instance", &string(&id)).map_err(sys)?;
        Ok(())
    })();
    if r.is_err() {
        SetupDiCallClassInstaller(5, set.0, &d);
    }
    r
}
fn install(digest: &str) -> R<()> {
    unsafe {
        if count()? != 0 || registration().is_some() {
            return Err(err("driver_exists"));
        }
        let data = files(digest)?;
        let dir = Path::new(DIR);
        fs::create_dir(dir).map_err(sys)?;
        let mut made = vec![];
        let r = (|| {
            for (name, bytes) in FILES.iter().zip(data) {
                let path = dir.join(name);
                let mut f = fs::File::create_new(&path).map_err(sys)?;
                made.push(path);
                f.write_all(&bytes).map_err(sys)?;
            }
            let inf = made[0].to_string_lossy();
            let mut out = [0; 1024];
            check(SetupCopyOEMInfW(
                wide(&inf).as_ptr(),
                null(),
                1,
                8,
                out.as_mut_ptr(),
                1024,
                null_mut(),
                null_mut(),
            ))?;
            let published = string(&out);
            if let Err(e) = register(&inf, &published, digest) {
                delete(&published)?;
                return Err(e);
            }
            Ok(())
        })();
        if r.is_err() {
            for p in made {
                let _ = fs::remove_file(p);
            }
            let _ = fs::remove_dir(dir);
        }
        r
    }
}
fn remove(restart: bool, repair: bool) -> R<()> {
    unsafe {
        let instance = registration().ok_or_else(|| err("driver_missing"))?;
        let root = RegKey::predef(HKEY_LOCAL_MACHINE);
        let k = root.open_subkey(KEY).map_err(sys)?;
        let pkg: String = k.get_value("Package").map_err(sys)?;
        let data = files(&pkg)?;
        let inf = k
            .get_value::<String, _>("Inf")
            .map_err(sys)?
            .to_ascii_lowercase();
        if !inf
            .strip_prefix("oem")
            .and_then(|s| s.strip_suffix(".inf"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(err("driver_mismatch"));
        }
        let published = system().join("../INF").join(inf);
        if fs::read(&published).map_err(sys)? != data[0] {
            return Err(err("driver_mismatch"));
        }
        let set = Set::new()?;
        let mut d = SP_DEVINFO_DATA::default();
        d.cbSize = size_of_val(&d) as _;
        check(SetupDiOpenDeviceInfoW(
            set.0,
            wide(&instance).as_ptr(),
            null_mut(),
            0,
            &mut d,
        ))?;
        let mut ids = [0; 2048];
        let mut n = 0;
        check(SetupDiGetDeviceRegistryPropertyW(
            set.0,
            &d,
            1,
            null_mut(),
            ids.as_mut_ptr() as _,
            4096,
            &mut n,
        ))?;
        if !String::from_utf16_lossy(&ids[..n as usize / 2])
            .trim_end_matches('\0')
            .eq_ignore_ascii_case(DEVICE)
        {
            return Err(err("driver_mismatch"));
        }
        if restart {
            if !Command::new(system().join("pnputil.exe"))
                .args(["/restart-device", &instance])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(sys)?
                .success()
            {
                return Err(err("restart_failed"));
            }
            return Ok(());
        }
        let dir = Path::new(DIR);
        let regular =
            |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & 0x400 == 0);
        let same = |i: usize| {
            let p = dir.join(FILES[i]);
            regular(&p) && fs::read(p).is_ok_and(|bytes| bytes == data[i])
        };
        if repair
            && (pkg != CURRENT
                || build() >= 22000
                || !regular(dir)
                || count()? != 1
                || fs::read_dir(dir).map_err(sys)?.count() != 4
                || !(0..4).all(same))
        {
            return Err(err("repair_unavailable"));
        }
        check(SetupDiCallClassInstaller(5, set.0, &d))?;
        drop(set);
        delete(&published.to_string_lossy())?;
        if regular(dir) {
            for i in 0..4 {
                if same(i) {
                    fs::remove_file(dir.join(FILES[i])).map_err(sys)?
                }
            }
            let _ = fs::remove_dir(dir);
        }
        drop(k);
        root.delete_subkey(KEY).map_err(sys)?;
        if repair {
            if let Err(e) = install(LEGACY) {
                let _ = install(CURRENT);
                return Err(e);
            }
        }
        Ok(())
    }
}
pub fn run(op: &str, elevated: bool) -> R {
    if cfg!(litedisplay) { return Err(err("external_driver_management")); }
    unsafe {
        if ipc::busy() || env::var_os("LITE_CONTROL_SESSION").is_some() {
            return Err(err("workspace_busy"));
        }
        let instance = registration();
        if instance.is_some() == (op == "install") && matches!(op, "install" | "uninstall") {
            return Ok(json!({"ok":true,"driver_installed":instance.is_some()}));
        }
        if elevated {
            if display::diagnose()["state"] == "active" {
                return Err(err("display_busy"));
            }
            match op {
                "install" => install(if build() < 22000 { LEGACY } else { CURRENT })?,
                "restart" | "repair" | "uninstall" => remove(op == "restart", op == "repair")?,
                _ => return Err(err("invalid_command")),
            }
        } else {
            if !matches!(op, "install" | "restart" | "repair" | "uninstall") {
                return Err(err("invalid_command"));
            }
            if display::diagnose()["state"] == "active" {
                if op != "uninstall" {
                    return Err(err("display_busy"));
                }
                display::close()?
            }
            let file = wide(&env::current_exe().map_err(sys)?.to_string_lossy());
            let verb = wide("runas");
            let args = wide(&format!("--manage-display {op}"));
            let mut launch = SHELLEXECUTEINFOW::default();
            launch.cbSize = size_of_val(&launch) as _;
            launch.fMask = SEE_MASK_NOCLOSEPROCESS;
            launch.lpVerb = verb.as_ptr();
            launch.lpFile = file.as_ptr();
            launch.lpParameters = args.as_ptr();
            launch.nShow = SW_HIDE;
            check(ShellExecuteExW(&mut launch))?;
            let process = ipc::Handle(launch.hProcess);
            if WaitForSingleObject(process.0, 120000) != 0 {
                return Err(err("driver_timeout"));
            }
            let mut code = 1;
            check(GetExitCodeProcess(process.0, &mut code))?;
            if code != 0 {
                return Err(err("driver_failed"));
            }
            if op != "uninstall" {
                for _ in 0..22 {
                    sleep(400);
                    let d = display::diagnose();
                    if d["state"] == "active" {
                        display::close()?;
                        break;
                    }
                    if d["state"] == "ready" {
                        break;
                    }
                }
            }
        }
        Ok(
            json!({"ok":true,"driver_installed":registration().is_some(),"diagnostic":display::diagnose()}),
        )
    }
}
