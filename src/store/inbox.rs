use super::{
    current, directory_page, installed_category, installed_package, portable_id, sf, version_parts,
    Installed, Package, DIRECTORY,
};
use crate::{catalog::checked_file, manage};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIMIT: u64 = 1280 * 1024 * 1024;
const PREFIX: &str = "local-paf:";

fn version(raw: &str) -> Option<String> {
    let number = |s: &str| (1..=9).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let raw = raw.strip_suffix("_online").unwrap_or(raw);
    let raw = raw
        .strip_suffix("_English")
        .or_else(|| raw.strip_suffix("_Multilingual"))
        .unwrap_or(raw);
    let base = match raw
        .split_once("_Rev_")
        .or_else(|| raw.split_once("_Release_"))
    {
        Some((base, rev)) if number(rev) => base,
        Some(_) => return None,
        None => raw,
    };
    ((2..=5).contains(&base.split('.').count()) && base.split('.').all(number))
        .then(|| raw.replace('_', " "))
}

fn newer(left: &str, right: &str) -> bool {
    super::newer(
        &left.replace(" Release ", " Rev "),
        &right.replace(" Release ", " Rev "),
    )
}

struct Candidate {
    filename: String,
    package: Package,
}

fn source(platform: &Path, filename: &str) -> io::Result<PathBuf> {
    manage::directory(platform)?;
    checked_file(platform, &Path::new("Packages").join(filename))
}

// 每個 AppID 只保留最新版。未知或歧義檔名使該 AppID 整組略過，不退回舊版。
fn scan(platform: &Path) -> io::Result<(BTreeMap<String, Candidate>, usize)> {
    if !platform
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("PortaNest"))
    {
        return Ok((BTreeMap::new(), 0));
    }
    let dir = platform.join("Packages");
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((BTreeMap::new(), 0)),
        Err(e) => return Err(e),
        Ok(_) => {
            manage::directory(platform)?;
            manage::directory(&dir)?;
        }
    }
    let allowed: HashMap<_, _> = DIRECTORY
        .lines()
        .filter_map(directory_page)
        .filter(|p| portable_id(&p.id))
        .map(|p| (p.id.to_ascii_lowercase(), p))
        .collect();
    let mut chosen: BTreeMap<String, Option<Candidate>> = BTreeMap::new();
    let mut issues = 0;
    for (i, item) in fs::read_dir(&dir)?.enumerate() {
        if i >= 4096 {
            return Err(io::Error::other("Packages 目錄項目過多，未能完整核對"));
        }
        let filename = item?.file_name().to_string_lossy().into_owned();
        if !filename.to_ascii_lowercase().ends_with(".exe") {
            continue;
        }
        let Some((id, raw)) = filename.split_once('_') else {
            issues += 1;
            continue;
        };
        let key = id.to_ascii_lowercase();
        let Some(meta) = allowed.get(&key) else {
            issues += 1;
            continue;
        };
        let Some(v) = raw.strip_suffix(".paf.exe").and_then(version) else {
            issues += 1;
            chosen.insert(key, None);
            continue;
        };
        if let Some(old) = chosen.get(&key) {
            let Some(old) = old else {
                continue;
            };
            if newer(&old.package.version, &v) {
                continue;
            }
            if !newer(&v, &old.package.version) {
                issues += 1;
                chosen.insert(key, None);
                continue;
            }
        }
        let mut package = meta.clone();
        let online = if raw.ends_with("_online.paf.exe") {
            "[需連網] "
        } else {
            ""
        };
        package.name = format!("[本機] {online}{}", package.name);
        package.version = v;
        package.upstream = false;
        chosen.insert(key, Some(Candidate { filename, package }));
    }
    Ok((
        chosen
            .into_iter()
            .filter_map(|(k, p)| p.map(|p| (k, p)))
            .collect(),
        issues,
    ))
}

fn fingerprint(file: &mut File) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(file, &mut digest)?;
    Ok(format!("{PREFIX}{:x}", digest.finalize()))
}

fn inspect(platform: &Path, item: &Candidate) -> io::Result<File> {
    let path = source(platform, &item.filename)?;
    let file = sf::lock_paf(&path)?;
    if !(1..=LIMIT).contains(&file.metadata()?.len()) {
        return Err(io::Error::other("本機套件大小不符"));
    }
    Ok(file)
}

fn eligible(
    p: &mut Package,
    root: &Path,
    local: &Installed,
    packages: &[Package],
    add: bool,
) -> io::Result<bool> {
    let key = p.id.to_ascii_lowercase();
    if let Some((_, info)) = local.get(&key) {
        if add {
            return Ok(false);
        }
        if !installed_package(local, &p.id) {
            return Err(io::Error::other("套件目錄或已安裝版本不符"));
        }
        let old = current(info)
            .filter(|v| version_parts(&v.replace(" Release ", " Rev ")).is_some())
            .ok_or_else(|| io::Error::other("無法辨識已安裝的版號"))?;
        if !newer(&p.version, old) {
            return Ok(false);
        }
        p.installed = Some(old.into());
        p.update = true;
        if let Some(c) = installed_category(info) {
            p.category = c.into();
        }
    } else {
        if !add {
            return Ok(false);
        }
        if !fs::symlink_metadata(root.join(&p.id))
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            return Err(io::Error::other("本機套件安裝位置已被占用"));
        }
    }
    Ok(!packages.iter().any(|other| {
        other.id.eq_ignore_ascii_case(&p.id)
            && (other.is_zip() || (!other.version.is_empty() && !newer(&p.version, &other.version)))
    }))
}

pub(super) fn append(
    platform: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
) -> usize {
    if !add && !manual {
        return 0;
    }
    let Some(root) = platform.parent() else {
        return 1;
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let Ok((items, mut issues)) = scan(platform) else {
        return 1;
    };
    let mut jobs = Vec::new();
    for mut item in items.into_values() {
        match eligible(&mut item.package, root, local, packages, add) {
            Ok(false) => continue,
            Err(_) => {
                issues += 1;
                continue;
            }
            Ok(true) => {}
        }
        match inspect(platform, &item) {
            Ok(file) => jobs.push((item, file)),
            Err(_) => issues += 1,
        }
    }
    let count = jobs.len();
    if count == 0 {
        return issues;
    }
    // 共用一次 PowerShell，逾時時下次從未核對的項目開始，避免大型套件庫永遠只列前段。
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let start = NEXT.load(Ordering::Relaxed) % count;
    jobs.rotate_left(start);
    let names: Vec<_> = jobs
        .iter()
        .map(|(item, _)| item.filename.as_str())
        .collect();
    let verified =
        sf::signatures(&platform.join("Packages"), &names, true, deadline).unwrap_or_default();
    let mut done = 0;
    for ((item, mut file), valid) in jobs.into_iter().zip(verified) {
        if done > 0 && Instant::now() >= deadline + Duration::from_secs(10) {
            break;
        }
        done += 1;
        if !valid || source(platform, &item.filename).is_err() {
            issues += 1;
            continue;
        }
        let result = file
            .metadata()
            .and_then(|meta| Ok((meta.len(), fingerprint(&mut file)?)));
        let Ok((size, hash)) = result else {
            issues += 1;
            continue;
        };
        let mut p = item.package;
        p.url = hash;
        p.size = format!("{} MB", size.div_ceil(1024 * 1024));
        packages.retain(|q| q.is_zip() || !q.id.eq_ignore_ascii_case(&p.id));
        packages.push(p);
    }
    NEXT.store(
        if done == count {
            0
        } else {
            start + done.max(1)
        },
        Ordering::Relaxed,
    );
    issues + count - done
}

// 從重新核對的直屬檔案開啟來源，清單中的網址只存雜湊，不解讀為路徑。
fn prepare(platform: &Path, p: &Package, dir: &Path) -> io::Result<(PathBuf, File)> {
    let changed = || io::Error::other("本機套件或版本已變更，請重新整理後再安裝");
    let item = scan(platform)?
        .0
        .remove(&p.id.to_ascii_lowercase())
        .ok_or_else(changed)?;
    if p.id != item.package.id
        || p.version != item.package.version
        || p.is_zip()
        || p.upstream
        || !p.url.starts_with(PREFIX)
        || p.installed.is_some() != p.update
        || p.installed
            .as_ref()
            .is_some_and(|old| !newer(&p.version, old))
    {
        return Err(changed());
    }
    let mut original = sf::verify(&source(platform, &item.filename)?, &item.filename)?;
    if !(1..=LIMIT).contains(&original.metadata()?.len()) {
        return Err(changed());
    }
    sf::check_space(dir, original.metadata()?.len())?;
    let exe = dir.join(&item.filename);
    io::copy(&mut original, &mut File::create_new(&exe)?)?;
    let mut lock = sf::verify(&exe, &item.filename)?;
    if fingerprint(&mut lock)? != p.url {
        return Err(changed());
    }
    Ok((exe, lock))
}

pub(super) fn install(platform: &Path, p: &Package) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (exe, _lock) = prepare(platform, p, dir.path())?;
    sf::run_verified(platform, p, &exe)
}

#[cfg(test)]
mod tests {
    use super::super::{read_installed, ZipSource};
    use super::*;

    fn sandbox() -> io::Result<(tempfile::TempDir, PathBuf)> {
        let qa = std::env::current_dir()?.join("target/qa-93");
        fs::create_dir_all(&qa)?;
        let dir = tempfile::Builder::new()
            .prefix("測試 路徑 ")
            .tempdir_in(qa)?;
        let platform = dir.path().join("PortaNest");
        fs::create_dir_all(platform.join("Packages"))?;
        Ok((dir, platform))
    }

    fn mock_install(root: &Path, folder: &str, id: &str, v: &str) -> io::Result<Installed> {
        let path = root.join(folder).join("App/AppInfo");
        fs::create_dir_all(&path)?;
        fs::write(
            path.join("appinfo.ini"),
            format!("[Details]\nAppID={id}\nCategory=Office\n[Version]\nDisplayVersion={v}\n"),
        )?;
        read_installed(root)
    }

    #[test]
    fn accepts_only_stable_full_versions() {
        for (file, display) in [
            ("1.2", "1.2"),
            ("1.2_Rev_10_Multilingual", "1.2 Rev 10"),
            ("3.1.0.28_English_online", "3.1.0.28"),
            ("4.52_Release_2_English_online", "4.52 Release 2"),
            ("2.0_Rev_3_online", "2.0 Rev 3"),
        ] {
            assert_eq!(version(file).as_deref(), Some(display));
        }
        assert!(newer("4.52 Release 2", "4.52 Rev 1"));
        assert!(!newer("4.52 Release 2", "4.52 Rev 2"));
        for bad in [
            "1",
            "1.2_Rev_",
            "1.2_Beta",
            "1.2_UpdateFrom_1.0",
            "1.2_English_English",
            "1.2_online_English",
            "1.2/..",
            "2..3",
            "12.34 +",
            "1.2;2.3",
            "1.2.3.4.5.6",
            "1.2_Rev_-1",
        ] {
            assert!(version(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn direct_known_files_only_and_no_fallback() -> io::Result<()> {
        let (dir, platform) = sandbox()?;
        let packages = platform.join("Packages");
        let nested = packages.join("sub");
        fs::create_dir(&nested)?;
        fs::write(nested.join("AIMPPortable_9.0.paf.exe"), [])?;
        fs::write(dir.path().join("AIMPPortable_10.0.paf.exe"), [])?;
        assert!(source(&platform, "../../AIMPPortable_10.0.paf.exe").is_err());
        for name in [
            "UnknownPortable_1.0.paf.exe",
            "run.exe",
            "AIMPPortable_1.9.paf.exe",
            "AIMPPortable_1.10_Rev_2.paf.exe",
        ] {
            fs::write(packages.join(name), [])?;
        }
        let (items, issues) = scan(&platform)?;
        assert_eq!((items.len(), issues), (1, 2));
        assert_eq!(items["aimpportable"].package.version, "1.10 Rev 2");
        let mut output = Vec::new();
        assert_eq!(
            append(&platform, &Installed::new(), &mut output, false, false),
            0
        );
        assert_eq!(
            append(&platform, &Installed::new(), &mut output, true, false),
            3
        );
        assert!(output.is_empty());
        fs::write(
            packages.join("AIMPPortable_1.11_UpdateFrom_1.10.paf.exe"),
            [],
        )?;
        assert!(scan(&platform)?.0.is_empty());
        let other = dir.path().join("PortableApps.com");
        fs::create_dir_all(other.join("Packages"))?;
        fs::write(other.join("Packages/AIMPPortable_2.0.paf.exe"), [])?;
        assert!(scan(&other)?.0.is_empty());
        Ok(())
    }

    #[test]
    fn official_zip_occupied_and_unrecognized_versions_are_protected() -> io::Result<()> {
        let (dir, platform) = sandbox()?;
        let root = dir.path();
        fs::write(platform.join("Packages/AIMPPortable_2.0.paf.exe"), [])?;
        let mut p = scan(&platform)?.0.remove("aimpportable").unwrap().package;
        let mut official = p.clone();
        let local = Installed::new();
        for v in ["2.0", "3.0"] {
            official.version = v.into();
            assert!(!eligible(&mut p, root, &local, &[official.clone()], true)?);
        }
        official.version = "1.9".into();
        assert!(eligible(&mut p, root, &local, &[official.clone()], true)?);
        official.source = Some(ZipSource {
            hash: String::new(),
            start: PathBuf::new(),
            page: None,
        });
        assert!(!eligible(&mut p, root, &local, &[official], true)?);
        let mut installed = mock_install(root, "AIMPPortable", "AIMPPortable", "2.0")?;
        assert!(eligible(&mut p, root, &local, &[], true).is_err());
        assert!(!eligible(&mut p, root, &installed, &[], false)?);
        installed = mock_install(root, "AIMPPortable", "AIMPPortable", "Unknown")?;
        assert!(eligible(&mut p, root, &installed, &[], false).is_err());
        installed = mock_install(root, "AIMPPortable", "AIMPPortable", "1.9")?;
        assert!(eligible(&mut p, root, &installed, &[], false)?);
        assert!(p.update && !p.upstream);
        assert_eq!(p.installed.as_deref(), Some("1.9"));
        assert_eq!(p.category, "辦公");
        installed.get_mut("aimpportable").unwrap().0 = "Other".into();
        assert!(eligible(&mut p, root, &installed, &[], false).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "需以 PORTANEST_INBOX_SAMPLE 指定本機原始已簽署安裝檔，僅驗證，不執行"]
    fn isolated_signed_inbox() -> io::Result<()> {
        let sample = PathBuf::from(std::env::var_os("PORTANEST_INBOX_SAMPLE").unwrap());
        let (dir, platform) = sandbox()?;
        let packages = platform.join("Packages");
        let file = packages.join(sample.file_name().unwrap());
        fs::copy(&sample, &file)?;
        let mut rows = Vec::new();
        assert_eq!(
            append(&platform, &Installed::new(), &mut rows, true, false),
            0
        );
        let mut p = rows.pop().unwrap();
        assert!(p.name.starts_with("[本機] ") && p.is_local_paf() && !p.update);
        let stage = tempfile::tempdir_in(dir.path())?;
        let (exe, lock) = prepare(&platform, &p, stage.path())?;
        assert!(File::options().write(true).open(&exe).is_err());
        drop(lock);
        assert_eq!(fingerprint(&mut File::open(&file)?)?, p.url);
        let installed = mock_install(dir.path(), &p.id, &p.id, "0.0")?;
        assert_eq!(append(&platform, &installed, &mut rows, false, true), 0);
        assert!(rows[0].update);
        p.url = format!("{PREFIX}{}", "0".repeat(64));
        let stage = tempfile::tempdir_in(dir.path())?;
        assert!(prepare(&platform, &p, stage.path()).is_err());
        fs::copy(
            &file,
            packages.join(format!("{}_999999999.0.paf.exe", p.id)),
        )?;
        rows.clear();
        assert_eq!(append(&platform, &installed, &mut rows, false, true), 1);
        assert!(rows.is_empty());
        Ok(())
    }
}
