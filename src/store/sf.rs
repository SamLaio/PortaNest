use super::{categories, download, newer, system32, Package};
use crate::{
    catalog::{is_platform, Catalog, PLUS_IDS},
    manage,
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, FILE_SHARE_READ};

const FEED: &str = "https://sourceforge.net/projects/portableapps/rss";
const FILES: &str = "https://downloads.sourceforge.net/project/portableapps/";
const LIMIT: u64 = 512 * 1024 * 1024;
const BUNDLED: &str = include_str!("portable.tsv");
const CURRENT_PIN: &str = "D131717D52AC2B169EADE97327CCA10257F2D13FF47DE10397823E7D96E03C12";
const EXTRA_PINS: &str = include_str!("publishers.txt");

pub(super) fn plus_id(id: &str) -> bool {
    PLUS_IDS.iter().any(|(app, _)| *app == id)
}

fn filename_id(id: &str) -> &str {
    PLUS_IDS
        .iter()
        .find(|(app, _)| *app == id)
        .map_or(id, |(_, file)| *file)
}

fn app_id(file: &str) -> &str {
    PLUS_IDS
        .iter()
        .find(|(_, name)| *name == file)
        .map_or(file, |(app, _)| *app)
}

fn limit(id: &str) -> u64 {
    match id {
        "SauerbratenPortable"
        | "StellariumPortable"
        | "SuperTuxKartPortable"
        | "XonoticPortable" => 1280 * 1024 * 1024,
        _ => LIMIT,
    }
}

pub(super) fn check_space(dir: &Path, bytes: u64) -> io::Result<()> {
    let path = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let mut available = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if available
        .checked_sub(bytes)
        .is_none_or(|left| left < 5 * 1024 * 1024 * 1024)
    {
        return Err(io::Error::other(
            "暫存磁碟空間不足，安裝前需預留 5 GiB 可用空間",
        ));
    }
    Ok(())
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    Some(text.split_once(start)?.1.split_once(end)?.0)
}

fn folder(name: &str) -> String {
    name.replace(' ', "%20")
        .replace('+', "%2B")
        .replace(',', "%2C")
}

fn localized(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        "FirefoxPortable" => Some((
            "Firefox Portable",
            "Mozilla Firefox, Portable Ed.",
            "TradChinese",
        )),
        "ThunderbirdPortable" => Some((
            "Thunderbird Portable",
            "Mozilla Thunderbird, P.E.",
            "TradChinese",
        )),
        "SeaMonkeyPortable" => Some(("SeaMonkey Portable", "SeaMonkey Portable", "TradChinese")),
        "XNResourceEditorPortable" => Some((
            "XN Resource Editor Portable",
            "XN Resource Editor Portable",
            "English",
        )),
        _ => None,
    }
}

fn version_dir(id: &str, version: &str) -> Option<String> {
    let (name, project, _) = localized(id)?;
    if name == project {
        return Some(format!("{project}/{name} {version}"));
    }
    let product = id.strip_suffix("Portable")?;
    Some(format!(
        "{project}/Mozilla {product}, Portable Edition {version}"
    ))
}

fn digits(part: &str) -> bool {
    !part.is_empty() && part.len() <= 9 && part.bytes().all(|c| c.is_ascii_digit())
}

fn numbers(value: &str, parts: std::ops::RangeInclusive<usize>) -> Option<Vec<u32>> {
    let mut fields = value
        .split('.')
        .map(|n| if digits(n) { n.parse().ok() } else { None })
        .collect::<Option<Vec<_>>>()?;
    if !parts.contains(&fields.len()) {
        return None;
    }
    while fields.last() == Some(&0) {
        fields.pop();
    }
    Some(fields)
}

fn date_parts(text: &str) -> Option<Vec<u32>> {
    let (year, rest) = text.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    if (year.len(), month.len(), day.len()) != (4, 2, 2)
        || ![year, month, day].into_iter().all(digits)
    {
        return None;
    }
    let (year, month, day) = (
        year.parse::<u32>().ok()?,
        month.parse().ok()?,
        day.parse().ok()?,
    );
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let last = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    (year > 0 && (1..=last).contains(&day)).then_some(vec![year, month, day])
}

// 特定套件的 DisplayVersion 使用自己的次版號，避免把不明後綴當作新版。
fn special_parts(id: &str, v: &str) -> Option<(Vec<u32>, Vec<u32>)> {
    let (base, extra) = match id {
        "LucasChessPortable" => (v.strip_prefix("R ")?, Vec::new()),
        "SupermiumPortable" => {
            let (base, rev) = v.split_once(" R")?;
            (base, numbers(rev, 1..=1)?)
        }
        "K-MeleonPortable" => {
            let (base, date) = v.split_once('-')?;
            (base, date_parts(date)?)
        }
        "LameXPPortable" => {
            let (date, build) = v.split_once(" Build ")?;
            return Some((date_parts(date)?, numbers(build, 1..=1)?));
        }
        "KompoZerPortable" => {
            let (base, beta) = v.split_once(" Beta ")?;
            (base, numbers(beta, 1..=1)?)
        }
        "ConsolePortable" => {
            let (base, build) = v.split_once(" b")?;
            let (build, rev) = build.split_once(" Rev ").unwrap_or((build, "0"));
            if !digits(build) || !digits(rev) {
                return None;
            }
            (base, vec![build.parse().ok()?, rev.parse().ok()?])
        }
        "SylpheedPortable" => (v.strip_suffix(" Cert Update")?, vec![1]),
        "ClamWinPortable" => {
            let (base, build) = v.split_once(" Build ")?;
            (base, numbers(build, 2..=5)?)
        }
        "FreeDownloadManagerPortable" => (v.strip_suffix(" Final")?, vec![1]),
        "StellaPortable" | "JPEGViewPortable" => {
            let letter = v.chars().last()?;
            if !letter.is_ascii_lowercase() {
                return None;
            }
            (v.strip_suffix(letter)?, vec![letter as u32])
        }
        "uGetPortable" | "WinWGetPortable" => {
            let (base, build) = v.split_once('-')?;
            (base, numbers(build, 1..=5)?)
        }
        "WAtomicPortable" => {
            let (base, revision) = v.split_once(" Revision ")?;
            (base, numbers(revision, 1..=1)?)
        }
        "winLAMEPortable" => {
            let (year, release) = v.split_once(" Release ")?;
            if year.len() != 4 {
                return None;
            }
            return Some((numbers(year, 1..=1)?, numbers(release, 1..=1)?));
        }
        _ => return None,
    };
    Some((numbers(base, 2..=5)?, extra))
}

pub(super) fn newer_package(id: &str, a: &str, b: &str) -> bool {
    let (left, right) = (special_parts(id, a), special_parts(id, b));
    if left.is_none() && right.is_none() {
        return newer(a, b);
    }
    let plain = |v: &str| {
        numbers(v, 2..=5).map(|base| {
            (
                base,
                if id == "KompoZerPortable" {
                    vec![u32::MAX]
                } else {
                    Vec::new()
                },
            )
        })
    };
    matches!((left.or_else(||plain(a)),right.or_else(||plain(b))),(Some(x),Some(y)) if x>y)
}

fn display_version(id: &str, raw: &str) -> Option<String> {
    if let Some((_, _, language)) = localized(id) {
        let release = raw.strip_suffix(language)?.strip_suffix('_')?;
        return ((2..=5).contains(&release.split('.').count()) && release.split('.').all(digits))
            .then(|| release.into());
    }
    if matches!(id, "UNetbootinPortable" | "Scorched3DPortable") && digits(raw) {
        return Some(raw.into());
    }
    let special = match id {
        "ClamWinPortable" | "StellaPortable" | "WinWGetPortable" | "WAtomicPortable"
        | "winLAMEPortable" | "ConsolePortable" | "KompoZerPortable" => {
            raw.strip_suffix("_English")
        }
        "FreeDownloadManagerPortable"
        | "JPEGViewPortable"
        | "uGetPortable"
        | "SylpheedPortable"
        | "K-MeleonPortable"
        | "LucasChessPortable"
        | "SupermiumPortable"
        | "LameXPPortable" => Some(raw),
        _ => None,
    };
    if let Some(raw) = special.filter(|raw| !raw.contains(' ')) {
        let text = raw.replace('_', " ");
        if special_parts(id, &text).is_some() {
            return Some(text);
        }
    }
    let suffix = match id {
        "OpenOfficePortable" => "_MultilingualAll",
        "GoogleChromePortable" => "_online",
        "FreeCADPortable" => "_NewPAcInstaller",
        _ => "_English",
    };
    let raw = raw.strip_suffix(suffix).unwrap_or(raw);
    let base = match raw.split_once("_Rev_") {
        Some((base, rev)) if digits(rev) => base,
        Some(_) => return None,
        None => raw,
    };
    let base = match base.split_once('-') {
        Some((base, build)) if digits(build) => base,
        Some(_) => return None,
        None => base,
    };
    ((2..=5).contains(&base.split('.').count()) && base.split('.').all(digits))
        .then(|| raw.replace("_Rev_", " Rev "))
}

fn download_path(name: &str, id: &str, version: &str) -> Option<String> {
    let release = display_version(id, version)?;
    if let Some((expected, _, _)) = localized(id) {
        if name != expected {
            return None;
        }
        return Some(format!(
            "{}/{}_{}.paf.exe",
            folder(&version_dir(id, &release)?),
            id,
            version
        ));
    }
    let standard_folder = match id {
        "LucasChessPortable" => name == "Lucas Chess Portable",
        "SupermiumPortable" => name == "Supermium Portable",
        "KompoZerPortable" => name == "KompoZer Portable",
        "K-MeleonPortable" => name == "K-Meleon Portable",
        "LameXPPortable" => name == "LameXP Portable",
        "CoolPlayer+Portable" => name == "CoolPlayer+ Portable",
        "Explorer++Portable" => name == "Explorer++ Portable",
        "SauerbratenPortable" => name == "Sauerbraten Portable",
        "StellariumPortable" => name == "Stellarium Portable",
        "SuperTuxKartPortable" => name == "SuperTuxCart Portable",
        "XonoticPortable" => name == "Xonotic Portable",
        "QuteComPortable" => name == "QuteCom Portable",
        "GreenfishIconEditorProPortable" => name == "Greenfish Icon Editor Pro",
        "KchmViewerPortable"
        | "MahJonggSolitaire3DPortable"
        | "MyPALPortable"
        | "wxMP3gainPortable" => name == id,
        "GoogleChromePortable" => name == "Google Chrome Portable",
        "OpenOfficePortable" => name == "OpenOffice.org Portable",
        "FreeCADPortable" => name == "FreeCAD Portable",
        _ => name.ends_with(" Portable"),
    };
    if !standard_folder
        || [
            "Firefox Portable",
            "Thunderbird Portable",
            "SeaMonkey Portable",
            "XN Resource Editor Portable",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
        || name.len() > 120
        || name.starts_with(['.', ' '])
        || name.contains("..")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .+-".contains(&c))
        || !id.ends_with("Portable")
        || id.len() > 80
        || !id.starts_with(|c: char| c.is_ascii_alphanumeric())
        || app_id(id) != id
        || (!plus_id(id) && !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
    {
        return None;
    }
    Some(format!(
        "{}/{}_{}.paf.exe",
        folder(name),
        filename_id(id),
        version
    ))
}

fn package(item: &str) -> Option<Package> {
    let path = between(item, "<title><![CDATA[/", "]]></title>")?;
    let (dir, filename) = path.rsplit_once('/')?;
    let (file_id, version) = filename.strip_suffix(".paf.exe")?.split_once('_')?;
    let id = app_id(file_id);
    if file_id != filename_id(id) {
        return None;
    }
    let name = localized(id).map_or(dir, |(name, _, _)| name);
    let bytes = between(item, "filesize=\"", "\"")?.parse::<u64>().ok()?;
    let mut date = between(item, "<pubDate>", "</pubDate>")?
        .split_whitespace()
        .skip(1);
    let day = date.next()?.parse::<u8>().ok()?;
    let month = date.next()?;
    let m = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|&s| s == month)?
        + 1;
    let year = date.next()?.parse::<u16>().ok()?;
    let p = entry(
        id,
        name,
        version,
        bytes,
        format!("{year}-{m:02}-{day:02}"),
        None,
    )?;
    let path = p.url.strip_prefix(FILES)?;
    (dir == version_dir(id, &p.version).as_deref().unwrap_or(name)
        && between(item, "<link>", "</link>")?
            == format!("https://sourceforge.net/projects/portableapps/files/{path}/download"))
    .then_some(p)
}

fn entry(
    id: &str,
    name: &str,
    version: &str,
    bytes: u64,
    date: String,
    category: Option<&str>,
) -> Option<Package> {
    let url = download_path(name, id, version)?;
    if !(1..=limit(id)).contains(&bytes)
        || date.len() != 10
        || !date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
    {
        return None;
    }
    let version = display_version(id, version)?;
    Some(Package {
        id: id.into(),
        name: if id == "KompoZerPortable" && version.contains(" Beta ") {
            format!("{name}（Beta）")
        } else {
            name.into()
        },
        version,
        category: category
            .unwrap_or_else(|| categories::classify(id, name, ""))
            .into(),
        size: format!("{} MB", bytes.div_ceil(1024 * 1024)),
        date,
        installed: None,
        update: false,
        url: format!("{FILES}{url}"),
        upstream: false,
        bundled: category.is_some(),
        source: None,
    })
}

fn bundled(line: &str) -> Option<Package> {
    let mut fields = line.split('\t');
    let id = fields.next()?;
    let name = fields.next()?;
    let version = fields.next()?;
    let bytes = fields.next()?.parse().ok()?;
    let date = fields.next()?;
    let category = fields.next()?;
    if fields.next().is_some() || category.is_empty() || category.contains(char::is_control) {
        return None;
    }
    entry(id, name, version, bytes, date.into(), Some(category))
}

pub(super) fn supplement(packages: &mut Vec<Package>, missing: impl Fn(&str) -> bool) {
    for p in BUNDLED.lines().filter_map(bundled) {
        if let Some(live) = packages
            .iter_mut()
            .find(|q| q.id.eq_ignore_ascii_case(&p.id))
        {
            if missing(&p.id) && newer_package(&p.id, &p.version, &live.version) {
                *live = p;
            } else {
                live.category = p.category;
            }
        } else if missing(&p.id) {
            packages.push(p);
        }
    }
}

fn installers(xml: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut releases = HashMap::new();
    xml.split("<item>")
        .skip(1)
        .filter(|item| item.to_ascii_lowercase().contains(".paf.exe"))
        .filter_map(move |item| {
            let path = between(item, "<title><![CDATA[/", "]]></title>").unwrap_or_default();
            let id = path
                .rsplit('/')
                .find_map(|part| part.split_once('_').map(|(id, _)| id))
                .unwrap_or_default();
            let id = app_id(id);
            let body = item.split_once("</item>").map_or("", |(body, _)| body);
            // QuteCom 的差分檔不是安裝來源，只可繼續尋找完全相同版本的完整檔。
            if id == "QuteComPortable" {
                let raw = path
                    .strip_prefix("QuteCom Portable/QuteComPortable_")
                    .and_then(|s| s.strip_suffix(".paf.exe"))
                    .unwrap_or_default();
                if let Some((full, from)) = raw
                    .strip_suffix("_ONLY")
                    .and_then(|s| s.split_once("_UpdateFrom_"))
                {
                    if display_version(id, full).is_some()
                        && numbers(from, 2..=5).is_some()
                        && *releases.entry(id).or_insert(full) == full
                        && between(body, "<link>", "</link>")
                            == Some(&format!(
                                "https://sourceforge.net/projects/portableapps/files/{}/download",
                                folder(path)
                            ))
                    {
                        return None;
                    }
                }
                if releases.get(id).is_some_and(|expected| *expected != raw) {
                    return Some((id, ""));
                }
            }
            // 同一版本依語言各佔一列，只略過同一版的其他語言。
            if let Some((_, _, expected)) = localized(id) {
                if let Some((release, language)) = path
                    .rsplit('/')
                    .next()?
                    .strip_suffix(".paf.exe")
                    .and_then(|file| file.split_once('_'))
                    .and_then(|(_, raw)| raw.split_once('_'))
                {
                    let first = releases.entry(id).or_insert(release);
                    if *first != release {
                        return Some((id, ""));
                    }
                    if language != expected
                        && !language.is_empty()
                        && language.bytes().all(|b| b.is_ascii_alphabetic())
                        && path
                            == format!(
                                "{}/{id}_{release}_{language}.paf.exe",
                                version_dir(id, release)?
                            )
                        && between(body, "<link>", "</link>")
                            == Some(&format!(
                                "https://sourceforge.net/projects/portableapps/files/{}/download",
                                folder(path)
                            ))
                    {
                        return None;
                    }
                }
            }
            Some((id, body))
        })
}

fn parse(xml: &str) -> io::Result<Vec<Package>> {
    // 在解析檔名格式前先記下 AppID，避免新版格式不支援時回退到舊版。
    let mut seen = HashSet::new();
    let packages: Vec<_> = installers(xml)
        .filter(|(id, _)| seen.insert(id.to_ascii_lowercase()))
        .filter_map(|(_, item)| package(item))
        .collect();
    if packages.is_empty() {
        return Err(io::Error::other("SourceForge 最近清單沒有可辨識的標準套件"));
    }
    Ok(packages)
}

pub(super) fn recent() -> io::Result<Vec<Package>> {
    parse(&feed(FEED, 30)?)
}

fn feed(url: &str, seconds: u32) -> io::Result<String> {
    let mut xml = String::new();
    download(url, 2 * 1024 * 1024, seconds)?.read_to_string(&mut xml)?;
    Ok(xml)
}

fn source_name(p: &Package) -> &str {
    if p.id == "KompoZerPortable" && p.name == "KompoZer Portable（Beta）" {
        "KompoZer Portable"
    } else {
        &p.name
    }
}

fn latest(xml: &str, p: &Package) -> Option<Package> {
    installers(xml)
        .find(|(id, _)| id.is_empty() || id.eq_ignore_ascii_case(&p.id))
        .and_then(|(_, item)| package(item))
        .filter(|candidate| {
            candidate.id == p.id
                && source_name(candidate) == source_name(p)
                && (candidate.version == p.version
                    || newer_package(&p.id, &candidate.version, &p.version))
        })
}

fn latest_matches(xml: &str, p: &Package) -> bool {
    latest(xml, p).is_some_and(|candidate| candidate.url == p.url)
}

fn project_feed(p: &Package, seconds: u32) -> io::Result<String> {
    let project = localized(&p.id).map_or(source_name(p), |(_, dir, _)| dir);
    feed(&format!("{FEED}?path=/{}", folder(project)), seconds)
}

pub(super) fn refresh(recent: &mut Vec<Package>, installed: impl Fn(&str) -> bool) -> usize {
    refresh_with(recent, installed, |p| project_feed(p, 8))
}

fn refresh_with(
    recent: &mut Vec<Package>,
    installed: impl Fn(&str) -> bool,
    query: impl Fn(&Package) -> io::Result<String> + Sync,
) -> usize {
    let jobs = BUNDLED
        .lines()
        .filter_map(bundled)
        .filter(|p| installed(&p.id) && !recent.iter().any(|q| q.id.eq_ignore_ascii_case(&p.id)))
        .collect::<Vec<_>>();
    let before = recent.len();
    // 最多四個並行查詢。逾時尚未核對的項目亦列入失敗筆數。
    let deadline = Instant::now() + Duration::from_secs(32);
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for i in 0..jobs.len().min(4) {
            let batch = jobs.iter().skip(i).step_by(4);
            let query = &query;
            workers.push(scope.spawn(move || {
                batch
                    .take_while(|_| Instant::now() < deadline)
                    .filter_map(|p| latest(&query(p).ok()?, p))
                    .collect::<Vec<_>>()
            }));
        }
        for worker in workers {
            recent.extend(worker.join().unwrap_or_default());
        }
    });
    jobs.len() - (recent.len() - before)
}

fn publishers(extra: &str) -> io::Result<String> {
    let mut pins = vec![CURRENT_PIN];
    for pin in extra.lines() {
        if pin.len() != 64
            || !pin
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
            || pins.contains(&pin)
        {
            return Err(io::Error::other("發行者憑證清單格式錯誤，已停止安裝"));
        }
        pins.push(pin);
    }
    Ok(pins.join(";"))
}

pub(super) fn verify(file: &Path, filename: &str) -> io::Result<File> {
    let lock = lock_paf(file)?;
    if signatures(
        file,
        &[filename],
        false,
        Instant::now() + Duration::from_secs(30),
    )? != [true]
    {
        return Err(io::Error::other(
            "安裝檔的 Windows 簽章、發行者憑證或套件名稱與版本無法確認，已停止安裝",
        ));
    }
    Ok(lock)
}

pub(super) fn lock_paf(file: &Path) -> io::Result<File> {
    // 從簽章驗證至安裝精靈結束都只允許共用讀取。
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(file)
}

// 批次只對已鎖住的同一資料夾直屬檔案使用，單檔允許下載檔名與 OriginalFilename 不同。
pub(super) fn signatures(
    file: &Path,
    names: &[&str],
    batch: bool,
    deadline: Instant,
) -> io::Result<Vec<bool>> {
    if names.is_empty()
        || names.len() > 512
        || (!batch && names.len() != 1)
        || names
            .iter()
            .any(|n| n.is_empty() || n.contains([';', '/', '\\', ':']) || !n.ends_with(".paf.exe"))
    {
        return Err(io::Error::other("無效的套件檔名清單"));
    }
    let ps = system32()?.join(r"WindowsPowerShell\v1.0");
    let mut child = Command::new(ps.join("powershell.exe"))
        .current_dir(&ps)
        .env("PSModulePath", ps.join("Modules"))
        .env("PORTANEST_PAF", std::path::absolute(file)?)
        .env("PORTANEST_NAMES", names.join(";"))
        .env("PORTANEST_BATCH", if batch {"1"} else {"0"})
        .env("PORTANEST_PINS",publishers(EXTRA_PINS)?)
        .stdout(Stdio::piped())
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", r#"
$ErrorActionPreference = 'Stop'
$sha = [Security.Cryptography.SHA256]::Create()
foreach ($name in $env:PORTANEST_NAMES.Split(';')) {
    $result = '0'
    try {
        $path = $env:PORTANEST_PAF
        if ($env:PORTANEST_BATCH -ceq '1') { $path = [IO.Path]::Combine($path,$name) }
        $sig = Get-AuthenticodeSignature -LiteralPath $path
        if ($sig.Status -eq 'Valid' -and $sig.SignatureType -eq 'Authenticode') {
            $pin = [BitConverter]::ToString($sha.ComputeHash($sig.SignerCertificate.RawData)).Replace('-', '')
            if (($env:PORTANEST_PINS.Split(';') -ccontains $pin) -and
                [string]::Equals([Diagnostics.FileVersionInfo]::GetVersionInfo($path).OriginalFilename,$name,[StringComparison]::Ordinal)) { $result = '1' }
        }
    } catch {}
    [Console]::Write($result)
}
exit 0
"#])
        .creation_flags(0x08000000)
        .spawn()?;
    let timed_out = loop {
        if child.try_wait()?.is_some() {
            break false;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break true;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    let output = child.wait_with_output()?;
    if timed_out && !batch {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "安裝檔驗簽逾時"));
    }
    if (!timed_out && (!output.status.success() || output.stdout.len() != names.len()))
        || output.stdout.len() > names.len()
        || output.stdout.iter().any(|b| !matches!(*b, b'0' | b'1'))
    {
        return Err(io::Error::other("安裝檔驗簽結果無效"));
    }
    Ok(output.stdout.into_iter().map(|b| b == b'1').collect())
}

pub(super) fn validate_destination(platform: &Path, p: &Package) -> io::Result<()> {
    if is_platform(p.id.as_ref()) || (!plus_id(&p.id) && !super::valid_id(&p.id)) {
        return Err(io::Error::other("不能將軟體安裝至平台目錄。"));
    }
    let apps = platform
        .parent()
        .ok_or_else(|| io::Error::other("找不到軟體目錄"))?;
    manage::directory(apps)?;
    manage::directory(platform)?;
    let target = apps.join(&p.id);
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && p.installed.is_none() => Ok(()),
        Ok(_) if p.update && p.installed.is_some() => {
            manage::inspect_tree(&target, None)?;
            if installed(platform, p, p.installed.as_deref().unwrap())? {
                return Ok(());
            }
            Err(io::Error::other("套件身分或版本已變更，請重新檢查更新"))
        }
        Err(e) => Err(e),
        _ => Err(io::Error::other("目標位置已被占用，無法安裝")),
    }
}

pub(super) fn installed(platform: &Path, p: &Package, version: &str) -> io::Result<bool> {
    Ok(Catalog::read(platform)?.apps.iter().any(|a| {
        a.rel
            .components()
            .next()
            .is_some_and(|dir| dir.as_os_str().eq_ignore_ascii_case(&p.id))
            && a.id
                .as_ref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&p.id))
            && a.version == version
    }))
}

fn installer_filename(p: &Package) -> Option<&str> {
    let filename = p.url.rsplit_once('/')?.1;
    let (file_id, raw) = filename.strip_suffix(".paf.exe")?.split_once('_')?;
    let path = download_path(source_name(p), &p.id, raw)?;
    (file_id == filename_id(&p.id)
        && display_version(&p.id, raw)? == p.version
        && p.url == format!("{FILES}{path}"))
    .then_some(filename)
}

fn prepare(p: &Package, dir: &Path) -> io::Result<(PathBuf, File)> {
    let filename =
        installer_filename(p).ok_or_else(|| io::Error::other("SourceForge 套件資訊無效"))?;
    let xml = project_feed(p, 30)
        .map_err(|e| io::Error::other(format!("無法核對最新版，已停止安裝。{e}")))?;
    if !latest_matches(&xml, p) {
        let reason = if p.bundled {
            "內嵌版本已過期或無法核對"
        } else {
            "線上版本已變更或無法核對"
        };
        return Err(io::Error::other(format!(
            "{reason}，已停止安裝。請從 SourceForge 專案目錄取得新版，再使用本機安裝。"
        )));
    }
    let max = limit(&p.id);
    // 下載暫存檔與驗簽用的具名執行檔會同時存在。
    check_space(dir, 2 * max)?;
    let mut src = download(&p.url, max, 600)?;
    let exe = dir.join(filename);
    io::copy(&mut src, &mut File::create_new(&exe)?)?;
    let lock = verify(&exe, filename)?;
    Ok((exe, lock))
}

pub(super) fn destination(root: &Path) -> std::ffi::OsString {
    // NSIS 讀取原始字串後直接附加 AppID，保留引號內最後一個反斜線。
    let mut arg = std::ffi::OsString::from("/DESTINATION=\"");
    arg.push(root);
    arg.push("\\\"");
    arg
}

pub(super) fn install(platform: &Path, p: &Package) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (exe, _lock) = prepare(p, dir.path())?;
    run_verified(platform, p, &exe)
}

// 呼叫端需持有 verify 回傳的檔案鎖，直到安裝精靈結束。
pub(super) fn run_verified(platform: &Path, p: &Package, exe: &Path) -> io::Result<()> {
    validate_destination(platform, p)?;
    let status = Command::new(exe)
        .current_dir(
            exe.parent()
                .ok_or_else(|| io::Error::other("找不到安裝檔目錄"))?,
        )
        .raw_arg(destination(platform.parent().unwrap()))
        .status()?;
    if !status.success() || !installed(platform, p, &p.version)? {
        return Err(io::Error::other(
            "已取消、安裝失敗，或未在指定位置找到預期版本",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = r#"<item><title><![CDATA[/WinSCP Portable/WinSCPPortable_6.7.2.paf.exe]]></title><link>https://sourceforge.net/projects/portableapps/files/WinSCP%20Portable/WinSCPPortable_6.7.2.paf.exe/download</link><pubDate>Wed, 23 Dec 2026 10:46:23 UT</pubDate><media:content filesize="9360504"/></item>"#;

    #[test]
    fn recent_only_accepts_matching_standard_files() {
        let item = ITEM;
        let p = parse(&item.repeat(2)).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].url,
            format!("{FILES}WinSCP%20Portable/WinSCPPortable_6.7.2.paf.exe")
        );
        assert_eq!(p[0].size, "9 MB");
        assert_eq!(p[0].date, "2026-12-23");
        for bad in [
            "6.7.2_en",
            "6..7",
            "6.7/../8",
            "6%2F7",
            "1",
            "1.2.3.4.5.6",
            "6.7_Rev_2_Rev_3",
            "6.7_Rev_",
            "6.7_English_Rev_2",
            "6.7_English_English",
        ] {
            let unsupported = item.replace("6.7.2", bad);
            assert!(parse(&unsupported).is_err());
            assert!(parse(&format!("{unsupported}{item}")).is_err(), "{bad}");
        }
        assert!(parse(&item.replace("sourceforge.net", "example.org")).is_err());
        assert!(parse(&item.replace("WinSCPPortable", "PortableApps.com")).is_err());
    }

    fn rss_item(path: &str) -> String {
        ITEM.replace("WinSCP Portable/WinSCPPortable_6.7.2.paf.exe", path)
            .replace(
                "WinSCP%20Portable/WinSCPPortable_6.7.2.paf.exe",
                &folder(path),
            )
    }

    #[test]
    fn plus_ids_differ_from_signed_filenames() -> io::Result<()> {
        let temp = tempfile::tempdir_in("target/qa-128").or_else(|_| tempfile::tempdir())?;
        let platform = temp.path().join("PortaNest");
        fs::create_dir(&platform)?;
        for (name, id, file_id) in [
            (
                "CoolPlayer+ Portable",
                "CoolPlayer+Portable",
                "CoolPlayerPlusPortable",
            ),
            (
                "Explorer++ Portable",
                "Explorer++Portable",
                "ExplorerPlusPlusPortable",
            ),
        ] {
            let filename = format!("{file_id}_1.2.paf.exe");
            let xml = rss_item(&format!("{name}/{filename}"));
            let mut p = parse(&xml)?.pop().unwrap();
            assert_eq!(p.id, id);
            assert_eq!(installer_filename(&p), Some(filename.as_str()));
            assert!(latest_matches(&xml, &p));
            assert!(parse(&rss_item(&format!("{name}/{id}_1.2.paf.exe"))).is_err());
            assert!(download_path(name, file_id, "1.2").is_none());
            validate_destination(&platform, &p)?;
            let dir = temp.path().join(id);
            fs::create_dir_all(dir.join(r"App\AppInfo"))?;
            fs::write(dir.join("run.exe"), "")?;
            fs::write(dir.join(super::super::INFO),format!("[Details]\nAppID={id}\n[Control]\nStart=run.exe\n[Version]\nDisplayVersion=1.0"))?;
            p.update = true;
            p.installed = Some("1.0".into());
            validate_destination(&platform, &p)?;
            assert!(installed(&platform, &p, "1.0")?);
            p.url = p.url.replace(file_id, id);
            assert!(installer_filename(&p).is_none());
        }
        for bad in [
            "Other+Portable",
            "explorer++portable",
            "CoolPlayerPlusPortable",
            "../CoolPlayer+Portable",
        ] {
            assert!(!plus_id(bad));
        }
        Ok(())
    }

    #[test]
    fn qutecom_requires_a_full_file_matching_the_patch_version() {
        let rss = |s: &str| rss_item(&format!("QuteCom Portable/QuteComPortable_{s}.paf.exe"));
        let patch = rss("2.2.1_Rev_2_UpdateFrom_2.2.1_ONLY");
        let full = rss("2.2.1_Rev_2");
        let p = parse(&full).unwrap().pop().unwrap();
        assert!(parse(&patch).is_err());
        assert!(latest_matches(&format!("{patch}{full}"), &p));
        assert!(parse(&format!("{patch}{}{full}", rss("2.2.1"))).is_err());
        assert!(parse(&format!(
            "{}{full}",
            patch.replace("sourceforge.net", "example.org")
        ))
        .is_err());
        assert!(display_version("QuteComPortable", "2.2.1_Rev_2_UpdateFrom_2.2.1_ONLY").is_none());
    }

    #[test]
    fn beta_is_labeled_and_ranks_before_the_final_version() {
        let xml = rss_item("KompoZer Portable/KompoZerPortable_0.8_Beta_3_English.paf.exe");
        let p = parse(&xml).unwrap().pop().unwrap();
        assert_eq!(p.name, "KompoZer Portable（Beta）");
        assert_eq!(p.version, "0.8 Beta 3");
        assert_eq!(
            installer_filename(&p),
            Some("KompoZerPortable_0.8_Beta_3_English.paf.exe")
        );
        assert!(latest_matches(&xml, &p));
        assert!(newer_package(&p.id, "0.8", &p.version));
        assert!(!newer_package(&p.id, &p.version, "0.8"));
        assert!(newer_package(&p.id, &p.version, "0.7"));
        assert!(latest(&xml.replace("_Beta_3", ""), &p).is_some());
        assert!(date_parts("2024-02-29").is_some());
        assert!(date_parts("2023-02-29").is_none());
    }

    #[test]
    fn large_files_are_limited_to_four_verified_app_ids() {
        for (id, name) in [
            ("SauerbratenPortable", "Sauerbraten Portable"),
            ("StellariumPortable", "Stellarium Portable"),
            ("SuperTuxKartPortable", "SuperTuxCart Portable"),
            ("XonoticPortable", "Xonotic Portable"),
            ("WinSCPPortable", "WinSCP Portable"),
        ] {
            let max = if id == "WinSCPPortable" {
                LIMIT
            } else {
                1280 * 1024 * 1024
            };
            let build = |n| entry(id, name, "1.0", n, "2026-12-30".into(), None);
            assert!(build(max).is_some());
            assert!(build(max + 1).is_none());
        }
        assert!(download_path("Sqliteman Portable", "StellariumPortable", "1.0").is_none());
        assert!(check_space(Path::new("target"), u64::MAX).is_err());
    }

    #[test]
    fn approved_certificates_are_exact_and_well_formed() {
        let sample = "A2".repeat(32);
        assert_eq!(
            publishers(&sample).unwrap(),
            format!("{CURRENT_PIN};{sample}")
        );
        assert!(publishers(EXTRA_PINS).is_ok());
        for bad in [
            CURRENT_PIN.to_string(),
            sample.to_ascii_lowercase(),
            format!("{sample}\n{sample}"),
            "A".repeat(63),
            format!("{};", &sample[..63]),
            "Z".repeat(64),
            "\n".into(),
        ] {
            assert!(publishers(&bad).is_err());
        }
    }

    #[test]
    fn refresh_requests_only_missing_installed_apps_and_rejects_stale_results() {
        let mut recent = parse(ITEM).unwrap();
        let failures = refresh_with(
            &mut recent,
            |id| matches!(id, "WinSCPPortable" | "7-ZipPortable" | "PuTTYPortable"),
            |p| match p.id.as_str() {
                "PuTTYPortable" => Err(io::Error::other("測試用連線失敗")),
                "7-ZipPortable" => Ok(ITEM.replace("WinSCP", "7-Zip").replace("6.7.2", "99999.1")),
                _ => panic!("不應查詢 {}", p.id),
            },
        );
        assert_eq!(failures, 1);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[1].id, "7-ZipPortable");
        assert_eq!(recent[1].version, "99999.1");
        assert!(!recent[1].bundled);
        assert!(latest(&ITEM.replace("6.7.2", "6.6.0"), &recent[0]).is_none());
        assert!(latest(
            &ITEM
                .replace("WinSCP Portable", "Other Portable")
                .replace("WinSCP%20Portable", "Other%20Portable"),
            &recent[0]
        )
        .is_none());
        assert!(!latest_matches(&ITEM.replace("6.7.2", "6.7.3"), &recent[0]));
    }

    #[test]
    fn exceptions_are_limited_to_known_projects() {
        for (id, name, raw, display) in [
            (
                "EvincePortable",
                "Evince Portable",
                "2.32.0-145_Rev_2",
                "2.32.0-145 Rev 2",
            ),
            (
                "LibreWolfPortable",
                "LibreWolf Portable",
                "162.0.1-1_English",
                "162.0.1-1",
            ),
            (
                "SWI-PrologPortable",
                "SWI-Prolog Portable",
                "10.0.2-1_English",
                "10.0.2-1",
            ),
            ("UNetbootinPortable", "UNetbootin Portable", "702", "702"),
            ("Scorched3DPortable", "Scorched 3D Portable", "44", "44"),
            (
                "GoogleChromePortable",
                "Google Chrome Portable",
                "159.0.8154.113_online",
                "159.0.8154.113",
            ),
            (
                "OpenOfficePortable",
                "OpenOffice.org Portable",
                "4.1.16_MultilingualAll",
                "4.1.16",
            ),
            (
                "FreeCADPortable",
                "FreeCAD Portable",
                "1.1.1_NewPAcInstaller",
                "1.1.1",
            ),
            (
                "GreenfishIconEditorProPortable",
                "Greenfish Icon Editor Pro",
                "3.6",
                "3.6",
            ),
            (
                "KchmViewerPortable",
                "KchmViewerPortable",
                "7.7_Rev_2",
                "7.7 Rev 2",
            ),
        ] {
            let p = entry(id, name, raw, 1, "2026-12-30".into(), None).unwrap();
            assert_eq!(p.version, display);
            assert_eq!(
                installer_filename(&p).unwrap(),
                format!("{id}_{raw}.paf.exe")
            );
        }
        for raw in [
            "1.2-1-2",
            "1.2-",
            "1.2-beta",
            "1.2_Beta",
            "1.2_Rev_1_UpdateFrom_1.0_ONLY",
            "1.2_online",
            "1.2_NewPAcInstaller",
            "1.2_MultilingualAll",
            "44",
        ] {
            assert!(display_version("OtherPortable", raw).is_none());
        }
        assert!(download_path("Greenfish Icon Editor Pro", "OtherPortable", "3.6").is_none());
        assert!(download_path("MyPALPortable", "KchmViewerPortable", "7.7").is_none());
        assert!(download_path("A Portable", "A+Portable", "1.0").is_none());
    }

    #[test]
    fn installer_keeps_the_signed_filename_separate_from_display_version() {
        for (raw, display) in [
            ("3.0.24_Rev_3", "3.0.24 Rev 3"),
            ("0.85_English", "0.85"),
            ("1.2.3.4.5_Rev_2_English", "1.2.3.4.5 Rev 2"),
        ] {
            let xml = ITEM.replace("6.7.2", raw);
            let mut p = parse(&xml).unwrap().pop().unwrap();
            assert_eq!(p.version, display);
            assert_eq!(
                installer_filename(&p).unwrap(),
                format!("WinSCPPortable_{raw}.paf.exe")
            );
            assert!(latest_matches(&xml, &p));
            p.version.push_str(".2");
            assert!(installer_filename(&p).is_none());
        }
        assert!(download_path("Q..A Portable", "QAPortable", "1.0").is_none());
        assert!(download_path("Q.A Portable", "QAPortable", "1.0").is_some());
    }

    #[test]
    fn historical_versions_are_limited_to_the_matching_app_id() {
        for (id, raw, display, older) in [
            ("LucasChessPortable", "R_6.0.3", "R 6.0.3", "R 6.0.2"),
            (
                "SupermiumPortable",
                "150.0.7871.323_R4",
                "150.0.7871.323 R4",
                "150.0.7871.323 R3",
            ),
            (
                "KompoZerPortable",
                "0.8_Beta_3_English",
                "0.8 Beta 3",
                "0.8 Beta 2",
            ),
            (
                "K-MeleonPortable",
                "76.5.5-2024-12-21",
                "76.5.5-2024-12-21",
                "76.5.5-2024-10-12",
            ),
            (
                "LameXPPortable",
                "2023-12-29_Build_2382",
                "2023-12-29 Build 2382",
                "2023-12-29 Build 999",
            ),
            (
                "ConsolePortable",
                "2.00_b148_Rev_2_English",
                "2.00 b148 Rev 2",
                "2.00 b148",
            ),
            (
                "SylpheedPortable",
                "3.7_Cert_Update",
                "3.7 Cert Update",
                "3.7",
            ),
            (
                "ClamWinPortable",
                "0.103.2.1_Build_1.4.3_English",
                "0.103.2.1 Build 1.4.3",
                "0.103.2.1 Build 1.3.99",
            ),
            (
                "FreeDownloadManagerPortable",
                "3.9.7.1641_Final",
                "3.9.7.1641 Final",
                "3.9.7.1640 Final",
            ),
            ("StellaPortable", "7.0c_English", "7.0c", "7.0b"),
            ("JPEGViewPortable", "1.3.46c", "1.3.46c", "1.3.46"),
            ("uGetPortable", "2.2.3-2.2", "2.2.3-2.2", "2.2.3-2.1"),
            (
                "WinWGetPortable",
                "0.20.2020-1.21.2_English",
                "0.20.2020-1.21.2",
                "0.20.2020-1.9.12",
            ),
            (
                "WAtomicPortable",
                "1.2.3_Revision_2_English",
                "1.2.3 Revision 2",
                "1.2.3 Revision 1",
            ),
            (
                "winLAMEPortable",
                "2025_Release_1_English",
                "2025 Release 1",
                "2024 Release 20",
            ),
        ] {
            assert_eq!(display_version(id, raw).as_deref(), Some(display));
            assert!(display_version("OtherPortable", raw).is_none());
            assert!(newer_package(id, display, older));
            assert!(!newer_package(id, older, display));
            assert!(!newer_package(id, display, display));
            assert!(!newer_package(id, "testing", display));
            assert!(!newer_package(id, display, "unknown"));
            assert!(!newer_package("OtherPortable", display, older));
        }
        for (id, raw) in [
            ("LucasChessPortable", "R_Beta_6.0.3"),
            ("SupermiumPortable", "150.0.7871.323_R4_English"),
            ("K-MeleonPortable", "76.5.5-2024-12-32"),
            ("LameXPPortable", "2023-02-29_Build_2382"),
            ("KompoZerPortable", "0.8_Beta_Update_English"),
            ("ConsolePortable", "2.00_b148_Rev_x_English"),
            ("SylpheedPortable", "3.7_Cert_Update_Only"),
            ("ClamWinPortable", "0.103.2.1_Build_1..4_English"),
            ("StellaPortable", "7.0rc_English"),
            ("JPEGViewPortable", "1.3.46c_English"),
            ("WAtomicPortable", "1.2.3_Revision_-2_English"),
            ("winLAMEPortable", "2025 Release 1_English"),
            ("WinWGetPortable", "0.20.2020-1.21.2_UpdateFrom_1.0_English"),
        ] {
            assert!(display_version(id, raw).is_none());
        }
        assert!(newer_package("uGetPortable", "2.2.4-1.0", "2.2.3-9.9"));
        assert!(newer_package("OtherPortable", "1.10", "1.9"));
    }

    #[test]
    fn bundled_entries_are_valid_unique_and_only_fill_missing_apps() {
        let mut entries = Vec::new();
        supplement(&mut entries, |_| true);
        assert!(!entries.is_empty());
        assert_eq!(entries.len(), BUNDLED.lines().count());
        assert!(entries
            .iter()
            .all(|p| p.bundled && !p.is_zip() && !p.category.is_empty()));
        let old = entries.remove(0);
        let mut live = old.clone();
        live.bundled = false;
        live.version = "999999999.0".to_string();
        live.category = "其他".to_string();
        let mut combined = vec![live];
        supplement(&mut combined, |_| true);
        assert_eq!(combined.len(), BUNDLED.lines().count());
        assert_eq!(combined[0].version, "999999999.0");
        assert_eq!(combined[0].category, old.category);
        assert!(!combined[0].bundled);
        let mut installed = Vec::new();
        supplement(&mut installed, |_| false);
        assert!(installed.is_empty());
    }

    #[test]
    fn newest_installer_must_match_before_downloading() {
        let p = bundled("WinSCPPortable\tWinSCP Portable\t6.7.2\t9360504\t2026-12-23\t網路工具")
            .unwrap();
        assert!(latest_matches(ITEM, &p));
        assert!(!latest_matches("", &p));
        let legacy = ITEM.replace("WinSCPPortable", "WinSCPPortableLegacy32bit");
        assert!(!latest_matches(&legacy, &p));
        assert!(latest_matches(&format!("{legacy}{ITEM}"), &p));
        for invalid in [
            ITEM.replace("6.7.2", "6.7.3"),
            ITEM.replace("6.7.2", "6.7.2_Rev_2"),
            ITEM.replace("6.7.2", "6.7.2_English"),
            ITEM.replace("6.7.2", "6.7.2_Unsupported"),
            ITEM.replace("WinSCPPortable_", "Subfolder/WinSCPPortable_"),
            ITEM.replace("sourceforge.net", "example.org"),
            ITEM.replace("WinSCP Portable", "WinSCP Beta Portable"),
        ] {
            assert!(!latest_matches(&format!("{invalid}{ITEM}"), &p));
        }
        assert_eq!(
            download_path("7-Zip Portable", "7-ZipPortable", "26.06").unwrap(),
            "7-Zip%20Portable/7-ZipPortable_26.06.paf.exe"
        );
        assert_eq!(
            download_path("Notepad++ Portable", "NotepadPlusPlusPortable", "8.9.9.1").unwrap(),
            "Notepad%2B%2B%20Portable/NotepadPlusPlusPortable_8.9.9.1.paf.exe"
        );
        assert!(download_path("../A Portable", "APortable", "1.0").is_none());
        assert!(download_path("A Portable", "A/BPortable", "1.0").is_none());
        let moved = ITEM.replace("WinSCPPortable_", "Subfolder/WinSCPPortable_");
        assert!(parse(&format!("{moved}{ITEM}")).is_err());
    }

    #[test]
    fn mozilla_requires_traditional_chinese_in_the_current_stable_release() {
        for (product, project, v) in [
            ("Firefox", "Mozilla Firefox, Portable Ed.", "162.0.2"),
            ("Thunderbird", "Mozilla Thunderbird, P.E.", "162.0"),
        ] {
            let id = format!("{product}Portable");
            let path = format!(
                "{project}/Mozilla {product}, Portable Edition {v}/{id}_{v}_TradChinese.paf.exe"
            );
            let xml = ITEM
                .replace("WinSCP Portable/WinSCPPortable_6.7.2.paf.exe", &path)
                .replace(
                    "WinSCP%20Portable/WinSCPPortable_6.7.2.paf.exe",
                    &folder(&path),
                );
            let app = bundled(&format!(
                "{id}\t{product} Portable\t{v}_TradChinese\t1000\t2026-12-22\t網路工具"
            ))
            .unwrap();
            let english = xml.replace("TradChinese", "English");
            let esr = xml.replace(&id, &format!("{id}ESR"));
            let list = format!("{esr}{english}{xml}");
            assert!(latest_matches(&list, &app));
            let found = parse(&list).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].url, app.url);
            assert_eq!(found[0].version, v);
            assert_eq!(
                installer_filename(&app).unwrap(),
                format!("{id}_{v}_TradChinese.paf.exe")
            );
            for bad in [
                english.replace(v, "163.1"),
                xml.replace("Edition", "Beta"),
                xml.replace("Mozilla", "Fake"),
                xml.replace("sourceforge.net", "other.org"),
            ] {
                let list = format!("{bad}{xml}");
                assert!(!latest_matches(&list, &app));
                assert!(parse(&list).is_err());
            }
            assert!(download_path("Fake Portable", &id, &format!("{v}_TradChinese")).is_none());
            assert!(download_path(&app.name, &id, &format!("{v}_English")).is_none());
        }
        assert!(download_path("WinSCP Portable", "WinSCPPortable", "6.7.2_TradChinese").is_none());
    }

    #[test]
    fn requires_matching_installed_package() {
        assert_eq!(
            destination(Path::new(r"D:\中文 空白\PortableApps")),
            r#"/DESTINATION="D:\中文 空白\PortableApps\""#
        );
        let mut p = parse(ITEM).unwrap().pop().unwrap();
        let root = tempfile::tempdir_in("target").unwrap();
        let platform = root.path().join("PortableApps.com");
        fs::create_dir(&platform).unwrap();
        let mut reserved = p.clone();
        reserved.id = "PortaNest".into();
        assert!(validate_destination(&platform, &reserved).is_err());
        validate_destination(&platform, &p).unwrap();
        let target = root.path().join(&p.id);
        fs::create_dir_all(target.join(r"App\AppInfo")).unwrap();
        fs::write(target.join("run.exe"), "").unwrap();
        fs::write(target.join(super::super::INFO), "[Details]\nAppID=WinSCPPortable\n[Control]\nStart=run.exe\n[Version]\nDisplayVersion=6.7.1").unwrap();
        assert!(validate_destination(&platform, &p).is_err());
        p.update = true;
        p.installed = Some("6.7.1".into());
        validate_destination(&platform, &p).unwrap();
        assert!(!installed(&platform, &p, &p.version).unwrap());
        p.installed = Some("6.7.0".into());
        assert!(validate_destination(&platform, &p).is_err());
    }

    #[test]
    fn version_subfolders_require_the_exact_language_and_latest_release() {
        for (name, id, v, lang) in [
            (
                "SeaMonkey Portable",
                "SeaMonkeyPortable",
                "2.53.25",
                "TradChinese",
            ),
            (
                "XN Resource Editor Portable",
                "XNResourceEditorPortable",
                "3.0.0.1",
                "English",
            ),
        ] {
            let raw = format!("{v}_{lang}");
            let path = format!("{name}/{name} {v}/{id}_{raw}.paf.exe");
            let xml = ITEM
                .replace("WinSCP Portable/WinSCPPortable_6.7.2.paf.exe", &path)
                .replace(
                    "WinSCP%20Portable/WinSCPPortable_6.7.2.paf.exe",
                    &folder(&path),
                );
            let p = entry(id, name, &raw, 1, "2026-12-30".into(), None).unwrap();
            let other = xml.replace(lang, "Swedish");
            assert!(latest_matches(&format!("{other}{xml}"), &p));
            assert!(!latest_matches(
                &format!("{}{xml}", other.replace(v, "9999.1")),
                &p
            ));
            assert!(!latest_matches(
                &xml.replace(&format!("{name} {v}"), "Testing"),
                &p
            ));
            assert!(display_version(id, &format!("{v}_Beta")).is_none());
        }
    }

    #[test]
    #[ignore = "須有隔離的公開 RSS 樣本，核對目錄檔案名稱、版本與完整連結，不連線。"]
    fn isolated_catalog_feeds() -> io::Result<()> {
        let mut samples = HashMap::new();
        for dir in ["target/qa-sort", "target/qa-shop", "target/qa-resolve/rss"] {
            for file in fs::read_dir(dir)? {
                let path = file?.path();
                if path.extension().is_some_and(|s| s == "xml")
                    && path.file_name().unwrap() != "feed.xml"
                {
                    let xml = fs::read_to_string(&path)?;
                    if let Some(project) = between(&xml, "<title><![CDATA[/", "/") {
                        samples.insert(project.to_string(), xml);
                    }
                }
            }
        }
        let mut failures = Vec::new();
        for line in BUNDLED.lines() {
            let p = bundled(line).unwrap_or_else(|| panic!("無法解析 {line}"));
            let project = localized(&p.id).map_or(source_name(&p), |(_, project, _)| project);
            if !samples
                .get(project)
                .is_some_and(|xml| latest_matches(xml, &p))
                || installer_filename(&p).is_none()
            {
                failures.push(p.id);
            }
        }
        println!(
            "內嵌 {} 項，公開目錄樣本 {} 份",
            BUNDLED.lines().count(),
            samples.len()
        );
        assert!(failures.is_empty(), "無法核對 {failures:?}");
        Ok(())
    }

    #[test]
    #[ignore = "需要連線至 SourceForge，僅下載驗簽，不執行。"]
    fn live_signed_download() {
        let packages = recent().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = packages
            .iter()
            .find(|p| p.id == "WinSCPPortable")
            .unwrap_or(&packages[0]);
        println!(
            "SourceForge 共 {} 個，驗證 {} {}",
            packages.len(),
            p.name,
            p.version
        );
        let (_exe, _lock) = prepare(p, dir.path()).unwrap();
    }

    #[test]
    #[ignore = "連線核對 7-Zip 內嵌版本，下載最新版並驗簽，不執行。"]
    fn live_bundled_download() {
        let p = BUNDLED
            .lines()
            .filter_map(bundled)
            .find(|p| p.id == "7-ZipPortable")
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let xml = project_feed(&p, 30).unwrap();
        let live = latest(&xml, &p).expect("無法核對 7-Zip 最新版");
        if live.version != p.version {
            assert!(newer_package(&p.id, &live.version, &p.version));
            assert!(!latest_matches(&xml, &p));
            let error = prepare(&p, dir.path()).unwrap_err();
            assert!(
                error.to_string().starts_with("內嵌版本已過期或無法核對"),
                "{error}"
            );
            assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
            println!("已拒絕舊版 {} {}", p.name, p.version);
        } else {
            assert_eq!(live.url, p.url);
        }
        let catalog = super::super::catalog(
            dir.path(),
            &Default::default(),
            vec![live.clone()],
            None,
            None,
        )
        .unwrap();
        let mut matches = catalog.iter().filter(|q| q.id == p.id);
        let selected = matches.next().unwrap();
        assert!(matches.next().is_none());
        assert!(!selected.bundled);
        assert_eq!(selected.url, live.url);
        assert_eq!(selected.version, live.version);
        assert_eq!(selected.category, p.category);
        let (exe, _lock) = prepare(selected, dir.path()).unwrap();
        assert!(File::options().write(true).open(&exe).is_err());
        println!(
            "已驗證 {} {}，分類為 {}",
            selected.name, selected.version, selected.category
        );
    }

    #[test]
    #[ignore = "連線核對 PuTTY 英文套件、下載並驗簽，不執行。"]
    fn live_putty_download() {
        let p = BUNDLED
            .lines()
            .filter_map(bundled)
            .find(|p| p.id == "PuTTYPortable")
            .unwrap();
        assert!(installer_filename(&p)
            .unwrap()
            .ends_with("_English.paf.exe"));
        let dir = tempfile::tempdir().unwrap();
        let (exe, _lock) = prepare(&p, dir.path()).unwrap();
        println!(
            "已核對 {}，版本 {}",
            exe.file_name().unwrap().to_string_lossy(),
            p.version
        );
    }

    #[test]
    #[ignore = "連線核對指定歷史樣本並驗簽，不執行安裝程式。"]
    fn live_historical_download() {
        let id = std::env::var("PORTANEST_SAMPLE_ID")
            .expect("請以 PORTANEST_SAMPLE_ID 指定已納入清單的軟體");
        let p = BUNDLED
            .lines()
            .filter_map(bundled)
            .find(|p| p.id == id)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (file, _lock) = prepare(&p, dir.path()).unwrap();
        println!(
            "已核對 {}，版本 {}",
            file.file_name().unwrap().to_string_lossy(),
            p.version
        );
    }

    #[test]
    #[ignore = "只核對已選取的兩個 SourceForge 公開目錄，無下載或執行安裝程式。"]
    fn live_installed_refresh() {
        let mut packages = Vec::new();
        let failures = refresh(&mut packages, |id| {
            matches!(id, "7-ZipPortable" | "PuTTYPortable")
        });
        for p in &packages {
            println!("{} {}", p.name, p.version);
        }
        assert_eq!(failures, 0);
        assert_eq!(packages.len(), 2);
    }

    #[test]
    #[ignore = "需隔離的 SourceForge RSS 及已簽署 WinSCP 樣本。只驗簽，不執行。"]
    fn isolated_publisher_check() {
        let dir = Path::new("target/qa-groups");
        let p = parse(&fs::read_to_string(dir.join("sf.xml")).unwrap()).unwrap();
        assert!(p
            .iter()
            .any(|p| p.id == "WinSCPPortable" && p.version == "6.7.2"));
        assert!(p
            .iter()
            .any(|p| p.id == "qBittorrentPortable" && p.version == "5.3.2"));
        let file = dir.join("sf-winscp.paf.exe").canonicalize().unwrap();
        let _lock = verify(&file, "WinSCPPortable_6.7.2.paf.exe").unwrap();
        assert!(File::options().write(true).open(&file).is_err());
        assert!(verify(&file, "qBittorrentPortable_5.3.2.paf.exe").is_err());
    }
}
