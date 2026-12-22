//! 키 → 터미널 바이트. 키 이름은 GPUI Keystroke.key 형식("enter", "up", "a", "f5" …).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// 특수키·조합키를 바이트로. 일반 글자 입력(조합 없음)은 None → IME/텍스트 입력 쪽에서 처리.
pub fn encode(key: &str, m: Mods, app_cursor: bool) -> Option<Vec<u8>> {
    let modn = 1 + (m.shift as u8) + (m.alt as u8) * 2 + (m.ctrl as u8) * 4;
    let csi = |f: char| -> Vec<u8> {
        if modn > 1 {
            format!("\x1b[1;{modn}{f}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{f}").into_bytes()
        } else {
            format!("\x1b[{f}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modn > 1 { format!("\x1b[{n};{modn}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    let b = match key {
        // Shift/Ctrl/Alt+Enter: Claude Code 프롬프트 줄바꿈 (옛 앱과 같음)
        "enter" if m.shift || m.ctrl || m.alt => b"\x1b\r".to_vec(),
        "enter" => b"\r".to_vec(),
        "backspace" if m.ctrl => b"\x08".to_vec(),
        "backspace" if m.alt => b"\x1b\x7f".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => b"\x1bOP".to_vec(),
        "f2" => b"\x1bOQ".to_vec(),
        "f3" => b"\x1bOR".to_vec(),
        "f4" => b"\x1bOS".to_vec(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.ctrl => vec![0],
        k if m.ctrl && !m.alt => {
            // Ctrl+글자 → 제어 문자
            let mut it = k.chars();
            let c = it.next()?;
            if it.next().is_some() {
                return None;
            }
            match c.to_ascii_lowercase() {
                c @ 'a'..='z' => vec![(c as u8) - b'a' + 1],
                '[' => vec![0x1b],
                '\\' => vec![0x1c],
                ']' => vec![0x1d],
                _ => return None,
            }
        }
        k if m.alt && !m.ctrl => {
            let mut it = k.chars();
            let c = it.next()?;
            if it.next().is_some() || !c.is_ascii_graphic() {
                return None;
            }
            let c = if m.shift { c.to_ascii_uppercase() } else { c };
            vec![0x1b, c as u8]
        }
        _ => return None,
    };
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: Mods = Mods { ctrl: false, shift: false, alt: false };
    const C: Mods = Mods { ctrl: true, shift: false, alt: false };
    const S: Mods = Mods { ctrl: false, shift: true, alt: false };

    #[test]
    fn enter_variants() {
        assert_eq!(encode("enter", N, false).unwrap(), b"\r");
        assert_eq!(encode("enter", S, false).unwrap(), b"\x1b\r");
        assert_eq!(encode("enter", C, false).unwrap(), b"\x1b\r");
    }

    #[test]
    fn ctrl_letters() {
        assert_eq!(encode("a", C, false).unwrap(), vec![1]);
        assert_eq!(encode("c", C, false).unwrap(), vec![3]);
        assert!(encode("a", N, false).is_none());
    }

    #[test]
    fn arrows() {
        assert_eq!(encode("up", N, false).unwrap(), b"\x1b[A");
        assert_eq!(encode("up", N, true).unwrap(), b"\x1bOA");
        assert_eq!(encode("left", C, false).unwrap(), b"\x1b[1;5D");
    }
}
