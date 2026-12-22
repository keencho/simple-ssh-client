//! 세션·폴더 고치기: 세션 편집 창, 폴더 이름 창, 지우기·가져오기 확인. 옛 앱 SessionModal 과 같은 칸·규칙.
//! 저장은 늘 파일을 새로 읽어 고친 뒤 쓴다 (옛 앱과 같음, 다른 곳에서 고친 것을 덮지 않게).

use ssh_core::i18n::{tr, trf};
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ssh_core::store::{JumpHost, Session, SessionsData};

use crate::app::{sid, SshWindow};
use crate::theme::Pal;

/// 키 접속 · 비밀번호 접속 입력칸 묶음 (대상 서버와 jump host 가 같은 모양)
pub struct Login {
    pub host: Entity<InputState>,
    pub port: Entity<InputState>,
    pub user: Entity<InputState>,
    pub key: Entity<InputState>,
    pub pw: Entity<InputState>,
    pub password: bool,
    pub store: bool,
    /// 자격 증명 관리자에 이미 있음 (비워 두면 그대로)
    pub saved: bool,
}

pub struct SessionForm {
    /// 고치는 세션 (새로 만들면 None)
    pub id: Option<String>,
    base: Session,
    pub name: Entity<InputState>,
    pub main: Login,
    pub folder: Option<String>,
    pub use_jump: bool,
    pub jump: Login,
    pub error: Option<String>,
    _subs: Vec<Subscription>,
}

pub enum Confirm {
    DeleteSession(String, String),
    DeleteFolder(String, String),
    Import(PathBuf),
    /// 열린 셸이 있을 때 업데이트
    Update,
}

/// 구독은 창이 떠 있는 동안 들고 있기만 함
#[allow(dead_code)]
pub enum Dialog {
    Session(Box<SessionForm>),
    /// 폴더 만들기(id 없음)·이름 바꾸기
    Folder(Option<String>, Entity<InputState>, Subscription),
    Confirm(Confirm),
}

fn input(window: &mut Window, cx: &mut Context<SshWindow>, value: &str, placeholder: &str) -> Entity<InputState> {
    let (v, p) = (value.to_string(), placeholder.to_string());
    cx.new(|cx| InputState::new(window, cx).placeholder(p).default_value(v))
}

fn login(window: &mut Window, cx: &mut Context<SshWindow>, host: &str, port: u16, user: &str, key: &str, method: &str, store: bool, saved: bool) -> Login {
    Login {
        host: input(window, cx, host, tr("호스트")),
        port: input(window, cx, &port.to_string(), "22"),
        user: input(window, cx, user, tr("사용자")),
        key: input(window, cx, key, tr("키 파일 경로")),
        pw: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(if saved { tr("저장됨 · 바꿀 때만 입력") } else { tr("비밀번호") })),
        password: method == "password",
        store,
        saved,
    }
}

fn val(e: &Entity<InputState>, cx: &App) -> String {
    e.read(cx).value().trim().to_string()
}

impl SshWindow {
    /// 파일을 새로 읽어 고치고 저장. 실패하면 알림
    pub fn commit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut SessionsData)) -> bool {
        let r = ssh_core::store::load().and_then(|mut d| {
            f(&mut d);
            ssh_core::store::save(&d).map(|_| d)
        });
        match r {
            Ok(d) => {
                self.data = d;
                self.load_error = None;
                cx.notify();
                true
            }
            Err(e) => {
                self.show_toast(format!("{}: {e}", tr("저장하지 못했습니다")), cx);
                false
            }
        }
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// 새 세션 (folder 에) 또는 고치기
    pub fn edit_session(&mut self, id: Option<String>, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let base = match &id {
            Some(i) => match self.data.session(i) {
                Some(s) => s.clone(),
                None => return,
            },
            None => Session::blank(folder),
        };
        let saved_main = id.as_deref().is_some_and(|i| ssh_core::secret::get(i, false).is_some());
        let saved_jump = id.as_deref().is_some_and(|i| ssh_core::secret::get(i, true).is_some());
        let main = login(window, cx, &base.host, base.port, &base.user, &base.key_file, &base.auth_method, base.store_password, saved_main);
        let j = base.jump_host.clone().unwrap_or(JumpHost { host: String::new(), port: 22, user: String::new(), key_file: String::new(), auth_method: "key".into(), store_password: true, extra: Default::default() });
        let jump = login(window, cx, &j.host, j.port, &j.user, &j.key_file, &j.auth_method, j.store_password, saved_jump);
        let name = input(window, cx, &base.name, tr("이름"));
        name.update(cx, |s, cx| s.focus(window, cx));
        // 어느 칸에서든 Enter 면 저장
        let mut subs = vec![];
        for e in [&name, &main.host, &main.port, &main.user, &main.key, &main.pw, &jump.host, &jump.port, &jump.user, &jump.key, &jump.pw] {
            subs.push(cx.subscribe_in(e, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.save_session(window, cx);
                }
            }));
        }
        let form = SessionForm { id, folder: base.folder_id.clone(), use_jump: base.jump_host.is_some(), base, name, main, jump, error: None, _subs: subs };
        self.dialog = Some(Dialog::Session(Box::new(form)));
        self.palette = None;
        cx.notify();
    }

    fn save_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Session(f)) = &mut self.dialog else { return };
        let read = |l: &Login, cx: &App| (val(&l.host, cx), val(&l.port, cx), val(&l.user, cx), val(&l.key, cx), l.pw.read(cx).value().to_string());
        let (name, (host, port, user, key, pw)) = (val(&f.name, cx), read(&f.main, cx));
        let fail = |f: &mut SessionForm, m: &str, cx: &mut Context<Self>| {
            f.error = Some(m.to_string());
            cx.notify();
        };
        if name.is_empty() || host.is_empty() || user.is_empty() {
            return fail(f, tr("이름·호스트·사용자를 넣어 주세요"), cx);
        }
        let Ok(port) = (if port.is_empty() { Ok(22) } else { port.parse::<u16>() }) else { return fail(f, tr("포트는 숫자로 넣어 주세요"), cx) };
        let need_pw = |l: &Login, typed: &str| l.password && l.store && !l.saved && typed.is_empty();
        if need_pw(&f.main, &pw) {
            return fail(f, tr("비밀번호를 넣어 주세요"), cx);
        }
        if !f.main.password && key.is_empty() {
            return fail(f, tr("키 파일을 골라 주세요"), cx);
        }
        let mut s = f.base.clone();
        s.name = name;
        s.host = host;
        s.port = port;
        s.user = user;
        s.auth_method = if f.main.password { "password" } else { "key" }.into();
        s.key_file = if f.main.password { String::new() } else { key };
        s.store_password = f.main.store;
        s.folder_id = f.folder.clone();
        let mut jpw = String::new();
        s.jump_host = if f.use_jump {
            let (jh, jp, ju, jk, p) = read(&f.jump, cx);
            if jh.is_empty() || ju.is_empty() {
                return fail(f, tr("jump host 의 호스트·사용자를 넣어 주세요"), cx);
            }
            let Ok(jp) = (if jp.is_empty() { Ok(22) } else { jp.parse::<u16>() }) else { return fail(f, tr("jump host 포트는 숫자로 넣어 주세요"), cx) };
            if need_pw(&f.jump, &p) {
                return fail(f, tr("jump host 비밀번호를 넣어 주세요"), cx);
            }
            if !f.jump.password && jk.is_empty() {
                return fail(f, tr("jump host 키 파일을 골라 주세요"), cx);
            }
            jpw = p;
            let extra = f.base.jump_host.as_ref().map(|j| j.extra.clone()).unwrap_or_default();
            Some(JumpHost { host: jh, port: jp, user: ju, key_file: if f.jump.password { String::new() } else { jk }, auth_method: if f.jump.password { "password" } else { "key" }.into(), store_password: f.jump.store, extra })
        } else {
            None
        };
        let editing = f.id.clone();
        let mut new_id = String::new();
        let ok = self.commit(cx, |d| match &editing {
            Some(_) => d.update_session(s.clone()),
            None => new_id = d.add_session(s.clone()),
        });
        if !ok {
            return;
        }
        if editing.is_none() {
            s.id = new_id;
        }
        if let Err(e) = ssh_core::secret::apply(&s, Some(&pw), Some(&jpw)) {
            self.show_toast(e, cx);
        }
        self.show_toast(if editing.is_some() { tr("저장됨") } else { tr("세션 추가됨") }, cx);
        self.close_dialog(window, cx);
    }

    pub fn copy_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut new = None;
        if self.commit(cx, |d| new = d.copy_session(id)) {
            if let Some(n) = new {
                ssh_core::secret::copy(id, &n);
                self.show_toast(tr("복사됨"), cx);
            }
        }
    }

    pub fn ask_delete_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self.data.session(id).map(|s| s.name.clone()).unwrap_or_default();
        self.dialog = Some(Dialog::Confirm(Confirm::DeleteSession(id.to_string(), name)));
        cx.notify();
    }

    pub fn ask_delete_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self.data.folders.iter().find(|f| f.id == id).map(|f| f.name.clone()).unwrap_or_default();
        self.dialog = Some(Dialog::Confirm(Confirm::DeleteFolder(id.to_string(), name)));
        cx.notify();
    }

    /// 폴더 만들기(id 없음) · 이름 바꾸기
    pub fn edit_folder(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let cur = id.as_deref().and_then(|i| self.data.folders.iter().find(|f| f.id == i)).map(|f| f.name.clone()).unwrap_or_default();
        let inp = input(window, cx, &cur, tr("폴더 이름"));
        inp.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&inp, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.save_folder(window, cx);
            }
        });
        self.dialog = Some(Dialog::Folder(id, inp, sub));
        self.palette = None;
        cx.notify();
    }

    fn save_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Folder(id, inp, _)) = &self.dialog else { return };
        let name = val(inp, cx);
        if name.is_empty() {
            return;
        }
        let id = id.clone();
        if self.commit(cx, |d| match &id {
            Some(i) => d.rename_folder(i, &name),
            None => {
                d.add_folder(&name);
            }
        }) {
            self.close_dialog(window, cx);
        }
    }

    fn run_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Confirm(c)) = self.dialog.take() else { return };
        match c {
            Confirm::DeleteSession(id, _) => {
                if self.commit(cx, |d| d.remove_session(&id)) {
                    ssh_core::secret::forget(&id);
                    self.show_toast(tr("지움"), cx);
                }
            }
            Confirm::DeleteFolder(id, _) => {
                self.commit(cx, |d| d.remove_folder(&id));
            }
            Confirm::Update => self.install_update(cx),
            Confirm::Import(path) => match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<SessionsData>(&s).map_err(|e| trf("세션 파일 모양이 아닙니다 ({})", &[&e.to_string()]))) {
                Ok(new) => {
                    if self.commit(cx, |d| *d = new) {
                        self.show_toast(tr("가져옴"), cx);
                    }
                }
                Err(e) => self.show_toast(format!("{}: {e}", tr("가져오지 못했습니다")), cx),
            },
        }
        self.close_dialog(window, cx);
    }

    /// 세션 파일을 다른 곳에 저장 (옛 앱 내보내기와 같은 JSON)
    pub fn export_sessions(&mut self, cx: &mut Context<Self>) {
        let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let rx = cx.prompt_for_new_path(&dir, Some("sessions.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |w, cx| {
                    let r = serde_json::to_string_pretty(&w.data).map_err(|e| e.to_string()).and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()));
                    w.show_toast(match r {
                        Ok(()) => tr("내보냄").to_string(),
                        Err(e) => format!("{}: {e}", tr("내보내지 못했습니다")),
                    }, cx);
                });
            }
        })
        .detach();
    }

    /// 세션 파일 가져오기: 지금 목록을 통째로 바꾸므로 먼저 묻는다
    pub fn import_sessions(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update(cx, |w, cx| {
                        w.dialog = Some(Dialog::Confirm(Confirm::Import(p)));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn pick_key(&mut self, jump: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |w, window, cx| {
                        if let Some(Dialog::Session(f)) = &w.dialog {
                            let e = if jump { f.jump.key.clone() } else { f.main.key.clone() };
                            e.update(cx, |s, cx| s.set_value(p.display().to_string(), window, cx));
                        }
                    });
                }
            }
        })
        .detach();
    }

    // ───────── 그리기 ─────────

    pub fn render_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pal = self.pal;
        let (title, body, ok_label, danger, width): (String, AnyElement, &str, bool, f32) = match self.dialog.as_ref()? {
            Dialog::Session(f) => (if f.id.is_some() { tr("세션 편집").into() } else { tr("새 세션").into() }, self.render_form(f, cx).into_any_element(), tr("저장"), false, 560.0),
            Dialog::Folder(id, inp, _) => (if id.is_some() { tr("폴더 이름 바꾸기").into() } else { tr("새 폴더").into() }, div().px_5().py_4().child(Input::new(inp)).into_any_element(), tr("저장"), false, 400.0),
            Dialog::Confirm(c) => {
                let (t, m, ok) = match c {
                    Confirm::DeleteSession(_, n) => (trf("{} 지우기", &[n]), tr("저장된 비밀번호도 같이 지웁니다").to_string(), tr("지우기")),
                    Confirm::DeleteFolder(_, n) => (trf("{} 폴더 지우기", &[n]), tr("안의 세션은 폴더 없음으로 옮깁니다").to_string(), tr("지우기")),
                    Confirm::Update => (tr("업데이트").to_string(), trf("열린 셸 {}개가 끊기고 새 버전으로 다시 시작합니다", &[&self.shells_open().to_string()]), tr("업데이트")),
                    Confirm::Import(p) => (tr("세션 가져오기").to_string(), trf("지금 세션 목록을 {} 의 내용으로 바꿉니다", &[&p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]), tr("가져오기")),
                };
                (t, div().px_5().py_4().text_sm().text_color(pal.dim).child(m).into_any_element(), ok, true, 400.0)
            }
        };
        let ok = Button::new("dlg-ok").label(ok_label).small().when(danger, |b| b.danger()).when(!danger, |b| b.primary()).on_click(cx.listener(|this, _, window, cx| match this.dialog {
            Some(Dialog::Session(_)) => this.save_session(window, cx),
            Some(Dialog::Folder(..)) => this.save_folder(window, cx),
            Some(Dialog::Confirm(_)) => this.run_confirm(window, cx),
            None => {}
        }));
        let card = v_flex()
            .w(px(width))
            .max_w_full()
            .max_h_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(pal.bg)
            .border_1()
            .border_color(pal.border)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(h_flex().px_5().pt_4().pb_1().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().flex_1().min_h_0().child(body))
            .child(
                h_flex()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .justify_end()
                    .border_t_1()
                    .border_color(pal.border)
                    .child(Button::new("dlg-cancel").label(tr("취소")).small().ghost().on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .child(ok),
            );
        let back = div()
            .id("dialog-back")
            .absolute()
            .inset_0()
            .occlude()
            .p(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().overlay.opacity(0.35))
            .child(crate::anim::rise(card, "dialog-card"));
        Some(crate::anim::fade(back, "dialog-in").into_any_element())
    }

    fn render_form(&self, f: &SessionForm, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        // 폴더 고르기
        let mut folders = h_flex().flex_wrap().gap_1();
        let mut list: Vec<(Option<String>, String)> = vec![(None, tr("폴더 없음").into())];
        let mut fs: Vec<_> = self.data.folders.iter().collect();
        fs.sort_by_key(|f| f.order);
        list.extend(fs.into_iter().map(|f| (Some(f.id.clone()), f.name.clone())));
        for (i, (id, name)) in list.into_iter().enumerate() {
            let on = f.folder == id;
            folders = folders.child(
                div()
                    .id(("fold-pick", i))
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .border_1()
                    .text_sm()
                    .cursor_pointer()
                    .border_color(if on { pal.accent } else { pal.border })
                    .when(on, |e| e.bg(pal.accent.opacity(0.14)).text_color(pal.fg))
                    .when(!on, |e| e.text_color(pal.dim).hover(|s| s.text_color(pal.fg)))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Dialog::Session(f)) = &mut this.dialog {
                            f.folder = id.clone();
                        }
                        cx.notify();
                    })),
            );
        }
        let use_jump = f.use_jump;
        v_flex()
            .id("session-form")
            .max_h(px(560.0))
            .overflow_y_scroll()
            .px_5()
            .py_3()
            .gap_4()
            .child(field(tr("이름"), Input::new(&f.name).into_any_element(), pal))
            .child(self.render_login(&f.main, false, cx))
            .child(field(tr("폴더"), folders.into_any_element(), pal))
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex().gap_2().text_sm().child(div().flex_1().child(tr("jump host 경유"))).child(Switch::new("use-jump").checked(use_jump).on_click(cx.listener(|this, v: &bool, _, cx| {
                            if let Some(Dialog::Session(f)) = &mut this.dialog {
                                f.use_jump = *v;
                            }
                            cx.notify();
                        }))),
                    )
                    .when(use_jump, |e| e.child(div().pl_3().border_l_2().border_color(pal.border).child(self.render_login(&f.jump, true, cx)))),
            )
            .when_some(f.error.clone(), |e, m| e.child(h_flex().gap_2().text_sm().text_color(pal.danger).child(Icon::new(IconName::CircleAlert).small()).child(m)))
    }

    fn render_login(&self, l: &Login, jump: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let set = move |this: &mut SshWindow, f: &dyn Fn(&mut Login)| {
            if let Some(Dialog::Session(form)) = &mut this.dialog {
                f(if jump { &mut form.jump } else { &mut form.main });
            }
        };
        let method = h_flex().p_0p5().gap_0p5().rounded_lg().bg(pal.raised).children([(false, tr("키 파일")), (true, tr("비밀번호"))].map(|(pw, label)| {
            let on = l.password == pw;
            div()
                .id(sid(format!("auth-{jump}-{pw}")))
                .px_3()
                .py_0p5()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(on, |e| e.bg(pal.panel).shadow_xs().text_color(pal.fg))
                .when(!on, |e| e.text_color(pal.dim).hover(|s| s.text_color(pal.fg)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, &|l| l.password = pw);
                    cx.notify();
                }))
        }));
        let cred: AnyElement = if l.password {
            v_flex()
                .gap_2()
                .child(Input::new(&l.pw).mask_toggle())
                .child(
                    h_flex().gap_2().text_sm().text_color(pal.dim).child(div().flex_1().child(tr("비밀번호 저장"))).child(Switch::new(sid(format!("store-{jump}"))).checked(l.store).on_click(cx.listener(move |this, v: &bool, _, cx| {
                        let v = *v;
                        set(this, &|l| l.store = v);
                        cx.notify();
                    }))),
                )
                .when(!l.store, |e| e.child(div().text_xs().text_color(pal.dim).child(tr("접속할 때마다 터미널에서 묻습니다"))))
                .into_any_element()
        } else {
            h_flex()
                .gap_2()
                .child(div().flex_1().child(Input::new(&l.key)))
                .child(Button::new(sid(format!("key-pick-{jump}"))).label(if ssh_core::i18n::is_en() { "Browse" } else { "찾기" }).small().outline().on_click(cx.listener(move |this, _, window, cx| this.pick_key(jump, window, cx))))
                .into_any_element()
        };
        v_flex()
            .gap_3()
            .child(h_flex().gap_2().child(div().flex_1().child(field(if jump { tr("jump 호스트") } else { tr("호스트") }, Input::new(&l.host).into_any_element(), pal))).child(div().w(px(90.0)).child(field(tr("포트"), Input::new(&l.port).into_any_element(), pal))))
            .child(field(tr("사용자"), Input::new(&l.user).into_any_element(), pal))
            .child(field(tr("인증"), method.into_any_element(), pal))
            .child(cred)
    }
}

fn field(label: &'static str, control: AnyElement, pal: Pal) -> impl IntoElement {
    v_flex().gap_1().child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(pal.dim).child(label)).child(control)
}
