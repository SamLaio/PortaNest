use super::{
    current, directory_page, download, installed_category, newer, system32, Installed, Package,
    ZipSource, DIRECTORY, WISE,
};
use crate::{catalog::checked_file, manage};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use zip::ZipArchive;

const INDEX: &str = "https://www.wisecleaner.com/download.html";
const BASE: &str = "https://downloads.wisecleaner.com/soft/";
const LIMIT: u64 = 48 * 1024 * 1024;
const FILES: &str = include_str!("wise.tsv");

struct App {
    page: &'static str,
    code: &'static str,
    exe: &'static str,
    minimum: &'static str,
    hash: &'static str,
}

const APPS: &[App] = &[
    App {
        page: "WiseDataRecoveryPortable",
        code: "WDR",
        exe: "WiseDataRecovery.exe",
        minimum: "6.2.2.520",
        hash: "556c80b4f493ca37f2672ed684f4507d9d684e92c24b6a8e9e68c52e08d46cc8",
    },
    App {
        page: "WiseDiskCleanerPortable",
        code: "WDCFree",
        exe: "WiseDiskCleaner.exe",
        minimum: "12.0.2.964",
        hash: "fd02133e76371c9e92cec01820f70f8a1794efba9156f02ce8e945f6f83a3e14",
    },
    App {
        page: "WiseJetSearchPortable",
        code: "WJS",
        exe: "WiseJetSearch.exe",
        minimum: "5.0.2.221",
        hash: "7dabe885cb95c83d7baf7245cc0fce919033de4d9ed0b860db788dfe426353b4",
    },
    App {
        page: "WiseProgramUninstallerPortable",
        code: "WPU",
        exe: "WiseProgramUninstaller.exe",
        minimum: "3.3.1.277",
        hash: "6c6b8b14b0fdf21c1d0184cfeb873a24ebe60b3549ffd5fda817873a378aa91e",
    },
    App {
        page: "WiseRegistryCleanerPortable",
        code: "WRCFree",
        exe: "WiseRegCleaner.exe",
        minimum: "12.0.2.740",
        hash: "2530a563d4ff99b488b6d5766efe38b55f3d5d846f4723c18e6b467e11364395",
    },
];

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "WiseCleaner 檔案、來源或版本不符，已停止安裝",
    )
}

fn version(s: &str) -> bool {
    s.split('.').count() == 4
        && s.split('.').all(|v| {
            (1..=8).contains(&v.len())
                && v.bytes().all(|b| b.is_ascii_digit())
                && (v == "0" || !v.starts_with('0'))
        })
}

fn index() -> io::Result<String> {
    let mut html = String::new();
    download(INDEX, 2 * 1024 * 1024, 15)?.read_to_string(&mut html)?;
    Ok(html)
}

impl App {
    fn latest<'a>(&self, html: &'a str) -> Option<&'a str> {
        let prefix = format!("{BASE}{}_", self.code);
        html.split("<a href=\"")
            .skip(1)
            .filter_map(|s| s.split_once('"').map(|(url, _)| url))
            .filter_map(|url| url.strip_prefix(&prefix)?.strip_suffix(".zip"))
            .filter(|v| version(v) && (*v == self.minimum || newer(v, self.minimum)))
            .reduce(|a, b| if newer(b, a) { b } else { a })
    }

    fn id(&self) -> String {
        format!("PortaNest.Wise.{}", self.page)
    }
    fn url(&self, v: &str) -> String {
        format!("{BASE}{}_{v}.zip", self.code)
    }
    fn outer(&self, v: &str) -> String {
        let code = if self.code == "WJS" {
            "WJSSetup"
        } else {
            self.code
        };
        format!("{code}_{v}")
    }
    fn dir(&self, v: &str) -> String {
        let outer = self.outer(v);
        if self.code == "WDR" {
            format!("{outer}/{outer}(x64)")
        } else {
            outer
        }
    }
    fn start(&self, v: &str) -> PathBuf {
        Path::new(r"App\Program")
            .join(self.dir(v).replace('/', r"\"))
            .join(self.exe)
    }
    fn package(&self, v: &str, hash: String) -> Option<Package> {
        let line = DIRECTORY
            .lines()
            .find(|s| s.split_once('\t').is_some_and(|(id, _)| id == self.page))?;
        let mut p = directory_page(line)?;
        p.id = self.id();
        p.name = p.name.strip_suffix(" Portable")?.into();
        p.url = self.url(v);
        p.version = v.into();
        p.upstream = false;
        p.source = Some(ZipSource {
            hash,
            start: self.start(v),
            page: Some(self.page),
        });
        Some(p)
    }
}

fn checked(p: &Package) -> io::Result<&'static App> {
    let source = p.source.as_ref().ok_or_else(invalid)?;
    let app = APPS
        .iter()
        .find(|a| Some(a.page) == source.page)
        .ok_or_else(invalid)?;
    let v = &p.version;
    if !cfg!(target_arch = "x86_64")
        || !version(v)
        || p.id != app.id()
        || p.upstream
        || p.url != app.url(v)
        || source.start != app.start(v)
        || p.update != p.installed.is_some()
        || p.installed
            .as_ref()
            .is_some_and(|old| !version(old) || !newer(v, old))
        || source.hash.len() != 64
        || !source.hash.bytes().all(|c| c.is_ascii_hexdigit())
        || if v == app.minimum {
            source.hash != app.hash
        } else {
            !newer(v, app.minimum)
        }
    {
        return Err(invalid());
    }
    Ok(app)
}

pub(super) fn append(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
) -> usize {
    collect(root, local, packages, add, manual, index)
}

fn collect(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
    fetch: impl FnOnce() -> io::Result<String>,
) -> usize {
    if !cfg!(target_arch = "x86_64") || (!add && !manual) {
        return 0;
    }
    let mut pending = vec![];
    for app in APPS {
        let Some(p) = app.package(app.minimum, app.hash.into()) else {
            continue;
        };
        let installed = local.get(&p.id.to_ascii_lowercase());
        if packages.iter().any(|q| q.id.eq_ignore_ascii_case(&p.id)) {
            continue;
        }
        let same = |name: &str| {
            name.strip_suffix(" Portable")
                .unwrap_or(name)
                .eq_ignore_ascii_case(&p.name)
        };
        let page = |q: &Package| {
            q.upstream
                && q.installed.is_none()
                && (q.id.eq_ignore_ascii_case(app.page) || same(&q.name))
        };
        if let Some((dir, info)) = installed {
            if !dir.as_os_str().eq_ignore_ascii_case(&p.id)
                || info.get("details", "appid") != Some(&p.id)
                || info.get("portanest", "source") != Some(WISE)
            {
                continue;
            }
            let Some(v) = current(info).filter(|v| version(v)) else {
                continue;
            };
            if checked_file(root, &dir.join(app.start(v))).is_err() {
                continue;
            }
            if add {
                packages.retain(|q| !page(q));
                continue;
            }
            pending.push((app, Some((v, info))));
        } else if add
            && [app.page, &p.id].iter().all(|id| {
                fs::symlink_metadata(root.join(id))
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            })
            && !local.contains_key(&app.page.to_ascii_lowercase())
            && !local
                .values()
                .any(|(_, ini)| ini.get("details", "name").is_some_and(same))
            && !packages.iter().any(|q| {
                !page(q)
                    && (q.id.eq_ignore_ascii_case(app.page)
                        || same(&q.name)
                        || q.vendor_page() == Some(app.page))
            })
        {
            pending.push((app, None));
        }
    }
    if pending.is_empty() {
        return 0;
    }
    let Ok(html) = fetch() else {
        return pending.len();
    };
    let mut failed = 0;
    let deadline = Instant::now() + Duration::from_secs(35);
    for (app, installed) in pending {
        let Some(v) = app.latest(&html) else {
            failed += 1;
            continue;
        };
        if installed.is_some_and(|(old, _)| !newer(v, old)) {
            continue;
        }
        let hash = if v == app.minimum {
            app.hash.to_owned()
        } else {
            let seconds = deadline
                .saturating_duration_since(Instant::now())
                .as_secs()
                .min(20);
            if seconds == 0 {
                failed += 1;
                continue;
            }
            let Ok((_, hash)) = archive(app, v, seconds as u32) else {
                failed += 1;
                continue;
            };
            hash
        };
        let Some(mut p) = app.package(v, hash) else {
            failed += 1;
            continue;
        };
        if let Some((old, ini)) = installed {
            p.installed = Some(old.into());
            p.update = true;
            if let Some(category) = installed_category(ini) {
                p.category = category.into()
            }
        }
        packages.retain(|q| {
            !(q.upstream
                && q.installed.is_none()
                && (q.id.eq_ignore_ascii_case(app.page)
                    || q.name
                        .strip_suffix(" Portable")
                        .unwrap_or(&q.name)
                        .eq_ignore_ascii_case(&p.name)))
        });
        packages.push(p);
    }
    failed
}

pub(super) fn prepare(p: &Package) -> io::Result<File> {
    let app = checked(p)?;
    if app.latest(&index()?) != Some(&p.version) {
        return Err(io::Error::other("原作者的 ZIP 版本已變更，請重新整理"));
    }
    let (file, hash) = archive(app, &p.version, 45)?;
    if hash != p.source.as_ref().unwrap().hash {
        return Err(invalid());
    }
    Ok(file)
}

fn archive(app: &App, v: &str, seconds: u32) -> io::Result<(File, String)> {
    audit_zip(app, v, download(&app.url(v), LIMIT, seconds)?)
}

pub(super) fn validate_extracted(p: &Package, folder: &Path) -> io::Result<()> {
    inspect(checked(p)?, &p.version, folder, signatures)
}

// wise.tsv 依序為產品代碼、相對路徑、PE 機型原始位元組、憑證、原始檔名、固定雜湊。
// 資源與沒有內嵌原始檔名的二進位檔必須與已核對樣本完全相同。
type Entry = [&'static str; 6];

fn layout(app: &App, v: &str) -> io::Result<HashMap<String, Option<Entry>>> {
    let mut entries = HashMap::new();
    let root = app.dir(v);
    let mut roots = vec![root.clone()];
    if app.code == "WDR" {
        entries.insert(app.outer(v), None);
        roots.push(root.replace("(x64)", "(x86)"));
    }
    for dir in roots {
        entries.insert(dir.clone(), None);
        entries.insert(format!("{dir}/Languages"), None);
        for line in FILES
            .lines()
            .filter(|s| s.split_once('\t').is_some_and(|(k, _)| k == app.code))
        {
            let row: Entry = line
                .split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| invalid())?;
            let file = row[1];
            if !super::safe_path(file)
                || (row[2] == "-" && row[5] == "-")
                || (row[2] != "-" && (row[3].len() != 64 || (row[4] == "-" && row[5] == "-")))
                || entries.insert(format!("{dir}/{file}"), Some(row)).is_some()
            {
                return Err(invalid());
            }
        }
    }
    if !matches!(entries.get(&format!("{root}/{}",app.exe)),Some(Some(row)) if row[2]!="-") {
        return Err(invalid());
    }
    Ok(entries)
}

fn checksum(mut input: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut input, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn audit_zip(app: &App, v: &str, mut file: File) -> io::Result<(File, String)> {
    if file.metadata()?.len() > LIMIT {
        return Err(invalid());
    }
    let hash = checksum(&mut file)?;
    if v == app.minimum && hash != app.hash {
        return Err(invalid());
    }
    file.rewind()?;
    let mut paths = layout(app, v)?;
    let mut zip = ZipArchive::new(&mut file)?;
    if zip.len() != paths.len() {
        return Err(invalid());
    }
    zip.validate_header_consistency()?;
    let mut left = 96 * 1024 * 1024u64;
    for i in 0..zip.len() {
        let item = zip.by_index(i)?;
        let size = item.size();
        let name = item.name()?.into_owned();
        let row = paths
            .remove(name.strip_suffix('/').unwrap_or(&name))
            .ok_or_else(invalid)?;
        if item.is_symlink()
            || item.is_file() != row.is_some()
            || size > left
            || item.enclosed_name().is_none()
            || (item.is_dir() && size != 0)
        {
            return Err(invalid());
        }
        left -= size;
        if let Some(row) = row {
            if row[5] != "-" && !name.contains("(x86)/") && checksum(item.take(size + 1))? != row[5]
            {
                return Err(invalid());
            }
        }
    }
    file.rewind()?;
    Ok((file, hash))
}

fn check_machine(file: &mut File, machine: &str) -> io::Result<()> {
    let mut header = [0u8; 64];
    file.read_exact(&mut header)?;
    if &header[..2] != b"MZ" {
        return Err(invalid());
    }
    let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe)?;
    if &pe[..4] != b"PE\0\0" || format!("{:02x}{:02x}", pe[4], pe[5]) != machine {
        return Err(invalid());
    }
    Ok(())
}

fn inspect(
    app: &App,
    v: &str,
    folder: &Path,
    verify: impl FnOnce(&Path, &str) -> io::Result<()>,
) -> io::Result<()> {
    let mut paths = layout(app, v)?;
    let mut pending = vec![folder.to_path_buf()];
    let mut checks = String::new();
    let mut locks = Vec::new();
    let mut discard = Vec::new();
    while let Some(dir) = pending.pop() {
        manage::directory(&dir)?;
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            let rel = path.strip_prefix(folder).map_err(|_| invalid())?;
            let name = rel.to_str().ok_or_else(invalid)?.replace('\\', "/");
            let Some(row) = paths.remove(&name).ok_or_else(invalid)? else {
                pending.push(path);
                continue;
            };
            let safe = checked_file(folder, rel)?;
            if name.contains("(x86)/") {
                discard.push(safe);
                continue;
            }
            let mut file = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&safe)?;
            if row[5] != "-" && checksum(&mut file)? != row[5] {
                return Err(invalid());
            }
            if row[2] != "-" {
                file.rewind()?;
                check_machine(&mut file, row[2])?;
                let ver = if row[1] == app.exe { v } else { "-" };
                checks.push_str(&format!("{}\t{}\t{}\t{ver}\n", row[1], row[3], row[4]));
            }
            locks.push(file);
        }
    }
    if !paths.is_empty() || checks.is_empty() {
        return Err(invalid());
    }
    verify(
        &folder.join(app.dir(v).replace('/', r"\")),
        checks.trim_end(),
    )?;
    // 僅移除暫存解壓樹中已逐項驗證過路徑的 x86 分支。
    if app.code == "WDR" {
        let x86 = folder.join(app.dir(v).replace("(x64)", "(x86)").replace('/', r"\"));
        for path in discard {
            fs::remove_file(path)?;
        }
        fs::remove_dir(x86.join("Languages"))?;
        fs::remove_dir(x86)?;
    }
    Ok(())
}

fn signatures(folder: &Path, checks: &str) -> io::Result<()> {
    // Windows PowerShell 5.1 的檔案提供者需使用一般磁碟或 UNC 路徑。
    let full = std::path::absolute(folder)?;
    let raw = full.to_str().ok_or_else(invalid)?;
    let normal = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned()
    };
    if folder.canonicalize()? != Path::new(&normal).canonicalize()? {
        return Err(invalid());
    }
    let ps = system32()?.join(r"WindowsPowerShell\v1.0");
    let mut child=Command::new(ps.join("powershell.exe"))
        .current_dir(&ps)
        .env("PSModulePath",ps.join("Modules"))
        .env("PORTANEST_WISE_FOLDER",normal)
        .env("PORTANEST_WISE_FILES",checks)
        .args(["-NoLogo","-NoProfile","-NonInteractive","-Command",r#"
$ErrorActionPreference = 'Stop'
$PSModuleAutoLoadingPreference = 'None'
Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1"
foreach ($line in $env:PORTANEST_WISE_FILES.Split([char]10)) {
    $fields = $line.Split([char]9)
    if ($fields.Length -ne 4) { exit 1 }
    $file = [IO.Path]::Combine($env:PORTANEST_WISE_FOLDER, $fields[0])
    $sig = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $file
    if ($sig.Status -ne 'Valid' -or $sig.SignatureType -ne 'Authenticode') { exit 2 }
    $pin = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($sig.SignerCertificate.RawData)).Replace('-', '')
    if ($pin -cne $fields[1]) { exit 3 }
    $meta = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
    if ($fields[2] -ne '-' -and ![String]::Equals($meta.OriginalFilename,$fields[2],[StringComparison]::Ordinal)) { exit 4 }
    if ($fields[3] -ne '-') {
        $version = $meta.FileVersion
        if ($fields[0] -ceq 'WiseDiskCleaner.exe') { $version = $version -replace ',(?=[0-9]+$)', '.' }
        if ($version -cne $fields[3]) { exit 5 }
    }
}
exit 0
"#])
        .creation_flags(0x08000000)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            return Err(io::Error::other(format!(
                "WiseCleaner 簽章、原始檔名或版本驗證失敗（{status}）"
            )));
        }
        if started.elapsed() >= Duration::from_secs(40) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "WiseCleaner 簽章檢查逾時",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::super::{read_installed, unpack, INFO};
    use super::*;

    fn html() -> String {
        APPS.iter()
            .map(|app| format!("<a href=\"{}\">ZIP</a>", app.url(app.minimum)))
            .collect()
    }

    #[test]
    fn exact_urls_versions_and_pinned_hashes() {
        for app in APPS {
            let index = format!(
                "{}<a href=\"{}\">ZIP</a>{}",
                html(),
                app.url("99.9.9.9"),
                html()
            );
            assert_eq!(app.latest(&index), Some("99.9.9.9"));
            let url = app.url(app.minimum);
            for bad in [
                url.replace("https:", "http:"),
                url.replace(".com/", ".com.invalid/"),
                format!("{url}?query=1"),
                app.url("1.0.0.0"),
                app.url("12.0.2"),
                app.url("99.99.99.99.5"),
                app.url("99.1.2.3/../test"),
            ] {
                assert!(
                    app.latest(&format!("<a href=\"{bad}\">")).is_none(),
                    "{bad}"
                );
            }
            let mut p = app.package(app.minimum, app.hash.into()).unwrap();
            assert!(checked(&p).is_ok());
            p.url.push_str("?x=1");
            assert!(checked(&p).is_err());
            p.url = url;
            p.source.as_mut().unwrap().hash = "0".repeat(64);
            assert!(checked(&p).is_err());
            let paths = layout(app, app.minimum).unwrap();
            assert!(paths.contains_key(&format!("{}/{}", app.dir(app.minimum), app.exe)));
        }
    }

    #[test]
    fn pages_are_preserved_on_failure_and_only_owned_updates_are_checked() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut pages: Vec<_> = DIRECTORY.lines().filter_map(directory_page).collect();
        let count = pages.len();
        let local = Installed::new();
        assert_eq!(
            collect(root, &local, &mut pages, false, true, || panic!(
                "沒有已安裝項目"
            )),
            0
        );
        assert_eq!(
            collect(root, &local, &mut pages, true, true, || Err(invalid())),
            APPS.len()
        );
        assert_eq!(pages.len(), count);
        let first = &APPS[0];
        fs::create_dir(root.join(first.page))?;
        assert_eq!(
            collect(root, &local, &mut pages, true, false, || Ok(html())),
            0
        );
        assert!(!pages.iter().any(|p| p.id == first.id()));
        assert_eq!(
            pages
                .iter()
                .filter(|p| p.id.starts_with("PortaNest.Wise."))
                .count(),
            APPS.len() - 1
        );
        let app = &APPS[1];
        let base = root.join(app.id());
        let old = "1.0.0.1";
        let start = app.start(old);
        fs::create_dir_all(base.join(r"App\AppInfo"))?;
        fs::create_dir_all(base.join(start.parent().unwrap()))?;
        fs::write(base.join(start), "test")?;
        for source in ["ScoopExtras", WISE] {
            fs::write(base.join(INFO),format!("[Details]\nAppID={}\n[Version]\nDisplayVersion={old}\n[PortaNest]\nSource={source}\n",app.id()))?;
            let local = read_installed(root)?;
            let mut updates = vec![];
            assert_eq!(
                collect(root, &local, &mut updates, false, false, || panic!(
                    "背景檢查"
                )),
                0
            );
            assert_eq!(
                collect(root, &local, &mut updates, false, true, || {
                    assert_eq!(source, WISE);
                    Ok(html())
                }),
                0
            );
            assert_eq!(
                updates.iter().any(|p| p.id == app.id() && p.update),
                source == WISE
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_unknown_or_missing_files_and_changed_resources() -> io::Result<()> {
        let app = &APPS[2];
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path();
        let root = folder.join(app.dir(app.minimum));
        fs::create_dir(&root)?;
        let no_sign = |_: &Path, _: &str| panic!("檔案清單異常不得進入簽章程序");
        assert!(inspect(app, app.minimum, folder, no_sign).is_err());
        fs::write(root.join("extra.dll"), b"test")?;
        assert!(inspect(app, app.minimum, folder, no_sign).is_err());
        fs::remove_file(root.join("extra.dll"))?;
        fs::write(root.join("config.ini"), b"modified")?;
        assert!(inspect(app, app.minimum, folder, no_sign).is_err());
        Ok(())
    }

    fn samples(sign: bool) -> io::Result<()> {
        let qa = Path::new("target/qa-93");
        let html = fs::read_to_string(qa.join("wise.html"))?;
        for app in APPS {
            println!("{}", app.page);
            assert_eq!(app.latest(&html), Some(app.minimum));
            let name = app.page.strip_suffix("Portable").unwrap();
            let src = File::open(Path::new("target/qa-128/vendor").join(format!("{name}.zip")))?;
            let (zip, hash) = audit_zip(app, app.minimum, src)?;
            let p = app.package(app.minimum, hash).unwrap();
            let tmp = tempfile::Builder::new()
                .prefix("繁中 Wise ")
                .tempdir_in(qa)?;
            let folder = tmp.path().join(r"App\Program");
            unpack(zip, &folder)?;
            if sign {
                validate_extracted(&p, &folder)?;
            } else {
                inspect(app, app.minimum, &folder, |dir, entries| {
                    assert!(dir.join(app.exe).is_file());
                    assert_eq!(
                        entries.lines().count(),
                        FILES
                            .lines()
                            .filter(|s| s.split('\t').next() == Some(app.code)
                                && s.split('\t').nth(2) != Some("-"))
                            .count()
                    );
                    Ok(())
                })?;
            }
            assert!(tmp.path().join(&p.source.unwrap().start).is_file());
            if app.code == "WDR" {
                assert!(!folder
                    .join(app.dir(app.minimum).replace("(x64)", "(x86)"))
                    .exists())
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "需本機 ZIP 及下載頁快照，不呼叫簽章服務"]
    fn vendor_archives() -> io::Result<()> {
        samples(false)
    }

    #[test]
    #[ignore = "需本機 ZIP 與 Windows 驗章，系統可能查詢憑證狀態"]
    fn vendor_signatures() -> io::Result<()> {
        samples(true)
    }
}
