//! 비밀번호 저장소 (Windows 자격 증명 관리자). 옛 앱과 같은 서비스·계정 이름이라 다시 넣을 필요 없음.
//! 계정: 대상 서버 = 세션 id, jump host = "{세션 id}:jump"

const SERVICE: &str = "simple-ssh-client";

pub fn account(session_id: &str, jump: bool) -> String {
    if jump { format!("{session_id}:jump") } else { session_id.to_string() }
}

fn entry(account: &str) -> Option<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).ok()
}

/// 계정 이름으로 읽기 (askpass 처럼 계정만 아는 곳에서)
pub fn get_account(account: &str) -> Option<String> {
    entry(account)?.get_password().ok().filter(|p| !p.is_empty())
}

pub fn get(session_id: &str, jump: bool) -> Option<String> {
    get_account(&account(session_id, jump))
}

pub fn set(session_id: &str, jump: bool, password: &str) -> Result<(), String> {
    entry(&account(session_id, jump)).ok_or(crate::i18n::tr("비밀번호 저장소를 열지 못했습니다"))?.set_password(password).map_err(|e| format!("{}: {e}", crate::i18n::tr("비밀번호를 저장하지 못했습니다")))
}

pub fn delete(session_id: &str, jump: bool) {
    if let Some(e) = entry(&account(session_id, jump)) {
        let _ = e.delete_credential();
    }
}

/// 세션을 저장할 때 비밀번호 정리 (옛 앱 update_session 규칙).
/// 비밀번호로 안 쓰거나 저장 안 함으로 바꾸면 지우고, 새로 넣은 값이 있고 저장이면 넣는다.
/// 저장 안 하는 비밀번호는 넘기지 않는다 (접속할 때 터미널·파일 창에서 묻는다)
pub fn apply(s: &crate::store::Session, password: Option<&str>, jump_password: Option<&str>) -> Result<(), String> {
    if s.auth_method == "password" && s.store_password {
        if let Some(p) = password.filter(|p| !p.is_empty()) {
            set(&s.id, false, p)?;
        }
    } else {
        delete(&s.id, false);
    }
    match &s.jump_host {
        Some(j) if j.auth_method == "password" && j.store_password => {
            if let Some(p) = jump_password.filter(|p| !p.is_empty()) {
                set(&s.id, true, p)?;
            }
        }
        _ => delete(&s.id, true),
    }
    Ok(())
}

/// 세션을 지울 때
pub fn forget(session_id: &str) {
    delete(session_id, false);
    delete(session_id, true);
}

/// 복사한 세션도 바로 붙게 저장된 비밀번호를 같이 복사
pub fn copy(from: &str, to: &str) {
    for jump in [false, true] {
        if let Some(p) = get(from, jump) {
            let _ = set(to, jump, &p);
        }
    }
}

#[cfg(test)]
mod tests {
    /// 로컬 시험 서버용 비밀번호 넣기·지우기: `SSH_TEST_PW=<값> cargo test -p ssh-core secret -- --ignored` (값이 비면 지움)
    #[test]
    #[ignore]
    fn 시험용_비밀번호() {
        let pw = std::env::var("SSH_TEST_PW").unwrap_or_default();
        for jump in [false, true] {
            if pw.is_empty() {
                super::delete("sshc-test", jump);
                assert!(super::get("sshc-test", jump).is_none());
            } else {
                super::set("sshc-test", jump, &pw).unwrap();
                assert_eq!(super::get("sshc-test", jump).as_deref(), Some(pw.as_str()));
            }
        }
    }
}
