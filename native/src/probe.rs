use super::*;
use std::sync::mpsc::{self, RecvTimeoutError};
use windows::{
    Win32::{System::Com::*, UI::Accessibility::*},
    core::BSTR,
};

// A provider can block in COM or WM_PRINT indefinitely. Keep the desktop owner
// responsive and discard timed-out work without ever replaying the action.
pub const PATIENT: u64 = 9000;
fn run(q: V, ms: u64) -> R<Vec<u8>> {
    let mut p = sub()
        .arg("--probe")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(sys)?;
    let mut stdout = p.stdout.take().unwrap();
    let mut input = p.stdin.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let answer = (|| -> io::Result<_> {
            writeln!(input, "{q}")?;
            drop(input);
            let mut data = vec![];
            stdout.read_to_end(&mut data)?;
            Ok(data)
        })();
        let _ = tx.send(answer);
    });
    // Starting the helper can take seconds on a busy computer. Allow for that,
    // but give up as soon as the user stops the task.
    let start = Instant::now();
    let out = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Err(RecvTimeoutError::Timeout)
                if start.elapsed() < Duration::from_millis(ms)
                    && (start.elapsed() < Duration::from_secs(2) || !hud::stopped()) => {}
            out => break out,
        }
    };
    if out.is_err() {
        let _ = p.kill();
    }
    let status = p.wait().map_err(sys)?;
    let data = out.map_err(|_| err("uia_timeout"))?.map_err(sys)?;
    if !status.success() {
        return Err(err("probe_failed"));
    }
    Ok(data)
}
pub fn pixels(h: H, b: Rect) -> R<Image> {
    screenshot(h, b, false)
}
pub fn screenshot(h: H, b: Rect, full: bool) -> R<Image> {
    if h == 0 {
        return Image::pixels(0, b);
    }
    let data = run(
        json!({"op":"pixels","window":h,"pid":pid(h),"full":full}),
        PATIENT,
    )
    .map_err(|_| err("capture_timeout"))?;
    if !b.valid() || data.len() != (b.w * b.h * 4) as usize {
        return Err(err("capture_failed"));
    }
    Ok(Image {
        w: b.w,
        h: b.h,
        data,
    })
}
pub fn query(h: H, op: &str, q: &V, field: &V, timeout: u64) -> R {
    let raw = run(
        json!({"op":op,"window":h,"pid":pid(h),"request":q,"field":field}),
        timeout,
    )?;
    let v: V = serde_json::from_slice(&raw).map_err(sys)?;
    if v["ok"] == true { Ok(v) } else { Err(v) }
}
pub fn child() {
    let mut s = String::new();
    let _ = io::stdin().read_line(&mut s);
    let Ok(r) = parse(&s) else { return };
    let h = num(&r, "window") as H;
    if h == 0 || pid(h) as i64 != num(&r, "pid") {
        return;
    }
    if r["op"] == "pixels" {
        let full = flag(&r, "full");
        if let Ok(img) = Image::take(h, if full { rect(h) } else { client(h) }, full) {
            let _ = io::stdout().write_all(&img.data);
        }
        return;
    }
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            emit(err("uia_unavailable"));
            return;
        }
        emit(result(inspect(h, &r)));
        CoUninitialize()
    }
}
type Element = IUIAutomationElement;
fn role(id: i32) -> &'static str {
    const ROLES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    ROLES.get((id - 50000) as usize).unwrap_or(&"Custom")
}
unsafe fn inspect(h: H, r: &V) -> R {
    let u: IUIAutomation =
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(sys)?;
    let root_el = u
        .ElementFromHandle(windows::Win32::Foundation::HWND(h as _))
        .map_err(sys)?;
    let walk = u.ControlViewWalker().map_err(sys)?;
    let b = client(h);
    let q = &r["request"];
    let labels = flag(q, "labels");
    let mut pending = vec![(root_el, 0usize, 0usize)];
    let mut nodes = vec![];
    let mut fields = vec![];
    let mut truncated = false;
    while let Some((el, parent, depth)) = pending.pop() {
        if nodes.len() >= 512 {
            truncated = true;
            break;
        }
        if el.CurrentProcessId().unwrap_or(0) as i64 != num(r, "pid") {
            continue;
        }
        let kind = role(el.CurrentControlType().map(|i| i.0).unwrap_or(0));
        let handle = el.CurrentNativeWindowHandle().unwrap_or_default().0 as H;
        let secret = el.CurrentIsPassword().map(|x| x.as_bool()).unwrap_or(true);
        let label = if secret {
            String::new()
        } else {
            el.CurrentName()
                .unwrap_or_default()
                .to_string()
                .chars()
                .take(256)
                .collect()
        };
        let rect = el.CurrentBoundingRectangle().unwrap_or_default();
        let bounds = Rect {
            x: rect.left - b.x,
            y: rect.top - b.y,
            w: rect.right - rect.left,
            h: rect.bottom - rect.top,
        };
        let enabled = el.CurrentIsEnabled().unwrap_or_default().as_bool();
        let nid = nodes.len() + 1;
        let mut node = json!({"id":nid,"parent":parent,"depth":depth,"role":kind,"enabled":enabled,"bounds":bounds.json()});
        if labels {
            node["label"] = json!(label)
        }
        if !secret && bounds.valid() && !el.CurrentIsOffscreen().unwrap_or_default().as_bool() {
            let mut actions = vec![];
            let mut what = kind.to_ascii_lowercase();
            let mut state = V::Null;
            match kind {
                "Edit" | "Document" => {
                    if let Ok(v) =
                        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    {
                        if v.CurrentIsReadOnly().is_ok_and(|x| !x.as_bool()) {
                            what = "edit".into();
                            actions.push("type")
                        }
                    }
                    actions.push("read")
                }
                "Button" | "CheckBox" => {
                    if let Ok(t) =
                        el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    {
                        what = "toggle".into();
                        state = json!({"value":if t.CurrentToggleState().is_ok_and(|s|s.0==1){"on"}else{"off"}});
                        actions.push("toggle")
                    } else if kind == "Button" {
                        actions.push("invoke")
                    }
                }
                "ComboBox" | "RadioButton" | "TreeItem" | "ListItem" | "TabItem" => {
                    if let Ok(t) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    ) {
                        state =
                            json!({"selected":t.CurrentIsSelected().unwrap_or_default().as_bool()});
                        actions.push("choose")
                    }
                    if let Ok(t) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ) {
                        state["expanded"] =
                            json!(t.CurrentExpandCollapseState().is_ok_and(|v| v.0 == 1));
                        actions.extend(["expand", "collapse"])
                    }
                }
                "Slider" | "Spinner" | "ScrollBar" => {
                    if let Ok(t) = el.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(
                        UIA_RangeValuePatternId,
                    ) {
                        state = json!({"minimum":t.CurrentMinimum().ok(),"maximum":t.CurrentMaximum().ok(),"value":t.CurrentValue().ok()});
                        actions.push("range")
                    }
                }
                "DataGrid" | "Table" => actions.push("read"),
                _ => {}
            }
            if matches!(kind, "Pane" | "List" | "Tree" | "Document" | "DataGrid")
                && el
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                    .is_ok()
            {
                actions.push("scroll_to")
            }
            if !actions.is_empty() {
                let f = fields.len() + 1;
                node["field"] = json!(f);
                let mut desc = json!({"field":f,"role":what,"bounds":bounds.json(),"enabled":enabled,"actions":actions,"state":state,"handle":handle});
                if labels {
                    desc["label"] = json!(label)
                }
                if r["op"] != "inspect" && num(&r["field"], "field") == f as i64 {
                    let old = &r["field"];
                    if !enabled
                        || old["bounds"] != desc["bounds"]
                        || old["role"] != desc["role"]
                        || old["handle"] != handle as i64
                        || old.get("label").is_some_and(|l| *l != label)
                        || pid(h) as i64 != num(r, "pid")
                        || b != client(h)
                    {
                        return Err(err("stale_observation"));
                    }
                    let op = text(r, "op");
                    if !actions.contains(&op) && !(op == "replace" && actions.contains(&"type")) {
                        return Err(err("unknown_field"));
                    }
                    // A provider can take seconds to enumerate. Recheck the
                    // binding on the far side of that wait, before any write.
                    if let Some(token) = q["_target"].as_str() {
                        if !binding::Tag::matches(h, token)
                            || !binding::enabled(h)
                            || q["_bounds"] != client(h).json()
                        {
                            return Err(err("target_changed"));
                        }
                        if ipc::event(text(q, "_pause")).done() {
                            return Err(err("paused"));
                        }
                    }
                    return act(h, handle, &el, op, q);
                }
                fields.push(desc)
            }
        }
        nodes.push(node);
        if depth >= 40 {
            truncated = true;
            continue;
        }
        let mut next = walk.GetFirstChildElement(&el);
        let start = pending.len();
        while let Ok(e) = next {
            if pending.len() + nodes.len() >= 512 {
                truncated = true;
                break;
            }
            next = walk.GetNextSiblingElement(&e);
            pending.push((e, nid, depth + 1));
        }
        pending[start..].reverse()
    }
    if r["op"] != "inspect" {
        return Err(err("stale_observation"));
    }
    Ok(json!({"ok":true,"fields":fields,"tree":{"nodes":nodes,"truncated":truncated}}))
}
unsafe fn act(h: H, hw: H, e: &Element, op: &str, q: &V) -> R {
    let native = hw != 0 && root(hw) == h && pid(hw) == pid(h) && IsWindowEnabled(hw as HWND) != 0;
    let cls = class(hw).to_ascii_lowercase();
    let mut verified = false;
    let mut route = "uia";
    let val = || {
        q["value"]
            .as_f64()
            .or_else(|| text(q, "value").parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .ok_or_else(|| err("invalid_value"))
    };
    match op {
        "read" => {
            let cell = if q.get("row").is_some() {
                e.GetCurrentPatternAs::<IUIAutomationGridPattern>(UIA_GridPatternId)
                    .map_err(sys)?
                    .GetItem(num(q, "row") as _, num(q, "column") as _)
                    .map_err(sys)?
            } else {
                e.clone()
            };
            if cell.CurrentIsPassword().map_err(sys)?.as_bool() {
                return Err(err("protected_field"));
            }
            let s = if let Ok(v) =
                cell.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            {
                v.CurrentValue().map_err(sys)?
            } else if let Ok(t) =
                cell.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            {
                t.DocumentRange().map_err(sys)?.GetText(2049).map_err(sys)?
            } else {
                cell.CurrentName().map_err(sys)?
            };
            let s = s.to_string();
            return Ok(
                json!({"ok":true,"text":s.chars().take(2048).collect::<String>(),"truncated":s.chars().count()>2048}),
            );
        }
        "type" | "replace" => {
            let v = e
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .map_err(sys)?;
            let s = text(q, "text");
            if v.CurrentIsReadOnly().map_err(sys)?.as_bool() || s.contains('\0') {
                return Err(err("invalid_value"));
            }
            if op == "type" && !v.CurrentValue().map_err(sys)?.is_empty() {
                return Err(err("occupied_field"));
            }
            if native
                && (cls == "edit" || cls.starts_with("windowsforms10.edit."))
                && q["via"] != "uia"
            {
                let mut result = 0;
                if SendMessageTimeoutW(
                    hw as HWND,
                    if op == "type" { 0xc2 } else { WM_SETTEXT },
                    (op == "type") as _,
                    wide(s).as_ptr() as _,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                    4000,
                    &mut result,
                ) == 0
                {
                    return Err(err("edit_timeout"));
                }
                route = if op == "type" {
                    "edit_replace_sel"
                } else {
                    "edit_set_text"
                };
            } else {
                v.SetValue(&BSTR::from(s)).map_err(sys)?
            }
            verified = v.CurrentValue().map_err(sys)?.to_string() == s
        }
        "invoke" => {
            if native && (cls == "button" || cls.starts_with("windowsforms10.button.")) {
                if PostMessageW(hw as HWND, BM_CLICK, 0, 0) == 0 {
                    return Err(err("message_rejected"));
                }
                route = "button_click"
            } else {
                e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .map_err(sys)?
                    .Invoke()
                    .map_err(sys)?
            }
        }
        "toggle" => {
            let t = e
                .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                .map_err(sys)?;
            let want = match text(q, "value") {
                "on" => 1,
                "off" => 0,
                "invert" if q["action"] == "click" => {
                    match t.CurrentToggleState().map_err(sys)?.0 {
                        0 => 1,
                        1 => 0,
                        _ => return Err(err("invalid_value")),
                    }
                }
                _ => return Err(err("invalid_value")),
            };
            if t.CurrentToggleState().map_err(sys)?.0 != want {
                t.Toggle().map_err(sys)?
            }
            verified = t.CurrentToggleState().map_err(sys)?.0 == want
        }
        "choose" => {
            let t = e
                .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                    UIA_SelectionItemPatternId,
                )
                .map_err(sys)?;
            t.Select().map_err(sys)?;
            verified = t.CurrentIsSelected().map_err(sys)?.as_bool()
        }
        "expand" | "collapse" => {
            let t = e
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
                .map_err(sys)?;
            let open = op == "expand";
            if open { t.Expand() } else { t.Collapse() }.map_err(sys)?;
            verified = t.CurrentExpandCollapseState().map_err(sys)?.0 == open as i32
        }
        "range" => {
            let t = e
                .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
                .map_err(sys)?;
            let n = val()?;
            t.SetValue(n).map_err(sys)?;
            verified = (t.CurrentValue().map_err(sys)? - n).abs() < 1e-5
        }
        "scroll_to" => {
            let t = e
                .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                .map_err(sys)?;
            let n = val()?;
            t.SetScrollPercent(-1., n).map_err(sys)?;
            verified = (t.CurrentVerticalScrollPercent().map_err(sys)? - n).abs() < 0.1
        }
        _ => return Err(err("unsupported_action")),
    }
    if op != "read" {
        sleep(100);
    }
    Ok(
        json!({"ok":true,"route":route,"effect":if verified{"verified"}else if op=="invoke"{"unverified"}else{"unknown"}}),
    )
}
