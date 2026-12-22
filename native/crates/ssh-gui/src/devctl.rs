//! 개발용 조종 통로 (`--dev-control=<포트>` 일 때만). tabsy devctl 을 줄임.
//! 127.0.0.1 에서 한 줄 명령을 받아 앱 안으로 키·글자를 넣고 화면을 읽는다. OS 마우스·키보드는 건드리지 않음.
//!
//! 명령: info | tabs | key ctrl-c | type 글자 | ime 조합중 | screen | keys 입력칸글자 | click·rclick·dclick X Y | shot 경로.png

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, Sender};

use gpui_kit::*;

use crate::app::SshWindow;

pub struct Cmd {
    pub line: String,
    pub reply: Sender<String>,
}

pub fn port_from_args() -> Option<u16> {
    std::env::args().find_map(|a| a.strip_prefix("--dev-control=").and_then(|p| p.parse().ok()))
}

pub fn start(port: u16) -> Receiver<Cmd> {
    let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
    std::thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else { return };
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let Ok(mut w) = stream.try_clone() else { return };
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    let (rtx, rrx) = std::sync::mpsc::channel();
                    if tx.send(Cmd { line, reply: rtx }).is_err() {
                        return;
                    }
                    let ans = rrx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| "timeout".into());
                    if writeln!(w, "{ans}").is_err() {
                        return;
                    }
                }
            });
        }
    });
    rx
}

pub fn run(hw: &WeakEntity<SshWindow>, line: &str, window: &mut Window, cx: &mut App) -> String {
    // 화면 밖 창은 OS 가 그리기 신호를 안 줘서, 명령마다 직접 한 프레임 그림
    window.refresh();
    window.draw(cx).clear(cx);
    let cmd = line.split_whitespace().next().unwrap_or("");
    let rest: String = line.splitn(2, ' ').nth(1).unwrap_or("").to_string();
    let nums: Vec<f32> = rest.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    let Some(h) = hw.upgrade() else { return "없음".into() };
    let view = h.read(cx).active_view();
    match cmd {
        "info" => return format!("bounds={:?} scale={}", window.bounds(), window.scale_factor()),
        "tabs" => return h.read(cx).tab_titles().join(" | "),
        "click" | "rclick" | "dclick" => {
            let at = point(px(*nums.first().unwrap_or(&0.0)), px(*nums.get(1).unwrap_or(&0.0)));
            let m = Modifiers::default();
            let button = if cmd == "rclick" { MouseButton::Right } else { MouseButton::Left };
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: m }), cx);
            for n in 1..=(if cmd == "dclick" { 2 } else { 1 }) {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers: m, click_count: n, first_mouse: false }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers: m, click_count: n }), cx);
            }
        }
        // 끌기: drag x1 y1 x2 y2
        "drag" => {
            let n = |i: usize| px(*nums.get(i).unwrap_or(&0.0));
            let (a, b) = (point(n(0), n(1)), point(n(2), n(3)));
            let m = Modifiers::default();
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: a, pressed_button: None, modifiers: m }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: a, modifiers: m, click_count: 1, first_mouse: false }), cx);
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                let p = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(MouseButton::Left), modifiers: m }), cx);
            }
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: b, modifiers: m, click_count: 1 }), cx);
        }
        // Ctrl+휠: wheel x y dy
        "wheel" => {
            let at = point(px(*nums.first().unwrap_or(&0.0)), px(*nums.get(1).unwrap_or(&0.0)));
            let dy = *nums.get(2).unwrap_or(&1.0);
            let m = Modifiers { control: true, ..Default::default() };
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }), cx);
            window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0.0, dy)), modifiers: m, touch_phase: TouchPhase::Moved, source: ScrollSource::Pointer }), cx);
        }
        "sel" => {
            let Some(v) = view else { return "터미널 없음".into() };
            return format!("{:?}", v.read(cx).term.selection_text());
        }
        // 창 X 를 누른 것처럼 (숨긴 창은 X 로 바로 끝나므로 묻는 부분만)
        "close" => return h.update(cx, |w, cx| w.ask_on_close(cx)).to_string(),
        "quit" => crate::quit(cx),
        "clip" => return cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default(),
        // parse 가 &'static 을 요구해서 (개발용이라 누수 무시)
        "key" => match Keystroke::parse(Box::leak(rest.trim().to_string().into_boxed_str())) {
            Ok(k) => {
                window.dispatch_keystroke(k, cx);
            }
            Err(e) => return format!("키 해석 실패: {e}"),
        },
        // 지금 초점이 있는 입력칸에 한 글자씩 (영문·숫자·기호)
        "keys" => {
            for ch in rest.chars() {
                let key = if ch == ' ' { "space".to_string() } else { ch.to_lowercase().to_string() };
                window.dispatch_keystroke(Keystroke { modifiers: Modifiers { shift: ch.is_ascii_uppercase(), ..Default::default() }, key, key_char: Some(ch.to_string()) }, cx);
            }
        }
        "type" => {
            let Some(v) = view else { return "터미널 없음".into() };
            v.update(cx, |v, cx| v.replace_text_in_range(None, &rest, window, cx));
        }
        "ime" => {
            let Some(v) = view else { return "터미널 없음".into() };
            v.update(cx, |v, cx| v.replace_and_mark_text_in_range(None, &rest, None, window, cx));
        }
        "screen" => {
            let Some(v) = view else { return "터미널 없음".into() };
            return v.read(cx).term.screen_text().replace('\n', " ⏎ ");
        }
        "shot" => {
            #[cfg(feature = "devshot")]
            {
                window.refresh();
                window.draw(cx).clear(cx);
                return match window.render_to_image() {
                    Ok(img) => match img.save(rest.trim()) {
                        Ok(()) => format!("saved {}x{}", img.width(), img.height()),
                        Err(e) => format!("저장 실패: {e}"),
                    },
                    Err(e) => format!("캡처 실패: {e}"),
                };
            }
            #[cfg(not(feature = "devshot"))]
            return "devshot 기능 없이 빌드됨".into();
        }
        _ => return format!("모르는 명령: {cmd}"),
    }
    "ok".into()
}
