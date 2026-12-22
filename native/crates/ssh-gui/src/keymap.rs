//! 단축키 지도. 기본값 + 사용자가 바꾼 것(`ui.json` 의 `keymap`). tabsy·hop 에서 가져옴.
//! 바꿀 수 있는 것만 바꾸고, 다른 기능·터미널·시스템 키와 겹치면 거부한다.

use ssh_core::i18n::{tr, trf};
use std::collections::BTreeMap;

use gpui_kit::Keystroke;

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    /// 기본 키 ("Ctrl+Shift+T" 모양)
    pub def: &'static str,
    /// false 면 바꿀 수 없음 (표에 보여 주기만)
    pub editable: bool,
}

const fn a(id: &'static str, label: &'static str, group: &'static str, def: &'static str, editable: bool) -> Action {
    Action { id, label, group, def, editable }
}

pub const GROUPS: &[&str] = &["화면", "탭", "터미널"];

pub const ACTIONS: &[Action] = &[
    a("palette", "찾기·명령", "화면", "Ctrl+Shift+P", true),
    a("sidebar", "세션 목록 접기·펴기", "화면", "Ctrl+Shift+E", true),
    a("reload", "세션 다시 읽기", "화면", "Ctrl+Shift+R", true),
    a("statusbar", "상태 바 켜기·끄기", "화면", "Ctrl+Shift+B", true),
    a("settings", "설정", "화면", "Ctrl+,", true),
    a("help", "도움말", "화면", "F1", true),
    a("reopen", "닫은 탭 다시 열기", "탭", "Ctrl+Shift+T", true),
    a("duplicate", "탭 복제", "탭", "Ctrl+Shift+D", true),
    a("files", "파일", "탭", "Ctrl+Shift+F", true),
    a("split", "나란히 열기", "탭", "Ctrl+Shift+5", true),
    a("zoom", "칸 크게", "탭", "Ctrl+Shift+Enter", true),
    a("closePane", "칸 닫기", "탭", "Ctrl+Shift+W", true),
    a("nextTab", "다음 탭", "탭", "Ctrl+Tab", false),
    a("prevTab", "이전 탭", "탭", "Ctrl+Shift+Tab", false),
    a("paneNext", "칸 이동", "탭", "Alt+← | Alt+→", false),
    a("paneResize", "칸 너비", "탭", "Alt+Shift+← | Alt+Shift+→", false),
    a("find", "찾기", "터미널", "Ctrl+F", false),
    a("copy", "복사", "터미널", "Ctrl+C | Ctrl+Shift+C", false),
    a("paste", "붙여넣기", "터미널", "Ctrl+V | Ctrl+Shift+V", false),
    a("fontSize", "글자 크기", "터미널", "Ctrl+= | Ctrl+- | Ctrl+0", false),
];

/// 터미널·시스템이 쓰는 키 — 단축키로 못 씀
const RESERVED: &[(&str, &str)] = &[
    ("Ctrl+Shift+C", "복사"),
    ("Ctrl+Shift+V", "붙여넣기"),
    ("Ctrl+Insert", "복사"),
    ("Shift+Insert", "붙여넣기"),
    ("Ctrl+=", "글자 크기"),
    ("Ctrl+-", "글자 크기"),
    ("Ctrl+0", "글자 크기"),
    ("Ctrl+Shift+=", "글자 크기"),
    ("Ctrl+Shift+-", "글자 크기"),
    ("Ctrl+Shift+0", "글자 크기"),
    ("Alt+F4", "창 닫기"),
    ("Alt+←", "칸 이동"),
    ("Alt+→", "칸 이동"),
    ("Alt+Shift+←", "칸 너비"),
    ("Alt+Shift+→", "칸 너비"),
    ("Ctrl+Tab", "다음 탭"),
    ("Ctrl+Shift+Tab", "이전 탭"),
];

/// Shift 를 누르면 나오는 기호 → 원래 키 (US 배열)
fn unshift(c: char) -> char {
    const FROM: &str = "~!@#$%^&*()_+{}|:\"<>?";
    const TO: &str = "`1234567890-=[]\\;',./";
    FROM.chars().position(|x| x == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c)
}

fn key_name(key: &str) -> Option<String> {
    Some(match key {
        "shift" | "control" | "alt" | "platform" | "function" | "capslock" => return None,
        "enter" => "Enter".into(),
        "escape" => "Esc".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        k if k.chars().count() == 1 => {
            let c = k.chars().next().unwrap();
            unshift(c).to_uppercase().to_string()
        }
        k => {
            let mut c = k.chars();
            let first = c.next()?;
            first.to_uppercase().chain(c).collect()
        }
    })
}

/// 누른 키 → "Ctrl+Shift+T" 모양. 수정키만 눌렀으면 None
pub fn combo_of(k: &Keystroke) -> Option<String> {
    let key = key_name(&k.key)?;
    let m = k.modifiers;
    let mut s = String::new();
    if m.control {
        s.push_str("Ctrl+");
    }
    if m.shift {
        s.push_str("Shift+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    s.push_str(&key);
    Some(s)
}

/// 표시용으로 "Ctrl+Shift+=" → ["Ctrl", "Shift", "="]. 여러 키("A | B")는 alternatives 로 먼저 나눔
pub fn alternatives(combo: &str) -> Vec<&str> {
    combo.split(" | ").collect()
}

pub fn parts(combo: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = combo;
    while let Some(i) = rest.find('+') {
        if i == 0 {
            // 키 자체가 '+'
            break;
        }
        out.push(rest[..i].to_string());
        rest = &rest[i + 1..];
    }
    out.push(rest.to_string());
    out
}

fn action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// 지금 그 기능에 걸린 키
pub fn key_for(custom: &BTreeMap<String, String>, id: &str) -> String {
    match action(id) {
        Some(a) if a.editable => custom.get(id).cloned().unwrap_or_else(|| a.def.to_string()),
        Some(a) => a.def.to_string(),
        None => String::new(),
    }
}

/// 누른 키가 바꿀 수 있는 기능 중 어느 것인지
pub fn action_for(custom: &BTreeMap<String, String>, combo: &str) -> Option<&'static str> {
    ACTIONS.iter().filter(|a| a.editable).find(|a| key_for(custom, a.id) == combo).map(|a| a.id)
}

/// 메뉴·툴팁 글: "새로고침  Ctrl+Shift+R"
pub fn hint(custom: &BTreeMap<String, String>, label: &str, id: &str) -> String {
    format!("{label}  {}", key_for(custom, id))
}

pub fn is_custom(custom: &BTreeMap<String, String>, id: &str) -> bool {
    custom.contains_key(id)
}

/// 바꾸기. 안 되면 이유를 돌려줌
pub fn set_key(custom: &mut BTreeMap<String, String>, id: &str, combo: &str) -> Result<(), String> {
    let Some(a) = action(id).filter(|a| a.editable) else { return Err(tr("바꿀 수 없는 키입니다").into()) };
    let ctrl = combo.starts_with("Ctrl+");
    let alt = combo.contains("Alt+");
    // F1~F12 는 혼자 눌러도 됨
    let f_key = combo.rsplit('+').next().and_then(|k| k.strip_prefix('F')).is_some_and(|n| n.parse::<u8>().is_ok());
    if !ctrl && !alt && !f_key {
        return Err(tr("Ctrl 이나 Alt 를 같이 눌러 주세요").into());
    }
    if ctrl && !alt && !combo.starts_with("Ctrl+Shift+") {
        let key = &combo["Ctrl+".len()..];
        if key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(trf("{} 는 터미널이 쓰는 키입니다. Shift 나 Alt 를 같이 눌러 주세요", &[combo]));
        }
    }
    if let Some((_, what)) = RESERVED.iter().find(|(k, _)| *k == combo) {
        return Err(trf("{} 는 {}에 쓰는 키라 쓸 수 없습니다", &[combo, tr(what)]));
    }
    if let Some(o) = ACTIONS.iter().find(|o| o.id != id && key_for(custom, o.id) == combo) {
        return Err(trf("이미 '{}' 에 쓰고 있습니다", &[tr(o.label)]));
    }
    if combo == a.def {
        custom.remove(id);
    } else {
        custom.insert(id.to_string(), combo.to_string());
    }
    Ok(())
}

pub fn reset_key(custom: &mut BTreeMap<String, String>, id: &str) {
    custom.remove(id);
    // 원래 키를 다른 기능이 가져갔으면 그쪽도 원래대로
    if let Some(a) = action(id) {
        custom.retain(|_, v| v != a.def);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn combo_names() {
        assert_eq!(combo_of(&ks("alt-1")).as_deref(), Some("Alt+1"));
        assert_eq!(combo_of(&ks("ctrl-shift-t")).as_deref(), Some("Ctrl+Shift+T"));
        assert_eq!(combo_of(&ks("ctrl-shift-%")).as_deref(), Some("Ctrl+Shift+5"));
        assert_eq!(combo_of(&ks("ctrl-shift-alt-5")).as_deref(), Some("Ctrl+Shift+Alt+5"));
        assert_eq!(combo_of(&ks("ctrl-,")).as_deref(), Some("Ctrl+,"));
        assert_eq!(combo_of(&ks("shift-insert")).as_deref(), Some("Shift+Insert"));
        assert_eq!(combo_of(&ks("ctrl-shift-enter")).as_deref(), Some("Ctrl+Shift+Enter"));
    }

    #[test]
    fn set_and_lookup() {
        let mut c = BTreeMap::new();
        assert_eq!(action_for(&c, "Ctrl+Shift+E"), Some("sidebar"));
        set_key(&mut c, "sidebar", "Alt+1").unwrap();
        assert_eq!(action_for(&c, "Alt+1"), Some("sidebar"));
        assert_eq!(action_for(&c, "Ctrl+Shift+E"), None);
        assert!(set_key(&mut c, "palette", "Alt+1").is_err());
        assert!(set_key(&mut c, "palette", "Ctrl+K").is_err());
        assert!(set_key(&mut c, "palette", "K").is_err());
        assert!(set_key(&mut c, "palette", "Shift+Insert").is_err());
        assert!(set_key(&mut c, "palette", "Ctrl+Tab").is_err());
        assert!(set_key(&mut c.clone(), "palette", "F5").is_ok());
        assert_eq!(hint(&c, "접기", "sidebar"), "접기  Alt+1");
        assert!(set_key(&mut c, "nextTab", "Alt+2").is_err());
        // 기본값으로 되돌리면 저장 안 함
        set_key(&mut c, "sidebar", "Ctrl+Shift+E").unwrap();
        assert!(c.is_empty());
    }

    #[test]
    fn reset_frees_default() {
        let mut c = BTreeMap::new();
        set_key(&mut c, "sidebar", "Alt+1").unwrap();
        set_key(&mut c, "palette", "Ctrl+Shift+E").unwrap();
        reset_key(&mut c, "sidebar");
        assert!(c.is_empty());
    }

    #[test]
    fn 기본_키는_서로_안_겹침() {
        let all: Vec<&str> = ACTIONS.iter().flat_map(|a| alternatives(a.def)).collect();
        let set: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(all.len(), set.len());
    }

    #[test]
    fn parts_split() {
        assert_eq!(parts("Ctrl+Shift+="), vec!["Ctrl", "Shift", "="]);
        assert_eq!(parts("Alt+1"), vec!["Alt", "1"]);
        assert_eq!(alternatives("Ctrl+V | Shift+Insert"), vec!["Ctrl+V", "Shift+Insert"]);
        assert_eq!(parts("Ctrl+-"), vec!["Ctrl", "-"]);
    }
}
