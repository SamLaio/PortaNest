use super::{safe_path, sf, Package, Value, ZipSource};
use crate::{catalog::checked_file, manage};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Shell::{SHGetFolderPathW, CSIDL_PROGRAM_FILES};

const MAX: u64 = 1024 * 1024 * 1024;
const AC_PAGE: &str = "https://www.petges.lu/download/";
const AC_URL: &str = "https://pubfiles.petges.lu/ac-11_51-portable.exe";
const AC_SHA: &str = "c51006b93514c2d88da02e610c37c985d65e8d593fa462ad7a0de40b6c23fe5f";
const INIS: [&str; 4] = [
    "PotPlayer.ini",
    "PotPlayer64.ini",
    "PotPlayerMini.ini",
    "PotPlayerMini64.ini",
];

pub(super) fn page(id: &str) -> Option<&'static str> {
    Some(match id {
        "opera" => "OperaPortable",
        "opera-gx" => "OperaGXPortable",
        "potplayer" => "PotPlayerPortable",
        "zoom" => "zmPortable",
        "foxit-reader" => "FoxitReaderPortable",
        "listary" => "ListaryPortable",
        "attribute-changer" => "AttributeChangerPortable",
        _ => return None,
    })
}

pub(super) fn tool() -> io::Result<PathBuf> {
    let mut buf = [0u16; 260];
    let result = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            std::ptr::null_mut(),
            0,
            buf.as_mut_ptr(),
        )
    };
    let n = buf.iter().position(|&u| u == 0).unwrap_or(0);
    let root = PathBuf::from(OsString::from_wide(&buf[..n]));
    if result != 0 || !root.is_absolute() {
        return Err(io::Error::other("找不到系統程式安裝目錄"));
    }
    manage::directory(&root)?;
    checked_file(&root, Path::new(r"7-Zip\7z.dll"))?;
    checked_file(&root, Path::new(r"7-Zip\7z.exe"))
}

fn spec(id: &str, v: &str) -> Option<(&'static str, &'static str, String)> {
    if id == "attribute-changer" {
        return (v == "11.51").then(|| ("Attribute Changer", "acmain.exe", AC_URL.into()));
    }
    let digits = |n: &str| (1..=9).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    let (date, release) = if id == "potplayer" {
        let (date, release) = v.split_once('-')?;
        if date.len() != 6 || !digits(date) {
            return None;
        }
        (date, release)
    } else {
        ("", v)
    };
    if release.split('.').count() != 4 || !release.split('.').all(digits) {
        return None;
    }
    Some(match id{
        "opera"=>("Opera","opera.exe",format!("https://get.geo.opera.com/pub/opera/desktop/{v}/win/Opera_{v}_Setup_x64.exe")),
        "opera-gx"=>("Opera GX","opera.exe",format!("https://get.opera.com/pub/opera_gx/{v}/win/Opera_GX_{v}_Setup_x64.exe")),
        "potplayer"=>("PotPlayer","PotPlayer64.exe",format!("https://t1.daumcdn.net/potplayer/PotPlayer/Version/{date}/PotPlayerSetup64.exe#/dl.7z")),
        "zoom"=>("Zoom","Zoom.exe",format!("https://cdn.zoom.us/prod/{v}/x64/ZoomInstallerFull.exe#/dl.7z")),
        "listary" if v.starts_with("6.")=>("Listary","Listary.exe",format!("https://www.listary.com/download/Listary.exe?version={v}#/dl.exe")),
        _=>return None,
    })
}

pub(super) fn source(id: &str, j: &Value) -> Option<(String, String, ZipSource)> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let (name, exe, url) = spec(id, j["version"].as_str()?)?;
    let hash = if id == "attribute-changer" {
        // Scoop 收錄的是需註冊右鍵選單的安裝版，僅採用其版本號。
        AC_SHA
    } else {
        let arch = if id == "listary" {
            if j["innosetup"] != true || j.get("architecture").is_some() {
                return None;
            }
            j
        } else {
            tool().ok()?;
            &j["architecture"]["64bit"]
        };
        let hash = arch["hash"].as_str()?;
        let shortcuts = arch.get("shortcuts").unwrap_or(&j["shortcuts"]);
        if arch["url"].as_str()? != url
            || hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || shortcuts[0] != serde_json::json!([exe, name])
        {
            return None;
        }
        hash
    };
    Some((
        if id == "listary" {
            "Listary 6（獨立解壓）".into()
        } else {
            name.into()
        },
        url.split('#').next()?.into(),
        ZipSource {
            hash: hash.into(),
            start: Path::new(r"App\Program").join(exe),
            page: Some(page(id)?),
        },
    ))
}

pub(super) fn download(p: &Package) -> io::Result<File> {
    let id = p.id.strip_prefix("PortaNest.").ok_or_else(invalid)?;
    let (_, _, url) = spec(id, &p.version).ok_or_else(invalid)?;
    if Some(p.url.as_str()) != url.split('#').next() {
        return Err(invalid());
    }
    if id == "attribute-changer" {
        let mut page = String::new();
        super::download(AC_PAGE, 2 * 1024 * 1024, 30)?.read_to_string(&mut page)?;
        if !page.contains(&format!("href=\"{AC_URL}\""))
            && !page.contains(&format!("href='{AC_URL}'"))
        {
            return Err(io::Error::other(
                "Attribute Changer 官網已變更，請至官網確認新版",
            ));
        }
        super::download_with_referer(AC_URL, 32 * 1024 * 1024, 120, Some(AC_PAGE))
    } else {
        super::download(&p.url, 512 * 1024 * 1024, 300)
    }
}

fn invalid() -> io::Error {
    io::Error::other("壓縮套件的格式、路徑或大小異常，已停止安裝")
}

// 7-Zip 只列清單或送出資料串流。所有目錄和檔案都由 Rust 依已驗證的清單建立。
pub(super) fn stream<T: Send>(
    exe: &Path,
    archive: &Path,
    list: bool,
    read: impl FnOnce(&mut dyn Read) -> io::Result<T> + Send,
) -> io::Result<T> {
    stream_member(exe, archive, list, None, read)
}

pub(super) fn stream_member<T: Send>(
    exe: &Path,
    archive: &Path,
    list: bool,
    member: Option<&str>,
    read: impl FnOnce(&mut dyn Read) -> io::Result<T> + Send,
) -> io::Result<T> {
    let mut cmd = Command::new(exe);
    if list {
        cmd.args(["l", "-slt", "-ba", "-sccUTF-8"]);
    } else {
        cmd.args(["x", "-so"]);
    }
    // 此固定 NSIS 封裝的卸載器未宣告大小，清單和資料串流必須同時排除它。
    if archive.ends_with("zsoft.nsis.exe") {
        cmd.arg("-x!uninst.exe");
    }
    if archive.ends_with("ZoomFull.cab") {
        cmd.arg("-t7z");
    }
    cmd.current_dir(exe.parent().ok_or_else(invalid)?)
        .args(["-bd", "-x!$*", "--"])
        .arg(std::path::absolute(archive)?);
    if let Some(member) = member {
        if !safe_path(member)
            || !member
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(invalid());
        }
        cmd.arg(member);
    }
    let mut child = cmd
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipe = child.stdout.take().ok_or_else(invalid)?;
    let deadline = Instant::now() + Duration::from_secs(if list { 30 } else { 180 });
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || read(&mut io::BufReader::with_capacity(128 * 1024, pipe)));
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(io::Error::other("7-Zip 處理套件失敗")),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "7-Zip 處理逾時"));
                }
            }
        }
        reader.join().map_err(|_| invalid())?
    })
}

pub(super) fn listing(text: &str, potplayer: bool) -> io::Result<Vec<(String, u64)>> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut left = MAX;
    for record in text
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .split("\n\n")
    {
        let mut lines = record.lines();
        let path = lines
            .next()
            .and_then(|s| s.strip_prefix("Path = "))
            .ok_or_else(invalid)?;
        let size = lines
            .next()
            .and_then(|s| s.strip_prefix("Size = "))
            .and_then(|n| n.parse::<u64>().ok())
            .ok_or_else(invalid)?;
        if seen.len() >= 4096
            || size > left
            || !safe_path(path)
            || !path
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"\\._- ()".contains(&c))
        {
            return Err(invalid());
        }
        left -= size;
        let mut dir = None;
        for line in lines {
            match line.split_once(" = ") {
                Some(("Attributes", attr @ ("" | "A" | "D" | "DA"))) if dir.is_none() => {
                    dir = Some(attr.starts_with('D'))
                }
                Some(
                    ("Encrypted", "-")
                    | (
                        "Modified" | "Packed Size" | "Method" | "CRC" | "Block" | "Solid"
                        | "Offset",
                        _,
                    ),
                ) => {}
                _ => return Err(invalid()),
            }
        }
        if dir.ok_or_else(invalid)? {
            if size != 0 || !seen.insert(path.to_ascii_lowercase()) {
                return Err(invalid());
            }
        } else {
            if seen.insert(path.to_ascii_lowercase()) {
                files.push((path.to_owned(), size));
            } else if potplayer && path == r"Logos\PotPlayer.png" {
                // NSIS 含兩款預設圖示。只保留首款，第二筆仍按宣告長度讀完。
                files.push((String::new(), size));
            } else {
                return Err(invalid());
            }
        }
    }
    if files.is_empty() {
        return Err(invalid());
    }
    Ok(files)
}

pub(super) fn unpack(exe: &Path, archive: &Path, dest: &Path, potplayer: bool) -> io::Result<()> {
    let files = stream(exe, archive, true, |input| {
        let mut text = String::new();
        if input.take(1024 * 1024 + 1).read_to_string(&mut text)? > 1024 * 1024 {
            return Err(invalid());
        }
        listing(&text, potplayer)
    })?;
    sf::check_space(dest, files.iter().map(|(_, n)| n).sum())?;
    stream(exe, archive, false, |input| {
        for (name, size) in files {
            if name.is_empty() {
                if io::copy(&mut input.take(size), &mut io::sink())? != size {
                    return Err(invalid());
                }
                continue;
            }
            let path = dest.join(name);
            fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
            let mut out = File::create_new(path)?;
            if io::copy(&mut input.take(size), &mut out)? != size {
                return Err(invalid());
            }
        }
        if input.read(&mut [0])? != 0 {
            return Err(invalid());
        }
        Ok(())
    })
}

fn unpack_program(id: &str, v: &str, archive: &Path, folder: &Path) -> io::Result<()> {
    use std::io::Write;
    let (_, start, _) = spec(id, v).ok_or_else(invalid)?;
    let exe = tool()?;
    fs::create_dir(folder)?;
    match id {
        "opera" | "opera-gx" => {
            let ver = folder.join(v);
            fs::create_dir(&ver)?;
            unpack(&exe, archive, &ver, false)?;
            checked_file(&ver, Path::new("opera_browser.dll"))?;
            checked_file(&ver, &PathBuf::from(format!("{v}.manifest")))?;
            for name in [
                "Assets",
                "Resources.pri",
                "opera.visualelementsmanifest.xml",
            ] {
                manage::transfer(&ver.join(name), &folder.join(name), false)?;
            }
            let auto = folder.join("autoupdate");
            fs::create_dir(&auto)?;
            for entry in fs::read_dir(&ver)? {
                let entry = entry?;
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("opera_autoupdate") {
                    manage::transfer(&entry.path(), &auto.join(name), false)?;
                } else if name.to_string_lossy().ends_with("_list") {
                    fs::remove_file(entry.path())?;
                }
            }
            manage::transfer(&ver.join(start), &folder.join(start), true)?;
            File::create_new(folder.join("installer_prefs.json"))?
                .write_all(br#"{"autoupdate":false,"enable_stats":false,"single_profile":true}"#)?;
        }
        "potplayer" => {
            unpack(&exe, archive, folder, true)?;
            checked_file(folder, Path::new("PotPlayer64.dll"))?;
            for name in INIS {
                File::create_new(folder.join(name))?.write_all(
                    b"[Settings]\r\nAutoUpdateStart=0\r\nCheckAutoUpdate=0\r\nFastAutoUpdate=0\r\n",
                )?;
            }
        }
        "zoom" => {
            let temp = tempfile::tempdir_in(folder.parent().ok_or_else(invalid)?)?;
            unpack(&exe, archive, temp.path(), false)?;
            let cab = checked_file(temp.path(), Path::new("ZoomFull.cab"))?;
            unpack(&exe, &cab, folder, false)?;
            let runtime = checked_file(folder, Path::new("win10rt.7z"))?;
            unpack(&exe, &runtime, folder, false)?;
            fs::remove_file(runtime)?;
        }
        _ => return Err(invalid()),
    }
    validate(folder, start)
}

fn validate(folder: &Path, start: &str) -> io::Result<()> {
    let mut header = [0; 2];
    File::open(checked_file(folder, Path::new(start))?)?.read_exact(&mut header)?;
    if header != *b"MZ" {
        return Err(invalid());
    }
    manage::inspect_tree(folder, None)
}

pub(super) fn extract_sudoku(input: File, folder: &Path) -> io::Result<()> {
    inno_files("simple-sudoku", input, folder, "simplesudoku.exe")
}

fn inno_files(id: &str, input: File, folder: &Path, start: &str) -> io::Result<()> {
    if input.metadata()?.len() > 64 * 1024 * 1024 {
        return Err(invalid());
    }
    manage::directory(folder)?;
    if fs::read_dir(folder)?.next().is_some() {
        return Err(invalid());
    }
    let mut archive = inno::Inno::new(input).map_err(|_| invalid())?;
    let ac = id == "attribute-changer";
    let mut entries = archive.streaming_files(|entry| {
        if ac {
            // 固定雜湊的 11.51：英文介面範本與對應英文手冊，其餘語系共用目的檔名。
            matches!(
                (entry.index(), entry.file().destination()),
                (1, Some(r"{app}\acmain.exe"))
                    | (2, Some(r"{app}\template.ini"))
                    | (20, Some(r"{app}\ac.pdf"))
            )
        } else if id == "simple-sudoku" {
            // 不寫入安裝器的 {userappdata} 題庫，只保留主程式與隨附語系、說明及題目。
            entry
                .file()
                .destination()
                .and_then(|s| s.strip_prefix(r"{app}\"))
                .is_some_and(|name| {
                    !name.contains(['\\', '/'])
                        && (matches!(
                            name,
                            "simplesudoku.exe" | "simplesudoku.cnt" | "simplesudoku.hlp"
                        ) || name.ends_with(".lang")
                            || name.ends_with(".ss"))
                })
        } else {
            true
        }
    });
    if entries.len() > 2048 || ac && entries.len() != 3 {
        return Err(invalid());
    }
    let mut left = 256 * 1024 * 1024;
    sf::check_space(folder, left)?;
    while let Some(entry) = entries.next() {
        let (entry, reader) = entry.map_err(|_| invalid())?;
        let name = entry
            .file()
            .destination()
            .and_then(|s| s.strip_prefix(r"{app}\"))
            .ok_or_else(invalid)?;
        let size = entry.file_location().uncompressed_size();
        if !safe_path(name)
            || name.contains(['{', '}'])
            || entry.file().attributes() != 0
            || size > left
        {
            return Err(invalid());
        }
        left -= size;
        let dest = folder.join(name);
        fs::create_dir_all(dest.parent().ok_or_else(invalid)?)?;
        if io::copy(&mut reader.take(size + 1), &mut File::create_new(dest)?)? != size {
            return Err(invalid());
        }
    }
    if ac {
        manage::transfer(
            &folder.join("template.ini"),
            &folder.join("messages.ini"),
            true,
        )?;
    } else if id == "simple-sudoku" {
        checked_file(folder, Path::new("ChineseT.lang"))?;
        checked_file(folder, Path::new("very_easy1.ss"))?;
    } else {
        checked_file(folder, Path::new("listary_engine.dll"))?;
        checked_file(folder, Path::new("Listary.exe.config"))?;
    }
    validate(folder, start)
}

pub(super) fn extract(p: &Package, mut input: File, folder: &Path) -> io::Result<()> {
    let id = p.id.strip_prefix("PortaNest.").ok_or_else(invalid)?;
    let (_, start, url) = spec(id, &p.version).ok_or_else(invalid)?;
    let source = p.source.as_ref().ok_or_else(invalid)?;
    if source.start != Path::new(r"App\Program").join(start)
        || source.page != page(id)
        || Some(p.url.as_str()) != url.split('#').next()
        || id == "attribute-changer" && source.hash != AC_SHA
    {
        return Err(invalid());
    }
    let app = folder.parent().ok_or_else(invalid)?;
    fs::create_dir_all(app)?;
    manage::directory(app)?;
    if matches!(id, "listary" | "attribute-changer") {
        fs::create_dir(folder)?;
        return inno_files(id, input, folder, start);
    }
    let dir = tempfile::tempdir_in(app)?;
    let archive = dir.path().join("payload.exe");
    let len = input.metadata()?.len();
    if !(1..=512 * 1024 * 1024).contains(&len) {
        return Err(invalid());
    }
    sf::check_space(app, len)?;
    if io::copy(&mut input, &mut File::create_new(&archive)?)? != len {
        return Err(invalid());
    }
    drop(input);
    // 父層已驗證下載內容。7-Zip 需要具名路徑，另核對並鎖住暫存複本。
    let mut lock = sf::lock_paf(&archive)?;
    let mut digest = Sha256::new();
    io::copy(&mut lock, &mut digest)?;
    if !source
        .hash
        .eq_ignore_ascii_case(&format!("{:x}", digest.finalize()))
    {
        return Err(invalid());
    }
    unpack_program(id, &p.version, &archive, folder)
}

pub(super) fn preserve(p: &Package, old: &Path, folder: &Path) -> io::Result<()> {
    // 父層已檢查整棵舊目錄。保留個人設定，套件隨附的模組和資源則優先用新版。
    let dirs: &[&str] = match p.id.as_str() {
        "PortaNest.opera" | "PortaNest.opera-gx" => &["profile"],
        "PortaNest.potplayer" => {
            for name in INIS {
                if old.join(name).try_exists()? {
                    fs::copy(checked_file(old, Path::new(name))?, folder.join(name))?;
                }
            }
            &[
                "Logos",
                "Model",
                "Skins",
                "Engine",
                "Module",
                "Capture",
                "Playlist",
                "UrlList",
                "IconPack",
                "PxShader",
                "Extension",
                "Extention",
            ]
        }
        "PortaNest.zoom" => return Ok(()),
        "PortaNest.listary" => &["UserData"],
        "PortaNest.attribute-changer" => {
            for name in ["acmain.cfg", "messages.ini"] {
                if old.join(name).try_exists()? {
                    fs::copy(checked_file(old, Path::new(name))?, folder.join(name))?;
                }
            }
            return Ok(());
        }
        _ => return Err(invalid()),
    };
    for name in dirs {
        if !old.join(name).try_exists()? {
            continue;
        }
        let mut stack = vec![PathBuf::from(name)];
        while let Some(path) = stack.pop() {
            let from = old.join(&path);
            let to = folder.join(&path);
            manage::directory(&from)?;
            fs::create_dir_all(&to)?;
            for entry in fs::read_dir(&from)? {
                let entry = entry?;
                let child = path.join(entry.file_name());
                if entry.file_type()?.is_dir() {
                    stack.push(child);
                } else if !folder.join(&child).try_exists()? {
                    manage::transfer(&checked_file(old, &child)?, &folder.join(child), true)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "以本機 Simple Sudoku 4.2n 樣本驗證解壓，不執行"]
    fn isolated_sudoku() -> io::Result<()> {
        let scratch = Path::new("target/qa-73/packed");
        fs::create_dir_all(scratch)?;
        let dir = tempfile::tempdir_in(scratch)?;
        extract_sudoku(File::open("target/qa-73/samples/sudoku.exe")?, dir.path())?;
        assert_eq!(fs::read_dir(dir.path())?.count(), 94);
        let mut digest = Sha256::new();
        io::copy(
            &mut File::open(dir.path().join("simplesudoku.exe"))?,
            &mut digest,
        )?;
        assert_eq!(
            format!("{:x}", digest.finalize()),
            "671e455162529432d5334aa946e35cc9ca1e33de210f2559e25a36e2444944d3"
        );
        Ok(())
    }
    #[test]
    fn rejects_unsafe_listing() {
        let row = |path: &str| format!("Path = {path}\nSize = 1\nAttributes = A\nEncrypted = -");
        assert_eq!(listing(&row(r"assets\image.bmp"), false).unwrap().len(), 1);
        for path in [
            r"..\p",
            r"\\srv\path",
            "a:b",
            "NUL.ini",
            "file. ",
            "a/./b",
            "a\nSize = 1",
        ] {
            assert!(listing(&row(path), false).is_err(), "{path}");
        }
        for invalid in [
            "Symbolic Link = abc",
            "Hard Link = abc",
            "Encrypted = +",
            "Attributes = L",
            "Size = 2",
        ] {
            assert!(listing(&format!("{}\n{invalid}", row("file")), false).is_err());
        }
        assert!(listing(&format!("{}\n\n{}", row("f"), row("F")), false).is_err());
        assert!(listing("Path = file\nSize = 1073741825\nAttributes = A", false).is_err());
        assert!(spec("opera", "1.2.3...\\4").is_none());
        assert!(spec("potplayer", "ABCDEF-1.2.3.4").is_none());
    }

    #[test]
    #[ignore = "以本機 Extras 與逐款測試樣本核對 SHA-256 和解壓結果，不啟動軟體"]
    fn isolated_packed() -> io::Result<()> {
        let mut extras = zip::ZipArchive::new(File::open("target/qa-groups/extras.zip")?)?;
        let scratch = Path::new("target/qa-73/packed");
        fs::create_dir_all(scratch)?;
        for id in [
            "listary",
            "attribute-changer",
            "opera",
            "opera-gx",
            "potplayer",
            "zoom",
        ] {
            let mut raw = String::new();
            extras
                .by_name(&format!("Extras-master/bucket/{id}.json"))?
                .read_to_string(&mut raw)?;
            let mut manifest: Value = serde_json::from_str(&raw)?;
            let (name, url, source) = super::source(id, &manifest).ok_or_else(invalid)?;
            let version = manifest["version"].as_str().unwrap().to_owned();
            let fake = Value::from("https://example.invalid/fake.exe");
            match id {
                "listary" => manifest["url"] = fake,
                "attribute-changer" => manifest["version"] = Value::from("11.52"),
                _ => manifest["architecture"]["64bit"]["url"] = fake,
            }
            assert!(super::source(id, &manifest).is_none());
            let sample = Path::new("target/qa-73/samples").join(if id == "attribute-changer" {
                "ac-portable"
            } else {
                id
            });
            let mut lock = sf::lock_paf(&sample)?;
            let mut hash = Sha256::new();
            io::copy(&mut lock, &mut hash)?;
            assert_eq!(format!("{:x}", hash.finalize()), source.hash);
            let dir = tempfile::tempdir_in(scratch)?;
            let folder = dir.path().join("Program");
            println!("核對 {id} {version}");
            let p = Package {
                id: format!("PortaNest.{id}"),
                name,
                version,
                category: String::new(),
                size: String::new(),
                date: String::new(),
                installed: None,
                update: false,
                url,
                upstream: false,
                bundled: false,
                source: Some(source),
            };
            if matches!(id, "listary" | "attribute-changer") {
                extract(&p, File::open(&sample)?, &folder)?;
                if id == "attribute-changer" {
                    assert!(fs::read_to_string(folder.join("messages.ini"))?.contains("ENGLISH"));
                }
            } else {
                unpack_program(id, &p.version, &sample, &folder)?;
            }
            let old = dir.path().join("old");
            fs::create_dir_all(old.join("profile"))?;
            fs::write(old.join("profile/test.txt"), "設定")?;
            fs::write(old.join("PotPlayer64.ini"), "舊設定")?;
            preserve(&p, &old, &folder)?;
            if id.starts_with("opera") {
                assert_eq!(fs::read_to_string(folder.join("profile/test.txt"))?, "設定");
                assert!(folder.join("installer_prefs.json").is_file());
            }
            if id == "potplayer" {
                assert_eq!(
                    fs::read_to_string(folder.join("PotPlayer64.ini"))?,
                    "舊設定"
                );
            }
            if id == "zoom" {
                assert!(folder.join("api-ms-win-core-console-l1-1-0.dll").is_file());
                assert!(!folder.join("Installer.exe").exists());
            }
            dir.close()?;
        }
        Ok(())
    }
}
