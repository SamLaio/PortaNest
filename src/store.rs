mod categories;
mod foxit;
mod gpu;
mod inbox;
mod index;
mod libreoffice;
mod packed;
mod sf;
mod signed;
mod standalone;
mod vendor;
mod wise;

use crate::catalog::{category, checked_file, is_platform, launcher_in, Ini};
use crate::manage;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Seek},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use zip::ZipArchive;

const EXTRAS: &str = "https://codeload.github.com/ScoopInstaller/Extras/zip/refs/heads/master";
const INFO: &str = r"App\AppInfo\appinfo.ini";
const DIRECTORY: &str = include_str!("store/directory.tsv");
const DIRECT: &str = "DirectZip";
const WISE: &str = "WiseZip";
const STANDALONE: &str = "Standalone";
const SCOOP: &str = "ScoopExtras";
const SCOOP_EXE: &str = "ScoopExe";
const SCOOP_PACKED: &str = "ScoopPacked";

#[derive(Clone, Debug)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub size: String,
    pub date: String,
    pub installed: Option<String>,
    pub update: bool,
    pub url: String,
    pub upstream: bool,
    bundled: bool,
    source: Option<ZipSource>,
}

impl Package {
    pub fn is_zip(&self) -> bool {
        self.source.is_some()
    }

    pub fn is_single_exe(&self) -> bool {
        self.source.is_some()
            && (matches!(zip_origin(&self.id), Ok(SCOOP_EXE))
                || (self.id.starts_with("PortaNest.Standalone.")
                    && !standalone::is_packed(self)
                    && self.url.to_ascii_lowercase().ends_with(".exe")))
    }
    pub fn is_packed(&self) -> bool {
        self.source.is_some()
            && (matches!(zip_origin(&self.id), Ok(SCOOP_PACKED)) || standalone::is_packed(self))
    }

    pub fn is_local_paf(&self) -> bool {
        self.url.starts_with("local-paf:")
    }

    pub fn vendor_page(&self) -> Option<&'static str> {
        self.source.as_ref()?.page
    }
}

#[derive(Clone, Debug)]
struct ZipSource {
    hash: String,
    start: PathBuf,
    page: Option<&'static str>,
}

fn system32() -> io::Result<PathBuf> {
    let mut buf = [0; 512];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

fn download(url: &str, limit: u64, seconds: u32) -> io::Result<File> {
    download_with_referer(url, limit, seconds, None)
}

fn download_with_referer(
    url: &str,
    limit: u64,
    seconds: u32,
    referer: Option<&str>,
) -> io::Result<File> {
    let exe = system32()?.join("curl.exe");
    let mut out = tempfile::tempfile()?;
    let mut command = Command::new(exe);
    command.creation_flags(0x0800_0000).args([
        "--disable",
        "--fail",
        "--silent",
        "--location",
        "--globoff",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "10",
        "--max-time",
        &seconds.to_string(),
        "--max-filesize",
        &limit.to_string(),
        "--url",
        url,
    ]);
    if let Some(referer) = referer {
        if url != "https://pubfiles.petges.lu/ac-11_51-portable.exe"
            || referer != "https://www.petges.lu/download/"
        {
            return Err(io::Error::other("不允許的下載來源"));
        }
        command.arg("--referer").arg(referer);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| io::Error::other(format!("無法啟動 Windows curl.exe，{e}")))?;
    let n = io::copy(&mut child.stdout.take().unwrap().take(limit + 1), &mut out);
    if !n.as_ref().is_ok_and(|n| *n <= limit) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    if n? > limit || status.code() == Some(63) {
        return Err(io::Error::other("下載檔案過大"));
    }
    if !status.success() || out.stream_position()? == 0 {
        return Err(io::Error::other(format!("HTTPS 下載失敗，curl {status}")));
    }
    out.rewind()?;
    Ok(out)
}

fn valid_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !id.ends_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn portable_id(id: &str) -> bool {
    (valid_id(id) || sf::plus_id(id))
        && !is_platform(id.as_ref())
        && !id.to_ascii_lowercase().starts_with("portanest.")
}

fn zip_origin(id: &str) -> io::Result<&'static str> {
    if let Some(name) = id.strip_prefix("PortaNest.").filter(|name| valid_id(name)) {
        for (prefix, origin) in [
            ("Direct.", DIRECT),
            ("Wise.", WISE),
            ("Standalone.", STANDALONE),
        ] {
            if name.strip_prefix(prefix).is_some_and(valid_id) {
                return Ok(origin);
            }
        }
        let single = |id: &str| matches!(id, "speedyfox" | "tinytask" | "pci-z" | "gpu-z");
        if single(name) {
            return Ok(SCOOP_EXE);
        }
        if packed::page(name).is_some() {
            return Ok(SCOOP_PACKED);
        }
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with("direct.")
            && !lower.starts_with("wise.")
            && !lower.starts_with("standalone.")
            && !single(&lower)
            && packed::page(&lower).is_none()
        {
            return Ok(SCOOP);
        }
    }
    Err(io::Error::other("不允許的獨立套件識別碼"))
}

fn safe_path(path: &str) -> bool {
    path.split(['/', '\\']).all(|c| {
        let stem = c.split('.').next().unwrap().trim_end().to_ascii_uppercase();
        !c.is_empty()
            && !c.ends_with(['.', ' '])
            && !c.contains([':', '<', '>', '"', '|', '?', '*'])
            && !c.contains(char::is_control)
            && !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            && !((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.chars().count() == 4
                && stem.ends_with(char::is_numeric))
    })
}

fn version_parts(s: &str) -> Option<(Vec<u64>, u64, u64)> {
    let number = |n: &str| n.parse::<u64>().ok().filter(|_| !n.starts_with('+'));
    let (release, revision) = s.split_once(" Rev ").unwrap_or((s, "0"));
    let (release, build) = release.split_once('-').unwrap_or((release, "0"));
    let mut v = release
        .strip_prefix('v')
        .unwrap_or(release)
        .split('.')
        .map(number)
        .collect::<Option<Vec<_>>>()?;
    while v.last() == Some(&0) {
        v.pop();
    }
    Some((v, number(build)?, number(revision)?))
}

fn newer(a: &str, b: &str) -> bool {
    matches!((version_parts(a),version_parts(b)),(Some(a),Some(b)) if a>b)
}

fn source(j: &Value) -> Option<(String, String, ZipSource)> {
    let arch = if cfg!(target_arch = "x86_64") {
        "64bit"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "32bit"
    };
    let d = match j.get("architecture") {
        Some(a) => a.get(arch)?,
        None => j,
    };
    for m in [j, d] {
        if [
            "pre_install",
            "post_install",
            "pre_uninstall",
            "post_uninstall",
            "installer",
            "uninstaller",
            "persist",
            "depends",
            "env_set",
            "env_add_path",
            "extract_to",
        ]
        .iter()
        .any(|k| m.get(*k).is_some())
        {
            return None;
        }
    }
    let field = |k: &str| d.get(k).unwrap_or(&j[k]);
    let url = field("url").as_str()?.split('#').next()?;
    let hash = field("hash").as_str()?;
    let shortcut = &field("shortcuts")[0];
    let file = shortcut[0].as_str()?;
    let name = shortcut[1].as_str()?;
    let prefix = field("extract_dir");
    let start = if prefix.is_null() {
        file.to_string()
    } else {
        format!("{}\\{file}", prefix.as_str()?)
    };
    let lower = url.to_ascii_lowercase();
    if !url.starts_with("https://")
        || !lower.ends_with(".zip")
        || lower.contains("portableapps")
        || hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        || !file.to_ascii_lowercase().ends_with(".exe")
        || !safe_path(&start)
        || name.trim().is_empty()
        || name.contains(char::is_control)
        || shortcut[2].as_str().is_some_and(|a| !a.is_empty())
    {
        return None;
    }
    Some((
        name.into(),
        url.into(),
        ZipSource {
            hash: hash.into(),
            start: Path::new(r"App\Program").join(start),
            page: None,
        },
    ))
}

type Installed = HashMap<String, (PathBuf, Ini)>;

fn read_installed(root: &Path) -> io::Result<Installed> {
    let launcher = launcher_in(root, &std::env::current_exe()?)?;
    let mut map = HashMap::new();
    for entry in fs::read_dir(root)? {
        let dir = PathBuf::from(entry?.file_name());
        if is_platform(dir.as_os_str()) || launcher.as_ref().is_some_and(|p| p.starts_with(&dir)) {
            continue;
        }
        if let Ok(path) = checked_file(root, &dir.join(INFO)) {
            let info = Ini::read(&path, true)?;
            if let Some(id) = info.get("details", "appid") {
                map.insert(id.to_ascii_lowercase(), (dir, info));
            }
        }
    }
    Ok(map)
}

fn current(info: &Ini) -> Option<&str> {
    info.get("version", "displayversion")
        .filter(|v| !v.is_empty())
        .or_else(|| info.get("version", "packageversion"))
        .filter(|v| !v.is_empty())
}

fn installed_package(local: &Installed, id: &str) -> bool {
    let key = id.to_ascii_lowercase();
    portable_id(id)
        && local.get(&key).is_some_and(|(dir, info)| {
            dir.as_os_str().eq_ignore_ascii_case(id) && current(info).is_some()
        })
}

fn installed_category(info: &Ini) -> Option<&str> {
    info.get("details", "category")
        .filter(|s| !s.is_empty() && *s != "ZIP 軟體" && !s.contains(char::is_control))
        .map(category)
}

fn homepage(info: &Ini) -> Option<String> {
    let page = info
        .get("details", "homepage")?
        .strip_prefix("https://portableapps.com/apps/")?;
    if !page.split('/').all(valid_id) {
        return None;
    }
    Some(format!("https://portableapps.com/apps/{page}"))
}

fn directory_url(url: &str) -> bool {
    if let Some(product) = url.strip_prefix("https://portableapps.com/apps#:~:text=") {
        let name = product.replace("%20", " ").replace("%2B", "+");
        return !product.contains([' ', '+'])
            && name.bytes().any(|c| c.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_ +".contains(&c));
    }
    if let Some(path) = url
        .strip_prefix("https://sourceforge.net/projects/portableapps/files/")
        .and_then(|p| p.strip_suffix('/'))
    {
        let folder = path
            .replace("%20", " ")
            .replace("%2B", "+")
            .replace("%2C", ",");
        return !folder.starts_with(['.', ' '])
            && !folder.ends_with(['.', ' '])
            && !folder.contains("..")
            && !folder.to_ascii_lowercase().ends_with(".exe")
            && folder.bytes().any(|b| b.is_ascii_alphanumeric())
            && !path.contains([' ', '+', ','])
            && folder
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._ +,".contains(&c));
    }
    let Some(path) = url.strip_prefix("https://portableapps.com/apps/") else {
        return false;
    };
    let slug = |part: &str| valid_id(part) && !part.contains('.');
    path.strip_suffix('/')
        .unwrap_or(path)
        .split_once('/')
        .is_some_and(|(group, app)| slug(group) && slug(app))
}

fn directory_id(id: &str) -> bool {
    // 網頁允許「+」，可安裝的套件另行核對。
    valid_id(&id.replace('+', "_"))
        && !is_platform(id.as_ref())
        && !id.to_ascii_lowercase().starts_with("portanest.")
}

fn directory_page(line: &str) -> Option<Package> {
    let mut fields = line.split('\t');
    let id = fields.next()?;
    let name = fields.next()?;
    let category = fields.next()?;
    let url = fields.next()?;
    if fields.next().is_some()
        || !directory_id(id)
        || [name, category]
            .iter()
            .any(|s| s.trim().is_empty() || s.contains(char::is_control))
        || !directory_url(url)
    {
        return None;
    }
    Some(Package {
        id: id.into(),
        name: name.into(),
        category: category.into(),
        url: url.into(),
        version: String::new(),
        size: String::new(),
        date: String::new(),
        installed: None,
        update: false,
        upstream: true,
        bundled: false,
        source: None,
    })
}

fn add_pages(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    pages: impl Iterator<Item = Package>,
) {
    // 網頁僅供查閱，既有安裝項目與上游提示一律優先。
    let mut names: HashSet<_> = packages
        .iter()
        .map(|p| p.name.to_ascii_lowercase())
        .chain(
            local
                .values()
                .filter_map(|(_, ini)| ini.get("details", "name").map(str::to_ascii_lowercase)),
        )
        .collect();
    let mut ids: HashSet<_> = packages
        .iter()
        .map(|p| p.id.to_ascii_lowercase())
        .chain(
            packages
                .iter()
                .filter_map(|p| p.vendor_page().map(str::to_ascii_lowercase)),
        )
        .chain(local.keys().cloned())
        .collect();
    for page in pages {
        let id = page.id.to_ascii_lowercase();
        let name = page.name.to_ascii_lowercase();
        if page.upstream
            && !page.update
            && page.installed.is_none()
            && !page.is_zip()
            && directory_id(&page.id)
            && directory_url(&page.url)
            && !ids.contains(&id)
            && !names.contains(&name)
            && fs::symlink_metadata(root.join(&page.id))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            ids.insert(id);
            names.insert(name);
            packages.push(page);
        }
    }
}

fn catalog(
    root: &Path,
    local: &Installed,
    mut recent: Vec<Package>,
    extras: Option<File>,
    discovered: Option<&[Package]>,
) -> io::Result<Vec<Package>> {
    sf::supplement(&mut recent, |id| {
        !local.contains_key(&id.to_ascii_lowercase())
    });
    recent.retain_mut(|p| {
        if !portable_id(&p.id) {
            return false;
        }
        if let Some((dir, info)) = local.get(&p.id.to_ascii_lowercase()) {
            if p.bundled || !dir.as_os_str().eq_ignore_ascii_case(&p.id) {
                return false;
            }
            p.installed = current(info).map(str::to_string);
            if let Some(c) = installed_category(info) {
                p.category = c.into();
            }
            p.update = p
                .installed
                .as_ref()
                .is_some_and(|v| sf::newer_package(&p.id, &p.version, v));
            return p.installed.is_some();
        }
        !root.join(&p.id).exists()
    });
    if let Some(extras) = extras {
        add_extras(root, local, &mut recent, extras)?;
    }
    if let Some(pages) = discovered {
        add_pages(
            root,
            local,
            &mut recent,
            DIRECTORY
                .lines()
                .filter_map(directory_page)
                .chain(pages.iter().cloned()),
        );
    }
    Ok(recent)
}

fn add_extras(
    root: &Path,
    local: &Installed,
    recent: &mut Vec<Package>,
    extras: File,
) -> io::Result<()> {
    let mut zip = ZipArchive::new(extras)?;
    let mut manifests = 0;
    let mut budget = 32 * 1024 * 1024;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let name = file.name()?;
        let Some(id) = name
            .strip_prefix("Extras-master/bucket/")
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|id| valid_id(id))
        else {
            continue;
        };
        let id = id.to_owned();
        if file.size() > 128 * 1024 || file.size() > budget {
            return Err(io::Error::other("目錄檔過大"));
        }
        budget -= file.size();
        let mut raw = Vec::new();
        let limit = file.size();
        if file.by_ref().take(limit + 1).read_to_end(&mut raw)? as u64 != limit {
            return Err(io::Error::other("目錄檔不完整"));
        }
        let j: Value = serde_json::from_slice(&raw)?;
        let Some(version) = j["version"]
            .as_str()
            .filter(|v| !v.is_empty() && !v.contains(char::is_control))
        else {
            continue;
        };
        manifests += 1;
        let classify = |name: &str| {
            categories::classify(&id, name, j["description"].as_str().unwrap_or_default())
        };
        let lower = id.to_ascii_lowercase();
        let app_id = format!("PortaNest.{id}");
        let vendor = vendor::lookup(&lower);
        let origin = match zip_origin(&app_id) {
            Ok(SCOOP) => SCOOP,
            Ok(SCOOP_EXE) if vendor.is_some() => SCOOP_EXE,
            Ok(SCOOP_PACKED) if vendor.is_some() => SCOOP_PACKED,
            _ => continue,
        };
        if vendor.is_some() && id != lower {
            continue;
        }
        let pa = vendor.as_ref().map_or_else(
            || format!("{lower}portable"),
            |v| v.page.to_ascii_lowercase(),
        );
        let existing = local.get(&app_id.to_ascii_lowercase());
        if let Some((_, info)) = local.get(&pa) {
            if !recent
                .iter()
                .any(|p| p.update && p.id.eq_ignore_ascii_case(&pa))
            {
                if let (Some(v), Some(url)) = (current(info), homepage(info)) {
                    if newer(version, v) {
                        let name = info.get("details", "name").unwrap_or(&id);
                        recent.push(Package {
                            id: pa.clone(),
                            name: name.into(),
                            version: version.into(),
                            category: installed_category(info)
                                .unwrap_or_else(|| classify(name))
                                .into(),
                            size: String::new(),
                            date: String::new(),
                            installed: Some(v.to_string()),
                            update: true,
                            url,
                            upstream: true,
                            bundled: false,
                            source: None,
                        });
                    }
                }
            }
            if existing.is_none() {
                continue;
            }
        }
        if let Some((folder, ini)) = existing {
            if !folder.as_os_str().eq_ignore_ascii_case(&app_id)
                || ini.get("portanest", "source") != Some(origin)
                || current(ini).is_none()
            {
                continue;
            }
        }
        let candidate = if let Some(v) = &vendor {
            // 既有 PAF 及可安裝的 PAF 優先，獨立 ZIP 僅能更新自己的目錄。
            if recent.iter().any(|p| p.id.eq_ignore_ascii_case(&app_id)) {
                continue;
            }
            if existing.is_none()
                && (recent.iter().any(|p| p.id.eq_ignore_ascii_case(v.page))
                    || !fs::symlink_metadata(root.join(v.page))
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
            {
                continue;
            }
            if id == "foxit-reader" {
                foxit::source(&j)
            } else if origin == SCOOP_PACKED {
                packed::source(&id, &j)
            } else {
                v.source(&j)
            }
        } else {
            source(&j)
        };
        let Some((name, url, source)) = candidate else {
            if let Some(page) = vendor.as_ref().and_then(|v| {
                v.weak_notice(&app_id, &j, existing.and_then(|(_, ini)| current(ini)))
            }) {
                recent.push(page);
            }
            continue;
        };
        let info = existing.map(|(_, ini)| ini);
        let installed = info.and_then(current).map(str::to_string);
        if installed.is_none() && root.join(&app_id).exists() {
            continue;
        }
        let category = info
            .and_then(installed_category)
            .or_else(|| vendor.as_ref().map(|v| v.category))
            .unwrap_or_else(|| classify(&name));
        let update = installed
            .as_ref()
            .is_some_and(|v| vendor::newer(&app_id, version, v));
        recent.push(Package {
            id: app_id,
            name,
            version: version.into(),
            category: category.into(),
            size: String::new(),
            date: String::new(),
            update,
            installed,
            url,
            upstream: false,
            bundled: false,
            source: Some(source),
        });
    }
    if manifests == 0 {
        return Err(io::Error::other("清單中沒有可辨識的軟體資訊"));
    }
    Ok(())
}

pub fn fetch(platform: &Path, add: bool, manual: bool) -> io::Result<(Vec<Package>, String)> {
    let root = platform
        .parent()
        .ok_or_else(|| io::Error::other("缺少軟體目錄"))?;
    let local = read_installed(root)?;
    let sf = std::thread::spawn(sf::recent);
    let index = add.then(|| std::thread::spawn(index::discover));
    let office = (add || (manual && installed_package(&local, libreoffice::ID)))
        .then(|| std::thread::spawn(libreoffice::latest));
    let extras = download(EXTRAS, 8 * 1024 * 1024, 35);
    let mut warning = String::new();
    let mut recent = sf
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("無法解析目錄")))
        .unwrap_or_else(|e| {
            warning = format!("SourceForge 未完成查詢，{e}。");
            Vec::new()
        });
    let pages = index.map(|task| {
        task.join().ok().and_then(Result::ok).unwrap_or_else(|| {
            warning.push_str("無法取得 SourceForge 新增目錄。");
            Vec::new()
        })
    });
    // 僅手動更新會查詢個別套件。Scoop 解析失敗時沿用同一份線上結果。
    if manual && !add {
        let failed = sf::refresh(&mut recent, |id| installed_package(&local, id));
        if failed > 0 {
            warning.insert_str(0, &format!("{failed} 個套件查詢失敗。"));
        }
    }
    // LibreOffice 僅由文件基金會提供，避免混入 SourceForge 的歷史套件。
    recent.retain(|p| !p.id.eq_ignore_ascii_case(libreoffice::ID));
    if let Some(task) = office {
        match task.join().ok().and_then(Result::ok) {
            Some(p) => recent.push(p),
            None => warning.insert_str(0, "LibreOffice 最新版查詢失敗。"),
        }
    }
    let mut packages = match extras
        .and_then(|file| catalog(root, &local, recent.clone(), Some(file), pages.as_deref()))
    {
        Ok(p) => p,
        Err(e) => {
            warning.push_str(&format!("Scoop Extras 未完成查詢，{e}。"));
            catalog(root, &local, recent, None, pages.as_deref())?
        }
    };
    gpu::resolve(platform, &mut packages);
    let failed = signed::append(root, &local, &mut packages, add, manual)
        + wise::append(root, &local, &mut packages, add, manual);
    if failed > 0 {
        warning.insert_str(0, &format!("{failed} 個獨立 ZIP 查詢失敗。"));
    }
    standalone::append(root, &local, &mut packages, add, manual, &mut warning);
    let failed = inbox::append(platform, &local, &mut packages, add, manual);
    if failed > 0 {
        warning.insert_str(0, &format!("{failed} 個本機套件未通過檢查。"));
    }
    if packages.is_empty() {
        return Err(io::Error::other(format!("無法取得軟體清單。{warning}")));
    }
    Ok((packages, warning))
}

fn unpack(input: File, folder: &Path) -> io::Result<()> {
    let mut zip = ZipArchive::new(input)?;
    if zip.len() > 50000 {
        return Err(io::Error::other("壓縮檔項目太多"));
    }
    let mut left = 2u64 * 1024 * 1024 * 1024;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let size = entry.size();
        if size > left
            || entry.is_symlink()
            || !safe_path(entry.name()?.trim_end_matches(['/', '\\']))
        {
            return Err(io::Error::other("ZIP 含有連結、不安全路徑或資料過大"));
        }
        left -= size;
        let path = folder.join(
            entry
                .enclosed_name()
                .ok_or_else(|| io::Error::other("ZIP 路徑越界"))?,
        );
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        fs::create_dir_all(path.parent().unwrap())?;
        let mut out = File::create_new(path)?;
        if io::copy(&mut entry.take(size + 1), &mut out)? != size {
            return Err(io::Error::other("ZIP 檔案大小不符"));
        }
    }
    Ok(())
}

fn apply_zip(platform: &Path, p: &Package, source: &ZipSource, mut input: File) -> io::Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)?;
    if format!("{:x}", hash.finalize()) != source.hash.to_ascii_lowercase() {
        return Err(io::Error::other("SHA-256 驗證失敗，已停止安裝"));
    }
    input.rewind()?;
    let root = platform
        .parent()
        .ok_or_else(|| io::Error::other("缺少軟體目錄"))?;
    manage::directory(root)?;
    manage::directory(platform)?;
    let origin = zip_origin(&p.id)?;
    if p.category.is_empty() || p.category.contains(char::is_control) {
        return Err(io::Error::other("無效的軟體分類"));
    }
    let target = root.join(&p.id);
    let staging = tempfile::Builder::new()
        .prefix("PortaNest-")
        .tempdir_in(platform)?;
    let dir = staging.path();
    let program = dir.join(r"App\Program");
    match origin {
        DIRECT => signed::extract(p, input, &program)?,
        STANDALONE => standalone::extract(p, input, &program)?,
        SCOOP_EXE => vendor::save_exe(p, input, &program)?,
        SCOOP_PACKED if p.id == foxit::ID => foxit::extract(p, input, &program)?,
        SCOOP_PACKED => packed::extract(p, input, &program)?,
        WISE => {
            unpack(input, &program)?;
            wise::validate_extracted(p, &program)?;
        }
        _ => unpack(input, &program)?,
    }
    checked_file(dir, &source.start)?;
    fs::create_dir(dir.join(r"App\AppInfo"))?;
    fs::write(
        dir.join(INFO),
        format!(
            "[Details]\r\nName={}\r\nAppID={}\r\nCategory={}\r\n\
         [Version]\r\nDisplayVersion={}\r\n[Control]\r\nStart={}\r\n\
         [PortaNest]\r\nSource={origin}\r\n",
            p.name,
            p.id,
            p.category,
            p.version,
            source.start.display()
        ),
    )?;

    if let Some(v) = &p.installed {
        if std::env::current_exe()?
            .canonicalize()?
            .starts_with(target.canonicalize()?)
        {
            return Err(io::Error::other(
                "不能更新包含正在使用的 PortaNest 的資料夾。",
            ));
        }
        let prior = Ini::read(&checked_file(root, &Path::new(&p.id).join(INFO))?, true)?;
        if prior.get("details", "appid") != Some(&p.id)
            || prior.get("portanest", "source") != Some(origin)
            || current(&prior) != Some(v)
            || !vendor::newer(&p.id, &p.version, v)
        {
            return Err(io::Error::other("安裝資訊已變更或來源不符，請重新檢查更新"));
        }
        let backups = platform.join("PortaNest-備份");
        fs::create_dir_all(&backups)?;
        manage::directory(&backups)?;
        manage::inspect_tree(&target, None)?;
        let old = target.join(r"App\Program");
        if origin == SCOOP_PACKED && p.id != foxit::ID {
            packed::preserve(p, &old, &program)?;
        } else if p.id == "PortaNest.snaptimer" {
            vendor::snap_settings(&program, Some(&old))?;
        } else if p.id == "PortaNest.balabolka" {
            vendor::balabolka_settings(&program, &old)?;
        }
        let backup = tempfile::Builder::new()
            .prefix(&format!("{}-", p.id))
            .tempdir_in(&backups)?
            .keep()
            .join(&p.id);
        manage::transfer(&target, &backup, false)?;
        if let Err(e) = manage::transfer(dir, &target, false) {
            if manage::transfer(&backup, &target, false).is_err() {
                return Err(io::Error::other(format!(
                    "更新失敗，舊版保留在 {}。{e}",
                    backup.display()
                )));
            }
            return Err(e);
        }
    } else {
        if target.try_exists()? {
            return Err(io::Error::other("同名資料夾已存在，請重新整理"));
        }
        if p.id == "PortaNest.snaptimer" {
            vendor::snap_settings(&program, None)?;
        }
        manage::transfer(dir, &target, false)?;
    }
    Ok(())
}

pub fn install(platform: &Path, p: &Package) -> io::Result<()> {
    if p.upstream {
        return Err(io::Error::other("請至官網確認可攜版並選擇本機安裝檔"));
    }
    if p.is_local_paf() {
        return inbox::install(platform, p);
    }
    let Some(source) = &p.source else {
        if p.id.eq_ignore_ascii_case(libreoffice::ID) {
            return libreoffice::install(platform, p);
        }
        return sf::install(platform, p);
    };
    let input = match zip_origin(&p.id)? {
        DIRECT => signed::prepare(p)?,
        STANDALONE => standalone::prepare(p)?,
        SCOOP_PACKED if p.id != foxit::ID => packed::download(p)?,
        WISE => wise::prepare(p)?,
        SCOOP_EXE if p.id == gpu::ID => gpu::prepare(platform, p)?,
        SCOOP_EXE => {
            vendor::checked_exe(p)?;
            download(&p.url, 32 * 1024 * 1024, 120)?
        }
        _ => download(&p.url, 512 * 1024 * 1024, 300)?,
    };
    apply_zip(platform, p, source, input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip(path: &str, content: &str) -> File {
        let mut z = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        z.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(content.as_bytes()).unwrap();
        let mut file = z.finish().unwrap();
        file.rewind().unwrap();
        file
    }

    #[test]
    fn compares_release_before_build_and_revision() {
        for (higher, lower) in [
            ("2.32.1", "2.32.0-145 Rev 2"),
            ("2.32.0-145", "2.32-99 Rev 10"),
            ("2.32.0-145 Rev 10", "2.32.0-145 Rev 2"),
            ("2.32-1", "2.32 Rev 20"),
        ] {
            assert!(newer(higher, lower));
            assert!(!newer(lower, higher));
        }
        assert!(!newer("2.32.0-0 Rev 0", "v2.32"));
        for invalid in [
            "2.32-",
            "2.32-beta",
            "2.32--1",
            "2.32-1-2",
            "2.32-+1",
            "2.32-1 Rev x",
            "2.32-18446744073709551616",
        ] {
            assert!(!newer(invalid, "1.0"));
            assert!(!newer("3.0", invalid));
        }
    }

    #[test]
    fn numeric_versions_and_unsafe_manifests() {
        assert!(newer("6.10.0", "6.9.99"));
        assert!(!newer("6.7.2", "6.7.2.0"));
        assert!(!newer("v6.7.2", "6.7.2 Rev 2"));
        assert!(newer("6.7.1", "6.7 Rev 2"));
        assert!(!newer("nightly", "1.0"));
        for path in [
            "../Bad.exe",
            r"\Bad.exe",
            "App:Bad.exe",
            "c:/bad",
            "nul.txt",
            "dir./bad",
            "AUX",
            "COM¹",
            ".. /A",
        ] {
            assert!(!safe_path(path));
        }
        let mut info = serde_json::json!({"url":"https://example.com/a.zip","hash":"f".repeat(64),"shortcuts":[["a.exe","範例"]]});
        assert!(source(&info).is_some());
        info["installer"] = serde_json::json!({"script":"noop"});
        assert!(source(&info).is_none());
    }

    #[test]
    fn excludes_platforms_from_installed_packages() -> io::Result<()> {
        let root = tempfile::tempdir_in("target")?;
        for name in ["PORTANEST", "PortableApps.com", "PortaNest.example"] {
            let dir = root.path().join(name);
            fs::create_dir_all(dir.join(r"App\AppInfo"))?;
            fs::write(dir.join(INFO), format!("[Details]\nAppID={name}"))?;
        }
        let installed = read_installed(root.path())?;
        assert_eq!(installed.len(), 1);
        assert!(installed.contains_key("portanest.example"));
        Ok(())
    }

    #[test]
    fn manual_checks_require_matching_folder_appid_and_version() -> io::Result<()> {
        let root = tempfile::tempdir_in("target")?;
        for (folder, id, version) in [
            ("ToolPortable", "toolportable", "DisplayVersion=1.0"),
            ("改名", "RenamedPortable", "DisplayVersion=1.0"),
            ("EmptyPortable", "EmptyPortable", "DisplayVersion="),
            (
                "PortaNest.Example",
                "PortaNest.Example",
                "PackageVersion=1.0",
            ),
            (
                "FallbackPortable",
                "FallbackPortable",
                "DisplayVersion=\nPackageVersion=2.0",
            ),
        ] {
            let dir = root.path().join(folder);
            fs::create_dir_all(dir.join(r"App\AppInfo"))?;
            fs::write(
                dir.join(INFO),
                format!("[Details]\nAppID={id}\n[Version]\n{version}"),
            )?;
        }
        let local = read_installed(root.path())?;
        assert!(installed_package(&local, "ToolPortable"));
        assert!(installed_package(&local, "FallbackPortable"));
        for id in [
            "RenamedPortable",
            "EmptyPortable",
            "AbsentPortable",
            "PortaNest.Example",
        ] {
            assert!(!installed_package(&local, id));
        }
        for id in ["CoolPlayer+Portable", "Explorer++Portable"] {
            assert!(portable_id(id));
            assert!(!valid_id(id));
            assert!(!portable_id(&id.to_ascii_lowercase()));
        }
        assert!(!portable_id("Unknown+Portable"));
        Ok(())
    }

    #[test]
    fn offline_catalog_adds_installers_but_keeps_upstream_notices() -> io::Result<()> {
        let root = tempfile::tempdir_in("target")?;
        let offline = catalog(
            root.path(),
            &read_installed(root.path())?,
            vec![],
            None,
            None,
        )?;
        assert!(offline.iter().all(|p| !p.upstream));
        let app = offline.into_iter().find(|p| p.bundled).unwrap();
        assert!(app.bundled && !app.update && app.installed.is_none());
        let dir = root.path().join(&app.id);
        fs::create_dir_all(dir.join(r"App\AppInfo"))?;
        fs::write(dir.join(INFO), format!("[Details]\nAppID={}\nHomepage=https://portableapps.com/apps/test/example\nCategory=個人工具\n[Version]\nDisplayVersion=1.0",app.id))?;
        let id = app
            .id
            .strip_suffix("Portable")
            .unwrap()
            .to_ascii_lowercase();
        let extras = zip(
            &format!("Extras-master/bucket/{id}.json"),
            r#"{"version":"2.0"}"#,
        );
        let combined = catalog(
            root.path(),
            &read_installed(root.path())?,
            vec![],
            Some(extras),
            Some(&[]),
        )?;
        let matching = combined
            .iter()
            .filter(|p| p.id.eq_ignore_ascii_case(&app.id))
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert!(matching[0].upstream && matching[0].update);
        assert_eq!(matching[0].category, "個人工具");
        let local = read_installed(root.path())?;
        let mut live = app.clone();
        live.bundled = false;
        for (version, upstream) in [("1.0", true), ("2.0", false)] {
            live.version = version.into();
            let extras = zip(
                &format!("Extras-master/bucket/{id}.json"),
                r#"{"version":"2.0"}"#,
            );
            let packages = catalog(root.path(), &local, vec![live.clone()], Some(extras), None)?;
            let updates = packages.iter().filter(|p| p.update).collect::<Vec<_>>();
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].upstream, upstream);
        }
        let stale = catalog(root.path(), &local, vec![app], None, None)?;
        assert!(!stale.iter().any(|p| p.update));
        Ok(())
    }

    #[test]
    fn directory_contains_only_web_pages() -> io::Result<()> {
        let sf = "https://sourceforge.net/projects/portableapps/files/";
        let pa = "https://portableapps.com/apps/";
        for path in [
            "A.B%20Portable/",
            "Notepad%2B%2B%20Portable/",
            "X-Y_Z%2C%20Q/",
        ] {
            assert!(directory_url(&format!("{sf}{path}")));
        }
        for path in [
            "/",
            "../",
            "A%2FB/",
            "A/evil/",
            "A/file.paf.exe/download",
            "A.paf.exe/",
            "A/?x=1",
            "a%252Fb/",
            "A%0D/",
            "A%5CB/",
            "A\\B/",
        ] {
            assert!(!directory_url(&format!("{sf}{path}")));
        }
        assert!(directory_url(&format!("{pa}internet/winscp_portable")));
        for path in [
            "internet/",
            "../file",
            "games/game.paf.exe",
            "a/b?x=y",
            "a/b#login",
            "a/b/c",
            "a/b%20test",
        ] {
            assert!(!directory_url(&format!("{pa}{path}")));
        }
        assert!(!directory_url(
            "https://portableapps.com@other.com/apps/games/test"
        ));
        let text = "https://portableapps.com/apps#:~:text=";
        assert!(directory_url(&format!("{text}A_1.0-%20B%2B")));
        for invalid in [
            "",
            "%20",
            "https://other.org",
            "&text=A",
            "A+B",
            "A%25",
            "A%3A",
            "A%2F",
            "A%0D",
            "A\r\nB",
            "軟體",
            "A#B",
            "A:~:text=B",
        ] {
            assert!(!directory_url(&format!("{text}{invalid}")));
        }
        assert!(!directory_url("https://portableapps.com/apps/#:~:text=A"));
        let root = tempfile::tempdir_in("target")?;
        let page = directory_page(&format!("APortable\tA\t測試\t{pa}internet/a")).unwrap();
        assert!(install(root.path(), &page).is_err());
        for line in DIRECTORY.lines() {
            let p = directory_page(line).unwrap_or_else(|| panic!("不支援的官網資料 {line}"));
            assert!(p.upstream && !p.update && p.installed.is_none() && !p.is_zip());
            assert!(p.size.is_empty() && p.version.is_empty() && p.date.is_empty());
        }
        Ok(())
    }

    #[test]
    fn directory_skips_installed_occupied_and_duplicate_ids() -> io::Result<()> {
        let root = tempfile::tempdir_in("target")?;
        let row = "APortable\t測試\t網路工具\thttps://portableapps.com/apps/internet/app";
        let mut item = directory_page(row).unwrap();
        item.upstream = false;
        let mut packages = vec![item];
        let pages = [
            "APortable",
            "BPortable",
            "CPortable",
            "DPortable",
            "dportable",
        ]
        .map(|id| row.replace("APortable", id).replace("測試", id));
        fs::create_dir(root.path().join("BPortable"))?;
        let renamed = root.path().join("自訂");
        fs::create_dir_all(renamed.join(r"App\AppInfo"))?;
        fs::write(renamed.join(INFO), "[Details]\nAppID=CPortable")?;
        add_pages(
            root.path(),
            &read_installed(root.path())?,
            &mut packages,
            pages
                .iter()
                .filter_map(|line| directory_page(line))
                .chain(directory_page(
                    &row.replace("APortable", "SameNamePortable"),
                )),
        );
        assert_eq!(packages.len(), 2);
        assert!(!packages[0].upstream);
        assert_eq!(packages[1].id, "DPortable");
        assert!(packages[1].upstream);
        Ok(())
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn vendor_zip_replaces_only_the_matching_page_and_preserves_paf() -> io::Result<()> {
        let dir = tempfile::tempdir_in("target")?;
        let root = dir.path();
        let mut manifest = serde_json::json!({
            "version":"5.2.1",
            "architecture":{"64bit":{
                "url":"https://github.com/paintdotnet/release/releases/download/v5.2.1/paint.net.5.2.1.portable.x64.zip",
                "hash":"a".repeat(64)
            }},
            "shortcuts":[["PaintDotNet.exe","Paint.NET"]],
            "pre_install":"忽略此欄"
        });
        let list = |json: &Value| {
            let extras = zip("Extras-master/bucket/paint.net.json", &json.to_string());
            catalog(
                root,
                &read_installed(root).unwrap(),
                vec![],
                Some(extras),
                Some(&[]),
            )
            .unwrap()
            .into_iter()
            .filter(|p| {
                p.id == "PortaNest.paint.net" || p.id.eq_ignore_ascii_case("PaintDotNetPortable")
            })
            .collect::<Vec<_>>()
        };
        let direct = list(&manifest);
        assert_eq!(direct.len(), 1);
        assert_eq!(direct[0].vendor_page(), Some("PaintDotNetPortable"));
        assert_eq!(direct[0].category, "圖像和圖片");
        assert_eq!(
            direct[0].source.as_ref().unwrap().start,
            Path::new(r"App\Program\PaintDotNet.exe")
        );
        assert!(source(&manifest).is_none());
        manifest["architecture"]["64bit"]["depends"] = serde_json::json!("helper");
        let fallback = list(&manifest);
        assert_eq!(fallback.len(), 1);
        assert!(fallback[0].upstream && !fallback[0].is_zip());
        manifest["architecture"]["64bit"]
            .as_object_mut()
            .unwrap()
            .remove("depends");
        let paf = root.join("PaintDotNetPortable");
        fs::create_dir_all(paf.join(r"App\AppInfo"))?;
        fs::write(paf.join(INFO), "[Details]\nAppID=PaintDotNetPortable\nHomepage=https://portableapps.com/apps/graphics/paint\n[Version]\nDisplayVersion=4.0")?;
        let installed = list(&manifest);
        assert_eq!(installed.len(), 1);
        assert!(installed[0].upstream && installed[0].update && !installed[0].is_zip());
        let independent = root.join("PortaNest.paint.net");
        fs::create_dir_all(independent.join(r"App\AppInfo"))?;
        fs::write(independent.join(INFO), "[Details]\nAppID=PortaNest.paint.net\n[Version]\nDisplayVersion=5.1\n[PortaNest]\nSource=ScoopExtras")?;
        let both = list(&manifest);
        assert!(both
            .iter()
            .any(|p| p.is_zip() && p.id == "PortaNest.paint.net" && p.update));
        assert!(both.iter().any(|p| !p.is_zip() && p.upstream && p.update));
        Ok(())
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn attribute_changer_newer_unverified_build_only_offers_website() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let app = root.path().join("PortaNest.attribute-changer");
        fs::create_dir_all(app.join(r"App\AppInfo"))?;
        fs::write(app.join(INFO),"[Details]\nAppID=PortaNest.attribute-changer\n[Version]\nDisplayVersion=11.51\n[PortaNest]\nSource=ScoopPacked")?;
        let file = zip(
            "Extras-master/bucket/attribute-changer.json",
            r#"{"version":"11.52","hash":"md5:00000000000000000000000000000000"}"#,
        );
        let mut results = Vec::new();
        add_extras(
            root.path(),
            &read_installed(root.path())?,
            &mut results,
            file,
        )?;
        assert_eq!(results.len(), 1);
        let p = &results[0];
        assert!(p.update && p.upstream && !p.is_zip());
        assert_eq!(p.url, "https://www.petges.lu/download/");
        assert_eq!(p.installed.as_deref(), Some("11.51"));
        Ok(())
    }

    #[test]
    fn scoop_cannot_claim_direct_zip_ids() -> io::Result<()> {
        assert_eq!(zip_origin("PortaNest.Direct.App")?, DIRECT);
        assert_eq!(zip_origin("PortaNest.Wise.App")?, WISE);
        assert_eq!(zip_origin("PortaNest.Standalone.App")?, STANDALONE);
        assert_eq!(zip_origin("PortaNest.pci-z")?, SCOOP_EXE);
        assert_eq!(zip_origin("PortaNest.opera")?, SCOOP_PACKED);
        assert!(zip_origin("PortaNest.Opera").is_err());
        assert_eq!(zip_origin("PortaNest.tinytask")?, SCOOP_EXE);
        assert!(zip_origin("PortaNest.TinyTask").is_err());
        assert_eq!(zip_origin("PortaNest.Example")?, SCOOP);
        assert!(zip_origin("PortaNest.direct.App").is_err());
        assert!(zip_origin("PortaNest.Direct.Explorer++").is_err());
        let dir = tempfile::tempdir()?;
        let manifest = serde_json::json!({
            "version":"1.0","url":"https://example.com/test.zip",
            "hash":"b".repeat(64), "shortcuts":[["Tool.exe","範例工具"]]
        })
        .to_string();
        for id in [
            "Direct.App",
            "direct.app",
            "dIrEcT.APP",
            "Wise.App",
            "wIsE.App",
            "Standalone.App",
            "standalone.app",
            "pci-z",
            "opera",
            "Opera-Gx",
            "potplayer",
            "zoom",
            "speedyfox",
            "TinyTask",
        ] {
            let mut entries = vec![];
            add_extras(
                dir.path(),
                &Installed::new(),
                &mut entries,
                zip(&format!("Extras-master/bucket/{id}.json"), &manifest),
            )?;
            assert!(entries.is_empty());
        }
        Ok(())
    }

    #[test]
    fn zip_install_rejects_mismatch_and_preserves_prior_directory() -> io::Result<()> {
        let base = tempfile::tempdir()?;
        let root = base.path().join("繁中 測試庫");
        let platform = root.join("PortableApps.com");
        fs::create_dir_all(&platform)?;
        let mut app = zip("Tool.exe", "合成測試");
        let mut hash = Sha256::new();
        io::copy(&mut app, &mut hash)?;
        let manifest = serde_json::json!({
            "version":"1.0","url":"https://example.com/test.zip",
            "hash":format!("{:x}",hash.finalize()),"shortcuts":[["Tool.exe","範例工具"]]
        })
        .to_string();
        let make = |text: &str| {
            catalog(
                &root,
                &read_installed(&root).unwrap(),
                vec![],
                Some(zip("Extras-master/bucket/example.json", text)),
                None,
            )
            .unwrap()
            .pop()
            .unwrap()
        };
        let p = make(&manifest);
        assert!(p.is_zip());
        assert_ne!(p.category, "ZIP 軟體");
        let target = root.join(&p.id);
        let apply = |p: &Package, f| apply_zip(&platform, p, p.source.as_ref().unwrap(), f);
        assert!(apply(&p, zip("Tool.exe", "不同內容")).is_err());
        assert!(!target.exists());
        assert!(unpack(zip("../外部.txt", ""), &platform).is_err());
        assert!(!root.join("外部.txt").exists());
        let fresh = || {
            let mut f = app.try_clone().unwrap();
            f.rewind().unwrap();
            f
        };
        let mut bad = p.clone();
        bad.category = "其他\r\n[Control]\r\nStart=Bad.exe".into();
        assert!(apply(&bad, fresh()).is_err());
        apply(&p, fresh())?;
        let config = fs::read_to_string(target.join(INFO))?;
        assert!(config.contains(&format!("Category={}\r\n", p.category)));
        fs::write(
            target.join(INFO),
            config.replace(&format!("Category={}", p.category), "Category=ZIP 軟體"),
        )?;
        assert_eq!(make(&manifest).category, p.category);
        fs::write(
            target.join(INFO),
            config.replace(&format!("Category={}", p.category), "Category=常用工具"),
        )?;
        assert_eq!(make(&manifest).category, "常用工具");
        assert_eq!(
            crate::catalog::Catalog::read(&platform)?.apps[0].name,
            "範例工具"
        );
        fs::write(target.join("原設定.ini"), "不覆寫")?;
        assert!(apply(&p, fresh()).is_err());
        let newer = make(&manifest.replace("1.0", "1.1"));
        assert!(newer.update);
        fs::write(
            target.join(INFO),
            config.replace("Source=ScoopExtras", "Source=DirectZip"),
        )?;
        assert!(apply(&newer, fresh()).is_err());
        assert!(!make(&manifest).is_zip());
        fs::write(target.join(INFO), config)?;
        apply(&newer, fresh())?;
        assert!(apply(&newer, fresh()).is_err());
        let backup = fs::read_dir(platform.join("PortaNest-備份"))?
            .next()
            .unwrap()?
            .path();
        assert_eq!(
            fs::read_to_string(backup.join(&p.id).join("原設定.ini"))?,
            "不覆寫"
        );
        Ok(())
    }
}
