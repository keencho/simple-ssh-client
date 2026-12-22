//! 한국어·영어. 화면 문구는 한국어를 그대로 열쇠로 쓰고 영어 표는 `en.rs` 에 둔다.
//! `tr("세션")` → 지금 언어의 문구. 영어 표에 없으면 한국어 그대로 (빠뜨린 것은 시험 `모든_문구에_영어가_있다` 가 잡는다).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

static ENGLISH: AtomicBool = AtomicBool::new(false);

static EN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| crate::en::EN.iter().copied().collect());

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Ko,
    En,
}

impl Lang {
    /// 처음 켤 때: Windows 표시 언어가 한국어면 한국어, 아니면 영어
    pub fn system() -> Self {
        match sys_locale::get_locale() {
            Some(l) if l.to_ascii_lowercase().starts_with("ko") => Lang::Ko,
            _ => Lang::En,
        }
    }
}

pub fn set(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}

pub fn is_en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn tr(ko: &'static str) -> &'static str {
    if is_en() {
        EN.get(ko).copied().unwrap_or(ko)
    } else {
        ko
    }
}

/// `{}` 자리에 값을 차례로 넣는다: `trf("{} 지우기", &[name])`
pub fn trf(ko: &'static str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut rest = tr(ko);
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        out.push_str(it.next().copied().unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 두 크레이트 소스의 tr·trf 문구가 모두 영어 표에 있는지
    #[test]
    fn 모든_문구에_영어가_있다() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut missing = vec![];
        for dir in ["ssh-core/src", "ssh-gui/src"] {
            for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
                let src = std::fs::read_to_string(e.path()).unwrap_or_default();
                for pat in ["tr(\"", "trf(\""] {
                    let mut s = src.as_str();
                    while let Some(i) = s.find(pat) {
                        // fn tr( 정의·다른 이름 끝(…_tr() 은 건너뜀
                        let before = s[..i].chars().last();
                        s = &s[i + pat.len()..];
                        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                            continue;
                        }
                        let end = s.find('"').unwrap();
                        let key = &s[..end];
                        if !EN.contains_key(key) && !missing.contains(&key.to_string()) {
                            missing.push(key.to_string());
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "영어 없음:\n{}", missing.join("\n"));
    }

    #[test]
    fn 영어_표에_같은_열쇠가_두번_없다() {
        let mut seen = std::collections::HashSet::new();
        for (k, _) in crate::en::EN {
            assert!(seen.insert(k), "두 번: {k}");
        }
    }

    #[test]
    fn 자리_채우기() {
        set(Lang::Ko);
        assert_eq!(trf("{} 지우기", &["a"]), "a 지우기");
    }
}
