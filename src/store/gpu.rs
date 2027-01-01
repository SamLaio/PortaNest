use super::{checked_file, manage, sf, vendor, Package};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Seek},
    path::Path,
};

pub(super) const URL: &str = "https://www.techpowerup.com/download/techpowerup-gpu-z/";
pub(super) const ID: &str = "PortaNest.gpu-z";
const DIR: &str = r"Data\Downloads";

impl Package {
    pub fn gpu_notice(&self) -> Option<String> {
        (self.id == ID && self.upstream).then(|| {
            let action = if self.installed.is_some() { "檢查更新" } else { "重新整理" };
            format!(
                r"請從 GPU-Z 官網下載標準版，存為 PortaNest 程式目錄下的 {DIR}\GPU-Z.{}.exe，再按「{action}」。",
                self.version
            )
        })
    }
}

// 清單只提供版本、檔名及雜湊。缺少合格的本機檔案時，僅提供官網入口。
pub(super) fn resolve(platform: &Path, packages: &mut [Package]) {
    for p in packages.iter_mut().filter(|p| p.id == ID) {
        if prepare(platform, p).is_err() {
            p.name = "GPU-Z（請先下載）".into();
            p.source = None;
            p.upstream = true;
            p.url = URL.into();
        }
    }
}

pub(super) fn prepare(platform: &Path, p: &Package) -> io::Result<File> {
    let invalid = || io::Error::other("GPU-Z 本機檔案缺失、已變更或驗證失敗，請重新查詢");
    if p.id != ID || p.upstream {
        return Err(invalid());
    }
    vendor::checked_exe(p)?;
    let hash = p
        .source
        .as_ref()
        .ok_or_else(invalid)?
        .hash
        .to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    manage::directory(platform)?;
    for name in [format!("{hash}.bin"), format!("GPU-Z.{}.exe", p.version)] {
        let path = Path::new(DIR).join(name);
        let Ok(mut file) = checked_file(platform, &path).and_then(|f| sf::lock_paf(&f)) else {
            continue;
        };
        // check_pe 同時限制為 32 MiB。鎖定同一個檔案直到暫存複製完成。
        if vendor::check_pe(&mut file, false).is_err() {
            continue;
        }
        let mut sha = Sha256::new();
        if io::copy(&mut file, &mut sha).is_ok() && format!("{:x}", sha.finalize()) == hash {
            file.rewind()?;
            return Ok(file);
        }
    }
    Err(invalid())
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn gpu_requires_a_local_matching_exe_and_rechecks_before_copy() -> io::Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let files = dir.path().join(DIR);
    fs::create_dir_all(&files)?;
    let mut bytes = [0u8; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 64;
    bytes[64..72].copy_from_slice(b"PE\0\0\x4c\x01\x01\0");
    bytes[84..90].copy_from_slice(b"\xe0\0\x02\x01\x0b\x01");
    let hash = format!("{:x}", Sha256::digest(bytes));
    let j = serde_json::json!({
        "version":"2.72.0","url":"http://us2-dl.techpowerup.com/files/GPU-Z.2.72.0.exe#/GPU-Z.exe",
        "hash":hash,"shortcuts":[["GPU-Z.exe","GPU-Z"]]
    });
    let (name, url, source) = vendor::lookup("gpu-z").unwrap().source(&j).unwrap();
    let p = Package {
        id: ID.into(),
        name,
        url,
        version: "2.72.0".into(),
        installed: Some("2.71.0".into()),
        update: true,
        category: "實用工具".into(),
        size: String::new(),
        date: String::new(),
        upstream: false,
        bundled: false,
        source: Some(source),
    };
    let mut missing = [p.clone()];
    resolve(dir.path(), &mut missing);
    assert!(missing[0].upstream && missing[0].update && !missing[0].is_zip());
    assert!(missing[0]
        .gpu_notice()
        .unwrap()
        .contains(r"Data\Downloads\GPU-Z.2.72.0.exe"));
    let cache = files.join(format!("{hash}.bin"));
    fs::write(&cache, bytes)?;
    let mut valid = [p.clone()];
    resolve(dir.path(), &mut valid);
    assert!(valid[0].is_single_exe() && !valid[0].upstream);
    let mut changed = bytes;
    changed[500] = 1;
    fs::write(&cache, changed)?;
    assert!(prepare(dir.path(), &p).is_err());
    let named = files.join("GPU-Z.2.72.0.exe");
    let outside = dir.path().join("outside.bin");
    fs::write(&outside, bytes)?;
    match std::os::windows::fs::symlink_file(outside, &named) {
        Ok(()) => {
            assert!(prepare(dir.path(), &p).is_err());
            fs::remove_file(&named)?;
        }
        Err(e) if e.raw_os_error() == Some(1314) => eprintln!("無建立符號連結權限，略過連結案例"),
        Err(e) => return Err(e),
    }
    fs::write(&named, bytes)?;
    let lock = prepare(dir.path(), &p)?;
    assert!(File::options().write(true).open(&named).is_err());
    drop(lock);
    fs::write(&named, b"invalid")?;
    let mut wrong = p.clone();
    wrong.source.as_mut().unwrap().hash = format!("{:x}", Sha256::digest(b"invalid"));
    assert!(prepare(dir.path(), &wrong).is_err());
    File::options()
        .write(true)
        .open(&named)?
        .set_len(32 * 1024 * 1024 + 1)?;
    assert!(prepare(dir.path(), &p).is_err());
    let mut unsafe_path = p;
    unsafe_path.version = "../bad".into();
    assert!(prepare(dir.path(), &unsafe_path).is_err());
    Ok(())
}
