//! 테마 구조체와 셀 색 계산. UI 라이브러리와 무관한 색 타입(Rgb8)을 씀.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rgb8(pub u8, pub u8, pub u8);

impl Rgb8 {
    pub fn hex(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    pub fn scale(self, f: f32) -> Self {
        let m = |v: u8| (v as f32 * f).round().clamp(0.0, 255.0) as u8;
        Rgb8(m(self.0), m(self.1), m(self.2))
    }

    /// self → other 쪽으로 t 만큼 섞기
    pub fn mix(self, other: Rgb8, t: f32) -> Self {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb8(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    pub fn luminance(self) -> f32 {
        let ch = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(self.0) + 0.7152 * ch(self.1) + 0.0722 * ch(self.2)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TermTheme {
    pub fg: Rgb8,
    pub bg: Rgb8,
    pub cursor: Rgb8,
    pub cursor_text: Rgb8,
    pub selection: Rgb8,
    /// 0~7 기본, 8~15 밝은 색
    pub ansi: [Rgb8; 16],
}

/// 앱 화면 색 (옛 앱의 CSS 변수와 같은 이름)
#[derive(Clone, Copy, Debug)]
pub struct UiTheme {
    pub bg: Rgb8,
    pub bg2: Rgb8,
    pub bg3: Rgb8,
    pub bg4: Rgb8,
    pub fg: Rgb8,
    pub fg_dim: Rgb8,
    pub accent: Rgb8,
    pub danger: Rgb8,
    pub border: Rgb8,
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeDef {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub group: &'static str,
    /// 밝은 테마 (화면 부품도 라이트 모드로)
    pub light: bool,
    pub term: TermTheme,
    pub ui: UiTheme,
}

/// 모든 테마 (다크 24 + 라이트 8), 표시 순서
pub fn all_themes() -> impl Iterator<Item = &'static ThemeDef> {
    crate::themes::THEMES.iter().chain(crate::themes_extra::EXTRA_THEMES.iter())
}

/// 고르기 화면의 묶음 (표시 순서)
pub fn all_groups() -> impl Iterator<Item = &'static (&'static str, &'static [&'static str])> {
    crate::themes::THEME_GROUPS.iter().chain(crate::themes_extra::EXTRA_GROUPS.iter()).filter(|(_, ids)| ids.iter().any(|id| all_themes().any(|t| t.id == *id)))
}

/// 이름으로 찾기 (없으면 기본 테마)
pub fn theme_by_id(id: Option<&str>) -> &'static ThemeDef {
    id.and_then(|id| all_themes().find(|t| t.id == id))
        .or_else(|| all_themes().find(|t| t.id == crate::themes::DEFAULT_THEME))
        .unwrap_or(&crate::themes::THEMES[0])
}

impl TermTheme {
    /// 256 색 팔레트의 기본값 (프로그램이 OSC 로 바꾼 값이 없을 때)
    pub fn default_color(&self, i: usize) -> Rgb8 {
        const FG: usize = NamedColor::Foreground as usize;
        const BG: usize = NamedColor::Background as usize;
        const CUR: usize = NamedColor::Cursor as usize;
        const DIM_BLACK: usize = NamedColor::DimBlack as usize;
        const BRIGHT_FG: usize = NamedColor::BrightForeground as usize;
        const DIM_FG: usize = NamedColor::DimForeground as usize;
        match i {
            0..=15 => self.ansi[i],
            16..=231 => {
                let n = i - 16;
                let v = |x: usize| if x == 0 { 0 } else { (55 + x * 40) as u8 };
                Rgb8(v(n / 36), v((n / 6) % 6), v(n % 6))
            }
            232..=255 => {
                let g = (8 + (i - 232) * 10) as u8;
                Rgb8(g, g, g)
            }
            FG | BRIGHT_FG => self.fg,
            BG => self.bg,
            CUR => self.cursor,
            DIM_FG => self.fg.scale(0.66),
            x if (DIM_BLACK..DIM_BLACK + 8).contains(&x) => self.ansi[x - DIM_BLACK].scale(0.66),
            _ => self.fg,
        }
    }

    pub fn resolve(&self, c: Color, colors: &Colors) -> Rgb8 {
        let idx = match c {
            Color::Spec(rgb) => return Rgb8(rgb.r, rgb.g, rgb.b),
            Color::Named(n) => n as usize,
            Color::Indexed(i) => i as usize,
        };
        match colors[idx] {
            Some(r) => Rgb8(r.r, r.g, r.b),
            None => self.default_color(idx),
        }
    }

    pub fn rgb(&self, i: usize, colors: &Colors) -> Rgb {
        let c = colors[i].map(|r| Rgb8(r.r, r.g, r.b)).unwrap_or_else(|| self.default_color(i));
        Rgb { r: c.0, g: c.1, b: c.2 }
    }
}

fn contrast(a: Rgb8, b: Rgb8) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// xterm 의 minimumContrastRatio 비슷하게: 글자와 배경 대비가 모자라면 글자를 밝게/어둡게 민다.
pub fn ensure_contrast(fg: Rgb8, bg: Rgb8, ratio: f32) -> Rgb8 {
    if ratio <= 1.0 || contrast(fg, bg) >= ratio {
        return fg;
    }
    // xterm.js minimumContrastRatio 처럼: 배경 반대쪽으로 먼저, 안 되면 다른 쪽으로. 둘 다 안 되면 더 나은 쪽
    let push = |target: Rgb8| {
        let mut c = fg;
        for _ in 0..12 {
            c = c.mix(target, 0.2);
            if contrast(c, bg) >= ratio {
                break;
            }
        }
        c
    };
    let (first, second) = if bg.luminance() < 0.5 { (Rgb8(255, 255, 255), Rgb8(0, 0, 0)) } else { (Rgb8(0, 0, 0), Rgb8(255, 255, 255)) };
    let a = push(first);
    if contrast(a, bg) >= ratio {
        return a;
    }
    let b = push(second);
    if contrast(b, bg) > contrast(a, bg) { b } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_bump() {
        let bg = Rgb8(0x28, 0x2c, 0x34);
        let dark = Rgb8(0x3f, 0x44, 0x51);
        let out = ensure_contrast(dark, bg, 4.5);
        assert!(contrast(out, bg) >= 4.5);
        assert_eq!(ensure_contrast(Rgb8(255, 255, 255), bg, 4.5), Rgb8(255, 255, 255));
        // ls 의 다른 사람 쓰기 가능 폴더(파랑 글자 + 초록 배경): 흰색으로는 모자라 검정 쪽으로
        let green = Rgb8(0x3f, 0xb9, 0x50);
        assert!(contrast(ensure_contrast(Rgb8(0x58, 0xa6, 0xff), green, 4.5), green) >= 4.5);
    }

    #[test]
    fn themes_load() {
        assert_eq!(crate::themes::THEMES.len(), 21);
        assert_eq!(all_themes().count(), 32);
        assert_eq!(all_themes().filter(|t| t.light).count(), 8);
        assert!(theme_by_id(Some("github-light")).light);
        assert!(all_themes().any(|t| t.light));
        // 묶음에 적힌 이름이 모두 실제 테마
        for (_, ids) in all_groups() {
            for id in ids.iter() {
                assert_eq!(theme_by_id(Some(id)).id, *id);
            }
        }
        assert_eq!(theme_by_id(Some("nope")).id, crate::themes::DEFAULT_THEME);
    }
}
