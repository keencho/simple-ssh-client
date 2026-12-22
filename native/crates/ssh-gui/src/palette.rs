//! 명령 팔레트 (Ctrl+Shift+P): 세션 열기와 화면 명령을 한 곳에서 찾기

use ssh_core::i18n::tr;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::app::{sid, Panel, Spec, SshWindow};
use crate::prefs::ThemeMode;

pub struct Palette {
    input: Entity<InputState>,
    sel: usize,
    /// 세션만 보이기 (탭 줄의 + 단추)
    sessions_only: bool,
    _sub: Subscription,
}

#[derive(Clone)]
enum Item {
    Shell(Spec),
    Cmd(&'static str),
}

struct Row {
    item: Item,
    icon: IconName,
    label: String,
    detail: String,
}

const CMDS: &[(&str, &str, IconName)] = &[
    ("settings", "설정", IconName::Settings),
    ("help", "도움말", IconName::CircleQuestionMark),
    ("reload", "세션 다시 읽기", IconName::RefreshCw),
    ("light", "라이트 테마", IconName::Sun),
    ("dark", "다크 테마", IconName::Moon),
    ("system", "시스템 테마", IconName::SunMoon),
    ("sidebar", "세션 목록 접기·펴기", IconName::PanelLeft),
    ("reopen", "닫은 탭 다시 열기", IconName::RotateCcw),
    ("files", "파일", IconName::FolderOpen),
    ("new-session", "새 세션", IconName::Plus),
    ("new-folder", "새 폴더", IconName::FolderPlus),
    ("export", "세션 내보내기", IconName::Download),
    ("import", "세션 가져오기", IconName::Upload),
    ("keys", "단축키 바꾸기", IconName::Keyboard),
];

pub fn open(w: &mut SshWindow, window: &mut Window, cx: &mut Context<SshWindow>) {
    open_with(w, false, window, cx);
}

pub fn open_sessions(w: &mut SshWindow, window: &mut Window, cx: &mut Context<SshWindow>) {
    open_with(w, true, window, cx);
}

fn open_with(w: &mut SshWindow, sessions_only: bool, window: &mut Window, cx: &mut Context<SshWindow>) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(if sessions_only { tr("세션 찾기") } else { tr("세션 · 명령 찾기") }));
    input.update(cx, |s, cx| s.focus(window, cx));
    let sub = cx.subscribe(&input, |w, _, ev: &InputEvent, cx| {
        if let InputEvent::Change = ev {
            if let Some(p) = w.palette.as_mut() {
                p.sel = 0;
            }
            cx.notify();
        }
    });
    w.palette = Some(Palette { input, sel: 0, sessions_only, _sub: sub });
    cx.notify();
}

fn rows(w: &SshWindow, cx: &App) -> Vec<Row> {
    let Some(p) = w.palette.as_ref() else { return vec![] };
    let q = p.input.read(cx).value().trim().to_lowercase();
    let hit = |s: &str| q.is_empty() || q.split_whitespace().all(|t| s.to_lowercase().contains(t));
    let mut out = vec![];
    for g in w.data.groups() {
        let folder = g.folder.map(|f| f.name.as_str()).unwrap_or("");
        for s in g.sessions {
            if hit(&format!("{} {folder} {} {}", s.name, s.user, s.host)) {
                let spec = Spec::of(s);
                let detail = if folder.is_empty() { spec.target.clone() } else { format!("{folder} · {}", spec.target) };
                out.push(Row { item: Item::Shell(spec), icon: IconName::SquareTerminal, label: s.name.clone(), detail });
            }
        }
    }
    if p.sessions_only {
        return out;
    }
    for (id, label, icon) in CMDS {
        let label = tr(label);
        if hit(label) {
            out.push(Row { item: Item::Cmd(id), icon: *icon, label: label.to_string(), detail: crate::keymap::key_for(&w.prefs.keymap, id) });
        }
    }
    out
}

fn run(w: &mut SshWindow, item: Item, window: &mut Window, cx: &mut Context<SshWindow>) {
    w.palette = None;
    match item {
        Item::Shell(spec) => w.open_or_focus(spec, window, cx),
        Item::Cmd(id) => match id {
            "settings" => w.open_panel("settings", cx),
            "keys" => w.open_panel("settings-keys", cx),
            "new-session" => w.edit_session(None, None, window, cx),
            "new-folder" => w.edit_folder(None, window, cx),
            "export" => w.export_sessions(cx),
            "import" => w.import_sessions(cx),
            "help" => w.panel = Panel::Help,
            "files" => {
                if w.tabs.is_empty() {
                    w.show_toast(tr("세션을 먼저 여세요"), cx);
                } else {
                    let ti = w.active;
                    w.toggle_files(ti, cx);
                }
            }
            "reload" => w.reload(cx),
            "light" => w.set_prefs(|p| p.theme_mode = ThemeMode::Light, window, cx),
            "dark" => w.set_prefs(|p| p.theme_mode = ThemeMode::Dark, window, cx),
            "system" => w.set_prefs(|p| p.theme_mode = ThemeMode::System, window, cx),
            "sidebar" => w.set_prefs(|p| p.sidebar_hidden = !p.sidebar_hidden, window, cx),
            "reopen" => w.reopen_closed(window, cx),
            _ => {}
        },
    }
    w.focus_active(window, cx);
    cx.notify();
}

/// 팔레트가 열려 있을 때 키 (처리했으면 true)
pub fn key(w: &mut SshWindow, key: &str, window: &mut Window, cx: &mut Context<SshWindow>) -> bool {
    let n = rows(w, cx).len();
    let Some(p) = w.palette.as_mut() else { return false };
    match key {
        "escape" => {
            w.palette = None;
            w.focus_active(window, cx);
        }
        "down" => p.sel = if n == 0 { 0 } else { (p.sel + 1) % n },
        "up" => p.sel = if n == 0 { 0 } else { (p.sel + n - 1) % n },
        "enter" => {
            let sel = p.sel;
            if let Some(r) = rows(w, cx).into_iter().nth(sel) {
                run(w, r.item, window, cx);
            }
        }
        _ => return false,
    }
    cx.notify();
    true
}

pub fn render(w: &SshWindow, cx: &mut Context<SshWindow>) -> AnyElement {
    let pal = w.pal;
    let Some(p) = w.palette.as_ref() else { return div().into_any_element() };
    let all = rows(w, cx);
    let sel = p.sel.min(all.len().saturating_sub(1));
    let mut list = v_flex().id("palette-list").max_h(px(380.0)).overflow_y_scroll().py_1();
    if all.is_empty() {
        list = list.child(div().px_4().py_3().text_sm().text_color(pal.dim).child(tr("없음")));
    }
    for (i, r) in all.into_iter().enumerate().take(60) {
        let item = r.item.clone();
        list = list.child(
            h_flex()
                .id(sid(format!("pal-{i}")))
                .mx_1()
                .px_3()
                .py_1p5()
                .gap_3()
                .rounded_md()
                .cursor_pointer()
                .when(i == sel, |e| e.bg(pal.accent.opacity(0.14)))
                .hover(|s| s.bg(pal.raised))
                .child(Icon::new(r.icon).small().text_color(pal.dim))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(r.label))
                .child(div().flex_none().text_xs().text_color(pal.dim).child(r.detail))
                .on_click(cx.listener(move |w, _, window, cx| run(w, item.clone(), window, cx))),
        );
    }
    let back = div()
        .id("palette-back")
        .absolute()
        .inset_0()
        .occlude()
        .bg(cx.theme().overlay.opacity(0.35))
        .flex()
        .justify_center()
        .items_start()
        .pt(px(72.0))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|w, _, window, cx| {
                w.palette = None;
                w.focus_active(window, cx);
                cx.notify();
            }),
        )
        .child(crate::anim::drop_in(
            v_flex()
                .w(px(560.0))
                .h_auto()
                .rounded_xl()
                .bg(pal.panel)
                .border_1()
                .border_color(pal.border)
                .shadow_lg()
                .overflow_hidden()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().p_2().border_b_1().border_color(pal.border).child(Input::new(&p.input).prefix(Icon::new(IconName::Search).small().text_color(pal.dim))))
                .child(list),
            "palette-card",
        ));
    crate::anim::fade(back, "palette-in").into_any_element()
}
