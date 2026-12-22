// 창·작업 표시줄 아이콘: GPUI 는 exe 의 1번 아이콘 리소스를 씀
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/app.ico");
    println!("cargo:rerun-if-changed=../../assets/conpty");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("../../assets/icon/app.ico", "1");
        res.set("ProductName", "Simple SSH Client");
        res.set("FileDescription", "Simple SSH Client");
        if let Err(e) = res.compile() {
            println!("cargo:warning=아이콘 리소스를 넣지 못함: {e}");
        }
        copy_conpty();
    }
}

/// 최신 ConPTY(conpty.dll + OpenConsole.exe)를 exe 옆에 둠. portable-pty 가 exe 옆 conpty.dll 을 먼저 씀.
fn copy_conpty() {
    let Ok(out) = std::env::var("OUT_DIR") else { return };
    // OUT_DIR = target/<profile>/build/<crate>-<hash>/out → 3단계 위가 exe 폴더
    let Some(profile_dir) = std::path::Path::new(&out).ancestors().nth(3) else { return };
    for f in ["conpty.dll", "OpenConsole.exe"] {
        let _ = std::fs::copy(format!("../../assets/conpty/{f}"), profile_dir.join(f));
    }
}
