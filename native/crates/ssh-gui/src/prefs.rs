//! 화면 설정 (`ui.json`, 데이터 폴더). 처음 켤 때는 옛 앱 config.json 의 테마·글꼴·선택하면 복사를 가져온다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    System,
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme_mode: ThemeMode,
    pub light_theme: String,
    pub dark_theme: String,
    pub term_font: String,
    pub term_size: f32,
    pub line_height: f32,
    pub cursor_blink: bool,
    /// 끌어 선택하면 바로 복사
    pub copy_on_select: bool,
    pub sidebar_width: f32,
    pub sidebar_hidden: bool,
    pub statusbar: bool,
    /// 열린 셸이 있을 때 끝내기 전에 묻기
    pub confirm_quit: bool,
    /// 마지막 창 위치·크기 (다음에 켤 때 그대로)
    pub window: Option<WinState>,
    /// 바꾼 단축키 (기능 id → "Alt+1"). 기본값은 keymap.rs
    pub keymap: BTreeMap<String, String>,
    /// 화면 언어. 없으면 Windows 표시 언어를 따름
    pub lang: Option<ssh_core::i18n::Lang>,
}

/// 창 자리. 최대화였으면 max, 그때 x·y·w·h 는 되돌릴 크기
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WinState {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub max: bool,
}

pub const TERM_FONTS: &[&str] = &["Cascadia Code", "Fira Code", "JetBrains Mono", "D2Coding", "NanumGothicCoding"];
pub const DEFAULT_LIGHT: &str = "github-light";
pub const DEFAULT_DARK: &str = "one-dark-pro";

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Light,
            light_theme: DEFAULT_LIGHT.into(),
            dark_theme: DEFAULT_DARK.into(),
            term_font: "Cascadia Code".into(),
            term_size: 14.0,
            line_height: 1.2,
            cursor_blink: true,
            copy_on_select: true,
            sidebar_width: 250.0,
            sidebar_hidden: false,
            statusbar: true,
            confirm_quit: true,
            window: None,
            keymap: BTreeMap::new(),
            lang: None,
        }
    }
}

fn path() -> std::path::PathBuf {
    ssh_core::paths::data_dir().join("ui.json")
}

impl Prefs {
    pub fn lang(&self) -> ssh_core::i18n::Lang {
        self.lang.unwrap_or_else(ssh_core::i18n::Lang::system)
    }

    pub fn load() -> Self {
        match std::fs::read_to_string(path()) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => {
                let p = Self::from_legacy(&ssh_core::store::load_config());
                p.save();
                p
            }
        }
    }

    /// 옛 앱 설정에서 한 번 옮김
    pub fn from_legacy(c: &ssh_core::store::LegacyConfig) -> Self {
        let mut p = Self::default();
        if let Some(t) = c.terminal_theme.as_deref().map(|id| ssh_term::theme_by_id(Some(id))).filter(|t| Some(t.id) == c.terminal_theme.as_deref()) {
            if t.light {
                p.light_theme = t.id.into();
                p.theme_mode = ThemeMode::Light;
            } else {
                p.dark_theme = t.id.into();
                p.theme_mode = ThemeMode::Dark;
            }
        }
        if let Some(f) = c.terminal_font.as_deref().filter(|f| TERM_FONTS.contains(f)) {
            p.term_font = f.into();
        }
        if let Some(v) = c.copy_on_select {
            p.copy_on_select = v;
        }
        p
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, s);
        }
    }

    /// 지금 쓸 테마 (시스템이면 창 밝기를 따름)
    pub fn theme(&self, system_dark: bool) -> &'static ssh_term::ThemeDef {
        let dark = match self.theme_mode {
            ThemeMode::System => system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };
        if dark {
            ssh_term::theme_by_id(Some(&self.dark_theme))
        } else {
            ssh_term::theme_by_id(Some(&self.light_theme))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 기본은_라이트() {
        let p = Prefs::default();
        assert!(p.theme(true).light);
        assert!(!Prefs { theme_mode: ThemeMode::Dark, ..p.clone() }.theme(false).light);
        assert!(!Prefs { theme_mode: ThemeMode::System, ..p }.theme(true).light);
    }

    #[test]
    fn 옛_설정_옮김() {
        let c: ssh_core::store::LegacyConfig = serde_json::from_str(r#"{"terminal_theme":"github-dark","terminal_font":"Fira Code","copy_on_select":false}"#).unwrap();
        let p = Prefs::from_legacy(&c);
        assert_eq!((p.theme_mode, p.dark_theme.as_str(), p.term_font.as_str(), p.copy_on_select), (ThemeMode::Dark, "github-dark", "Fira Code", false));
        let p = Prefs::from_legacy(&Default::default());
        assert_eq!(p, Prefs::default());
    }

    #[test]
    fn 빈_파일도_읽힘() {
        let p: Prefs = serde_json::from_str("{\"term_size\":16}").unwrap();
        assert_eq!((p.term_size, p.theme_mode), (16.0, ThemeMode::Light));
    }
}
