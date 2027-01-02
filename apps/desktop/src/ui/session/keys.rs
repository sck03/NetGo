//! Translate logical viewer keys to the platform-independent remote VK protocol.
//! Do not infer keypad origin when the event only identifies a logical key.

pub(super) const MODIFIERS: [u32; 8] = [162, 163, 164, 165, 160, 161, 91, 92];

pub(super) fn modifier_pressed(code: u32) -> bool {
    #[cfg(windows)]
    {
        // SAFETY: synchronous thread-queue state for a known modifier VK.
        // Only queried while the focused viewer handles an active modifier.
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(code as i32) < 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = code;
        false
    }
}

pub(super) fn modifier_mask(active: [bool; 4], held: impl Fn(u32) -> bool) -> u32 {
    let mut mask = 0;
    for (pair, pressed) in active.into_iter().enumerate() {
        if !pressed {
            continue;
        }
        let left = 2 * pair;
        let right = held(MODIFIERS[left + 1]);
        if right {
            mask |= 1 << (left + 1);
        }
        // Logical-only backends and synthetic shortcuts use the left VK.
        if !right || held(MODIFIERS[left]) {
            mask |= 1 << left;
        }
    }
    mask
}

pub(super) fn keycode(key: &str) -> Option<(u32, bool)> {
    let key = unshifted(key).unwrap_or(key);
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some((111 + number, false));
    }
    if key.len() == 1 {
        let value = key.as_bytes()[0].to_ascii_uppercase();
        if value.is_ascii_alphanumeric() {
            return Some((value as u32, false));
        }
    }
    if let Some(digit) = key
        .strip_prefix("numpad")
        .or_else(|| key.strip_prefix("kp_"))
        && digit.len() == 1
        && digit.as_bytes()[0].is_ascii_digit()
    {
        return Some((96 + u32::from(digit.as_bytes()[0] - b'0'), false));
    }
    let code = match key {
        "insert" => 45,
        "capslock" => 20,
        ";" => 186,
        "=" => 187,
        "," => 188,
        "-" => 189,
        "." => 190,
        "/" => 191,
        "`" => 192,
        "[" => 219,
        "\\" => 220,
        "]" => 221,
        "'" => 222,
        "numpadenter" | "kp_enter" => return Some((13, true)),
        "numpadmultiply" | "kp_multiply" => 106,
        "numpadadd" | "kp_add" => 107,
        "numpadseparator" | "kp_separator" => 108,
        "numpadsubtract" | "kp_subtract" => 109,
        "numpaddecimal" | "kp_decimal" => 110,
        "numpaddivide" | "kp_divide" => 111,
        "numlock" => 144,
        "enter" => 13,
        "backspace" => 8,
        "tab" => 9,
        "escape" => 27,
        "space" => 32,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "delete" => 46,
        "home" => 36,
        "end" => 35,
        "pageup" => 33,
        "pagedown" => 34,
        "menu" => 93,
        _ => return None,
    };
    Some((code, netgo_domain::input::EXTENDED_KEYS.contains(&code)))
}

/// GPUI normalizes shifted punctuation into its character and clears Shift.
/// Restore both pieces when translating that logical key back into a VK event.
pub(super) fn unshifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        ":" => ";",
        "+" => "=",
        "<" => ",",
        "_" => "-",
        ">" => ".",
        "?" => "/",
        "~" => "`",
        "{" => "[",
        "|" => "\\",
        "}" => "]",
        "\"" => "'",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_right_and_simultaneous_modifiers_and_altgr() {
        let ctrl_alt = [true, true, false, false];
        assert_eq!(
            modifier_mask(ctrl_alt, |code| matches!(code, 162 | 165)),
            0b1001
        );
        assert_eq!(
            modifier_mask(ctrl_alt, |code| matches!(code, 163 | 165)),
            0b1010
        );
        assert_eq!(modifier_mask(ctrl_alt, |_| false), 0b0101);
        assert_eq!(modifier_mask([true; 4], |_| true), 255);
        assert_eq!(
            modifier_mask([false; 4], |_| panic!("no active modifiers")),
            0
        );
    }

    #[test]
    fn navigation_is_distinct_from_keypad_input() {
        for key in [
            "home", "end", "pageup", "pagedown", "left", "up", "right", "down", "insert", "delete",
        ] {
            assert!(keycode(key).unwrap().1, "{key}");
        }
        assert_eq!(keycode("enter"), Some((13, false)));
        assert_eq!(keycode("kp_enter"), Some((13, true)));
        assert_eq!(keycode("/"), Some((191, false)));
        assert_eq!(keycode("kp_divide"), Some((111, true)));
        assert_eq!(keycode("0"), Some((48, false)));
        assert_eq!(keycode("numpad0"), Some((96, false)));
        assert_eq!(keycode("kp_9"), Some((105, false)));
    }

    #[test]
    fn accepts_only_supported_function_keys_and_named_keys() {
        assert_eq!(keycode("f24"), Some((135, false)));
        assert_eq!(keycode("a"), Some((65, false)));
        for key in ["f0", "f25", "numpad10", "kp_x", "unknown", "中"] {
            assert_eq!(keycode(key), None, "{key}");
        }
    }

    #[test]
    fn normalized_shifted_punctuation_keeps_its_vk_and_shift() {
        for (shifted, plain) in [
            ("!", "1"),
            ("@", "2"),
            ("#", "3"),
            ("$", "4"),
            ("%", "5"),
            ("^", "6"),
            ("&", "7"),
            ("*", "8"),
            ("(", "9"),
            (")", "0"),
            (":", ";"),
            ("+", "="),
            ("<", ","),
            ("_", "-"),
            (">", "."),
            ("?", "/"),
            ("~", "`"),
            ("{", "["),
            ("|", "\\"),
            ("}", "]"),
            ("\"", "'"),
        ] {
            assert_eq!(unshifted(shifted), Some(plain));
            assert_eq!(keycode(shifted), keycode(plain));
            assert!(keycode(shifted).is_some(), "{shifted}");
            assert_eq!(unshifted(plain), None);
        }
    }
}
