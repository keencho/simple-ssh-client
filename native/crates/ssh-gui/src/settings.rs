//! 설정(가운데 창) · 도움말(오른쪽 패널). hop settings.rs 에서 가져옴

use ssh_core::i18n::{tr, trf};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssh_term::ThemeDef;

use crate::app::{icon_btn, sid, Panel, SshWindow, MONO};
use crate::prefs::{ThemeMode, TERM_FONTS};
use ssh_core::i18n::Lang;
use crate::theme::{hsla, Pal};

/// 설정 창의 분류
#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    General,
    Theme,
    Terminal,
    Keys,
    Log,
    App,
}

const TABS: &[(Tab, &str, IconName)] = &[
    (Tab::General, "일반", IconName::Settings),
    (Tab::Theme, "테마", IconName::Palette),
    (Tab::Terminal, "터미널", IconName::SquareTerminal),
    (Tab::Keys, "단축키", IconName::Keyboard),
    (Tab::Log, "로그", IconName::ScrollText),
    (Tab::App, "정보", IconName::Info),
];

/// 관련된 줄을 카드 하나로. 줄 사이는 가는 선. 제목이 비면 카드만
fn group(title: &'static str, rows: Vec<AnyElement>, pal: Pal) -> Div {
    let mut card = v_flex().rounded_lg().border_1().border_color(pal.border).bg(pal.panel);
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(div().w_full().px_3().when(i > 0, |e| e.border_t_1().border_color(pal.border)).child(r));
    }
    v_flex().gap_2().when(!title.is_empty(), |e| e.child(div().px_1().text_xs().font_weight(FontWeight::MEDIUM).text_color(pal.dim).child(title))).child(card)
}

/// 이름 왼쪽, 조절하는 것 오른쪽
fn line(label: &'static str, control: impl IntoElement) -> AnyElement {
    h_flex().w_full().min_h(px(44.0)).gap_3().text_sm().child(div().flex_1().min_w_0().child(label)).child(control).into_any_element()
}

/// 버튼 여럿 중 하나 고르기
pub fn segment<T: Copy + PartialEq + 'static>(id: &'static str, items: &[(T, &'static str)], cur: T, pal: Pal, on: impl Fn(T, &mut Window, &mut App) + 'static) -> impl IntoElement {
    let on = std::rc::Rc::new(on);
    let mut row = h_flex().flex_wrap().p_0p5().gap_0p5().rounded_lg().bg(pal.raised);
    for (i, (v, label)) in items.iter().enumerate() {
        let (v, sel) = (*v, *v == cur);
        let on = on.clone();
        row = row.child(
            div()
                .id((id, i))
                .px_3()
                .py_1()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(sel, |e| e.bg(pal.panel).shadow_xs().text_color(pal.fg))
                .when(!sel, |e| e.text_color(pal.dim).hover(|s| s.text_color(pal.fg)))
                .child(*label)
                .on_click(move |_, window, cx| on(v, window, cx)),
        );
    }
    row
}

fn swatch(t: &'static ThemeDef, sel: bool, pal: Pal) -> Stateful<Div> {
    let tm = &t.term;
    v_flex()
        .id(sid(format!("theme-{}", t.id)))
        .w(px(80.0))
        .gap_1()
        .cursor_pointer()
        .child(
            v_flex()
                .h(px(36.0))
                .p_1()
                .gap_1()
                .rounded_md()
                .border_2()
                .border_color(if sel { pal.accent } else { pal.border })
                .bg(hsla(tm.bg))
                .child(div().h(px(4.0)).w(px(40.0)).rounded_full().bg(hsla(tm.fg)))
                .child(h_flex().gap_0p5().children([1usize, 2, 3, 4, 5, 6].map(|i| div().size(px(7.0)).rounded_full().bg(hsla(tm.ansi[i]))))),
        )
        .child(div().text_xs().truncate().text_color(if sel { pal.fg } else { pal.dim }).child(t.name))
}

/// "Ctrl+Shift+T" 를 키 모양으로
pub fn key_chips(combo: &str, pal: Pal) -> Div {
    let mut row = h_flex().gap_1().flex_wrap().justify_end();
    for (i, alt) in crate::keymap::alternatives(combo).into_iter().enumerate() {
        if i > 0 {
            row = row.child(div().text_xs().text_color(pal.dim).child("/"));
        }
        for k in crate::keymap::parts(alt) {
            row = row.child(div().px_1().min_w(px(20.0)).h(px(20.0)).flex().items_center().justify_center().rounded(px(4.0)).border_1().border_color(pal.border).bg(pal.bg).text_xs().text_color(pal.fg).child(k));
        }
    }
    row
}

impl SshWindow {
    fn start_record(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.key_msg = None;
        self.recording = if self.recording == Some(id) { None } else { Some(id) };
        // 터미널·입력칸이 키를 먼저 먹지 않게 창으로 (받는 곳은 capture_keys)
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// 새 키를 받는 중이면 true (그 키는 다른 데로 안 넘김)
    pub fn on_record(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.recording else { return false };
        // 받는 중에 설정을 닫았으면 그만둠
        if self.panel != Panel::Settings {
            self.recording = None;
            return false;
        }
        if ks.key == "escape" && !ks.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return true;
        }
        let Some(combo) = crate::keymap::combo_of(ks) else { return true };
        match crate::keymap::set_key(&mut self.prefs.keymap, id, &combo) {
            Ok(()) => self.prefs.save(),
            Err(e) => self.key_msg = Some((id, e)),
        }
        self.recording = None;
        cx.notify();
        true
    }

    fn render_keys(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let custom = &self.prefs.keymap;
        let mut col = v_flex().gap_5();
        for g in crate::keymap::GROUPS {
            let mut rows: Vec<AnyElement> = vec![];
            for a in crate::keymap::ACTIONS.iter().filter(|a| a.group == *g) {
                let id = a.id;
                let rec = self.recording == Some(id);
                let chips = key_chips(&crate::keymap::key_for(custom, id), pal);
                let mut row = h_flex().min_h(px(30.0)).gap_1().text_sm().child(div().flex_1().min_w_0().child(tr(a.label)));
                if a.editable {
                    if crate::keymap::is_custom(custom, id) && !rec {
                        row = row.child(icon_btn(sid(format!("key-reset-{id}")), IconName::RotateCcw, tr("원래대로"), pal).size(px(22.0)).on_click(cx.listener(move |this, _, _, cx| {
                            this.key_msg = None;
                            crate::keymap::reset_key(&mut this.prefs.keymap, id);
                            this.prefs.save();
                            cx.notify();
                        })));
                    }
                    row = row.child(
                        h_flex()
                            .id(sid(format!("key-{id}")))
                            .h(px(28.0))
                            .min_w(px(96.0))
                            .px_1()
                            .justify_end()
                            .rounded_md()
                            .border_1()
                            .cursor_pointer()
                            .border_color(if rec { pal.accent } else { transparent_black() })
                            .when(rec, |e| e.bg(pal.accent.opacity(0.12)))
                            .hover(|s| s.border_color(if rec { pal.accent } else { pal.border }))
                            .child(if rec { div().px_1().text_xs().text_color(pal.accent).child(tr("새 키 입력")).into_any_element() } else { chips.into_any_element() })
                            .on_click(cx.listener(move |this, _, window, cx| this.start_record(id, window, cx))),
                    );
                } else {
                    row = row.child(Icon::new(IconName::Lock).xsmall().text_color(pal.dim)).child(chips.px_1());
                }
                let err = self.key_msg.as_ref().filter(|(m, _)| *m == id).map(|(_, m)| m.clone());
                rows.push(v_flex().w_full().py_1().child(row).when_some(err, |e, m| e.child(div().pb_1().text_xs().text_right().text_color(pal.danger).child(m))).into_any_element());
            }
            col = col.child(group(tr(g), rows, pal));
        }
        col
    }

    /// 오른쪽 패널 (도움말). 설정은 가운데 창이라 여기서 안 그림
    pub fn render_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pal = self.pal;
        let body: AnyElement = match self.panel {
            Panel::None | Panel::Settings => return None,
            Panel::Help => self.render_help(cx),
        };
        Some(
            v_flex()
                .id("panel")
                .w(px(400.0))
                .h_full()
                .flex_none()
                .bg(pal.panel)
                .shadow_lg()
                .border_l_1()
                .border_color(pal.border)
                // 패널 안 클릭·휠이 뒤 화면으로 새지 않게
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .px_4()
                        .py_2()
                        .child(div().flex_1().truncate().font_weight(FontWeight::SEMIBOLD).child(tr("도움말")))
                        .child(icon_btn("panel-close", IconName::X, format!("{}  Esc", tr("닫기")), pal).on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Help, window, cx)))),
                )
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
    }

    /// 설정: 가운데 창. 왼쪽 분류, 오른쪽 내용
    pub fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        let mut nav = v_flex().w(px(168.0)).flex_none().h_full().p_2().gap_0p5().bg(pal.panel).border_r_1().border_color(pal.border).child(div().px_2().pt_2().pb_3().font_weight(FontWeight::SEMIBOLD).child(tr("설정")));
        for (tab, name, icon) in TABS {
            let (tab, on) = (*tab, self.settings_tab == *tab);
            nav = nav.child(
                h_flex()
                    .id(sid(format!("set-{name}")))
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(if on { pal.fg } else { pal.dim })
                    .when(on, |e| e.bg(pal.accent.opacity(0.14)))
                    .when(!on, |e| e.hover(|s| s.bg(pal.raised).text_color(pal.fg)))
                    .child(Icon::new(*icon).small().text_color(if on { pal.accent } else { pal.dim }))
                    .child(tr(name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = tab;
                        this.recording = None;
                        this.key_msg = None;
                        cx.notify();
                    })),
            );
        }
        let tab = self.settings_tab;
        let title = TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.1);
        let body = match tab {
            Tab::General => self.set_general(cx).into_any_element(),
            Tab::Theme => self.set_theme(cx).into_any_element(),
            Tab::Terminal => self.set_terminal(cx).into_any_element(),
            Tab::Keys => self.render_keys(cx).into_any_element(),
            Tab::Log => self.set_log(cx).into_any_element(),
            Tab::App => self.set_app(cx).into_any_element(),
        };
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(52.0))
                    .pl_6()
                    .pr_3()
                    .gap_2()
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(tr(title)))
                    .when(tab == Tab::Keys, |e| {
                        e.child(Button::new("keys-reset").icon(Icon::new(IconName::RotateCcw)).label(tr("모두 원래대로")).small().ghost().disabled(self.prefs.keymap.is_empty()).on_click(cx.listener(|this, _, _, cx| {
                            this.key_msg = None;
                            this.prefs.keymap.clear();
                            this.prefs.save();
                            cx.notify();
                        })))
                    })
                    .child(icon_btn("settings-close", IconName::X, format!("{}  Esc", tr("닫기")), pal).on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Settings, window, cx)))),
            )
            // 분류마다 스크롤 자리를 따로
            .child(div().id(sid(format!("set-body-{title}"))).flex_1().min_h_0().overflow_y_scroll().px_6().pb_6().child(body));
        let back = div()
            .id("settings-back")
            .absolute()
            .inset_0()
            .occlude()
            .p(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().overlay.opacity(0.35))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Settings, window, cx)))
            .child(crate::anim::rise(
                h_flex()
                    .w(px(780.0))
                    .max_w_full()
                    .h(px(600.0))
                    .max_h_full()
                    .items_start()
                    .rounded_xl()
                    .overflow_hidden()
                    .bg(pal.bg)
                    .border_1()
                    .border_color(pal.border)
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(nav)
                    .child(content),
                "settings-card",
            ));
        crate::anim::fade(back, "settings-in").into_any_element()
    }

    fn pref_switch(&self, id: &'static str, on: bool, f: fn(&mut crate::prefs::Prefs, bool), cx: &mut Context<Self>) -> Switch {
        Switch::new(id).checked(on).on_click(cx.listener(move |this, v: &bool, window, cx| {
            let v = *v;
            this.set_prefs(|p| f(p, v), window, cx);
        }))
    }

    fn set_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, p) = (self.pal, &self.prefs);
        let me = cx.entity().downgrade();
        let lang = segment("lang", &[(None, tr("시스템")), (Some(Lang::Ko), "한국어"), (Some(Lang::En), "English")], p.lang, pal, move |l, w, cx| {
            let _ = me.update(cx, |this, cx| this.set_prefs(|p| p.lang = l, w, cx));
        });
        v_flex()
            .gap_5()
            .child(group("", vec![line(tr("언어"), lang)], pal))
            .child(group(tr("종료"), vec![line(tr("셸이 열려 있으면 끝낼 때 묻기"), self.pref_switch("confirm", p.confirm_quit, |p, v| p.confirm_quit = v, cx))], pal))
            .child(group(
                tr("화면"),
                vec![
                    line(tr("세션 목록"), self.pref_switch("sidebar", !p.sidebar_hidden, |p, v| p.sidebar_hidden = !v, cx)),
                    line(tr("상태 바"), self.pref_switch("statusbar", p.statusbar, |p, v| p.statusbar = v, cx)),
                ],
                pal,
            ))
    }

    fn set_theme(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, p) = (self.pal, &self.prefs);
        let me = cx.entity().downgrade();
        let mode = segment("mode", &[(ThemeMode::System, tr("시스템")), (ThemeMode::Light, tr("라이트")), (ThemeMode::Dark, tr("다크"))], p.theme_mode, pal, move |m, w, cx| {
            let _ = me.update(cx, |this, cx| this.set_prefs(|p| p.theme_mode = m, w, cx));
        });
        let mut col = v_flex().gap_5().child(group("", vec![line(tr("밝기"), mode)], pal));
        // 지금 쓰는 쪽만. 시스템이면 둘 다
        for (label, light) in [("라이트 테마", true), ("다크 테마", false)] {
            if p.theme_mode == (if light { ThemeMode::Dark } else { ThemeMode::Light }) {
                continue;
            }
            let cur = if light { &p.light_theme } else { &p.dark_theme };
            let mut grid = h_flex().flex_wrap().gap_3().py_3();
            for t in ssh_term::all_themes().filter(|t| t.light == light) {
                grid = grid.child(swatch(t, t.id == cur, pal).on_click(cx.listener(move |this, _, window, cx| {
                    this.set_prefs(|p| *(if light { &mut p.light_theme } else { &mut p.dark_theme }) = t.id.to_string(), window, cx)
                })));
            }
            col = col.child(group(tr(label), vec![grid.into_any_element()], pal));
        }
        col
    }

    fn set_terminal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (pal, p) = (self.pal, &self.prefs);
        let fonts: Vec<(&'static str, &'static str)> = TERM_FONTS.iter().map(|f| (*f, *f)).collect();
        let cur_font = TERM_FONTS.iter().copied().find(|f| *f == p.term_font).unwrap_or(TERM_FONTS[0]);
        let (m1, m2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let font = segment("font", &fonts, cur_font, pal, move |f, w, cx| {
            let _ = m1.update(cx, |this, cx| this.set_prefs(|p| p.term_font = f.to_string(), w, cx));
        });
        let height = segment("lh", &[(10u8, tr("좁게")), (12, tr("보통")), (14, tr("넓게"))], (p.line_height * 10.0).round() as u8, pal, move |v, w, cx| {
            let _ = m2.update(cx, |this, cx| this.set_prefs(|p| p.line_height = v as f32 / 10.0, w, cx));
        });
        let size = h_flex()
            .gap_1()
            .child(icon_btn("fs-down", IconName::Minus, format!("{}  Ctrl+-", tr("작게")), pal).on_click(cx.listener(|this, _, window, cx| this.font_step(-1, window, cx))))
            .child(div().w(px(32.0)).text_center().font_family(MONO).child(format!("{:.0}", p.term_size)))
            .child(icon_btn("fs-up", IconName::Plus, format!("{}  Ctrl+=", if ssh_core::i18n::is_en() { "Larger" } else { "크게" }), pal).on_click(cx.listener(|this, _, window, cx| this.font_step(1, window, cx))));
        // 글꼴 이름이 길어 한 줄에 다 안 들어감 → 제목 아래에 놓음
        let font_row = v_flex().w_full().py_3().gap_2().text_sm().child(tr("글꼴")).child(font).into_any_element();
        v_flex()
            .gap_5()
            .child(group(tr("글자"), vec![font_row, line(tr("크기"), size), line(tr("줄 간격"), height)], pal))
            .child(group(
                tr("동작"),
                vec![
                    line(tr("커서 깜빡임"), self.pref_switch("blink", p.cursor_blink, |p, v| p.cursor_blink = v, cx)),
                    line(tr("끌어 선택하면 복사"), self.pref_switch("cos", p.copy_on_select, |p, v| p.copy_on_select = v, cx)),
                ],
                pal,
            ))
    }

    fn set_log(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let on = ssh_core::store::load_config().ssh_verbose.unwrap_or(false);
        let custom = ssh_core::store::load_config().log_dir.is_some_and(|d| !d.trim().is_empty());
        let dir = ssh_core::store::log_dir();
        let shown = dir.display().to_string();
        let verbose = Switch::new("verbose").checked(on).on_click(cx.listener(|this, v: &bool, _, cx| {
            if let Err(e) = ssh_core::store::set_config("ssh_verbose", Some((*v).into())) {
                this.show_toast(e, cx);
            }
            cx.notify();
        }));
        let path = div()
            .id("log-dir")
            .max_w(px(360.0))
            .truncate()
            .text_xs()
            .font_family(MONO)
            .text_color(pal.dim)
            .cursor_pointer()
            .hover(|s| s.text_color(pal.accent))
            .tooltip(crate::app::tip(tr("열기")))
            .child(shown)
            .on_click(move |_, _, _| {
                let _ = std::fs::create_dir_all(&dir);
                let _ = open::that(&dir);
            });
        let buttons = h_flex()
            .gap_2()
            .child(Button::new("log-change").label(tr("바꾸기")).small().outline().on_click(cx.listener(|_, _, _, cx| {
                let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(p))) = rx.await {
                        if let Some(p) = p.into_iter().next() {
                            let _ = this.update(cx, |this, cx| {
                                if let Err(e) = ssh_core::store::set_config("log_dir", Some(p.display().to_string().into())) {
                                    this.show_toast(e, cx);
                                }
                                cx.notify();
                            });
                        }
                    }
                })
                .detach();
            })))
            .when(custom, |e| {
                e.child(Button::new("log-reset").label(tr("기본값")).small().ghost().on_click(cx.listener(|this, _, _, cx| {
                    let _ = ssh_core::store::set_config("log_dir", None);
                    this.show_toast(tr("기본 폴더로 바꿈"), cx);
                    cx.notify();
                })))
            });
        let clear = Button::new("log-clear").label(tr("다 지우기")).small().outline().on_click(cx.listener(|this, _, _, cx| {
            let n = ssh_core::store::clear_logs();
            this.show_toast(trf("로그 {}개 지움", &[&n.to_string()]), cx);
        }));
        v_flex()
            .gap_5()
            .child(group("", vec![line(tr("접속 과정 기록"), verbose)], pal))
            .child(group(tr("로그 폴더"), vec![line(tr("위치"), path), line(tr("폴더"), buttons), line(tr("로그 파일"), clear)], pal))
    }

    fn update_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let u = &self.upd;
        let msg = u.msg.clone();
        let button = match (&u.release, u.busy) {
            (_, true) => None,
            (Some(r), false) => Some(Button::new("upd-install").label(ssh_core::i18n::trf("{} 설치", &[&r.version])).small().primary().on_click(cx.listener(|this, _, _, cx| this.ask_update(cx)))),
            (None, false) => Some(Button::new("upd-check").label(tr("확인")).small().outline().on_click(cx.listener(|this, _, _, cx| this.check_update(false, cx)))),
        };
        h_flex().gap_2().when_some(msg, |e, m| e.child(div().text_xs().text_color(pal.dim).child(m))).children(button)
    }

    fn set_app(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let sessions = h_flex()
            .gap_2()
            .child(Button::new("export").label(tr("내보내기")).small().outline().on_click(cx.listener(|this, _, _, cx| this.export_sessions(cx))))
            .child(Button::new("import").label(tr("가져오기")).small().outline().on_click(cx.listener(|this, _, window, cx| {
                this.toggle_panel(Panel::Settings, window, cx);
                this.import_sessions(cx);
            })));
        let data = ssh_core::paths::data_dir().display().to_string();
        let dir = data.clone();
        v_flex().gap_5().child(group(
            "",
            vec![
                line(tr("버전"), div().text_color(pal.dim).child(env!("CARGO_PKG_VERSION"))),
                line(
                    tr("데이터 폴더"),
                    div()
                        .id("data-dir")
                        .max_w(px(360.0))
                        .truncate()
                        .text_xs()
                        .font_family(MONO)
                        .text_color(pal.dim)
                        .cursor_pointer()
                        .hover(|s| s.text_color(pal.accent))
                        .tooltip(crate::app::tip(tr("열기")))
                        .child(data)
                        .on_click(move |_, _, _| {
                            let _ = open::that(&dir);
                        }),
                ),
                line(tr("세션 파일"), sessions),
                line(tr("업데이트"), self.update_row(cx)),
            ],
            pal,
        ))
    }
}
