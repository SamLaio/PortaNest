use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=src/PortaNest.rc");
    println!("cargo:rerun-if-changed=assets/PortaNest.ico");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    let sdk = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("ProgramFiles(x86)").expect("請安裝 Windows SDK"))
                .join(r"Windows Kits\10")
        });
    let rc = fs::read_dir(sdk.join("bin"))
        .expect("找不到 Windows SDK 的 bin 目錄")
        .flatten()
        .map(|entry| entry.path().join(r"x64\rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .expect("請安裝 Windows SDK 的 x64 資源編譯器");
    let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("PortaNest.res");
    let source = res.with_extension("rc");
    let version = env!("CARGO_PKG_VERSION");
    fs::write(
        &source,
        include_str!("PortaNest.rc")
            .replace("@VERSION@", version)
            .replace("@NUMERIC@", &version.replace('.', ",")),
    )
    .expect("無法寫入 PortaNest 版本資源");
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg(source)
        .status()
        .expect("無法執行 rc.exe");
    assert!(status.success(), "無法編譯 PortaNest 圖示及版本資源");
    println!("cargo:rustc-link-arg-bin=PortaNest={}", res.display());
    println!("cargo:rerun-if-changed=src/build.rs");
    println!("cargo:rustc-link-arg-bin=PortaNest=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bin=PortaNest=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
}
