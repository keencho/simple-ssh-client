//! 한 번만 실행: 먼저 뜬 앱이 127.0.0.1 임의 포트에서 기다리고(포트는 설정 폴더 instance.port),
//! 두 번째로 실행된 앱은 거기에 "보여 줘" 를 보내고 바로 끝난다.
//! 남은 포트 파일이 다른 프로그램 포트를 가리킬 수 있어 응답(HELLO)을 확인한다.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use gpui_kit::*;

const ASK: &str = "simple-ssh-show";
const HELLO: &str = "simple-ssh-ok";

fn port_file() -> std::path::PathBuf {
    ssh_core::paths::data_dir().join("instance.port")
}

/// 이미 떠 있는 앱에 알렸으면 None (이 프로세스는 끝내야 함). 아니면 기다릴 소켓 (확인용 숨긴 창은 없음)
pub fn claim() -> Option<Option<TcpListener>> {
    if crate::offscreen() {
        return Some(None);
    }
    if let Some(port) = std::fs::read_to_string(port_file()).ok().and_then(|s| s.trim().parse::<u16>().ok()) {
        if ask(port) {
            return None;
        }
    }
    let l = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    if let Ok(addr) = l.local_addr() {
        let _ = std::fs::create_dir_all(ssh_core::paths::data_dir());
        let _ = std::fs::write(port_file(), addr.port().to_string());
    }
    Some(Some(l))
}

fn ask(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    if writeln!(s, "{ASK}").is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).is_ok() && line.trim() == HELLO
}

/// 두 번째 실행이 보낸 요청을 받아 창을 띄움
pub fn listen(listener: Option<TcpListener>, handle: AnyWindowHandle, cx: &mut App) {
    let Some(listener) = listener else { return };
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let Ok(mut w) = stream.try_clone() else { continue };
            let mut line = String::new();
            if BufReader::new(stream).read_line(&mut line).is_ok() && line.trim() == ASK {
                let _ = writeln!(w, "{HELLO}");
                let _ = tx.send(());
            }
        }
    });
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_millis(200)).await;
        if rx.try_recv().is_ok() {
            crate::show_window(handle, cx);
        }
    })
    .detach();
}
