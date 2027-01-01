use super::{Package, Value, ZipSource, DIRECTORY};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

pub(super) struct Vendor {
    pub page: &'static str,
    pub category: &'static str,
    name: &'static str,
    start: &'static str,
    url: &'static str,
}

// 只在 x64 平台將已核對的獨立版本對應到相同軟體的官網入口。
pub(super) fn lookup(id: &str) -> Option<Vendor> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let (page, start, url) = match id {
        "everything" => ("EverythingPortable", "Everything.exe", "https://www.voidtools.com/Everything-{v}.x64.zip"),
        "cpu-z" => ("CPU-ZPortable", "cpuz_x64.exe", "https://download.cpuid.com/cpu-z/cpu-z_{v}-en.zip"),
        "q-dir" => ("Q-DirPortable", r"Q-Dir\Q-Dir_x64.exe", "https://www.softwareok.com/Download/Q-Dir_Portable_x64.zip"),
        "paint.net" => ("PaintDotNetPortable", "PaintDotNet.exe", "https://github.com/paintdotnet/release/releases/download/v{v}/paint.net.{v}.portable.x64.zip"),
        "pdf-xchange-editor" => ("PDF-XChangeEditorPortable", "PXCEditor.exe", "https://www.pdf-xchange.com/downloads/PXCEditor{major}_Portable_x64.zip?version={v}"),
        "wiztree" => ("WizTreePortable", "WizTree64.exe", "https://www.diskanalyzer.com/files/wiztree_{underscores}_portable.zip"),
        "wizfile" => ("WizFilePortable", "WizFile64.exe", "https://antibody-software.com/files/wizfile_{underscores}_portable.zip"),
        "picpick" => ("PicPickPortable", "picpick.exe", "https://download.picpick.net/{v}/picpick_portable.zip"),
        "treesize-free" => ("TreeSizeFreePortable", "TreeSizeFree.exe", "https://downloads.jam-software.de/treesize_free/TreeSizeFree-Portable.zip"),
        "revouninstaller" => ("RevoUninstallerPortable", r"RevoUninstaller_Portable\RevoUPort.exe", "https://download.revouninstaller.com/download/RevoUninstaller_Portable.zip"),
        "teamviewer" => ("TeamViewerPortable", "TeamViewer.exe", "https://download.teamviewer.com/download/version_{major}x/TeamViewerPortable.zip"),
        "babelpad" => ("BabelPadPortable", "BabelPad.exe", "https://www.babelstone.co.uk/Software/Download/BabelPad.zip"),
        "babelmap" => ("BabelMapPortable", "BabelMap.exe", "https://www.babelstone.co.uk/Software/Download/BabelMap.zip"),
        "hwmonitor" => ("HWMonitorPortable", "hwmonitor_x64.exe", "https://download.cpuid.com/hwmonitor/hwmonitor_{v}.zip"),
        "dont-sleep" => ("DontSleepPortable", "DontSleep_x64.exe", "https://www.softwareok.com/Download/DontSleep_x64.zip"),
        "innounpacker" => ("InnoUnpackerPortable", "InnoUnpack.exe", "https://www.rathlev-home.de/tools/download/innounpacker.zip"),
        "resource-hacker" => ("ResourceHackerPortable", "ResourceHacker.exe", "https://www.angusj.com/resourcehacker/resource_hacker.zip"),
        "xmplay" => ("XMPlayPortable", "xmplay.exe", "https://www.un4seen.com/files/xmplay{digits}.zip"),
        "xnviewmp" => ("XnViewMPPortable", r"XnViewMP\xnviewmp.exe", "https://download.xnview.com/versions/XnView_MP/XnView_MP-{v}-win-x64.zip"),
        "xnview" => ("XnViewPortable", r"XnView\xnview.exe", "https://download.xnview.com/versions/XnView_Classic/XnView_Classic-{v}-win-full.zip"),
        "aimp" => ("AIMPPortable", r"AIMP\AIMP.exe", "https://www.aimp.ru/?do=download.file&id=31#/dl.zip"),
        "renamer" => ("ReNamerPortable", "ReNamer.exe", "https://www.den4b.com/download/renamer/portable/{v}?token=scoop#/dl.zip"),
        "hwinfo" => ("HWiNFOPortable", "HWiNFO64.exe", "https://www.sac.sk/download/utildiag/hwi_{digits}.zip"),
        "speedyfox" => ("SpeedyFoxPortable", "speedyfox.exe", "https://www.crystalidea.com/downloads/speedyfox.exe"),
        "tinytask" => ("TinyTaskPortable", "TinyTask.exe", "https://raw.githubusercontent.com/ScoopInstaller/Binary/master/tinytask/tinytask_{digits}.exe#/TinyTask.exe"),
        "pci-z" => ("PCI-ZPortable", "PCI-Z.exe", "https://www.pci-z.com/current/x64/PCI-Z.exe"),
        "snaptimer" => ("SnapTimerPortable", r"SnapTimer\SnapTimer.exe", "https://cdn.hersam.com/software/snaptimer/SnapTimer.zip"),
        "balabolka" => ("BalabolkaPortable", r"Balabolka\balabolka.exe", "http://balabolka.site/balabolka_portable.zip"),
        "gpu-z" => ("GPU-ZPortable", "GPU-Z.exe", "http://us2-dl.techpowerup.com/files/GPU-Z.{v}.exe#/GPU-Z.exe"),
        // 這些來源的格式、檔名和路徑由 packed::source 一併核對。
        _ => (super::packed::page(id)?, "", ""),
    };
    let mut fields = DIRECTORY
        .lines()
        .find(|line| line.split_once('\t').is_some_and(|(id, _)| id == page))?
        .split('\t');
    let name = fields.nth(1)?.strip_suffix(" Portable")?;
    Some(Vendor {
        page,
        name,
        category: fields.next()?,
        start,
        url,
    })
}

// PCI-Z 在主版號後標示 PCI ID 日期，PotPlayer 則以日期開頭。
fn dated_version(id: &str, s: &str) -> Option<(Vec<u64>, Vec<u64>)> {
    let (first, last) = s.split_once('-')?;
    if ![first, last]
        .iter()
        .all(|v| v.bytes().all(|c| c.is_ascii_digit() || c == b'.'))
    {
        return None;
    }
    match id {
        "PortaNest.pci-z"
            if last.split('.').map(str::len).eq([4, 2, 2])
                && (2..=5).contains(&first.split('.').count()) => {}
        "PortaNest.potplayer"
            if first.len() == 6 && !first.contains('.') && last.split('.').count() == 4 => {}
        _ => return None,
    }
    Some((
        super::version_parts(first)?.0,
        super::version_parts(last)?.0,
    ))
}

pub(super) fn newer(id: &str, a: &str, b: &str) -> bool {
    if matches!(id, "PortaNest.pci-z" | "PortaNest.potplayer") {
        matches!((dated_version(id,a),dated_version(id,b)), (Some(x),Some(y)) if x>y)
    } else {
        super::newer(a, b)
    }
}

// SHA-1 字串只辨識已核對的清單項目，下載內容一律驗證 SHA-256。
fn pin(page: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match page {
        "PCI-ZPortable" => Some((
            "2.0-2017.07.01",
            "sha1:b7f3084e77c5629e84d660f0e4f9021374be4c3b",
            "bc50e54e04b6f2832f4c3014af4cce3f85f5d518d57f8143ea8532882d34fb15",
        )),
        "SnapTimerPortable" => Some((
            "0.1",
            "sha1:7131f4c79038b8059f8ef16601077f075cfad2dc",
            "227df1414eefda1d98249d6e96465266a9b6517e29808e0eb57f3eca8875d23b",
        )),
        _ => None,
    }
}

impl Vendor {
    fn url(&self, version: &str) -> Option<String> {
        let digits = |n: &str| (1..=9).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit());
        let version = if self.page == "HWiNFOPortable" {
            let (release, build) = version.split_once('-')?;
            if !digits(build) || release.split('.').count() != 2 {
                return None;
            }
            release
        } else if self.page == "PCI-ZPortable" {
            dated_version("PortaNest.pci-z", version)?;
            version.split_once('-')?.0
        } else {
            version
        };
        if !(2..=5).contains(&version.split('.').count()) || !version.split('.').all(digits) {
            return None;
        }
        Some(
            self.url
                .replace("{v}", version)
                .replace("{major}", version.split_once('.')?.0)
                .replace("{digits}", &version.replace('.', ""))
                .replace("{underscores}", &version.replace('.', "_")),
        )
    }

    // 舊 HTTP 字串只核對清單，下載一律使用固定的 HTTPS 來源。
    fn download_url<'a>(&self, listed: &'a str) -> &'a str {
        match self.page {
            "BalabolkaPortable" => "https://www.cross-plus-a.com/balabolka_portable.zip",
            "GPU-ZPortable" => super::gpu::URL,
            _ => listed.split('#').next().unwrap(),
        }
    }

    fn fields(&self, j: &Value) -> bool {
        let arch = match self.page {
            "AIMPPortable" | "HWiNFOPortable" | "PCI-ZPortable" => true,
            "ReNamerPortable" | "SpeedyFoxPortable" | "TinyTaskPortable" | "SnapTimerPortable"
            | "BalabolkaPortable" | "GPU-ZPortable" => false,
            _ => return true,
        };
        if arch != j.get("architecture").is_some() {
            return false;
        }
        let known = |k: &str| match k {
            "homepage" | "version" | "description" | "license" | "bin" | "checkver"
            | "autoupdate" => true,
            "architecture" => arch,
            "pre_install" => matches!(
                self.page,
                "ReNamerPortable" | "TinyTaskPortable" | "SnapTimerPortable"
            ),
            "post_install" => matches!(self.page, "AIMPPortable" | "BalabolkaPortable"),
            "extract_dir" => matches!(
                self.page,
                "AIMPPortable" | "SnapTimerPortable" | "BalabolkaPortable"
            ),
            "persist" => matches!(
                self.page,
                "AIMPPortable"
                    | "ReNamerPortable"
                    | "TinyTaskPortable"
                    | "SnapTimerPortable"
                    | "BalabolkaPortable"
            ),
            "shortcuts" => self.page != "HWiNFOPortable",
            "url" | "hash" => !matches!(self.page, "AIMPPortable" | "PCI-ZPortable"),
            "installer" | "uninstaller" => {
                (self.page == "HWiNFOPortable"
                    || (self.page == "BalabolkaPortable" && k == "uninstaller"))
                    && j[k]
                        .as_object()
                        .is_some_and(|m| m.len() == 1 && m.contains_key("script"))
            }
            "pre_uninstall" => self.page == "HWiNFOPortable",
            _ => false,
        };
        if !j.as_object().is_some_and(|m| m.keys().all(|k| known(k))) {
            return false;
        }
        !arch
            || (j["architecture"].as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "64bit" | "32bit" | "arm64"))
            }) && j["architecture"]["64bit"].as_object().is_some_and(|m| {
                m.keys().all(|k| match self.page {
                    "AIMPPortable" | "PCI-ZPortable" => matches!(k.as_str(), "url" | "hash"),
                    _ => matches!(k.as_str(), "pre_install" | "bin" | "shortcuts"),
                })
            }))
    }

    // 不讀取或執行 Scoop 腳本，不套用 persist、登錄檔、捷徑指令或環境變數。
    pub(super) fn source(&self, j: &Value) -> Option<(String, String, ZipSource)> {
        let d = match j.get("architecture") {
            Some(a) => a.get("64bit")?,
            None => j,
        };
        if self.start.is_empty()
            || !d.is_object()
            || !self.fields(j)
            || [j, d].iter().any(|m| {
                (self.page != "HWiNFOPortable" && m.get("installer").is_some())
                    || ["depends", "env_set", "env_add_path", "extract_to"]
                        .iter()
                        .any(|k| m.get(*k).is_some())
            })
        {
            return None;
        }
        let field = |key: &str| d.get(key).unwrap_or(&j[key]);
        let version = j["version"].as_str()?;
        let url = self.url(version)?;
        let mut hash = field("hash").as_str()?;
        if let Some((fixed, legacy, strong)) = pin(self.page) {
            let listed = hash.strip_prefix("sha256:").unwrap_or(hash);
            if fixed == version && (hash == legacy || listed.eq_ignore_ascii_case(strong)) {
                hash = strong;
            } else if !newer(
                if self.page == "PCI-ZPortable" {
                    "PortaNest.pci-z"
                } else {
                    "PortaNest.snaptimer"
                },
                version,
                fixed,
            ) {
                return None;
            } else {
                hash = listed;
            }
        }
        let (folder, exe) = self
            .start
            .rsplit_once('\\')
            .map_or((None, self.start), |(dir, exe)| (Some(dir), exe));
        let shortcut = match field("shortcuts").as_array()?.as_slice() {
            [main, converter, editor]
                if self.page == "AIMPPortable"
                    && *converter == serde_json::json!(["AIMPac.exe", "AIMP Audio Converter"])
                    && *editor
                        == serde_json::json!(["AIMPate.exe", "AIMP Advanced Tag Editor"]) =>
            {
                main
            }
            [main] if self.page != "AIMPPortable" => main,
            _ => return None,
        };
        let shortcut_name = if self.page == "XnViewMPPortable" {
            "XnViewMP"
        } else {
            self.name
        };
        if field("url").as_str()? != url
            || hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || *field("extract_dir") != Value::from(folder)
            || shortcut.as_array()?.len() != 2
            || shortcut[0].as_str()? != exe
            || shortcut[1].as_str()? != shortcut_name
        {
            return None;
        }
        Some((
            self.name.into(),
            self.download_url(&url).into(),
            ZipSource {
                hash: hash.into(),
                start: Path::new(r"App\Program").join(self.start),
                page: Some(self.page),
            },
        ))
    }

    pub(super) fn weak_notice(
        &self,
        id: &str,
        j: &Value,
        installed: Option<&str>,
    ) -> Option<Package> {
        let attribute = self.page == "AttributeChangerPortable";
        let fixed = if attribute {
            "11.51"
        } else {
            pin(self.page)?.0
        };
        let version = j["version"].as_str()?;
        self.url(version)?;
        let hash = if self.page == "PCI-ZPortable" {
            &j["architecture"]["64bit"]["hash"]
        } else {
            &j["hash"]
        };
        if (!attribute && !hash.as_str()?.starts_with("sha1:"))
            || !newer(id, version, installed.unwrap_or(fixed))
            || !newer(id, version, fixed)
        {
            return None;
        }
        let line = DIRECTORY
            .lines()
            .find(|l| l.split_once('\t').is_some_and(|(k, _)| k == self.page))?;
        let mut page = super::directory_page(line)?;
        page.name = if attribute {
            format!("{}（請查官網）", self.name)
        } else {
            format!("{}（缺 SHA-256）", self.name)
        };
        page.url = if attribute {
            "https://www.petges.lu/download/"
        } else if self.page == "PCI-ZPortable" {
            "https://www.pci-z.com/"
        } else {
            "https://dan.hersam.com/software/snaptimer/index.php"
        }
        .into();
        page.version = version.into();
        page.installed = installed.map(str::to_owned);
        page.update = installed.is_some();
        Some(page)
    }
}

pub(super) fn snap_settings(folder: &Path, old: Option<&Path>) -> io::Result<()> {
    let path = Path::new(r"SnapTimer\SnapTimer.ini");
    let mut out = File::create_new(folder.join(path))?;
    if let Some(root) = old {
        match super::checked_file(root, path) {
            Ok(file) => {
                io::copy(&mut File::open(file)?, &mut out)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn balabolka_settings(folder: &Path, old: &Path) -> io::Result<()> {
    for name in ["balabolka.dat", "balabolka.pcfg", "balabolka.echo"] {
        let path = Path::new("Balabolka").join(name);
        match super::checked_file(old, &path) {
            Ok(file) => {
                fs::copy(file, folder.join(path))?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn checked_exe(p: &Package) -> io::Result<Vendor> {
    let invalid = || io::Error::other("單檔程式的來源或啟動檔不符");
    if !p.is_single_exe() {
        return Err(invalid());
    }
    let rule = lookup(p.id.strip_prefix("PortaNest.").ok_or_else(invalid)?).ok_or_else(invalid)?;
    let source = p.source.as_ref().ok_or_else(invalid)?;
    let url = rule.url(&p.version).ok_or_else(invalid)?;
    if p.url != rule.download_url(&url)
        || p.name != rule.name
        || source.page != Some(rule.page)
        || source.start != Path::new(r"App\Program").join(rule.start)
    {
        return Err(invalid());
    }
    Ok(rule)
}

pub(super) fn check_pe(input: &mut File, x64: bool) -> io::Result<()> {
    let (machine, optional, magic) = if x64 {
        (0x8664, 240, 0x20b)
    } else {
        (0x14c, 224, 0x10b)
    };
    let invalid = || io::Error::other("無效的單檔 PE 程式");
    let length = input.metadata()?.len();
    let mut dos = [0; 64];
    input.read_exact(&mut dos)?;
    let offset = u32::from_le_bytes(dos[60..].try_into().unwrap()) as u64;
    if !dos.starts_with(b"MZ") || offset < 64 || offset + 248 > length || length > 32 * 1024 * 1024
    {
        return Err(invalid());
    }
    input.seek(SeekFrom::Start(offset))?;
    let mut header = [0; 26];
    input.read_exact(&mut header)?;
    let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    if !header.starts_with(b"PE\0\0")
        || word(4) != machine
        || !(1..=96).contains(&word(6))
        || word(20) != optional
        || word(22) & 0x2002 != 2
        || word(24) != magic
        || offset + 24 + u64::from(optional) + 40 * u64::from(word(6)) > length
    {
        return Err(invalid());
    }
    input.rewind()
}

pub(super) fn save_exe(p: &Package, mut input: File, folder: &Path) -> io::Result<()> {
    let rule = checked_exe(p)?;
    check_pe(&mut input, rule.page == "PCI-ZPortable")?;
    fs::create_dir_all(folder)?;
    io::copy(&mut input, &mut File::create_new(folder.join(rule.start))?)?;
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn pinned_versions_require_a_strong_digest_to_upgrade() {
    use serde_json::json;
    for (id, next) in [("pci-z", "2.0-2017.08.01"), ("snaptimer", "0.2")] {
        let rule = lookup(id).unwrap();
        let app = format!("PortaNest.{id}");
        let (fixed, legacy, strong) = pin(rule.page).unwrap();
        let mut j = if id == "pci-z" {
            json!({"version":fixed,"architecture":{"64bit":{"url":rule.url,"hash":legacy}},
                "shortcuts":[["PCI-Z.exe","PCI-Z"]]})
        } else {
            json!({"version":fixed,"url":rule.url,"hash":legacy,"extract_dir":"SnapTimer",
                "shortcuts":[["SnapTimer.exe","SnapTimer"]]})
        };
        let field = if id == "pci-z" {
            "/architecture/64bit/hash"
        } else {
            "/hash"
        };
        assert_eq!(rule.source(&j).unwrap().2.hash, strong);
        *j.pointer_mut(field).unwrap() = json!("b".repeat(64));
        assert!(rule.source(&j).is_none());
        *j.pointer_mut(field).unwrap() = json!(legacy);
        j["version"] = json!(next);
        assert!(rule.source(&j).is_none());
        let notice = rule.weak_notice(&app, &j, Some(fixed)).unwrap();
        assert!(notice.update && notice.upstream && !notice.is_zip());
        assert!(rule.weak_notice(&app, &j, Some(next)).is_none());
        *j.pointer_mut(field).unwrap() = json!("c".repeat(64));
        assert_eq!(rule.source(&j).unwrap().2.hash, "c".repeat(64));
    }
    let id = "PortaNest.potplayer";
    assert!(newer(id, "261021-1.7.23159.0", "261021-1.7.9999.0"));
    assert!(!newer(id, "261021-1.7.23159.0", "261022-1.7.9999.0"));
    assert!(!newer(id, "261021-1.7.23159.0", "invalid"));
}

#[test]
fn snaptimer_settings_are_created_or_preserved() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let old = temp.path().join("old");
    let new = temp.path().join("new");
    for dir in [&old, &new] {
        fs::create_dir_all(dir.join("SnapTimer"))?;
    }
    let path = Path::new(r"SnapTimer\SnapTimer.ini");
    snap_settings(&old, None)?;
    assert_eq!(fs::metadata(old.join(path))?.len(), 0);
    fs::write(old.join(path), b"[Settings]\r\nTime=5\r\n")?;
    snap_settings(&new, Some(&old))?;
    assert_eq!(fs::read(old.join(path))?, fs::read(new.join(path))?);
    assert!(snap_settings(&new, None).is_err());
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn legacy_urls_only_map_to_the_exact_https_source() -> io::Result<()> {
    for (id, version, expected) in [
        (
            "balabolka",
            "2.15.0.926",
            "https://www.cross-plus-a.com/balabolka_portable.zip",
        ),
        ("gpu-z", "2.72.0", super::gpu::URL),
    ] {
        let rule = lookup(id).unwrap();
        let (dir, exe) = rule
            .start
            .rsplit_once('\\')
            .map_or((None, rule.start), |(d, e)| (Some(d), e));
        let mut j = serde_json::json!({
            "version":version,"hash":"d".repeat(64),"url":rule.url(version),
            "extract_dir":dir,"shortcuts":[[exe,rule.name]]
        });
        if dir.is_none() {
            j.as_object_mut().unwrap().remove("extract_dir");
        }
        assert_eq!(rule.source(&j).unwrap().1, expected);
        j["url"] = Value::from("http://invalid.example/file.zip");
        assert!(rule.source(&j).is_none());
    }
    let temp = tempfile::tempdir()?;
    let old = temp.path().join("old");
    let new = temp.path().join("new");
    for dir in [&old, &new] {
        fs::create_dir_all(dir.join("Balabolka"))?;
    }
    fs::write(old.join(r"Balabolka\balabolka.echo"), b"test")?;
    fs::write(new.join(r"Balabolka\balabolka.echo"), b"default")?;
    balabolka_settings(&new, &old)?;
    assert_eq!(fs::read(new.join(r"Balabolka\balabolka.echo"))?, b"test");
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn exact_vendor_fields_and_build_numbers() {
    use serde_json::json;
    let rule = lookup("hwinfo").unwrap();
    let mut j = json!({
        "version":"8.70-6150","url":"https://www.sac.sk/download/utildiag/hwi_870.zip",
        "hash":"b".repeat(64),"architecture":{"64bit":{"shortcuts":[["HWiNFO64.exe","HWiNFO"]]}},
        "installer":{"script":"不執行"}
    });
    assert!(rule.source(&j).is_some());
    assert!(super::newer("8.70-6150", "8.70-6149"));
    assert!(!super::newer("8.70-6150", "8.71-1"));
    for v in ["8.70", "8.70-1-2", "8.70-beta", "8.71-6150"] {
        j["version"] = json!(v);
        assert!(rule.source(&j).is_none());
    }
    j["version"] = json!("8.70-6150");
    j["installer"]["file"] = json!("unknown.exe");
    assert!(rule.source(&j).is_none());
    let rule = lookup("aimp").unwrap();
    let mut j = json!({
        "version":"5.40.2732","extract_dir":"AIMP",
        "architecture":{"64bit":{"url":"https://www.aimp.ru/?do=download.file&id=31#/dl.zip","hash":"b".repeat(64)}},
        "shortcuts":[["AIMP.exe","AIMP"],["AIMPac.exe","AIMP Audio Converter"],["AIMPate.exe","AIMP Advanced Tag Editor"]]
    });
    let (_, url, source) = rule.source(&j).unwrap();
    assert_eq!(url, "https://www.aimp.ru/?do=download.file&id=31");
    assert_eq!(source.start, Path::new(r"App\Program\AIMP\AIMP.exe"));
    j["shortcuts"][1][0] = json!("new.exe");
    assert!(rule.source(&j).is_none());
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn single_exe_requires_exact_manifest_and_pe() -> io::Result<()> {
    use serde_json::json;
    use std::io::Write;
    let rule = lookup("tinytask").unwrap();
    let mut manifest = json!({
        "version":"1.77", "hash":"a".repeat(64), "shortcuts":[["TinyTask.exe","TinyTask"]],
        "url":"https://raw.githubusercontent.com/ScoopInstaller/Binary/master/tinytask/tinytask_177.exe#/TinyTask.exe"
    });
    let (_, url, _) = rule.source(&manifest).unwrap();
    assert!(url.ends_with("/tinytask_177.exe"));
    assert!(super::source(&manifest).is_none());
    manifest["unexpected"] = json!({});
    assert!(rule.source(&manifest).is_none());
    let mut file = tempfile::tempfile()?;
    let mut data = [0; 512];
    data[..2].copy_from_slice(b"MZ");
    data[60] = 64;
    data[64..72].copy_from_slice(b"PE\0\0\x4c\x01\x01\0");
    data[84..90].copy_from_slice(b"\xe0\0\x02\x01\x0b\x01");
    file.write_all(&data)?;
    file.rewind()?;
    check_pe(&mut file, false)?;
    data[87] = 0x20;
    file.write_all(&data)?;
    file.rewind()?;
    assert!(check_pe(&mut file, false).is_err());
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn vendor_xmplay_and_xnviewmp_match_exact_fields() {
    use serde_json::json;
    let xm = lookup("xmplay").unwrap();
    let mut file = json!({
        "version":"4.2", "hash":"5".repeat(64), "shortcuts":[["xmplay.exe","XMPlay"]],
        "url":"https://www.un4seen.com/files/xmplay42.zip"
    });
    assert!(xm.source(&file).is_some());
    file["version"] = json!("4.3");
    assert!(xm.source(&file).is_none());
    let mp = lookup("xnviewmp").unwrap();
    let mut file = json!({
        "version":"1.12.4", "hash":"5".repeat(64), "extract_dir":"XnViewMP",
        "shortcuts":[["xnviewmp.exe","XnViewMP"]],
        "url":"https://download.xnview.com/versions/XnView_MP/XnView_MP-1.12.4-win-x64.zip"
    });
    assert_eq!(mp.source(&file).unwrap().0, "XnView MP");
    file["shortcuts"][0][1] = json!("XnView MP");
    assert!(mp.source(&file).is_none());
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn vendor_rejects_unexpected_urls_paths_arguments_and_dependencies() {
    use serde_json::json;
    let rule = lookup("q-dir").unwrap();
    let good = json!({
        "version":"12.93", "hash":"5".repeat(64), "extract_dir":"Q-Dir",
        "url":"https://www.softwareok.com/Download/Q-Dir_Portable_x64.zip",
        "shortcuts":[["Q-Dir_x64.exe","Q-Dir"]], "persist":["settings.ini"],
        "pre_install":"完全忽略", "post_install":"完全忽略"
    });
    let (_, _, source) = rule.source(&good).unwrap();
    assert_eq!(source.start, Path::new(r"App\Program\Q-Dir\Q-Dir_x64.exe"));
    for (key, value) in [
        (
            "url",
            json!("https://www.softwareok.com.invalid/Download/Q-Dir_Portable_x64.zip"),
        ),
        (
            "url",
            json!("https://www.softwareok.com/Download/other.zip"),
        ),
        (
            "url",
            json!("http://www.softwareok.com/Download/Q-Dir_Portable_x64.zip"),
        ),
        ("version", json!("../other")),
        ("hash", json!("x".repeat(64))),
        ("hash", json!("0".repeat(63))),
        ("extract_dir", json!("..")),
        ("shortcuts", json!([["Q-Dir_x64.exe", "Q-Dir", "--args"]])),
        ("shortcuts", json!([["other.exe", "Q-Dir"]])),
        ("shortcuts", json!([["Q-Dir_x64.exe", "其他"]])),
        ("depends", json!("helper")),
        ("architecture", json!({"32bit": {}})),
        ("installer", json!({"script": "忽略"})),
    ] {
        let mut invalid = good.clone();
        invalid[key] = value;
        assert!(rule.source(&invalid).is_none(), "{key}");
    }
    assert!(lookup("unknown").is_none());
}
