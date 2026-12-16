use super::*;
use std::cell::RefCell;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
struct Panel {
    zh: bool,
    dpi: i32,
    body: Vec<HWND>,
    regular: HFONT,
    heading: HFONT,
    clients: V,
    diagnosis: V,
}
thread_local! {static PANEL:RefCell<Option<Panel>>=const{RefCell::new(None)};}
impl Panel {
    fn scale(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }
    fn lang<'a>(&self, a: &'a str, b: &'a str) -> &'a str {
        if self.zh { a } else { b }
    }
    unsafe fn item(
        &mut self,
        w: HWND,
        title: &str,
        x: i32,
        y: i32,
        width: i32,
        id: usize,
        bold: bool,
    ) {
        let class = if id > 0 { "BUTTON" } else { "STATIC" };
        let button = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | if id > 0 { WS_TABSTOP } else { 0 },
            self.scale(x),
            self.scale(y),
            self.scale(width),
            self.scale(if id > 0 { 34 } else { 26 }),
            w,
            id as HMENU,
            null_mut(),
            null(),
        );
        SendMessageW(
            button,
            WM_SETFONT,
            if bold { self.heading } else { self.regular } as usize,
            1,
        );
        self.body.push(button);
    }
    unsafe fn draw(&mut self, w: HWND) {
        for h in self.body.drain(..) {
            DestroyWindow(h);
        }
        self.clients = result(setup::run(&["clients".into()]))["clients"].clone();
        self.diagnosis = display::diagnose();
        self.item(w, "LiteCUA", 28, 22, 386, 0, true);
        self.item(w, self.lang("重新检测", "Refresh"), 504, 21, 116, 1, false);
        self.item(
            w,
            self.lang("Windows 工作屏", "Windows work screen"),
            28,
            87,
            360,
            0,
            true,
        );
        let msg = match text(&self.diagnosis, "state") {
            "ready" => self.lang("已就绪，任务开始时自动开启", "Ready · Starts with a task"),
            "driver_required" if cfg!(litedisplay) => self.lang("未检测到 LiteDisplay 驱动", "LiteDisplay driver not detected"),
            "driver_required" => self.lang(
                "首次安装需要管理员权限",
                "Administrator access required for setup",
            ),
            "active" => self.lang("工作屏正在使用", "Work screen in use"),
            _ => self.lang("请查看检测详情", "See diagnostics for details"),
        };
        self.item(w, msg, 28, 116, 363, 0, false);
        if cfg!(litedisplay) {
            self.item(w, "LiteDisplay", 470, 91, 145, 0, false);
        } else if display::registration().is_none() {
            self.item(
                w,
                self.lang("安装驱动", "Install driver"),
                493,
                91,
                127,
                2,
                false,
            )
        } else {
            self.item(w, self.lang("卸载", "Uninstall"), 517, 91, 103, 3, false);
            if flag(&self.diagnosis, "can_repair") {
                self.item(w, self.lang("修复驱动", "Repair"), 402, 91, 103, 5, false)
            } else if flag(&self.diagnosis, "can_restart") && self.diagnosis["state"] != "ready" {
                self.item(w, self.lang("重启驱动", "Restart"), 402, 91, 103, 4, false)
            }
        }
        self.item(
            w,
            self.lang("AI 客户端", "AI clients"),
            28,
            171,
            330,
            0,
            true,
        );
        for i in 0..4 {
            let y = 216 + i as i32 * 64;
            let row = self.clients[i].clone();
            self.item(w, text(&row, "title"), 28, y, 340, 0, false);
            let known = flag(&row, "installed");
            self.item(
                w,
                if known {
                    self.lang("已接入 · Skill + MCP", "Connected · Skill + MCP")
                } else if flag(&row, "detected") {
                    self.lang("已检测到", "Detected")
                } else {
                    self.lang("未检测到，可手动接入", "Manual setup available")
                },
                28,
                y + 24,
                350,
                0,
                false,
            );
            if known {
                self.item(
                    w,
                    self.lang("断开", "Disconnect"),
                    394,
                    y + 4,
                    110,
                    20 + i,
                    false,
                )
            }
            self.item(
                w,
                if known {
                    self.lang("更新", "Update")
                } else {
                    self.lang("接入", "Connect")
                },
                516,
                y + 4,
                104,
                10 + i,
                false,
            );
        }
        self.item(
            w,
            self.lang(
                "接入后，请在客户端新建会话。",
                "Open a new chat after connecting.",
            ),
            28,
            493,
            434,
            0,
            false,
        );
        self.item(w, self.lang("检测详情", "Details"), 506, 485, 114, 6, false);
    }
    unsafe fn action(&mut self, w: HWND, n: usize) {
        if n == 3
            && MessageBoxW(
                w,
                wide(self.lang(
                    "Hermes Lite 也使用这个驱动。确定卸载？",
                    "Hermes Lite also uses this driver. Uninstall?",
                ))
                .as_ptr(),
                wide("LiteCUA").as_ptr(),
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        let v = match n {
            1 => {
                self.draw(w);
                return;
            }
            2..=5 => result(driver::run(
                ["install", "uninstall", "restart", "repair"][n - 2],
                false,
            )),
            6 => self.diagnosis.clone(),
            10..=13 | 20..=23 => {
                let c = &self.clients[n % 10];
                let op = if n >= 20 {
                    "uninstall"
                } else if flag(c, "installed") {
                    "update"
                } else {
                    "install"
                };
                result(setup::run(&[op.into(), text(c, "name").into()]))
            }
            _ => return,
        };
        if n == 6 || v["ok"] != true {
            MessageBoxW(
                w,
                wide(&serde_json::to_string_pretty(&v).unwrap()).as_ptr(),
                wide("LiteCUA").as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        self.draw(w)
    }
}
unsafe extern "system" fn window(h: HWND, m: u32, w: usize, l: isize) -> isize {
    match m {
        WM_COMMAND => {
            PANEL.with(|p| {
                if let Ok(mut s) = p.try_borrow_mut() {
                    if let Some(s) = s.as_mut() {
                        s.action(h, w & 65535)
                    }
                }
            });
            0
        }
        WM_CTLCOLORSTATIC => {
            SetBkColor(w as _, 0xffffff);
            SetTextColor(w as _, 0x46321b);
            GetStockObject(WHITE_BRUSH) as _
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
pub fn open(a: &[String]) {
    unsafe {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn FreeConsole() -> i32;
            fn GetUserDefaultUILanguage() -> u16;
        }
        FreeConsole();
        let zh = match a
            .windows(2)
            .find(|v| v[0] == "--lang")
            .map(|v| v[1].as_str())
        {
            Some("zh") => true,
            Some("en") => false,
            _ => GetUserDefaultUILanguage() & 1023 == 4,
        };
        let dpi = GetDpiForSystem() as i32;
        let font = |size: i32, weight: i32| {
            CreateFontW(
                -size * dpi / 96,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                wide(if zh { "Microsoft YaHei UI" } else { "Segoe UI" }).as_ptr(),
            )
        };
        let mut p = Panel {
            dpi,
            zh,
            regular: font(15i32, 400),
            heading: font(19i32, 600),
            clients: V::Null,
            diagnosis: V::Null,
            body: vec![],
        };
        let inst = GetModuleHandleW(null());
        let name = wide("LiteCUA.Setup");
        let icon = LoadIconW(inst, 1 as _);
        let class = WNDCLASSW {
            hInstance: inst,
            lpszClassName: name.as_ptr(),
            lpfnWndProc: Some(window),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetStockObject(WHITE_BRUSH) as _,
            hIcon: icon,
            ..Default::default()
        };
        RegisterClassW(&class);
        let (width, height) = (p.scale(666), p.scale(606));
        let w = CreateWindowExW(
            0,
            name.as_ptr(),
            wide("LiteCUA").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            (GetSystemMetrics(0) - width) / 2,
            (GetSystemMetrics(1) - height) / 2,
            width,
            height,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if w.is_null() {
            return;
        }
        p.draw(w);
        PANEL.with(|s| *s.borrow_mut() = Some(p));
        ShowWindow(w, SW_SHOWNORMAL);
        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(w, &m) == 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}
