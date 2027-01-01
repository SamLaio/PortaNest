use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    process::Command,
};

pub const NAME: &str = "appsrenamed";
pub const CATEGORY: &str = "appsrecategorized";
pub const FAVORITE: &str = "appsfavorite";
pub const HIDDEN: &str = "appshidden";
const RUNS: &str = "timesrun";
const LOCAL: &str = "Data\\PortaNest.ini";
const MENU: &str = "Data\\PortableAppsMenu.ini";
pub(crate) const PLUS_IDS: [(&str, &str); 2] = [
    ("CoolPlayer+Portable", "CoolPlayerPlusPortable"),
    ("Explorer++Portable", "ExplorerPlusPlusPortable"),
];

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Ini(BTreeMap<String, BTreeMap<String, String>>);

impl Ini {
    pub(crate) fn read(path: &Path, metadata: bool) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Err(e) if !metadata && e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            result => result?,
        };
        let text = if let Some(raw) = bytes.strip_prefix(&[0xff, 0xfe]) {
            if raw.len() % 2 != 0 {
                return Err(io::Error::other("UTF-16 設定檔不完整"));
            }
            String::from_utf16(
                &raw.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes(*p))
                    .collect::<Vec<_>>(),
            )
            .map_err(io::Error::other)?
        } else if metadata {
            // 少數舊套件的說明欄位使用本機字碼頁，但啟動檔名仍是 ASCII。
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            String::from_utf8(bytes).map_err(io::Error::other)?
        };
        let mut ini = Self::default();
        let mut section = String::new();
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with(';') || line.is_empty() {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.trim().to_lowercase();
            } else if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_lowercase();
                let key = if let Some(s) = key.strip_prefix("-beginbracket-") {
                    format!("[{s}")
                } else {
                    key
                };
                ini.0
                    .entry(section.clone())
                    .or_default()
                    .insert(key, v.trim().to_owned());
            }
        }
        Ok(ini)
    }

    pub(crate) fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.0.get(section)?.get(key).map(String::as_str)
    }

    fn commit(&self, platform: &Path, before: &Self) -> io::Result<()> {
        let dst = platform.join(LOCAL);
        let dir = platform.join("Data");
        if !dir.exists() {
            fs::create_dir(&dir)?
        }
        if reparse(&dir)? {
            return Err(io::Error::other("拒絕寫入連結資料夾"));
        }
        let tmp = dir.join("PortaNest.ini.tmp");
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let result = (|| {
            if Self::read(&dst, false)? != *before {
                return Err(io::Error::other("設定已被修改，請先重新整理"));
            }
            for (section, pairs) in &self.0 {
                if pairs.is_empty() {
                    continue;
                }
                writeln!(file, "[{section}]")?;
                for (key, value) in pairs {
                    let encoded = if let Some(s) = key.strip_prefix('[') {
                        format!("-BeginBracket-{s}")
                    } else {
                        key.clone()
                    };
                    writeln!(file, "{encoded}={value}")?;
                }
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &dst)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub rel: PathBuf,
    pub name: String,
    pub category: String,
    pub version: String,
    pub favorite: bool,
    pub hidden: bool,
    pub runs: u32,
    pub id: Option<String>,
    pub auto_start: bool,
    pub icon: Option<PathBuf>,
}

pub struct Catalog {
    pub platform: PathBuf,
    pub apps: Vec<App>,
    pub skipped: usize,
    local: Ini,
    menu: Ini,
}

fn reparse(path: &Path) -> io::Result<bool> {
    Ok(fs::symlink_metadata(path)?.file_attributes() & 0x400 != 0)
}

pub(crate) fn is_platform(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case("PortaNest") || name.eq_ignore_ascii_case("PortableApps.com")
}

// 每次掃描只解析一次執行中的程式位置，包含改名後從版本目錄執行的情況。
pub(crate) fn launcher_in(root: &Path, exe: &Path) -> io::Result<Option<PathBuf>> {
    Ok(exe
        .canonicalize()?
        .strip_prefix(root.canonicalize()?)
        .ok()
        .map(Path::to_owned))
}

pub(crate) fn normal_path(path: &Path) -> PathBuf {
    use std::path::Prefix;
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::VerbatimDisk(_) => PathBuf::from(&path.to_string_lossy()[4..]),
            Prefix::VerbatimUNC(..) => {
                PathBuf::from(format!(r"\\{}", &path.to_string_lossy()[8..]))
            }
            _ => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}

fn checked_exe(root: &Path, path: &Path) -> io::Result<PathBuf> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(io::Error::other("僅支援 EXE"));
    }
    checked_file(root, path)
}

pub(crate) fn checked_file(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let mut file = root.to_owned();
    for part in path.components() {
        let Component::Normal(part) = part else {
            return Err(io::Error::other("執行檔超出範圍"));
        };
        if part.to_string_lossy().contains(':') {
            return Err(io::Error::other("無效的路徑"));
        }
        file.push(part);
        if reparse(&file)? {
            return Err(io::Error::other("不允許連結執行檔或目錄"));
        }
    }
    if !file.is_file() || !file.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(io::Error::other("找不到指定位置內的執行檔"));
    }
    Ok(file)
}

pub fn command(root: &Path, path: &Path) -> io::Result<Command> {
    let exe = checked_exe(root, path)?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(exe.parent().unwrap());
    Ok(cmd)
}

fn yes(value: &str) -> bool {
    value == "1" || value.eq_ignore_ascii_case("true")
}

pub fn category(s: &str) -> &str {
    match s {
        "Utilities" | "Utility" => "實用工具",
        "Office" => "辦公",
        "Development" => "開發工具",
        "Accessibility" => "無障礙協助工具",
        "Games" => "遊戲",
        "Graphics & Pictures" => "圖像和圖片",
        "Music & Video" => "音樂和影片",
        "Security" => "安全",
        "Internet" => "網路工具",
        "Education" => "教育",
        "Operating Systems" => "作業系統",
        "Other" | "" => "其他",
        _ => s,
    }
}

impl Catalog {
    pub fn read(platform: &Path) -> io::Result<Self> {
        Self::read_for(platform, &std::env::current_exe()?)
    }

    fn read_for(platform: &Path, exe: &Path) -> io::Result<Self> {
        if !platform.file_name().is_some_and(is_platform) || !platform.is_dir() {
            return Err(io::Error::other(
                "請將 PortaNest.exe 放入與軟體資料夾並列的 PortaNest 資料夾。",
            ));
        }
        let platform = normal_path(&std::path::absolute(platform)?);
        if reparse(&platform)? {
            return Err(io::Error::other("請直接使用平台目錄，避免連結。"));
        }
        if platform.join("Cargo.toml").is_file() && platform.join(r"src\main.rs").is_file() {
            return Err(io::Error::other(
                "請將 PortaNest.exe 放在軟體庫的 PortaNest 資料夾，避免掃描原始碼目錄。",
            ));
        }
        let root = platform
            .parent()
            .ok_or_else(|| io::Error::other("缺少軟體根目錄"))?;
        let launcher = launcher_in(root, exe)?;
        let menu = Ini::read(&platform.join(MENU), false)?;
        let local = Ini::read(&platform.join(LOCAL), false)?;
        let hide_portable = menu
            .get("displayoptions", "hideportableinappnames")
            .is_some_and(yes);
        let mut apps = Vec::new();
        let mut skipped = 0;
        let mut seen = HashSet::new();
        for item in fs::read_dir(root)? {
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let dir = item.path();
            if is_platform(&item.file_name()) || !dir.is_dir() {
                continue;
            }
            if reparse(&dir).unwrap_or(true) {
                skipped += 1;
                continue;
            }
            let mut add = |start: &Path,
                           mut name: String,
                           cat: &str,
                           version: &str,
                           id: Option<&str>,
                           icon: Option<PathBuf>| {
                let rel = PathBuf::from(item.file_name()).join(start);
                if start
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("PortaNest.exe"))
                    || launcher.as_ref() == Some(&rel)
                {
                    return;
                }
                if checked_exe(&dir, start).is_err() {
                    skipped += 1;
                    return;
                }
                let key = rel.to_string_lossy().to_lowercase();
                if !seen.insert(key.clone()) {
                    return;
                }
                let value = |s| local.get(s, &key).or_else(|| menu.get(s, &key));
                if name.is_empty() {
                    name = start.file_stem().unwrap().to_string_lossy().into_owned()
                }
                if hide_portable && name.ends_with(" Portable") {
                    name.truncate(name.len() - 9)
                }
                apps.push(App {
                    rel,
                    version: version.to_string(),
                    icon,
                    auto_start: menu.get("appsautostart", &key).is_some_and(yes),
                    id: id
                        .filter(|s| {
                            PLUS_IDS.iter().any(|(id, _)| id == s)
                                || !s.is_empty()
                                    && s.bytes()
                                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                        })
                        .map(str::to_owned),
                    name: value(NAME).unwrap_or(&name).to_string(),
                    category: value(CATEGORY).unwrap_or(category(cat)).to_string(),
                    favorite: value(FAVORITE).is_some_and(yes),
                    hidden: value(HIDDEN).is_some_and(yes),
                    runs: value(RUNS).and_then(|s| s.parse().ok()).unwrap_or(0),
                });
            };
            let info = dir.join("App\\AppInfo\\appinfo.ini");
            if info.try_exists().unwrap_or(true) {
                // 套件管理以整個資料夾為單位，不能把正在使用的程式移走。
                if launcher
                    .as_ref()
                    .is_some_and(|p| p.starts_with(item.file_name()))
                {
                    continue;
                }
                let Ok(ini) = Ini::read(&info, true) else {
                    skipped += 1;
                    continue;
                };
                let icons = ini
                    .get("control", "icons")
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(1)
                    .min(256);
                for n in 1..=icons {
                    let suffix = if icons == 1 {
                        String::new()
                    } else {
                        n.to_string()
                    };
                    let start = ini.get("control", &format!("start{suffix}")).or_else(|| {
                        if n == 1 {
                            ini.get("control", "start")
                        } else {
                            None
                        }
                    });
                    let name = ini
                        .get("control", &format!("name{suffix}"))
                        .or_else(|| ini.get("details", "name"))
                        .unwrap_or_default();
                    add(
                        Path::new(start.unwrap_or_default()),
                        name.to_owned(),
                        ini.get("details", "category").unwrap_or_default(),
                        ini.get("version", "displayversion")
                            .or_else(|| ini.get("version", "packageversion"))
                            .unwrap_or_default(),
                        ini.get("details", "appid"),
                        Some(
                            PathBuf::from(item.file_name())
                                .join(format!(r"App\AppInfo\appicon{suffix}.ico")),
                        ),
                    );
                }
            } else {
                let Ok(files) = fs::read_dir(&dir) else {
                    skipped += 1;
                    continue;
                };
                for file in files.flatten() {
                    let name = PathBuf::from(file.file_name());
                    if name
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                        && !file.file_name().eq_ignore_ascii_case("uninstall.exe")
                    {
                        add(&name, String::new(), "", "", None, None);
                    }
                }
            }
        }
        apps.sort_by_cached_key(|app| (!app.favorite, app.name.to_lowercase(), app.rel.clone()));
        Ok(Self {
            platform,
            apps,
            local,
            menu,
            skipped,
        })
    }

    pub fn rows(&self, query: &str, filter: usize, categories: &[String]) -> Vec<usize> {
        let mut rows: Vec<_> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.hidden == (filter == 2)
                    && (filter != 1 || a.favorite)
                    && (filter < 3 || categories.get(filter) == Some(&a.category))
                    && (query.is_empty()
                        || format!("{}\n{}\n{}", a.name, a.category, a.rel.display())
                            .to_lowercase()
                            .contains(query))
            })
            .map(|(i, _)| i)
            .collect();
        // 穩定排序，讓每個分類內的最愛仍然排在最前。
        rows.sort_by_key(|&i| {
            let cat = self.apps[i].category.as_str();
            (cat == "其他", cat)
        });
        rows
    }

    pub fn export_efu(&self, rows: &[usize], dest: &Path) -> io::Result<()> {
        use std::path::Prefix;
        if rows.is_empty() {
            return Err(io::Error::other("目前清單沒有可匯出的軟體。"));
        }
        if !dest.is_absolute()
            || !dest
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("efu"))
            || dest.components().any(|part| match part {
                Component::Prefix(p) => {
                    matches!(p.kind(), Prefix::DeviceNS(_) | Prefix::Verbatim(_))
                }
                Component::Normal(s) => s.to_string_lossy().contains(':'),
                Component::RootDir => false,
                _ => true,
            })
        {
            return Err(io::Error::other("請選擇有效的 .efu 檔案路徑。"));
        }
        let root = self.platform.parent().unwrap();
        let mut out = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        out.write_all(b"Filename,Size,Date Modified,Date Created,Attributes\r\n")?;
        for &index in rows {
            let rel = &self.apps[index].rel;
            let path = checked_exe(root, rel).map_err(|e| {
                io::Error::other(format!("無法讀取 {}，請重新整理清單。\n{e}", rel.display()))
            })?;
            let meta = path.metadata()?;
            let name = path
                .to_str()
                .ok_or_else(|| io::Error::other("無法將啟動檔路徑轉為 UTF-8。"))?;
            write!(
                out,
                "\"{name}\",{},{},{},{}\r\n",
                meta.file_size(),
                meta.last_write_time(),
                meta.creation_time(),
                meta.file_attributes()
            )?;
        }
        out.as_file().sync_all()?;
        out.persist(dest)?;
        Ok(())
    }

    pub fn update(&mut self, app: &App, changes: &[(&str, Option<String>)]) -> io::Result<()> {
        let key = app.rel.to_string_lossy().to_lowercase();
        if key.contains(['=', '\r', '\n'])
            || key.starts_with(';')
            || key.starts_with("-beginbracket-")
        {
            return Err(io::Error::other("檔名無法寫入 INI，請重新命名資料夾。"));
        }
        let mut next = self.local.clone();
        for (section, value) in changes {
            let pairs = next.0.entry(section.to_string()).or_default();
            if let Some(s) = value {
                if s.trim().is_empty() || s.contains(['\r', '\n', '\0']) {
                    return Err(io::Error::other("請填寫名稱與分類，勿使用換行。"));
                }
                pairs.insert(key.clone(), s.trim().to_string());
            } else {
                pairs.remove(&key);
            }
        }
        next.0.retain(|_, v| !v.is_empty());
        if next != self.local {
            next.commit(&self.platform, &self.local)?;
            self.local = next;
        }
        Ok(())
    }

    pub fn launch(&mut self, index: usize) -> io::Result<()> {
        let app = self.apps[index].clone();
        let mut cmd = command(self.platform.parent().unwrap(), &app.rel)?;
        self.environment(&mut cmd);
        cmd.spawn()?;
        let runs = app.runs.saturating_add(1);
        self.update(&app, &[(RUNS, Some(runs.to_string()))])
            .map_err(|e| io::Error::other(format!("已啟動，無法儲存使用次數。\n{e}")))?;
        self.apps[index].runs = runs;
        Ok(())
    }
}

impl App {
    pub fn icon(&self, root: &Path) -> Option<PathBuf> {
        self.icon
            .as_ref()
            .and_then(|path| checked_file(root, path).ok())
            .or_else(|| checked_exe(root, &self.rel).ok())
    }
}

impl Catalog {
    pub fn auto_update(&self) -> bool {
        self.local
            .get("updater", "updateautomatically")
            .or_else(|| self.menu.get("updater", "updateautomatically"))
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
    }

    pub fn startup_errors(&self) -> bool {
        self.menu
            .get("updater", "showstartupmodeerrors")
            .is_some_and(yes)
    }

    pub fn toggle_auto_update(&mut self) -> io::Result<()> {
        let mut next = self.local.clone();
        next.0.entry("updater".into()).or_default().insert(
            "updateautomatically".into(),
            (!self.auto_update()).to_string(),
        );
        next.commit(&self.platform, &self.local)?;
        self.local = next;
        Ok(())
    }

    pub fn window_placement(&self) -> Option<[i32; 6]> {
        let mut fields = self.local.get("window", "placement")?.split(',');
        let mut values = [0; 6];
        for value in &mut values {
            *value = fields.next()?.parse().ok()?;
        }
        fields.next().is_none().then_some(values)
    }

    pub fn save_window_placement(&self, values: [i32; 6]) -> io::Result<()> {
        if self.window_placement() == Some(values) {
            return Ok(());
        }
        let mut next = self.local.clone();
        next.0
            .entry("window".into())
            .or_default()
            .insert("placement".into(), values.map(|v| v.to_string()).join(","));
        next.commit(&self.platform, &self.local)
    }

    pub fn hotkey(&self) -> bool {
        self.menu
            .get("displayoptions", "globalhotkey")
            .is_some_and(|s| s.eq_ignore_ascii_case("CTRL-ALT-SPACE"))
    }

    pub fn environment(&self, cmd: &mut Command) {
        let apps = self.platform.parent().unwrap();
        let root = apps.parent().unwrap_or(apps);
        let documents = root.join("Documents");
        cmd.env("PortableApps.comRoot", root)
            .env("PortableApps.comApps", apps)
            .env("PortableApps.comDocuments", &documents);
        for dir in ["Pictures", "Music", "Videos"] {
            cmd.env(format!("PortableApps.com{dir}"), documents.join(dir));
        }
        if let Ok(info) = Ini::read(&self.platform.join("App\\AppInfo\\appinfo.ini"), true) {
            if let Some(v) = info.get("version", "packageversion") {
                cmd.env("PortableApps.comPlatformVersion", v);
            }
        }
        cmd.env_remove("PortableApps.comDisableSplash");
        if self
            .menu
            .get("displayoptions", "disablesplashscreens")
            .is_some_and(yes)
        {
            cmd.env("PortableApps.comDisableSplash", "true");
        }
        let language = self
            .menu
            .get("displayoptions", "language")
            .unwrap_or_default();
        if language.is_empty()
            || !language
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        {
            return;
        }
        let locale = Ini::read(
            &self
                .platform
                .join("App\\Locale")
                .join(format!("{language}.locale")),
            true,
        )
        .unwrap_or_default();
        let disable = self
            .menu
            .get("localization", "disableapplanguageswitching")
            .is_some_and(yes);
        let traditional = language.eq_ignore_ascii_case("ChineseTraditional");
        for (key, field, fallback) in [
            ("LocaleID", "localeid", "1028"),
            ("LocaleWinName", "localewinname", "LANG_TRADCHINESE"),
            ("LocaleCode2", "localecode2", "zh"),
            ("LocaleCode3", "localecode3", "zho"),
            ("LanguageCode", "languagecode", "zh-tw"),
            ("Localeglibc", "localeglibc", "zh_TW"),
            ("LanguageLCID", "localeid", "1028"),
            ("LanguageCode2", "localecode2", "zh"),
            ("LanguageCode3", "localecode3", "zho"),
            ("LanguageGlibc", "localeglibc", "zh_TW"),
            ("LanguageNSIS", "localewinname", "LANG_TRADCHINESE"),
            ("LanguageName", "name", "Chinese (Traditional)"),
        ] {
            if let Some(v) = locale
                .get("portableapps.comlocaledetails", field)
                .or(traditional.then_some(fallback))
            {
                cmd.env(format!("PortableApps.com{key}_INTERNAL"), v);
                if !disable {
                    cmd.env(format!("PortableApps.com{key}"), v);
                } else {
                    cmd.env_remove(format!("PortableApps.com{key}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_tree(name: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "測試 {name} {}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        let platform = root.join("PortableApps").join("PortableApps.com");
        fs::create_dir_all(platform.join("Data")).unwrap();
        platform
    }

    fn fixture(root: &Path, path: &str, data: impl AsRef<[u8]>) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }

    #[test]
    fn ignores_manager_copies_and_the_renamed_launcher_but_not_sibling_apps() -> io::Result<()> {
        let library = tempfile::tempdir()?;
        let root = library.path();
        let platform = root.join("PortaNest");
        fs::create_dir(&platform)?;
        fixture(root, r"0.1.0\PORTANEST.EXE", "");
        fixture(root, r"0.1.0\改名.exe", "");
        fixture(root, r"0.1.0\其他工具.exe", "");
        fixture(root, r"舊版\PortaNest.exe", "");
        fixture(root, r"舊版\工具.exe", "");
        fixture(
            root,
            r"舊版\App\AppInfo\appinfo.ini",
            "[Details]\nAppID=Example\n[Control]\nIcons=2\nStart1=PortaNest.exe\nStart2=工具.exe",
        );
        let exe = root.join(r"0.1.0\改名.exe");
        let apps = Catalog::read_for(&platform, &exe)?.apps;
        assert_eq!(apps.len(), 2);
        assert!(apps
            .iter()
            .any(|a| a.rel == Path::new(r"0.1.0\其他工具.exe")));
        assert!(apps.iter().any(|a| a.rel == Path::new(r"舊版\工具.exe")));
        fixture(
            root,
            r"0.1.0\App\AppInfo\appinfo.ini",
            "[Details]\nAppID=Fake\n[Control]\nIcons=2\nStart1=改名.exe\nStart2=其他工具.exe",
        );
        let apps = Catalog::read_for(&platform, &exe)?.apps;
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].rel, Path::new(r"舊版\工具.exe"));
        Ok(())
    }

    #[test]
    fn standalone_uses_only_its_own_settings_and_skips_both_platforms() {
        let library = tempfile::tempdir_in("target").unwrap();
        let root = library.path();
        let platform = root.join("PortaNest");
        fixture(&platform, "PortaNest.exe", "");
        assert!(Catalog::read(&platform).unwrap().apps.is_empty());
        fixture(root, r"一般\a.exe", "");
        let original = root.join("PortableApps.com");
        fixture(&original, "menu.exe", "");
        fixture(&original, MENU, "[Updater]\nUpdateAutomatically=True");
        fixture(&platform, MENU, "[AppsRenamed]\n一般\\a.exe=本機名稱");
        let mut c = Catalog::read(&platform).unwrap();
        assert_eq!(c.apps.len(), 1);
        assert_eq!(c.apps[0].name, "本機名稱");
        assert!(!c.auto_update());
        c.toggle_auto_update().unwrap();
        assert!(platform.join(LOCAL).is_file());
        assert!(!original.join(LOCAL).exists());
        assert_eq!(Catalog::read(&original).unwrap().apps.len(), 1);
        fixture(&platform, "Cargo.toml", "");
        fixture(&platform, r"src\main.rs", "");
        assert!(Catalog::read(&platform).is_err());
    }

    #[test]
    fn efu_exports_filtered_launchers_and_keeps_previous_file_on_error() -> io::Result<()> {
        let library = tempfile::tempdir_in("target")?;
        let root = library.path();
        let platform = root.join("PortaNest");
        fixture(&platform, MENU, "[AppsHidden]\n隱藏\\run.exe=true");
        fixture(root, r"甲, 乙\run.exe", "123");
        fixture(root, r"甲, 乙\bin\helper.exe", "");
        fixture(
            root,
            r"套件\App\AppInfo\appinfo.ini",
            "[Control]\nStart=run.exe",
        );
        fixture(root, r"套件\run.exe", "45");
        fixture(root, r"套件\helper.exe", "");
        fixture(root, r"隱藏\run.exe", "");
        fixture(root, r"其他\test.exe", "");
        let c = Catalog::read(&platform)?;
        let shown = c.rows("run", 0, &[]);
        assert_eq!(shown.len(), 2);
        let dest = root.join("繁中 清單.EFU");
        c.export_efu(&shown, &dest)?;
        let mut expected = String::from("Filename,Size,Date Modified,Date Created,Attributes\r\n");
        for (path, size) in [(r"套件\run.exe", 2), (r"甲, 乙\run.exe", 3)] {
            let path = root.join(path);
            let meta = path.metadata()?;
            expected.push_str(&format!(
                "\"{}\",{size},{},{},{}\r\n",
                path.display(),
                meta.last_write_time(),
                meta.creation_time(),
                meta.file_attributes()
            ));
        }
        assert_eq!(fs::read(&dest)?, expected.as_bytes());
        c.export_efu(&c.rows("", 2, &[]), &dest)?;
        let hidden = fs::read_to_string(&dest)?;
        assert_eq!(hidden.lines().count(), 2);
        assert!(hidden.contains(r"隱藏\run.exe"));
        for invalid in ["舊檔.txt", "舊檔.exe:stream.efu", "舊檔.efu:stream.efu"] {
            assert!(c.export_efu(&shown, &root.join(invalid)).is_err());
        }
        assert!(c.export_efu(&[], &dest).is_err());
        fs::remove_file(root.join(r"甲, 乙\run.exe"))?;
        assert!(c.export_efu(&shown, &dest).is_err());
        assert_eq!(fs::read_to_string(dest)?, hidden);
        Ok(())
    }

    #[test]
    fn regular_and_multilauncher_entries_keep_relative_identity() {
        let platform = test_tree("清單");
        let apps = platform.parent().unwrap();
        for file in [
            r"[美術] 範例\Run.EXE",
            r"[美術] 範例\Uninstall.exe",
            r"[美術] 範例\bin\sub.exe",
            r"套件\a.exe",
            r"套件\b.exe",
            r"套件\helper.exe",
            r"PortableApps.com\test.exe",
        ] {
            fixture(apps, file, "");
        }
        fixture(apps,r"套件\App\AppInfo\appinfo.ini","\u{feff}[Details]\nName=原名\nAppID=App_1\nCategory=Office\n[Control]\nIcons=2\nStart1=a.exe\nName1=重名\nName2=重名\nStart2=b.exe");
        let menu="\u{feff}[DisplayOptions]\nGlobalHotKey=Ctrl-Alt-Space\n[AppsAutoStart]\n套件\\b.exe=true\n[AppsRenamed]\r\n-BeginBracket-美術] 範例\\run.exe=新名稱\r\n[AppsHidden]\n套件\\A.exe=TRUE\n[AppsFavorite]\n套件\\b.exe=true\n[TimesRun]\n套件\\b.exe=9\n[AppsRecategorized]\n套件\\b.exe=文書";
        fixture(
            &platform,
            MENU,
            menu.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        let c = Catalog::read(&platform).unwrap();
        assert_eq!(c.apps.len(), 3);
        assert_eq!(c.apps[0].id.as_deref(), Some("App_1"));
        assert_eq!(c.apps[0].category, "文書");
        assert!(c.apps[0].favorite);
        assert!(c.hotkey());
        assert!(c.apps[0].auto_start);
        assert!(c.apps[0].icon(apps).unwrap().ends_with("b.exe"));
        fixture(apps, r"套件\App\AppInfo\appicon2.ico", "");
        assert!(c.apps[0].icon(apps).unwrap().ends_with("appicon2.ico"));
        assert_eq!(c.apps[0].runs, 9);
        assert_eq!(c.apps.iter().filter(|a| a.name == "重名").count(), 2);
        assert!(c.apps.iter().any(|a| a.hidden && a.category == "辦公"));
        assert!(c
            .apps
            .iter()
            .any(|a| a.name == "新名稱" && a.rel == Path::new(r"[美術] 範例\Run.EXE")));
    }

    #[test]
    fn rejects_invalid_starts_and_corrupt_settings() {
        let platform = test_tree("越界");
        let root = platform.parent().unwrap();
        fixture(root, r"其他\test.exe", "");
        fixture(
            root,
            r"套件\App\AppInfo\appinfo.ini",
            "[Control]\nStart=..\\其他\\test.exe",
        );
        let c = Catalog::read(&platform).unwrap();
        assert_eq!(c.apps.len(), 1);
        assert_eq!(c.skipped, 1);
        for bad in [
            "..\\其他\\test.exe",
            "C:\\Windows\\system32\\cmd.exe",
            "a.bat",
            "a.exe /param",
            "x:file.exe",
            "\\\\server\\share\\test.exe",
        ] {
            assert!(command(root, Path::new(bad)).is_err());
        }

        assert!(Catalog::read(root).is_err());
        fixture(&platform, MENU, [0xff, 0xfe, 0x01]);
        assert!(Catalog::read(&platform).is_err());
    }

    #[test]
    fn overlay_preserves_menu_and_detects_concurrent_writes() {
        let platform = test_tree("覆寫");
        fixture(platform.parent().unwrap(), r"[畫圖]\run.exe", "");
        let menu = "[AppsRenamed]\n-BeginBracket-畫圖]\\run.exe=原名\n[未知區段]\n欄位=不動\n";
        fixture(&platform, MENU, menu);
        let mut c = Catalog::read(&platform).unwrap();
        let stale = Catalog::read(&platform).unwrap();
        let app = c.apps[0].clone();
        assert!(c.update(&app, &[(NAME, Some("\n注入".into()))]).is_err());
        c.update(&app, &[(CATEGORY, Some("個人".into()))]).unwrap();
        assert_eq!(fs::read_to_string(platform.join(MENU)).unwrap(), menu);
        assert!(stale.local.commit(&platform, &stale.local).is_err());
        fixture(&platform, MENU, menu.replace("原名", "變更"));
        let mut c = Catalog::read(&platform).unwrap();
        assert_eq!(c.apps[0].category, "個人");
        assert_eq!(c.apps[0].name, "變更");
        c.update(&app, &[(CATEGORY, None)]).unwrap();
        assert_eq!(Catalog::read(&platform).unwrap().apps[0].category, "其他");
        assert!(!platform.join("Data\\PortaNest.ini.tmp").exists());
    }

    #[test]
    fn language_environment_does_not_require_platform_binaries() {
        let platform = test_tree("參數");
        fixture(
            &platform,
            r"App\AppInfo\appinfo.ini",
            "[Version]\nPackageVersion=30.7.0.0",
        );
        fixture(
            &platform,
            r"App\Locale\ChineseTraditional.locale",
            "[PortableApps.comLocaleDetails]\nLanguageCode=zh-tw\nLocaleID=1028",
        );
        let menu="[DisplayOptions]\nLanguage=ChineseTraditional\nDisableSplashScreens=True\nHidePortableInAppNames=True\n[AppDirectory]\nShowFreeware=Education\n[Connection]\nConnectionType=Automatic";
        fixture(&platform, MENU, menu);
        let c = Catalog::read(&platform).unwrap();
        let mut cmd = Command::new("sample.exe");
        c.environment(&mut cmd);
        let env = |name: &str| cmd.get_envs().find(|(k, _)| *k == name).unwrap().1.unwrap();
        assert_eq!(env("PortableApps.comLanguageCode"), "zh-tw");
        assert_eq!(env("PortableApps.comLocaleID_INTERNAL"), "1028");
        assert_eq!(env("PortableApps.comDisableSplash"), "true");
        assert_eq!(env("PortableApps.comPlatformVersion"), "30.7.0.0");
        assert_eq!(env("PortableApps.comApps"), platform.parent().unwrap());
        assert_eq!(
            env("PortableApps.comRoot"),
            platform.parent().unwrap().parent().unwrap()
        );
        fixture(
            &platform,
            MENU,
            format!("{menu}\n[Localization]\nDisableAppLanguageSwitching=true"),
        );
        let mut cmd = Command::new("sample.exe");
        Catalog::read(&platform).unwrap().environment(&mut cmd);
        assert!(cmd
            .get_envs()
            .any(|(k, v)| k == "PortableApps.comLanguageCode" && v.is_none()));
        assert!(cmd
            .get_envs()
            .any(|(k, v)| k == "PortableApps.comLanguageCode_INTERNAL" && v.unwrap() == "zh-tw"));
    }

    #[test]
    fn window_placement_preserves_other_settings_and_rejects_conflicts() {
        let platform = test_tree("視窗位置");
        let menu = "[Window]\nPlacement=1,2,800,600,96,0";
        fixture(&platform, MENU, menu);
        let c = Catalog::read(&platform).unwrap();
        assert_eq!(c.window_placement(), None);
        fixture(&platform, LOCAL, "[Updater]\nUpdateAutomatically=True\n[Window]\nOther=保留\nPlacement=2147483648,2,800,600,96,0");
        let values = [-1200, 44, 910, 680, 96, 1];
        assert!(c.save_window_placement(values).is_err());
        let c = Catalog::read(&platform).unwrap();
        assert_eq!(c.window_placement(), None);
        c.save_window_placement(values).unwrap();
        let c = Catalog::read(&platform).unwrap();
        assert_eq!(c.window_placement(), Some(values));
        assert_eq!(c.local.get("window", "other"), Some("保留"));
        assert!(c.auto_update());
        assert_eq!(fs::read_to_string(platform.join(MENU)).unwrap(), menu);
    }

    #[test]
    fn automatic_checks_are_explicit_and_overridable() {
        let platform = test_tree("啟動更新");
        assert!(!Catalog::read(&platform).unwrap().auto_update());
        for value in ["False", "hourly", "daily", "1"] {
            fixture(
                &platform,
                MENU,
                format!("[Updater]\nUpdateAutomatically={value}"),
            );
            assert!(!Catalog::read(&platform).unwrap().auto_update());
        }
        let original = "[Updater]\nUpdateAutomatically=True\nShowStartupModeErrors=False";
        fixture(&platform, MENU, original);
        let mut c = Catalog::read(&platform).unwrap();
        assert!(c.auto_update());
        assert!(!c.startup_errors());
        c.toggle_auto_update().unwrap();
        assert!(!Catalog::read(&platform).unwrap().auto_update());
        assert_eq!(fs::read_to_string(platform.join(MENU)).unwrap(), original);
        c.toggle_auto_update().unwrap();
        fixture(
            &platform,
            MENU,
            "[Updater]\nUpdateAutomatically=False\nShowStartupModeErrors=True",
        );
        let c = Catalog::read(&platform).unwrap();
        assert!(c.auto_update());
        assert!(c.startup_errors());
    }

    #[test]
    fn groups_preserve_favorites_versions_and_identity_after_filtering() {
        let platform = test_tree("分類");
        let root = platform.parent().unwrap();
        for dir in ["Alpha", "Bravo", "Charlie", "Delta", "Echo"] {
            fixture(root, &format!(r"{dir}\main.exe"), "");
            fixture(root,&format!(r"{dir}\App\AppInfo\appinfo.ini"),format!("[Details]\nName={dir}\nCategory=Office\n[Version]\nDisplayVersion=1.2\nPackageVersion=1.2.0.0\n[Control]\nStart=main.exe"));
        }
        fixture(&platform,MENU,"[AppsRecategorized]\nBravo\\main.exe=AAA\nEcho\\main.exe=AAA\n[AppsFavorite]\nDelta\\main.exe=true\n[AppsHidden]\nEcho\\main.exe=true\n[AppsRenamed]\nCharlie\\main.exe=Alpha");
        let c = Catalog::read(&platform).unwrap();
        let categories = vec![
            "全部軟體".into(),
            "我的最愛".into(),
            "已隱藏".into(),
            "辦公".into(),
        ];
        let names = |query: &str, filter| {
            c.rows(query, filter, &categories)
                .iter()
                .map(|&i| c.apps[i].rel.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("", 0),
            [
                r"Bravo\main.exe",
                r"Delta\main.exe",
                r"Alpha\main.exe",
                r"Charlie\main.exe"
            ]
        );
        assert_eq!(names("alpha", 3), [r"Alpha\main.exe", r"Charlie\main.exe"]);
        assert_eq!(names("", 1), [r"Delta\main.exe"]);
        assert_eq!(names("", 2), [r"Echo\main.exe"]);
        assert_eq!(names("aaa", 0), [r"Bravo\main.exe"]);
        assert!(c.apps.iter().all(|a| a.version == "1.2"));
    }
    #[test]
    fn traditional_chinese_without_locale_files() {
        let platform = test_tree("繁中");
        for disabled in [false, true] {
            fixture(&platform,MENU,format!("[DisplayOptions]\nLanguage=ChineseTraditional\n[Localization]\nDisableAppLanguageSwitching={disabled}"));
            let mut cmd = Command::new("sample.exe");
            Catalog::read(&platform).unwrap().environment(&mut cmd);
            for (key, value) in [
                ("LocaleID", "1028"),
                ("LocaleWinName", "LANG_TRADCHINESE"),
                ("LocaleCode2", "zh"),
                ("LocaleCode3", "zho"),
                ("LanguageCode", "zh-tw"),
                ("Localeglibc", "zh_TW"),
                ("LanguageName", "Chinese (Traditional)"),
            ] {
                let key = format!("PortableApps.com{key}");
                let env = |k: &str| cmd.get_envs().find(|(name, _)| *name == k).unwrap().1;
                assert_eq!(
                    env(&format!("{key}_INTERNAL")),
                    Some(std::ffi::OsStr::new(value))
                );
                assert_eq!(
                    env(&key),
                    (!disabled).then_some(std::ffi::OsStr::new(value))
                );
            }
        }
    }

    #[test]
    fn empty_library_no_vendor_files_required() {
        let root = test_tree("空目錄");
        let bare = root
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(r"新資料夾\PortableApps.com");
        fs::create_dir_all(&bare).unwrap();
        let mut catalog = Catalog::read(&bare).unwrap();
        assert!(catalog.apps.is_empty());
        assert!(!catalog.auto_update());
        assert_eq!(fs::read_dir(&bare).unwrap().count(), 0);
        catalog.toggle_auto_update().unwrap();
        assert!(bare.join(LOCAL).is_file());
        assert!(!bare.join(MENU).exists());
    }

    #[test]
    fn verbatim_paths_are_not_exported() {
        assert_eq!(
            normal_path(Path::new(r"\\?\C:\測試\PortableApps")),
            Path::new(r"C:\測試\PortableApps")
        );
        assert_eq!(
            normal_path(Path::new(r"\\?\UNC\host\share\PortableApps")),
            Path::new(r"\\host\share\PortableApps")
        );
    }
}
