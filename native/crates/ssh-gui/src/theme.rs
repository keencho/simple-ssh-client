//! 옛 앱 테마(21개)를 gpui-component 테마 색에 입힘 — 사이드바·탭·다이얼로그까지 전부 같은 테마.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Rgba};
use ssh_term::{Rgb8, ThemeDef};

pub fn hsla(c: Rgb8) -> Hsla {
    Rgba { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: 1.0 }.into()
}

/// 두 색 섞기 (t = 0 이면 a, 1 이면 b)
fn mix(a: Rgb8, b: Rgb8, t: f32) -> Rgb8 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb8(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

pub fn hsla_a(c: Rgb8, a: f32) -> Hsla {
    let mut h = hsla(c);
    h.a = a;
    h
}

/// 흐린 글자가 배경에 묻히지 않게 (배경→본문 70% 지점보다 어두우면 올림)
pub fn readable_dim(dim: Rgb8, fg: Rgb8, bg: Rgb8) -> Rgb8 {
    let floor = bg.mix(fg, 0.68);
    if (dim.luminance() - bg.luminance()).abs() < (floor.luminance() - bg.luminance()).abs() {
        floor
    } else {
        dim
    }
}

/// 앱 곳곳에서 쓰는 색
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub fg: Hsla,
    pub dim: Hsla,
    pub accent: Hsla,
    pub danger: Hsla,
    pub border: Hsla,
    pub warn: Hsla,
    /// 완료 표시 (터미널 테마의 초록)
    pub ok: Hsla,
    pub star: Hsla,
    pub term_bg: Hsla,
}

impl Pal {
    pub fn new(t: &ThemeDef) -> Self {
        let u = &t.ui;
        Self {
            bg: hsla(u.bg),
            panel: hsla(u.bg2),
            raised: hsla(u.bg3),
            hover: hsla(u.bg4),
            fg: hsla(u.fg),
            dim: hsla(readable_dim(u.fg_dim, u.fg, u.bg2)),
            accent: hsla(u.accent),
            danger: hsla(u.danger),
            border: hsla(u.border),
            warn: hsla(Rgb8(0xf5, 0x9e, 0x0b)),
            ok: hsla(t.term.ansi[2]),
            star: hsla(Rgb8(0xfa, 0xcc, 0x15)),
            term_bg: hsla(t.term.bg),
        }
    }

    /// 사용률 막대 색 (90 이상 빨강, 70 이상 주황, 그 외 강조색)
    pub fn pct(&self, pct: f64) -> Hsla {
        if pct >= 90.0 {
            self.danger
        } else if pct >= 70.0 {
            self.warn
        } else {
            self.accent
        }
    }
}

pub fn apply(t: &ThemeDef, ui_font: &str, mono_font: &str, ui_size: f32, cx: &mut App) {
    Theme::change(if t.light { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
    let u = &t.ui;
    let fg = hsla(u.fg);
    let dim = hsla(readable_dim(u.fg_dim, u.fg, u.bg2));
    let accent = hsla(u.accent);
    // 강조색이 밝은 테마(예: GitHub Dark)는 강조 버튼 글자를 어둡게
    let on_accent = if u.accent.luminance() > 0.45 { hsla(Rgb8(0x10, 0x12, 0x16)) } else { hsla(Rgb8(255, 255, 255)) };
    let th = Theme::global_mut(cx);
    th.font_family = ui_font.to_string().into();
    th.mono_font_family = mono_font.to_string().into();
    th.font_size = gpui_kit::px(ui_size);
    th.radius = gpui_kit::px(6.0);
    th.radius_lg = gpui_kit::px(10.0);
    // 열고 닫는 움직임은 짧고 가볍게
    th.motion.duration_normal = std::time::Duration::from_millis(140);
    th.motion.duration_fast = std::time::Duration::from_millis(100);
    let c = &mut th.colors;
    c.background = hsla(u.bg);
    c.foreground = fg;
    c.border = hsla(u.border);
    c.input = hsla(u.border);
    c.ring = accent;
    c.muted = hsla(u.bg3);
    c.muted_foreground = dim;
    c.accent = hsla(u.bg4);
    c.accent_foreground = fg;
    c.primary = accent;
    c.primary_hover = hsla_a(u.accent, 0.9);
    c.primary_active = hsla_a(u.accent, 0.8);
    c.primary_foreground = on_accent;
    c.button_primary = accent;
    c.button_primary_hover = hsla_a(u.accent, 0.88);
    c.button_primary_active = hsla_a(u.accent, 0.78);
    c.button_primary_foreground = on_accent;
    c.button = hsla(u.bg3);
    c.button_hover = hsla(u.bg4);
    c.button_active = hsla(u.bg4);
    c.button_foreground = fg;
    c.button_danger = hsla(u.danger);
    c.button_danger_hover = hsla_a(u.danger, 0.88);
    c.button_danger_active = hsla_a(u.danger, 0.78);
    c.button_danger_foreground = hsla(Rgb8(255, 255, 255));
    c.secondary = hsla(u.bg3);
    c.secondary_hover = hsla(u.bg4);
    c.secondary_active = hsla(u.bg4);
    c.secondary_foreground = fg;
    c.danger = hsla(u.danger);
    c.danger_foreground = hsla(Rgb8(255, 255, 255));
    c.popover = hsla(u.bg2);
    c.popover_foreground = fg;
    c.list = hsla(u.bg2);
    c.list_hover = hsla(u.bg3);
    c.list_active = hsla_a(u.accent, 0.18);
    c.list_active_border = accent;
    c.sidebar = hsla(u.bg2);
    c.sidebar_foreground = fg;
    c.sidebar_border = hsla(u.border);
    c.sidebar_accent = hsla(u.bg3);
    c.sidebar_accent_foreground = fg;
    c.sidebar_primary = accent;
    c.tab_bar = hsla(u.bg2);
    c.tab = hsla(u.bg2);
    c.tab_active = hsla(t.term.bg);
    c.tab_foreground = dim;
    c.tab_active_foreground = fg;
    c.title_bar = hsla(u.bg2);
    c.title_bar_border = hsla(u.border);
    c.status_bar = hsla(u.bg2);
    c.status_bar_border = hsla(u.border);
    c.selection = hsla_a(u.accent, 0.35);
    c.scrollbar_thumb = hsla_a(u.fg_dim, 0.4);
    c.scrollbar_thumb_hover = hsla_a(u.fg_dim, 0.6);
    c.switch = hsla(u.bg4);
    // 손잡이는 켜고 꺼도 잘 보이게 흰색
    c.switch_thumb = hsla(Rgb8(0xF5, 0xF6, 0xF8));
    // 다이얼로그 뒤 배경: 뒤 글자가 흐릿하게만 보일 정도로 (다크 테마는 배경이 원래 검어서 글자를 눌러야 티가 남)
    c.overlay = hsla_a(Rgb8(0x05, 0x06, 0x0a), if t.light { 0.55 } else { 0.8 });
    c.window_border = hsla(u.border);
    // 메뉴·팝업: 뒤 목록과 구분되게 한 단계 띄운 배경
    // 다크: 목록보다 확실히 밝게 / 라이트: 흰색 쪽으로
    c.popover = hsla(if t.light { mix(u.bg, Rgb8(255, 255, 255), 0.6) } else { mix(u.bg3, u.fg, 0.07) });
    c.popover_foreground = fg;
    c.link = accent;
    // 부품(버튼·스위치 등)은 colors 가 아니라 tokens 에서 색을 읽으므로 같이 맞춤
    th.tokens = (&th.colors).into();
}
