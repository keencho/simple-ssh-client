//! 데이터 폴더.
//! 설치판: `~/.simple-ssh-client` (옛 `~/.keencho-ssh` 가 있으면 한 번 옮김, Tauri 판과 같은 규칙)
//! 개발판: `~/.simple-ssh-client-dev`. 처음 켤 때 설치판 폴더를 그대로 복사해 둔다 (설치판 데이터는 건드리지 않음)

use std::path::{Path, PathBuf};

const PROD: &str = ".simple-ssh-client";
const DEV: &str = ".simple-ssh-client-dev";
const LEGACY: &str = ".keencho-ssh";

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_dev() -> bool {
    cfg!(debug_assertions)
}

pub fn prod_dir() -> PathBuf {
    home().join(PROD)
}

/// 이 실행이 쓰는 데이터 폴더 (없으면 만들고, 옮길 것이 있으면 옮김)
pub fn data_dir() -> PathBuf {
    let prod = prod_dir();
    let legacy = home().join(LEGACY);
    if !prod.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &prod);
    }
    if !is_dev() {
        let _ = std::fs::create_dir_all(&prod);
        return prod;
    }
    let dev = home().join(DEV);
    if !dev.exists() {
        if prod.exists() {
            let _ = copy_dir(&prod, &dev);
        }
        let _ = std::fs::create_dir_all(&dev);
    }
    dev
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}
