//! 도움말 패널. 일하면서 보는 것이라 화면을 막지 않고 옆에 둔다 (자리는 settings.rs render_panel)
//! 열 때 지금 화면에 맞는 분류부터 (세션이 없으면 시작, 파일 패널이 열려 있으면 파일).
//! 표시 설명은 화면에 나오는 모양 그대로 그리고, 단축키는 keymap 에서 바로 읽어 바꾼 키도 맞게 보인다.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable};
use gpui_kit::*;
use ssh_core::i18n::tr;

use crate::app::{icon_btn, sid, Panel, SshWindow, MONO};
use crate::settings::{key_chips, segment, Tab};
use crate::theme::Pal;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum HelpTab {
    Start,
    #[default]
    Session,
    Files,
    Trouble,
    Keys,
}

const TABS: &[(HelpTab, &str)] = &[(HelpTab::Start, "시작"), (HelpTab::Session, "세션"), (HelpTab::Files, "파일"), (HelpTab::Trouble, "문제"), (HelpTab::Keys, "단축키")];

#[derive(Clone, Copy)]
enum Act {
    NewSession,
    NewFolder,
    Import,
}

enum Item {
    /// 이름, 설명
    Row(&'static str, &'static str),
    /// 이름, 단축키 (keymap id)
    Key(&'static str, &'static str),
    /// 상태 점 (켜짐/꺼짐), 설명
    Dot(bool, &'static str),
    /// 화면에 나오는 아이콘, 켜짐 색인지, 설명
    Mark(IconName, bool, &'static str),
    /// 복사해서 쓰는 명령
    Cmd(&'static str),
    /// 증상, 할 일
    Fix(&'static str, &'static str),
    /// 설정의 그 분류로
    Open(&'static str, Tab),
    /// 바로 하기
    Do(&'static str, Act),
}

use Item::*;

type Section = (&'static str, &'static [Item]);

const OPENSSH: &str = "Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0";

const START: &[Section] = &[
    ("세션 만들기", &[Do("새 세션", Act::NewSession), Do("새 폴더", Act::NewFolder)]),
    ("옛 앱에서", &[Row("세션", "그대로 이어서 보임"), Row("비밀번호", "저장한 것 그대로 씀"), Do("세션 가져오기", Act::Import)]),
    ("필요한 프로그램", &[Row("OpenSSH", "Windows 에 기본으로 있음"), Cmd("ssh -V"), Row("없으면", "관리자 PowerShell 에서"), Cmd(OPENSSH)]),
];

const SESSION: &[Section] = &[
    ("열기", &[Row("열기", "이름 클릭"), Row("새 탭", "이름 두 번 클릭"), Row("나란히", "오른쪽 클릭 → 지금 탭에 나란히"), Key("세션 찾기", "palette")]),
    ("고치기", &[Row("편집·복사·지우기", "세션 오른쪽 클릭"), Row("폴더", "폴더 이름 오른쪽 클릭"), Row("추가", "목록 아래 + 버튼")]),
    ("표시", &[Dot(true, "열려 있는 세션"), Mark(IconName::Route, false, "jump host 를 거쳐 접속"), Mark(IconName::SquareTerminal, true, "연결된 탭"), Mark(IconName::SquareTerminal, false, "끊긴 탭")]),
    ("연결", &[Row("비밀번호", "저장했으면 자동, 아니면 터미널에서 물음"), Row("다시 연결", "끊긴 칸의 다시 연결 · 탭 오른쪽 클릭"), Row("출력 저장", "터미널 오른쪽 클릭"), Row("끊기", "탭 닫기")]),
];

const FILES: &[Section] = &[
    ("파일", &[Row("열기", "탭 오른쪽 클릭 → 파일"), Key("열고 닫기", "files"), Row("받기", "파일 두 번 클릭"), Row("올리기", "파일 끌어 놓기"), Row("받는 곳", "다운로드 폴더")]),
    ("터미널", &[Row("링크", "클릭하면 브라우저로"), Row("복사", "끌어서 선택"), Row("붙여넣기", "오른쪽 클릭 → 붙여넣기"), Row("글자 크기", "Ctrl+휠"), Key("찾기", "find")]),
];

const TROUBLE: &[Section] = &[
    (
        "접속",
        &[
            Fix("Permission denied", "사용자·키 파일·비밀번호를 확인합니다"),
            Fix("Connection timed out", "호스트·포트와 서버 방화벽을 확인합니다"),
            Fix("Host key verification failed", "서버를 새로 만들었다면 예전 기록을 지웁니다"),
            Cmd("ssh-keygen -R <host>"),
            Fix("UNPROTECTED PRIVATE KEY FILE", "키 파일 권한은 앱이 고칩니다. 계속되면 키 파일을 내 폴더로 옮깁니다"),
            Fix("ssh 를 찾을 수 없음", "OpenSSH 를 설치합니다"),
            Cmd(OPENSSH),
        ],
    ),
    ("원인 찾기", &[Fix("접속 과정 기록", "켜고 다시 접속하면 로그 폴더에 남습니다"), Open("로그 설정", Tab::Log)]),
];

/// 왼쪽 이름표 칸 너비
const KEY_W: f32 = 112.0;

fn title(t: &'static str, pal: Pal) -> Div {
    div().text_xs().font_weight(FontWeight::MEDIUM).text_color(pal.dim).child(tr(t))
}

fn pair(left: impl IntoElement, right: impl IntoElement) -> AnyElement {
    h_flex().items_start().gap_3().text_sm().child(h_flex().w(px(KEY_W)).min_h(px(20.0)).flex_none().child(left)).child(div().flex_1().min_w_0().child(right)).into_any_element()
}

impl SshWindow {
    /// 도움말을 열 때 먼저 보여 줄 분류
    pub fn pick_help_tab(&mut self) {
        self.help_tab = if self.data.sessions.is_empty() {
            HelpTab::Start
        } else if self.tabs.get(self.active).is_some_and(|t| t.files.is_some()) {
            HelpTab::Files
        } else {
            HelpTab::Session
        };
    }

    pub fn render_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        let me = cx.entity().downgrade();
        let labels: Vec<(HelpTab, &'static str)> = TABS.iter().map(|(t, l)| (*t, tr(l))).collect();
        let tabs = segment("help-tab", &labels, self.help_tab, pal, move |t, _, cx| {
            let _ = me.update(cx, |this, cx| {
                this.help_tab = t;
                cx.notify();
            });
        });
        let mut col = v_flex().gap_5();
        let sections = match self.help_tab {
            HelpTab::Start => START,
            HelpTab::Session => SESSION,
            HelpTab::Files => FILES,
            HelpTab::Trouble => TROUBLE,
            HelpTab::Keys => &[],
        };
        for (name, items) in sections {
            let mut sec = v_flex().gap_2().child(title(name, pal));
            // 이어진 바로 하기 버튼은 한 줄로
            let mut buttons: Option<Div> = None;
            for it in *items {
                if matches!(it, Do(..)) {
                    buttons = Some(buttons.unwrap_or_else(|| h_flex().gap_2().flex_wrap()).child(self.help_item(it, cx)));
                    continue;
                }
                if let Some(b) = buttons.take() {
                    sec = sec.child(b);
                }
                sec = sec.child(self.help_item(it, cx));
            }
            if let Some(b) = buttons {
                sec = sec.child(b);
            }
            col = col.child(sec);
        }
        if self.help_tab == HelpTab::Keys {
            for g in crate::keymap::GROUPS {
                let mut sec = v_flex().gap_2().child(title(g, pal));
                for a in crate::keymap::ACTIONS.iter().filter(|a| a.group == *g) {
                    sec = sec.child(h_flex().gap_3().text_sm().child(div().flex_1().min_w_0().child(tr(a.label))).child(key_chips(&crate::keymap::key_for(&self.prefs.keymap, a.id), pal)));
                }
                col = col.child(sec);
            }
            col = col.child(self.help_item(&Open("단축키 바꾸기", Tab::Keys), cx));
        }
        v_flex()
            .size_full()
            .child(h_flex().flex_none().px_4().pb_3().child(tabs))
            // 분류마다 스크롤 자리를 따로
            .child(div().id(("help-body", self.help_tab as usize)).flex_1().min_h_0().overflow_y_scroll().px_4().pt_1().pb_4().child(col))
            .into_any_element()
    }

    fn help_item(&self, it: &'static Item, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.pal;
        match it {
            Row(k, v) => pair(div().text_color(pal.dim).child(tr(k)), tr(v)),
            Key(k, id) => pair(div().text_color(pal.dim).child(tr(k)), h_flex().child(key_chips(&crate::keymap::key_for(&self.prefs.keymap, id), pal))),
            Dot(on, v) => pair(div().mt(px(7.0)).size(px(6.0)).rounded_full().bg(if *on { pal.ok } else { pal.dim }), tr(v)),
            Mark(icon, on, v) => pair(Icon::new(*icon).small().text_color(if *on { pal.ok } else { pal.dim }), tr(v)),
            Fix(k, v) => v_flex().gap_0p5().text_sm().child(div().font_weight(FontWeight::MEDIUM).child(tr(k))).child(div().text_color(pal.dim).child(tr(v))).into_any_element(),
            Cmd(c) => {
                let c = *c;
                let key = format!("help:{c}");
                let done = self.copied.as_deref() == Some(key.as_str());
                h_flex()
                    .gap_2()
                    .pl_2()
                    .pr_1()
                    .py_1()
                    .rounded_md()
                    .bg(pal.bg)
                    .border_1()
                    .border_color(pal.border)
                    .child(div().flex_1().min_w_0().font_family(MONO).text_xs().child(c))
                    .child(icon_btn(sid(key.clone()), if done { IconName::Check } else { IconName::Copy }, tr(if done { "복사됨" } else { "복사" }), pal).on_click(cx.listener(move |this, _, _, cx| this.copy_text(&key, c.to_string(), cx))))
                    .into_any_element()
            }
            Open(label, tab) => {
                let tab = *tab;
                h_flex()
                    .child(Button::new(sid(format!("help-open-{label}"))).label(tr(label)).small().outline().on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_tab = tab;
                        this.panel = Panel::None;
                        this.toggle_panel(Panel::Settings, window, cx);
                    })))
                    .into_any_element()
            }
            Do(label, act) => {
                let act = *act;
                h_flex()
                    .child(Button::new(sid(format!("help-do-{label}"))).label(tr(label)).small().outline().on_click(cx.listener(move |this, _, window, cx| match act {
                        Act::NewSession => this.edit_session(None, None, window, cx),
                        Act::NewFolder => this.edit_folder(None, window, cx),
                        Act::Import => this.import_sessions(cx),
                    })))
                    .into_any_element()
            }
        }
    }

    /// 눌러 복사하고 잠깐 체크 표시
    pub fn copy_text(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(key.to_string());
        cx.notify();
        let key = key.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
            let _ = this.update(cx, |w, cx| {
                if w.copied.as_deref() == Some(key.as_str()) {
                    w.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
