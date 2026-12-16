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
        "numlock" => 0xff7f,
        "scrolllock" => 0xff14,
        "pause" | "break" => 0xff13,
        // Punctuation by name.
        "plus" => 0x2b,
        "minus" | "hyphen" | "dash" => 0x2d,
        "equal" | "equals" => 0x3d,
        "comma" => 0x2c,
        "period" | "dot" => 0x2e,
        "slash" => 0x2f,
        "backslash" => 0x5c,
        "semicolon" => 0x3b,
        "quote" | "apostrophe" => 0x27,
        "doublequote" => 0x22,
        "bracketleft" | "leftbracket" => 0x5b,
        "bracketright" | "rightbracket" => 0x5d,
        "grave" | "backtick" | "backquote" => 0x60,
        "tilde" => 0x7e,
        // Keypad.
        "kp_enter" | "numpadenter" => 0xff8d,
        "kp_add" | "numpadadd" | "add" => 0xffab,
        "kp_subtract" | "numpadsubtract" | "subtract" => 0xffad,
        "kp_multiply" | "numpadmultiply" | "multiply" => 0xffaa,
        "kp_divide" | "numpaddivide" | "divide" => 0xffaf,
        "kp_decimal" | "numpaddecimal" | "decimal" => 0xffae,
        "kp_equal" | "numpadequal" => 0xffbd,
        // Media keys (XF86).
        "volumeup" | "audiovolumeup" => 0x1008ff13,
        "volumedown" | "audiovolumedown" => 0x1008ff11,
        "volumemute" | "mute" | "audiomute" => 0x1008ff12,
        "playpause" | "mediaplaypause" | "play" => 0x1008ff14,
        "stop" | "mediastop" => 0x1008ff15,
        "prevtrack" | "mediaprevious" | "previous" => 0x1008ff16,
        "nexttrack" | "medianext" => 0x1008ff17,
        "brightnessup" => 0x1008ff02,
        "brightnessdown" => 0x1008ff03,
        _ => {
            for p in ["kp_", "kp", "numpad"] {
                if let Some(d) = n.strip_prefix(p).and_then(|d| d.parse::<u32>().ok()).filter(|d| *d <= 9) {
                    return Some(0xffb0 + d);
                }
            }
            if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|d| (1..=35).contains(d)) {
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
