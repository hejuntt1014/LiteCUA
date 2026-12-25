//! Borrow the system clipboard for one paste and give it back.
//!
//! The clipboard belongs to the person at the computer. A paste saves what is
//! there, puts our content in, and restores the saved content afterwards, unless
//! the person copied something new in the meantime.
//!
//! Our content is offered with delayed rendering, so Windows tells us when the
//! target reads it, and other programs watching the clipboard never see it. A busy target can read the clipboard many seconds after the
//! paste keys; restoring before that read would paste the person's own content
//! into the target. So the saved content comes back once the target has read
//! ours, or has clearly handled the keys without reading. While a target is
//! still hung, our content stays and the saved content returns afterwards.
use super::*;
use std::{cell::{Cell, RefCell}, thread::sleep as wait};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};

const OPEN_TRIES: u32 = 40;
const MAX_SAVED: usize = 512 << 20;
const MAX_IMAGE_FILE: u64 = 64 << 20;
// Formats whose data is a GDI handle, not memory: Windows rebuilds the common
// ones (CF_BITMAP from CF_DIB), the rest cannot be copied byte for byte.
fn memory_format(f: u32) -> bool {
    !matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E | 0x200..=0x3FF)
}

pub enum Content {
    Text(String),
    Image(String),
    Files(Vec<String>),
}
impl Content {
    pub fn from(q: &V) -> R<Self> {
        if let Some(list) = q.get("files") {
            if q.get("text").is_some() || q.get("image").is_some() {
                return Err(err("invalid_value"));
            }
            let paths = list.as_array().ok_or_else(|| err("invalid_value"))?;
            if paths.is_empty() || paths.len() > 32 {
                return Err(err("invalid_value"));
            }
            let mut files = vec![];
            for p in paths {
                let p = p.as_str().filter(|p| !p.contains('\0')).ok_or_else(|| err("invalid_value"))?;
                // Explorer copies absolute paths; a relative one would resolve in the receiver's folder.
                if !std::path::Path::new(p).is_absolute() || !fs::metadata(p).is_ok_and(|m| m.is_file()) {
                    return Err(err("file_unavailable"));
                }
                files.push(p.to_owned());
            }
            return Ok(Self::Files(files));
        }
        match (q.get("text").and_then(V::as_str), q.get("image").and_then(V::as_str)) {
            (Some(t), None) if !t.is_empty() && t.len() <= 1 << 20 && !t.contains('\0') => {
                Ok(Self::Text(t.to_owned()))
            }
            (None, Some(p)) => {
                let size = fs::metadata(p).map_err(|_| err("image_unavailable"))?.len();
                if size == 0 || size > MAX_IMAGE_FILE {
                    return Err(err("image_unavailable"));
                }
                Ok(Self::Image(p.to_owned()))
            }
            _ => Err(err("invalid_value")),
        }
    }
}

// How long a hung target may take to read the clipboard after the paste keys,
// and how long one that answers messages may.
const READ_WAIT: Duration = Duration::from_secs(12);
const IDLE_WAIT: Duration = Duration::from_secs(4);

thread_local! {
    static OWNER: Cell<HWND> = const { Cell::new(null_mut()) };
    // Formats offered but not yet rendered.
    static PENDING: RefCell<Vec<(u32, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    static TARGET: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static SENT: Cell<bool> = const { Cell::new(false) };
    static READ: Cell<bool> = const { Cell::new(false) };
    // The reader opened the clipboard without a window, so its process is unknown.
    static UNNAMED: Cell<bool> = const { Cell::new(false) };
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static LATE: RefCell<Option<(Saved, H, Instant)>> = const { RefCell::new(None) };
}
// SetClipboardData needs an owner window once the clipboard is emptied; it also
// receives the render requests.
fn owner() -> HWND {
    OWNER.with(|o| {
        if o.get().is_null() {
            let class: Vec<u16> = "LiteCuaClipboardOwner\0".encode_utf16().collect();
            unsafe {
                let module = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
                let wc = WNDCLASSW { lpfnWndProc: Some(owner_proc), hInstance: module, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                RegisterClassW(&wc);
                o.set(CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), module, null()));
            }
        }
        o.get()
    })
}
unsafe extern "system" fn owner_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_RENDERFORMAT => {
            // The reader holds the clipboard open; GetOpenClipboardWindow names it.
            let reader = GetOpenClipboardWindow();
            let mut pid = 0;
            if !reader.is_null() {
                GetWindowThreadProcessId(reader, &mut pid);
            }
            ASKED.set(Some(Instant::now()));
            // Only the target gets our content, and only after the paste keys. Anyone else,
            // such as a clipboard manager or an input method, gets nothing: the format stays
            // delayed, so the target's own read still reaches us. Chromium opens the
            // clipboard without naming a window; watchers have had their turn by then.
            if SENT.get() && (reader.is_null() || TARGET.with(|t| t.borrow().contains(&pid))) {
                if reader.is_null() {
                    UNNAMED.set(true);
                } else {
                    READ.set(true);
                }
                render(Some(w as u32));
            }
            0
        }
        WM_RENDERALLFORMATS => {
            if GetClipboardOwner() == h && OpenClipboard(h) != 0 {
                render(None);
                CloseClipboard();
            }
            0
        }
        WM_DESTROYCLIPBOARD => {
            PENDING.with(|p| p.borrow_mut().clear());
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
// Hand over one pending format, or all of them, while the clipboard is open.
fn render(only: Option<u32>) {
    let items = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        let (take, keep): (Vec<_>, Vec<_>) = p.drain(..).partition(|(f, _)| only.is_none_or(|o| o == *f));
        *p = keep;
        take
    });
    for (f, d) in items {
        let _ = set(f, &d);
    }
}
// Serve render requests until done() or the deadline.
fn pump(until: Instant, done: impl Fn() -> bool) {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        // Messages sent from other threads are delivered inside PeekMessage.
        while unsafe { PeekMessageW(&mut msg, owner(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { DispatchMessageW(&msg) };
        }
        let now = Instant::now();
        if done() || now >= until {
            return;
        }
        let ms = (until - now).as_millis().min(50) as u32;
        unsafe { MsgWaitForMultipleObjects(0, null(), 0, ms, QS_SENDMESSAGE | QS_POSTMESSAGE) };
    }
}
fn ours() -> bool {
    unsafe { GetClipboardOwner() == owner() }
}
// Clipboard watchers open it as soon as it changes, and many editors give up on the
// first failed open. Let the watchers finish before sending the paste keys.
fn quiet() {
    let started = Instant::now();
    let busy = Cell::new(started);
    pump(started + Duration::from_millis(1500), || {
        if !unsafe { GetOpenClipboardWindow() }.is_null() {
            busy.set(Instant::now());
        }
        let last = ASKED.get().map_or(busy.get(), |t| t.max(busy.get()));
        started.elapsed() >= Duration::from_millis(320) && last.elapsed() >= Duration::from_millis(140)
    });
}
fn answers(h: H) -> bool {
    let mut out = 0;
    unsafe { SendMessageTimeoutW(h as HWND, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 200, &mut out) != 0 }
}
/// Return the content saved for a target that was hung when its paste ended.
pub fn settle_late(force: bool) {
    let due = LATE.with(|l| {
        l.borrow().as_ref().is_some_and(|(_, h, since)| {
            force || READ.get() || UNNAMED.get() || !ours() || since.elapsed() > IDLE_WAIT && answers(*h)
        })
    });
    if !LATE.with(|l| l.borrow().is_some()) {
        return;
    }
    pump(Instant::now(), || true);
    if due && let Some((saved, ..)) = LATE.with(|l| l.borrow_mut().take()) {
        SENT.set(false);
        if ours() {
            let _ = saved.restore();
        }
    }
}
struct Open;
impl Open {
    fn new() -> R<Self> {
        for _ in 0..OPEN_TRIES {
            if unsafe { OpenClipboard(owner()) } != 0 {
                return Ok(Self);
            }
            wait(Duration::from_millis(25));
        }
        fail("clipboard_busy", "Another program is holding the clipboard. Nothing was pasted.")
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}
fn set(f: u32, data: &[u8]) -> R<()> {
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
        if mem.is_null() {
            return Err(err("clipboard_rejected"));
        }
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            GlobalFree(mem);
            return Err(err("clipboard_rejected"));
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        GlobalUnlock(mem);
        if SetClipboardData(f, mem).is_null() {
            GlobalFree(mem);
            return Err(err("clipboard_rejected"));
        }
    }
    Ok(())
}

/// What was on the clipboard before we borrowed it.
#[derive(Default)]
pub struct Saved(Vec<(u32, Vec<u8>)>);
impl Saved {
    pub fn take() -> R<Self> {
        let _open = Open::new()?;
        let mut items = vec![];
        let mut total = 0;
        let mut f = 0;
        loop {
            f = unsafe { EnumClipboardFormats(f) };
            if f == 0 {
                break;
            }
            if !memory_format(f) {
                continue;
            }
            unsafe {
                let mem = GetClipboardData(f);
                let size = if mem.is_null() { 0 } else { GlobalSize(mem) };
                if size == 0 {
                    continue;
                }
                total += size;
                if total > MAX_SAVED {
                    return fail("clipboard_too_large", "The clipboard holds too much to save. Nothing was pasted.");
                }
                let p = GlobalLock(mem) as *const u8;
                if p.is_null() {
                    continue;
                }
                items.push((f, std::slice::from_raw_parts(p, size).to_vec()));
                GlobalUnlock(mem);
            }
        }
        Ok(Self(items))
    }
    pub fn restore(&self) -> R<()> {
        let _open = Open::new()?;
        unsafe { EmptyClipboard() };
        for (f, data) in &self.0 {
            let _ = set(*f, data);
        }
        Ok(())
    }
}

fn put(content: &Content) -> R<()> {
    let data = match content {
        Content::Text(t) => vec![(13u32, t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())],
        Content::Image(p) => {
            let mut v = vec![(8u32, dib(p)?)];
            if p.to_ascii_lowercase().ends_with(".png") {
                v.push((format("PNG"), fs::read(p).map_err(|_| err("image_unavailable"))?));
            }
            v
        }
        Content::Files(paths) => {
            // CF_HDROP: a DROPFILES header, then each wide path and a closing empty one.
            let mut d = vec![];
            for x in [20u32, 0, 0, 0, 1] {
                d.extend(x.to_le_bytes());
            }
            for p in paths {
                d.extend(p.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            }
            d.extend([0, 0]);
            // DROPEFFECT_COPY: the receiver copies the files, it never moves them.
            vec![(15u32, d), (format("Preferred DropEffect"), 1u32.to_le_bytes().to_vec())]
        }
    };
    let _open = Open::new()?;
    unsafe { EmptyClipboard() };
    for (f, _) in &data {
        // Delayed rendering returns NULL on success too; only the last error tells.
        unsafe {
            SetLastError(0);
            SetClipboardData(*f, null_mut());
            if GetLastError() != 0 {
                return Err(err("clipboard_rejected"));
            }
        }
    }
    PENDING.with(|p| *p.borrow_mut() = data);
    // Keep the borrowed content out of clipboard history and sync.
    let _ = set(format("CanIncludeInClipboardHistory"), &0u32.to_le_bytes());
    let _ = set(format("CanUploadToCloudClipboard"), &0u32.to_le_bytes());
    let _ = set(format("ExcludeClipboardContentFromMonitorProcessing"), &0u32.to_le_bytes());
    Ok(())
}

/// Decode any image Windows can read into a bottom-up 32-bit CF_DIB.
fn dib(path: &str) -> R<Vec<u8>> {
    use windows::{Win32::Foundation::GENERIC_READ, Win32::Graphics::Imaging::*, Win32::System::Com::*, core::HSTRING};
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let decoded = (|| -> windows::core::Result<(u32, u32, Vec<u8>)> {
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dec = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let src = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &dec.GetFrame(0)?)?;
            let (mut w, mut h) = (0, 0);
            src.GetSize(&mut w, &mut h)?;
            let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
            if !px.is_empty() {
                src.CopyPixels(null(), w * 4, &mut px)?;
            }
            Ok((w, h, px))
        })();
        if init {
            CoUninitialize();
        }
        let (w, h, px) = decoded.map_err(|_| err("image_unreadable"))?;
        if w == 0 || h == 0 || (w as u64) * (h as u64) > 100_000_000 {
            return Err(err("image_unreadable"));
        }
        let row = w as usize * 4;
        let mut out = Vec::with_capacity(40 + px.len());
        for v in [40u32, w, h] {
            out.extend(v.to_le_bytes());
        }
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((px.len() as u32).to_le_bytes());
        out.extend([0u8; 16]);
        for r in px.chunks(row).rev() {
            out.extend_from_slice(r);
        }
        Ok(out)
    }
}

/// The clipboard on loan for one paste.
pub struct Borrow {
    saved: Option<Saved>,
    sent: bool,
    files: bool,
    target: H,
}
/// How the loan ended.
pub struct Returned {
    /// The person's content is back on the clipboard.
    pub restored: bool,
    /// The target read our content. False after the paste keys means nothing was pasted.
    pub read: bool,
}
impl Borrow {
    pub fn put(content: &Content, target: H) -> R<Self> {
        settle_late(true);
        let saved = Saved::take()?;
        TARGET.set(family(target));
        SENT.set(false);
        READ.set(false);
        UNNAMED.set(false);
        ASKED.set(None);
        if owner().is_null() {
            return Err(err("clipboard_rejected"));
        }
        if let Err(e) = put(content) {
            // Nothing was pasted: give the person's content back at once.
            let _ = saved.restore();
            return Err(e);
        }
        let files = matches!(content, Content::Files(_));
        quiet();
        Ok(Self { saved: Some(saved), sent: false, files, target })
    }
    pub fn sent(&mut self) {
        self.sent = true;
        SENT.set(true);
    }
    /// The keys never went out, so nothing will read the content.
    pub fn unsent(&mut self) {
        self.sent = false;
        SENT.set(false);
    }
    pub fn finish(mut self) -> R<Returned> {
        self.give_back()
    }
    fn give_back(&mut self) -> R<Returned> {
        let Some(saved) = self.saved.take() else { return Ok(Returned { restored: true, read: true }) };
        let got = || READ.get() || UNNAMED.get();
        let mut hung = false;
        if self.sent {
            let started = Instant::now();
            loop {
                pump(started + IDLE_WAIT, || got() || !ours());
                hung = !got() && ours() && !answers(self.target);
                if !hung || started.elapsed() > READ_WAIT {
                    break;
                }
                pump(Instant::now() + Duration::from_millis(250), || got() || !ours());
            }
            if got() {
                // The rest of the same paste: other formats, or a file copy started from a worker.
                // An unnamed reader may not have been the target, so give the target longer.
                let more = if self.files { 3000 } else if READ.get() { 300 } else { 900 };
                pump(Instant::now() + Duration::from_millis(more), || false);
            }
        }
        let read = got() || !self.sent;
        if hung && ours() {
            // It may still read once it recovers. Keep our content until then.
            LATE.set(Some((saved, self.target, Instant::now())));
            return Ok(Returned { restored: false, read: false });
        }
        SENT.set(false);
        if !ours() {
            // The person copied something new meanwhile, and it stays.
            return Ok(Returned { restored: false, read });
        }
        saved.restore()?;
        Ok(Returned { restored: true, read })
    }
}
impl Drop for Borrow {
    fn drop(&mut self) {
        let _ = self.give_back();
    }
}
