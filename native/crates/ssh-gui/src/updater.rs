//! 자동 업데이트 화면 쪽. 켤 때 확인해 새 버전이면 바로 설치하고 다시 시작(아직 열린 셸이 없을 때),
//! 쓰는 동안은 30분마다 확인해 상태 바에 업데이트 버튼을 띄운다. 개발판·화면 밖 실행은 자동 확인을 안 함.

use std::time::Duration;

use gpui_kit::*;
use ssh_core::i18n::{tr, trf};

use crate::app::SshWindow;

const EVERY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct UpdateState {
    pub release: Option<ssh_core::update::Release>,
    pub busy: bool,
    /// 마지막 확인 결과 (설정 정보 탭)
    pub msg: Option<String>,
}

impl SshWindow {
    pub fn auto_update_task(cx: &mut Context<Self>) -> Option<Task<()>> {
        if ssh_core::paths::is_dev() || crate::offscreen() {
            return None;
        }
        Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let mut first = true;
            loop {
                if this.update(cx, |w, cx| w.check_update(first, cx)).is_err() {
                    return;
                }
                first = false;
                cx.background_executor().timer(EVERY).await;
            }
        }))
    }

    /// 새 버전 확인. install_now 면 찾자마자 설치 (열린 셸이 없을 때만)
    pub fn check_update(&mut self, install_now: bool, cx: &mut Context<Self>) {
        if self.upd.busy {
            return;
        }
        self.upd.busy = true;
        self.upd.msg = Some(tr("확인 중").into());
        cx.notify();
        let job = self.rt.spawn(ssh_core::update::check(env!("CARGO_PKG_VERSION")));
        cx.spawn(async move |this, cx| {
            let r = job.await.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |w, cx| {
                w.upd.busy = false;
                match r {
                    Ok(rel) => {
                        w.upd.msg = if rel.is_none() { Some(tr("최신 버전").into()) } else { None };
                        w.upd.release = rel;
                    }
                    Err(e) => w.upd.msg = Some(format!("{}: {e}", tr("확인하지 못했습니다"))),
                }
                cx.notify();
                if install_now && w.upd.release.is_some() && w.shells_open() == 0 {
                    w.install_update(cx);
                }
            });
        })
        .detach();
    }

    /// 업데이트 버튼: 열린 셸이 있으면 먼저 묻는다
    pub fn ask_update(&mut self, cx: &mut Context<Self>) {
        if self.shells_open() > 0 {
            self.dialog = Some(crate::editor::Dialog::Confirm(crate::editor::Confirm::Update));
            cx.notify();
        } else {
            self.install_update(cx);
        }
    }

    /// 받아서 서명 확인 → 설치 파일 실행 → 앱 끝냄 (설치가 끝나면 설치 파일이 다시 띄움)
    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(rel) = self.upd.release.clone() else { return };
        if self.upd.busy {
            return;
        }
        self.upd.busy = true;
        self.upd.msg = Some(trf("{} 받는 중", &[&rel.version]));
        cx.notify();
        let job = self.rt.spawn(async move { ssh_core::update::download(&rel).await });
        cx.spawn(async move |this, cx| {
            let r = job.await.map_err(|e| e.to_string()).and_then(|r| r).and_then(|p| ssh_core::update::launch_installer(&p));
            let _ = this.update(cx, |w, cx| match r {
                Ok(()) => {
                    w.close_all_files(cx);
                    crate::quit(cx);
                }
                Err(e) => {
                    w.upd.busy = false;
                    w.upd.msg = Some(format!("{}: {e}", tr("업데이트하지 못했습니다")));
                    w.show_toast(tr("업데이트하지 못했습니다"), cx);
                }
            });
        })
        .detach();
    }
}
