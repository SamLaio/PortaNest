use super::{
    current, directory_page, download, newer, safe_path, system32, valid_id, Installed, Package,
    ZipSource, DIRECT, DIRECTORY,
};
use crate::{catalog::checked_file, manage};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use zip::ZipArchive;

const RULES: &str = include_str!("signed.tsv");
const LIMIT: u64 = 24 * 1024 * 1024;

struct Rule {
    page: &'static str,
    url: &'static str,
    exe: &'static str,
    original: &'static str,
    version: &'static str,
    hash: &'static str,
    pin: &'static str,
}

fn version(s: &str) -> bool {
    (2..=4).contains(&s.split('.').count())
        && s.split('.')
            .all(|v| (1..=9).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_digit()))
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Rule {
    fn parse(line: &'static str) -> Option<Self> {
        let [page, url, exe, original, version_str, hash, pin]: [&str; 7] =
            line.split('\t').collect::<Vec<_>>().try_into().ok()?;
        let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
        if !cfg!(target_arch = "x86_64")
            || !host.contains('.')
            || !host.split('.').all(|s| valid_id(s) && !s.contains('_'))
            || !path.ends_with(".zip")
            || !path.split('/').all(valid_id)
            || !page.ends_with("Portable")
            || !valid_id(page)
            || !valid_id(exe)
            || !safe_path(exe)
            || !exe.to_ascii_lowercase().ends_with(".exe")
            || original.is_empty()
            || !original.bytes().all(|c| c.is_ascii_graphic() || c == b' ')
            || !version(version_str)
            || !digest(hash)
            || !digest(pin)
        {
            return None;
        }
        Some(Self {
            page,
            url,
            exe,
            original,
            version: version_str,
            hash,
            pin,
        })
    }

    fn package(&self) -> Option<Package> {
        let line = DIRECTORY
            .lines()
            .find(|s| s.split_once('\t').is_some_and(|(key, _)| key == self.page))?;
        let mut p = directory_page(line)?;
        p.name = p.name.strip_suffix(" Portable")?.into();
        p.id = format!("PortaNest.Direct.{}", self.page);
        p.version = self.version.into();
        p.url = self.url.into();
        p.upstream = false;
        p.source = Some(ZipSource {
            hash: self.hash.into(),
            start: Path::new(r"App\Program").join(self.exe),
            page: Some(self.page),
        });
        Some(p)
    }

    fn checked(p: &Package) -> io::Result<Self> {
        let err = || io::Error::other("原作者 ZIP 的來源、版本或啟動檔與清單不符");
        let source = p.source.as_ref().ok_or_else(err)?;
        let rules = RULES.lines().filter_map(Self::parse);
        #[cfg(all(test, target_arch = "x86_64"))]
        let rules = rules.chain(std::iter::once_with(tests::fake_rule));
        let rule = rules
            .into_iter()
            .find(|r| Some(r.page) == source.page && r.url == p.url)
            .ok_or_else(err)?;
        let expected = rule.package().ok_or_else(err)?;
        if p.upstream
            || p.id != expected.id
            || p.name != expected.name
            || p.category != expected.category
            || source.start != expected.source.unwrap().start
            || !version(&p.version)
            || !digest(&source.hash)
            || p.update != p.installed.is_some()
            || p.installed
                .as_ref()
                .is_some_and(|v| !version(v) || !newer(&p.version, v))
            || if source.hash == rule.hash {
                p.version != rule.version
            } else {
                !p.update || !newer(&p.version, rule.version)
            }
        {
            return Err(err());
        }
        Ok(rule)
    }
}

fn base(name: &str) -> &str {
    name.strip_suffix(" Portable").unwrap_or(name)
}

pub(super) fn append(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
) -> usize {
    // 整批手動查詢共用期限，避免每個套件另外等待一輪。
    let deadline = Instant::now() + Duration::from_secs(32);
    collect(root, local, packages, add, manual, |rule| {
        latest(rule, deadline)
    })
}

fn collect(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
    check: impl Fn(&Rule) -> io::Result<(String, String)>,
) -> usize {
    if !cfg!(target_arch = "x86_64") || (!add && !manual) {
        return 0;
    }
    let mut failed = 0;
    for rule in RULES.lines().filter_map(Rule::parse) {
        let Some(mut p) = rule.package() else {
            continue;
        };
        let same = |name: &str| base(name).eq_ignore_ascii_case(&p.name);
        let existing = local.get(&p.id.to_ascii_lowercase());
        let occupied = |id: &str| {
            !fs::symlink_metadata(root.join(id)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        if let Some((dir, info)) = existing {
            if !dir.as_os_str().eq_ignore_ascii_case(&p.id)
                || info.get("details", "appid") != Some(&p.id)
                || info.get("portanest", "source") != Some(DIRECT)
                || checked_file(root, &dir.join(&p.source.as_ref().unwrap().start)).is_err()
            {
                continue;
            }
            let Some(v) = current(info).filter(|v| version(v)) else {
                continue;
            };
            p.installed = Some(v.into());
        } else if !add
            || occupied(&p.id)
            || occupied(rule.page)
            || local.contains_key(&rule.page.to_ascii_lowercase())
            || local
                .values()
                .any(|(_, ini)| ini.get("details", "name").is_some_and(same))
        {
            continue;
        }
        if packages.iter().any(|q| {
            q.id.eq_ignore_ascii_case(&p.id)
                || (existing.is_none()
                    && (!q.upstream || q.installed.is_some())
                    && (same(&q.name)
                        || q.id.eq_ignore_ascii_case(rule.page)
                        || q.vendor_page() == Some(rule.page)))
        }) {
            continue;
        }
        packages.retain(|q| {
            !(q.upstream
                && q.installed.is_none()
                && (q.id.eq_ignore_ascii_case(rule.page) || same(&q.name)))
        });
        if let Some(installed) = &p.installed {
            if add {
                continue;
            }
            match check(&rule) {
                Ok((v, hash)) => {
                    if !newer(&v, installed) {
                        continue;
                    }
                    p.version = v;
                    p.source.as_mut().unwrap().hash = hash;
                    p.update = true;
                }
                Err(_) => {
                    failed += 1;
                    continue;
                }
            }
        }
        packages.push(p);
    }
    failed
}

fn sha256(input: &mut File) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(input, &mut hash)?;
    input.rewind()?;
    Ok(format!("{:x}", hash.finalize()))
}

fn latest(rule: &Rule, deadline: Instant) -> io::Result<(String, String)> {
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .as_secs()
        .min(12);
    if remaining == 0 {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "原作者 ZIP 查詢已逾時",
        ));
    }
    let mut file = download(rule.url, LIMIT, remaining as u32)?;
    let hash = sha256(&mut file)?;
    if hash == rule.hash {
        return Ok((rule.version.into(), hash));
    }
    let v = verified_version(rule, &mut file, deadline)?;
    if !newer(&v, rule.version) {
        return Err(io::Error::other("原作者 ZIP 的版本未增加"));
    }
    Ok((v, hash))
}

pub(super) fn prepare(p: &Package) -> io::Result<File> {
    let rule = Rule::checked(p)?;
    let file = download(rule.url, LIMIT, 30)?;
    verify_download(&rule, p, file)
}

fn verify_download(rule: &Rule, p: &Package, mut file: File) -> io::Result<File> {
    if sha256(&mut file)? != p.source.as_ref().unwrap().hash {
        return Err(io::Error::other(
            "原作者 ZIP 的 SHA-256 與確認時不符，已停止安裝",
        ));
    }
    if verified_version(rule, &mut file, Instant::now() + Duration::from_secs(20))? != p.version {
        return Err(io::Error::other("原作者執行檔的版本與確認時不符"));
    }
    file.rewind()?;
    Ok(file)
}

pub(super) fn extract(p: &Package, input: File, folder: &Path) -> io::Result<()> {
    let rule = Rule::checked(p)?;
    // 呼叫端已建立本次安裝專屬暫存目錄，只在其下新建 App 與 Program。
    let app = folder
        .parent()
        .ok_or_else(|| io::Error::other("缺少暫存目錄"))?;
    fs::create_dir(app)?;
    fs::create_dir(folder)?;
    unpack(&rule, input, folder)?;
    // 這兩款工具的原作者說明指定用同目錄的 INI 啟用可攜模式。
    if matches!(rule.page, "ProcessKOPortable" | "QuickMemoryTestOKPortable") {
        File::create_new(folder.join(format!(
            "{}.ini",
            rule.page.strip_suffix("Portable").unwrap()
        )))?;
    }
    Ok(())
}

fn unpack(rule: &Rule, input: File, folder: &Path) -> io::Result<String> {
    manage::directory(folder)?;
    let mut zip = ZipArchive::new(input)?;
    let invalid = || io::Error::other("原作者 ZIP 的項目不安全或缺少指定啟動檔");
    if zip.len() > 64 {
        return Err(invalid());
    }
    zip.validate_header_consistency()?;
    let mut names = HashSet::new();
    let mut hash = None;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let name = entry.name()?;
        if !entry.is_file()
            || name.contains(['/', '\\'])
            || !safe_path(&name)
            || entry.enclosed_name().is_none()
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err(invalid());
        }
        let limit = if name == rule.exe {
            64 * 1024 * 1024
        } else if name == "Eula.txt"
            || (name == "readme portable and install.txt"
                && matches!(rule.page, "ProcessKOPortable" | "QuickMemoryTestOKPortable"))
        {
            256 * 1024
        } else {
            continue;
        };
        let size = entry.size();
        if size == 0 || size > limit {
            return Err(invalid());
        }
        let path = folder.join(name.as_ref());
        let executable = name == rule.exe;
        let mut data = Vec::with_capacity(size as usize);
        entry.take(size + 1).read_to_end(&mut data)?;
        if data.len() as u64 != size {
            return Err(invalid());
        }
        if executable {
            hash = Some(format!("{:x}", Sha256::digest(&data)));
        }
        File::create_new(path)?.write_all(&data)?;
    }
    hash.ok_or_else(invalid)
}

fn verified_version(rule: &Rule, input: &mut File, deadline: Instant) -> io::Result<String> {
    let tmp = tempfile::tempdir()?;
    let expected = unpack(rule, input.try_clone()?, tmp.path())?;
    let exe = tmp.path().join(rule.exe);
    let mut lock = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&exe)?;
    if sha256(&mut lock)? != expected {
        return Err(io::Error::other("待驗證的暫存執行檔已被修改"));
    }
    let ps = system32()?.join(r"WindowsPowerShell\v1.0");
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Windows 簽章檢查逾時",
        ));
    }
    let mut child=Command::new(ps.join("powershell.exe"))
        .current_dir(&ps)
        .env("PSModulePath",ps.join("Modules"))
        .env("PORTANEST_EXE",&exe)
        .env("PORTANEST_PIN",rule.pin.to_ascii_uppercase())
        .env("PORTANEST_ORIGINAL",rule.original)
        .args(["-NoLogo","-NoProfile","-NonInteractive","-Command", r#"
$ErrorActionPreference = 'Stop'
$PSModuleAutoLoadingPreference = 'None'
Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1"
$sig = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $env:PORTANEST_EXE
if ($sig.Status -ne 'Valid' -or $sig.SignatureType -ne 'Authenticode') { exit 2 }
$pin = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($sig.SignerCertificate.RawData)).Replace('-', '')
if ($pin -cne $env:PORTANEST_PIN) { exit 3 }
$info = [Diagnostics.FileVersionInfo]::GetVersionInfo($env:PORTANEST_EXE)
if ($info.OriginalFilename -cne $env:PORTANEST_ORIGINAL -or $info.FileVersion -cnotmatch '^[0-9]{1,9}(\.[0-9]{1,9}){1,3}$') { exit 4 }
[Console]::Out.Write($info.FileVersion)
"#])
        .creation_flags(0x08000000)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline || start.elapsed() >= Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Windows 簽章檢查逾時",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output()?;
    let v = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !version(&v) {
        return Err(io::Error::other(
            "無法確認執行檔的 Windows 簽章、憑證、原始檔名或版本",
        ));
    }
    Ok(v.into_owned())
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::super::{read_installed, INFO};
    use super::*;

    fn rules() -> impl Iterator<Item = Rule> {
        RULES
            .lines()
            .map(|line| Rule::parse(line).unwrap_or_else(|| panic!("無效的簽章資料 {line}")))
    }

    #[test]
    fn fixed_rules_and_download_identity() -> io::Result<()> {
        let mut pages = HashSet::new();
        for rule in rules() {
            assert!(pages.insert(rule.page.to_ascii_lowercase()));
            let p = rule
                .package()
                .unwrap_or_else(|| panic!("缺少對應頁面 {}", rule.page));
            Rule::checked(&p)?;
            let mut bad = p.clone();
            bad.id = rule.page.into();
            assert!(Rule::checked(&bad).is_err());
            bad = p.clone();
            bad.url.push_str("?other");
            assert!(Rule::checked(&bad).is_err());
            bad = p.clone();
            bad.source.as_mut().unwrap().start = Path::new("other.exe").into();
            assert!(Rule::checked(&bad).is_err());
            bad = p.clone();
            bad.version = "999.0".into();
            bad.source.as_mut().unwrap().hash = "f".repeat(64);
            assert!(Rule::checked(&bad).is_err());
            assert!(verify_download(&rule, &p, tempfile::tempfile()?).is_err());
        }
        assert!(!pages.is_empty());
        Ok(())
    }

    #[test]
    fn replaces_page_only_and_preserves_existing_installations() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let rule = rules().next().unwrap();
        let p = rule.package().unwrap();
        let mut pages: Vec<_> = DIRECTORY.lines().filter_map(directory_page).collect();
        let local = Installed::new();
        assert_eq!(append(root, &local, &mut pages, true, true), 0);
        assert!(pages.iter().any(|item| item.id == p.id));
        assert!(!pages.iter().any(|item| item.id == rule.page));
        fs::create_dir(root.join(rule.page))?;
        let mut list = Vec::new();
        append(root, &local, &mut list, true, false);
        assert!(!list.iter().any(|item| item.id == p.id));
        let app = root.join(&p.id);
        fs::create_dir_all(app.join(r"App\AppInfo"))?;
        fs::create_dir(app.join(r"App\Program"))?;
        fs::write(app.join(&p.source.as_ref().unwrap().start), b"test")?;
        for source in ["ScoopExtras", DIRECT] {
            fs::write(app.join(INFO),format!("[Details]\nAppID={}\n[Version]\nDisplayVersion=0.0\n[PortaNest]\nSource={source}\n",p.id))?;
            let local = read_installed(root)?;
            for (add, manual) in [(true, false), (true, true), (false, false)] {
                let mut results = vec![];
                assert_eq!(
                    collect(root, &local, &mut results, add, manual, |_| panic!(
                        "不得查詢"
                    )),
                    0
                );
                assert!(!results.iter().any(|q| q.id == p.id));
            }
            let mut updates = vec![];
            assert_eq!(
                collect(root, &local, &mut updates, false, true, |r| Ok((
                    r.version.into(),
                    r.hash.into()
                ))),
                0
            );
            assert_eq!(
                updates.iter().any(|q| q.id == p.id && q.update),
                source == DIRECT
            );
            let mut unknown = vec![];
            assert_eq!(
                collect(root, &local, &mut unknown, false, true, |r| latest(
                    r,
                    Instant::now()
                )),
                usize::from(source == DIRECT)
            );
            assert!(unknown.is_empty());
        }
        Ok(())
    }

    fn archive(files: &[&str]) -> File {
        let mut z = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for file in files {
            z.start_file(*file, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"example").unwrap();
        }
        let mut f = z.finish().unwrap();
        f.rewind().unwrap();
        f
    }

    #[test]
    fn only_extracts_selected_flat_files() -> io::Result<()> {
        let rule = rules().next().unwrap();
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path().join(r"App\Program");
        extract(
            &rule.package().unwrap(),
            archive(&[rule.exe, "Eula.txt", "other.exe", "setup.dll"]),
            &folder,
        )?;
        assert_eq!(fs::read_dir(&folder)?.count(), 2);
        assert!(folder.join(rule.exe).is_file() && folder.join("Eula.txt").is_file());
        for invalid in ["../test.txt", r"link\file.txt", "eULA.txt", "test.txt:ads"] {
            let tmp = tempfile::tempdir()?;
            assert!(unpack(&rule, archive(&[rule.exe, "Eula.txt", invalid]), tmp.path()).is_err());
        }
        Ok(())
    }

    // 僅測試版編入的合成清單，檔案內容是純文字，不簽章也不執行。
    pub(super) fn fake_rule() -> Rule {
        static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let mut rule = rules().next().unwrap();
        rule.url = "https://example.invalid/fixture.zip";
        rule.exe = "Fixture.exe";
        rule.version = "1.0";
        rule.hash = HASH.get_or_init(|| sha256(&mut archive(&[rule.exe])).unwrap());
        rule
    }

    #[test]
    fn apply_zip_installs_updates_and_keeps_wrong_sources_untouched() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let platform = tmp.path().join("繁中 測試");
        fs::create_dir(&platform)?;
        let rule = fake_rule();
        let mut p = rule.package().unwrap();
        let apply = |p: &Package, input: File| {
            super::super::apply_zip(&platform, p, p.source.as_ref().unwrap(), input)
        };
        let target = tmp.path().join(&p.id);
        apply(&p, archive(&[rule.exe]))?;
        let info = target.join(INFO);
        let config = fs::read_to_string(&info)?;
        assert!(config.contains("Source=DirectZip"));
        assert_eq!(
            fs::read(target.join(&p.source.as_ref().unwrap().start))?,
            b"example"
        );
        let new = || archive(&[rule.exe, "Eula.txt"]);
        p.installed = Some(p.version);
        p.version = "2.0".into();
        p.update = true;
        p.source.as_mut().unwrap().hash = sha256(&mut new())?;
        fs::write(
            &info,
            config.replace("Source=DirectZip", "Source=ScoopExtras"),
        )?;
        let backups = platform.join("PortaNest-備份");
        assert!(apply(&p, new()).is_err());
        assert!(!backups.exists() && !target.join(r"App\Program\Eula.txt").exists());
        fs::write(&info, &config)?;
        apply(&p, new())?;
        assert!(fs::read_to_string(&info)?.contains("DisplayVersion=2.0"));
        assert!(target.join(r"App\Program\Eula.txt").is_file());
        let old = fs::read_dir(&backups)?.next().unwrap()?.path().join(&p.id);
        assert_eq!(fs::read_to_string(old.join(INFO))?, config);
        assert!(!old.join(r"App\Program\Eula.txt").exists());
        Ok(())
    }

    fn sample(rule: &Rule) -> io::Result<File> {
        let name = rule.page.strip_suffix("Portable").unwrap();
        File::open(Path::new("target/qa-128/vendor").join(format!("{name}.zip")))
    }

    #[test]
    #[ignore = "需要本機公開 ZIP 樣本，不執行檔案"]
    fn vendor_archives() -> io::Result<()> {
        for rule in rules() {
            println!("{}", rule.page);
            let mut file = sample(&rule)?;
            assert_eq!(sha256(&mut file)?, rule.hash);
            let tmp = tempfile::tempdir()?;
            let folder = tmp.path().join(r"App\Program");
            extract(&rule.package().unwrap(), file, &folder)?;
            assert!(folder.join(rule.exe).is_file());
        }
        Ok(())
    }

    #[test]
    #[ignore = "需要本機樣本與 Windows 簽章驗證，系統可能查詢憑證狀態"]
    fn vendor_signatures() -> io::Result<()> {
        for rule in rules() {
            println!("{}", rule.page);
            verify_download(&rule, &rule.package().unwrap(), sample(&rule)?)?;
        }
        Ok(())
    }
}
