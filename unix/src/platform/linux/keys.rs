//! Key names and characters to X keysyms.

pub fn named(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase();
    Some(match n.as_str() {
        "enter" | "return" => 0xff0d,
        "tab" => 0xff09,
        "escape" | "esc" => 0xff1b,
        "backspace" => 0xff08,
        "delete" | "del" | "forwarddelete" => 0xffff,
        "insert" => 0xff63,
        "space" => 0x20,
        "up" | "arrowup" => 0xff52,
        "down" | "arrowdown" => 0xff54,
        "left" | "arrowleft" => 0xff51,
        "right" | "arrowright" => 0xff53,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "page_up" | "prior" => 0xff55,
        "pagedown" | "page_down" | "next" => 0xff56,
        "ctrl" | "control" | "lctrl" => 0xffe3,
        "rctrl" => 0xffe4,
        "shift" | "lshift" => 0xffe1,
        "rshift" => 0xffe2,
        "alt" | "option" | "opt" | "lalt" => 0xffe9,
        "ralt" | "altgr" => 0xffea,
        "super" | "cmd" | "command" | "meta" | "win" | "windows" => 0xffeb,
        "capslock" => 0xffe5,
        "menu" | "apps" => 0xff67,
        "printscreen" | "print" => 0xff61,
        _ => {
            if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|d| (1..=24).contains(d)) {
                return Some(0xffbe + f - 1);
            }
            let mut chars = name.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            return Some(char_keysym(c.to_ascii_lowercase()));
        }
    })
}

pub fn char_keysym(c: char) -> u32 {
    match c {
        '\n' | '\r' => 0xff0d,
        '\t' => 0xff09,
        '\u{8}' => 0xff08,
        c if (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) => c as u32,
        c => 0x0100_0000 + c as u32,
    }
}

pub fn is_modifier(sym: u32) -> bool {
    (0xffe1..=0xffee).contains(&sym)
}
