use super::{
    current, directory_page, download, newer, safe_path, Installed, Package, ZipSource, DIRECTORY,
    STANDALONE,
};
use crate::catalog::checked_file;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek},
    path::Path,
    time::{Duration, Instant},
};
use zip::ZipArchive;

struct Rule {
    page: &'static str,
    version: &'static str,
    size: u64,
    start: &'static str,
    site: &'static str,
    href: &'static str,
    url: &'static str,
    hash: &'static str,
}

// 只允許已核對原作者下載檔的完整 SHA-256。網頁只用於核對版本，絕不動態取出下載網址。
const ZSOFT: &str = "ZSoftUninstallerPortable";
const RULES: &[Rule] = &[
    Rule {
        page: ZSOFT,
        version: "2.5.0.0",
        size: 1231522,
        start: "Uninstaller.exe",
        site: "https://www.zsoft.dk/index/software_get/4",
        href: "/download.php?appid=4",
        url: "https://www.zsoft.dk/download.php?appid=4",
        hash: "993cfb9712137c1da2b96d7b2ae82b48ddb95bc197c3ee696d2db1af619f023b",
    },
    Rule {
        page: "SimpleSudokuPortable", // 下載頁 4.2n，採主程式內嵌數字版本。
        version: "4.2.1.83",
        size: 794877,
        start: "simplesudoku.exe",
        site: "https://www.angusj.com/sudoku/",
        href: "sudoku_setup.exe",
        url: "https://www.angusj.com/sudoku/sudoku_setup.exe",
        hash: "a13bcc21fac8495365401df0128d8f5bc5a1c73f5921ffbf18a98a441e08b53d",
    },
    Rule {
        page: "WinContigPortable",
        version: "5.0.3.4",
        size: 1473749,
        start: "WinContig.exe",
        site: "https://www.mdtzone.it/sw/wincontig/en/",
        href: "https://www.mdtzone.it/Files/WContig.zip",
        url: "https://www.mdtzone.it/Files/WContig.zip",
        hash: "4bed207c46041c438cc566a6120135ce072ba03ed9336147026c3b0c0dd742b7",
    },
    Rule {
        page: "QuickSolitairePortable",
        version: "3.3.16.1",
        size: 1299688,
        start: "QuickSolitaire.exe",
        site: "https://wesleysteiner.com/quickgames/solitaire.html",
        href: "solitaire/qcksolw32_3_3.exe",
        url: "https://wesleysteiner.com/quickgames/solitaire/qcksolw32_3_3.exe",
        hash: "e747b5cf271f4dd9019a7faeeb29a1d2fa328309cba43176f707f79e1c781dc4",
    },
    Rule {
        page: "QuickBlackjackPortable",
        version: "3.0.13.1",
        size: 1312639,
        start: "QuickBlackjack.exe",
        site: "https://wesleysteiner.com/quickgames/blackjack.html",
        href: "blackjack/qckbjkw32_3_0.exe",
        url: "https://wesleysteiner.com/quickgames/blackjack/qckbjkw32_3_0.exe",
        hash: "bb52fd87a40daf56df0385eef22929cd5c4d4c05c132bee7ca29a5b4c72eab68",
    },
    Rule {
        page: "QuickBridgePortable",
        version: "3.3.15.1",
        size: 1297625,
        start: "QuickBridge.exe",
        site: "https://wesleysteiner.com/quickgames/bridge.html",
        href: "bridge/qckbrgw32_3_3.exe",
        url: "https://wesleysteiner.com/quickgames/bridge/qckbrgw32_3_3.exe",
        hash: "b2b2d1d5eb52257d55b36acf11ab6a34a9675ea69f229b0b318807744c90c9c5",
    },
    Rule {
        page: "QuickCribbagePortable",
        version: "3.5.15.1",
        size: 1290416,
        start: "QuickCribbage.exe",
        site: "https://wesleysteiner.com/quickgames/cribbage.html",
        href: "cribbage/qckcrbw32_3_5.exe",
        url: "https://wesleysteiner.com/quickgames/cribbage/qckcrbw32_3_5.exe",
        hash: "8d63300d609092e00efab1e6ab69ffe6e92fcb43dd3e9df6fd07f60543555e61",
    },
    Rule {
        page: "QuickPokerPortable",
        version: "3.3.13.1",
        size: 1324655,
        start: "QuickPoker.exe",
        site: "https://wesleysteiner.com/quickgames/poker.html",
        href: "poker/qckpkrw32_3_3.exe",
        url: "https://wesleysteiner.com/quickgames/poker/qckpkrw32_3_3.exe",
        hash: "41d5244c574e93e143a1aab38b48bdef26f8c9a86314c9d910c08d2d80cc66ba",
    },
    // 官方舊站無法下載，FileEagle 鏡像檔與 Chocolatey ssd-z.portable 16.09.09 的 SHA-256 相同。
    Rule {
        page: "SSD-ZPortable",
        version: "16.09.09",
        size: 431751,
        start: "SSD-Z.exe",
        site: "https://www.fileeagle.com/software/1567/SSD-Z",
        href: "/software/download/7630/ccddc3",
        url: "https://download.fileeagle.com/files/2018/08/SSD-Z_16.09.09wip.zip",
        hash: "16c047a85c7aea25b7793cf7e36314396604cda92573b862476ad31e5c574109",
    },
    Rule {
        page: "BYONDPortable",
        version: "516.1694",
        size: 8622997,
        start: r"byond\bin\byond.exe",
        site: "https://www.byond.com/download/",
        href: "build/516/516.1694_byond.zip",
        url: "https://www.byond.com/download/build/516/516.1694_byond.zip",
        hash: "05e7a52ff5c6d7591b654e3e650b7fac6557d868c3faac374f5fbbbcc8ca6a69",
    },
    Rule {
        page: "CintaNotesPortable",
        version: "3.14",
        size: 5070583,
        start: r"CintaNotes_3_14\CintaNotes.exe",
        site: "https://cintanotes.com/download/",
        href: "https://cintanotes.com/download-start?file=/files/CintaNotes_3_14.zip",
        url: "https://cintanotes.com/files/CintaNotes_3_14.zip",
        hash: "da11a8b7751dfca8bdac712b481f0eb6b34d6d5892c3284ba504bd492a197a7e",
    },
    Rule {
        page: "ControlPadPortable",
        version: "0.72",
        size: 1100965,
        start: r"ControlPad.exe",
        site: "https://www.sector-seven.com/software/controlpad",
        href: "/assets/downloads/controlpad.zip",
        url: "https://www.sector-seven.com/assets/downloads/controlpad.zip",
        hash: "38592ef609fe0870be0671844aaef9ad4ea8dbb24b0fb36a0db56b4980c1936f",
    },
    Rule {
        page: "FeedRollerPortable",
        version: "0.65",
        size: 461907,
        start: r"FeedRoller.exe",
        site: "https://www.sector-seven.com/software/feedroller",
        href: "/assets/downloads/feedroller.zip",
        url: "https://www.sector-seven.com/assets/downloads/feedroller.zip",
        hash: "5ad7d0680de77e68b3c9a63b8b2bfba5789016b41757c0e24e0adde60b8a6968",
    },
    Rule {
        page: "FotoSketcherPortable",
        version: "3.98.2.0",
        size: 17049088,
        start: r"FotoSketcher.exe",
        site: "https://fotosketcher.com/download-fotosketcher/",
        href: "https://www.fotosketcher.com/FotoSketcher_3.98_portable_64bit.exe",
        url: "https://www.fotosketcher.com/FotoSketcher_3.98_portable_64bit.exe",
        hash: "ac25283f6508bab7b832fbdc1d37fc3f93065dcf3a40b178cc249ee52072c64f",
    },
    Rule {
        page: "JartePortable",
        version: "6.2",
        size: 8200719,
        start: r"Jarte.exe",
        site: "https://www.jarte.com/download.html",
        href: "download_secret_afer9_gorp3/jarte_plus_62.zip",
        url: "https://www.jarte.com/download_secret_afer9_gorp3/jarte_plus_62.zip",
        hash: "54ee3d4e81978a9a78bb16e8ec04d58ba8d9cac1ddc0294f0c0ac9cda6103fc0",
    },
    Rule {
        page: "ListaryClassicPortable",
        version: "5.0.2843.0",
        size: 4726109,
        start: r"ListaryPortable\Listary.exe",
        site: "https://www.listary.com/download",
        href: "https://dl.listary.com/ListaryPortable171014.zip",
        url: "https://dl.listary.com/ListaryPortable171014.zip",
        hash: "52c82c32fd719e782fd66c0a87f08ba073a93edc06fce60c64219ea0530b5682",
    },
    Rule {
        page: "NempPortable",
        version: "5.2.0",
        size: 13809677,
        start: r"nemp.exe",
        site: "https://www.gausi.de/home.html",
        href: "home.html?file=files/nemp/recent/nemp.zip&amp;cid=962",
        url: "https://www.gausi.de/files/nemp/recent/nemp.zip",
        hash: "362100b307d82387d4274c8b3064976fc2ba6544afe83224ea5814fc23336570",
    },
    Rule {
        page: "PhotoFiltrePortable",
        version: "7.2.1",
        size: 5332573,
        start: r"PhotoFiltre7\PhotoFiltre7.exe",
        site: "https://www.photofiltre-studio.com/pf7-en.htm",
        href: "utils/pf7-en-7.2.1.zip",
        url: "https://www.photofiltre-studio.com/utils/pf7-en-7.2.1.zip",
        hash: "dee1337abbde74ed8f908ad405ddb8f0ee5fa801dc323ca38039a860cced6356",
    },
    Rule {
        page: "PrivaZerPortable",
        version: "5.0.1.0",
        size: 30464312,
        start: r"PrivaZer.exe",
        site: "https://privazer.com/en/download.php",
        href: "download-page2.php?f=portable",
        url: "https://privazer.com/PrivaZer.exe",
        hash: "04d46306951746291707fcafce0e8dd519efcc23a357b0641b2959f78d47aeb5",
    },
    Rule {
        page: "StickiesPortable",
        // 上游用尾碼 a 表示第一個修訂版，內部改用可比較的第三段數字。
        version: "10.2.1",
        size: 2645398,
        start: r"stickies.exe",
        site: "https://www.zhornsoftware.co.uk/stickies/download.html",
        href: "stickies_setup_10_2a.zip",
        url: "https://www.zhornsoftware.co.uk/stickies/stickies_setup_10_2a.zip",
        hash: "ba030891b8627078444e37d9dc8e0ceeb63fd18b69866ace2c8d88ff7deb5634",
    },
];

fn mismatch() -> io::Error {
    io::Error::other("下載檔、版本或 SHA-256 與已核對清單不符，請至官網確認")
}

impl Rule {
    fn package(&self) -> Option<Package> {
        let line = DIRECTORY
            .lines()
            .find(|line| line.split_once('\t').is_some_and(|(k, _)| k == self.page))?;
        let mut p = directory_page(line)?;
        p.id = format!("PortaNest.Standalone.{}", self.page);
        p.name = match self.page {
            "FotoSketcherPortable" => "FotoSketcher Classic",
            "JartePortable" => "Jarte Plus",
            "PhotoFiltrePortable" => "PhotoFiltre 7",
            _ => p.name.strip_suffix(" Portable")?,
        }
        .to_owned();
        p.version = self.version.into();
        p.size = format!("{:.1} MB", self.size as f64 / 1_048_576.);
        p.url = self.url.into();
        p.upstream = false;
        p.source = Some(ZipSource {
            hash: self.hash.into(),
            start: Path::new(r"App\Program").join(self.start),
            page: Some(self.page),
        });
        Some(p)
    }

    fn check_file(&self, input: &mut File) -> io::Result<()> {
        if input.metadata()?.len() != self.size {
            return Err(mismatch());
        }
        input.rewind()?;
        let mut hash = Sha256::new();
        io::copy(input, &mut hash)?;
        input.rewind()?;
        if format!("{:x}", hash.finalize()) != self.hash {
            return Err(mismatch());
        }
        Ok(())
    }

    fn linked(&self, html: &str) -> bool {
        if payload(self.page).is_some() {
            // 此系列的頁面會保留歷史檔，第一個 EXE 連結才是目前版本。
            return html
                .split("href=\"")
                .skip(1)
                .filter_map(|s| s.split_once('"').map(|(k, _)| k))
                .find(|k| k.ends_with(".exe"))
                == Some(self.href);
        }
        let href = format!("href=\"{}\"", self.href.to_ascii_lowercase());
        html.to_ascii_lowercase().contains(&href)
    }

    fn check_remote(&self, deadline: Instant) -> io::Result<()> {
        let remaining = || {
            let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
            if secs == 0 {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "獨立軟體查詢逾時"));
            }
            Ok(secs.min(50) as u32)
        };
        let mut html = Vec::new();
        let limit = if self.page == "CintaNotesPortable" {
            30
        } else {
            12
        };
        download(self.site, 2 * 1024 * 1024, remaining()?.min(limit))?.read_to_end(&mut html)?;
        if !self.linked(&String::from_utf8_lossy(&html)) {
            return Err(io::Error::other("下載頁連結已變更"));
        }
        self.check_file(&mut download(self.url, self.size, remaining()?)?)
    }
}

fn checked(p: &Package) -> io::Result<&'static Rule> {
    let source = p.source.as_ref().ok_or_else(mismatch)?;
    let rule = RULES
        .iter()
        .find(|r| Some(r.page) == source.page)
        .ok_or_else(mismatch)?;
    let expected = rule.package().ok_or_else(mismatch)?;
    if !cfg!(target_arch = "x86_64")
        || p.upstream
        || p.id != expected.id
        || p.name != expected.name
        || p.category != expected.category
        || p.url != rule.url
        || p.version != rule.version
        || source.hash != rule.hash
        || source.start != expected.source.unwrap().start
        || p.update != p.installed.is_some()
        || p.installed
            .as_ref()
            .is_some_and(|v| !newer(rule.version, v))
    {
        return Err(mismatch());
    }
    Ok(rule)
}

pub(super) fn append(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
    warning: &mut String,
) -> usize {
    let failed = collect(root, local, packages, add, manual, |r| {
        r.check_remote(Instant::now() + Duration::from_secs(65))
    });
    if !failed.is_empty() {
        warning.insert_str(
            0,
            &format!(
                "下列軟體無法確認更新，請到原作者官網查核。{}。",
                failed.join("、")
            ),
        );
    }
    failed.len()
}

fn collect(
    root: &Path,
    local: &Installed,
    packages: &mut Vec<Package>,
    add: bool,
    manual: bool,
    check: impl Fn(&Rule) -> io::Result<()> + Sync,
) -> Vec<String> {
    if !cfg!(target_arch = "x86_64") || (!add && !manual) {
        return Vec::new();
    }
    let mut failed = vec![];
    let mut pending = vec![];
    for rule in RULES {
        let Some(mut p) = rule.package() else {
            continue;
        };
        if add && rule.page == ZSOFT && super::packed::tool().is_err() {
            // 未安裝 7-Zip 時保留原本的官網入口。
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
                && (q.id.eq_ignore_ascii_case(rule.page) || same(&q.name))
        };
        if packages.iter().any(|q| q.id.eq_ignore_ascii_case(&p.id)) {
            continue;
        }
        if let Some((dir, info)) = local.get(&p.id.to_ascii_lowercase()) {
            if !dir.as_os_str().eq_ignore_ascii_case(&p.id)
                || info.get("details", "appid") != Some(&p.id)
                || info.get("portanest", "source") != Some(STANDALONE)
            {
                continue;
            }
            packages.retain(|q| !page(q));
            if add {
                continue;
            }
            let Some(old) = current(info) else {
                failed.push(format!("{}（安裝資訊不符）", p.name));
                continue;
            };
            let Some(start) = info.get("control", "start") else {
                failed.push(format!("{}（安裝資訊不符）", p.name));
                continue;
            };
            if !safe_path(start)
                || !start.to_ascii_lowercase().ends_with(".exe")
                || !start.starts_with(r"App\Program\")
                || checked_file(root, &dir.join(start)).is_err()
            {
                failed.push(format!("{}（安裝資訊不符）", p.name));
                continue;
            }
            if old != rule.version && !newer(rule.version, old) {
                failed.push(format!("{}（安裝資訊不符）", p.name));
                continue;
            }
            p.installed = Some(old.into());
            p.update = old != rule.version;
            pending.push((rule, p));
            continue;
        } else {
            if !add
                || local.contains_key(&rule.page.to_ascii_lowercase())
                || local
                    .values()
                    .any(|(_, info)| info.get("details", "name").is_some_and(same))
                || [rule.page, &p.id].iter().any(|id| {
                    !fs::symlink_metadata(root.join(id))
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                })
                || packages.iter().any(|q| {
                    !page(q)
                        && (q.vendor_page() == Some(rule.page)
                            || q.id.eq_ignore_ascii_case(rule.page)
                            || same(&q.name))
                })
            {
                continue;
            }
            packages.retain(|q| !page(q));
        }
        packages.push(p);
    }
    // 最多四筆同時查詢。每一筆開始時才計時，不讓慢速站點耗盡後續項目的時限。
    for group in pending.chunks(4) {
        std::thread::scope(|scope| {
            let requests: Vec<_> = group
                .iter()
                .map(|(rule, _)| scope.spawn(|| check(rule)))
                .collect();
            for ((_, p), request) in group.iter().zip(requests) {
                match request.join() {
                    Ok(Ok(())) if p.update => packages.push(p.clone()),
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => failed.push(format!("{}（{}）", p.name, e)),
                    Err(_) => failed.push(format!("{}（查詢中斷）", p.name)),
                }
            }
        });
    }
    failed
}

fn payload(page: &str) -> Option<(usize, &'static str)> {
    match page {
        "QuickSolitairePortable" => Some((
            2059924,
            "d43b711cea1cc25263b31e4bfb7d2b23d7f3d3dba7cbaea59232182f3a08bac1",
        )),
        "QuickBlackjackPortable" => Some((
            2091320,
            "967b6a087393e0d14567096294ed7fb2b8b76e7bc3a626fc929e0e5945dd69a1",
        )),
        "QuickBridgePortable" => Some((
            2048456,
            "cff590a3a6fedd4277d8ddedcaef379ff5ab5e106c27e1ea0be5fc67d1452631",
        )),
        "QuickCribbagePortable" => Some((
            2070024,
            "895853f79e8f7358da497bfafa6b4d95d5e2149fcb1b8c2e1a941bb520ee9c68",
        )),
        "QuickPokerPortable" => Some((
            2113588,
            "468971707bfc0b4cfb8b5510ccaae32aba7d23aa6dab31da4f0a3d1ab7a1ca53",
        )),
        _ => None,
    }
}

pub(super) fn is_packed(p: &Package) -> bool {
    p.id.starts_with("PortaNest.Standalone.")
        && p.vendor_page()
            .is_some_and(|v| payload(v).is_some() || matches!(v, "SimpleSudokuPortable" | ZSOFT))
}

// 只讀取已核對封裝的第一個壓縮段，完全不執行安裝程序。
fn unpack_pelles(mut input: File, dest: &Path, expected: usize, hash: &str) -> io::Result<()> {
    input.seek(std::io::SeekFrom::Start(57352))?;
    let mut header = [0; 28];
    input.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header[24..].try_into().unwrap());
    let compressed = u64::from(length & 0x7fff_ffff);
    if &header[..12] != b"PellesC_Inst"
        || length >> 31 != 1
        || compressed == 0
        || compressed + 57380 > input.metadata()?.len()
    {
        return Err(mismatch());
    }
    let mut decoder = flate2::read::ZlibDecoder::new(input.take(compressed));
    let mut output = Vec::with_capacity(expected);
    (&mut decoder)
        .take(expected as u64 + 1)
        .read_to_end(&mut output)?;
    if output.len() != expected
        || decoder.total_in() != compressed
        || !output.starts_with(b"MZ")
        || format!("{:x}", Sha256::digest(&output)) != hash
    {
        return Err(mismatch());
    }
    std::io::Write::write_all(&mut File::create_new(dest)?, &output)
}

pub(super) fn prepare(p: &Package) -> io::Result<File> {
    let rule = checked(p)?;
    if rule.page == ZSOFT {
        super::packed::tool()?;
    }
    let mut file = download(rule.url, rule.size, 100)?;
    rule.check_file(&mut file)?;
    Ok(file)
}

pub(super) fn extract(p: &Package, mut input: File, folder: &Path) -> io::Result<()> {
    let rule = checked(p)?;
    rule.check_file(&mut input)?;
    fs::create_dir(folder.parent().ok_or_else(mismatch)?)?;
    fs::create_dir(folder)?;
    if let Some((size, hash)) = payload(rule.page) {
        unpack_pelles(input, &folder.join(rule.start), size, hash)?;
    } else if rule.page == ZSOFT {
        let tool = super::packed::tool()?;
        let app = folder.parent().ok_or_else(mismatch)?;
        super::sf::check_space(app, rule.size)?;
        let dir = tempfile::tempdir_in(app)?;
        let archive = dir.path().join("zsoft.nsis.exe");
        if io::copy(&mut input, &mut File::create_new(&archive)?)? != rule.size {
            return Err(mismatch());
        }
        let mut lock = super::sf::lock_paf(&archive)?;
        rule.check_file(&mut lock)?;
        super::packed::unpack(&tool, &archive, folder, false)?;
        let mut hash = Sha256::new();
        io::copy(
            &mut File::open(checked_file(folder, Path::new(rule.start))?)?,
            &mut hash,
        )?;
        if format!("{:x}", hash.finalize())
            != "c3a6164ddcbbb67cf4c7b00e1fd938433649413729732d8cb76ee10e4f1ca0c4"
            || folder.join("uninst.exe").try_exists()?
        {
            return Err(mismatch());
        }
    } else if rule.page == "SimpleSudokuPortable" {
        super::packed::extract_sudoku(input, folder)?;
        let mut hash = Sha256::new();
        io::copy(&mut File::open(folder.join(rule.start))?, &mut hash)?;
        if format!("{:x}", hash.finalize())
            != "671e455162529432d5334aa946e35cc9ca1e33de210f2559e25a36e2444944d3"
        {
            return Err(mismatch());
        }
    } else if rule.url.ends_with(".exe") {
        io::copy(&mut input, &mut File::create_new(folder.join(rule.start))?)?;
    } else {
        let mut zip = ZipArchive::new(input)?;
        if zip.len() > 1024 {
            return Err(mismatch());
        }
        zip.validate_header_consistency()?;
        let mut names = HashSet::new();
        let mut left = 128 * 1024 * 1024u64;
        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            let name = entry.name()?;
            let size = entry.size();
            let key = name.trim_end_matches('/').to_ascii_lowercase();
            if size > left || entry.is_symlink() || !safe_path(&key) || !names.insert(key.clone()) {
                return Err(mismatch());
            }
            left -= size;
            let path = folder.join(entry.enclosed_name().ok_or_else(mismatch)?);
            // 不解出額外的安裝程式、批次檔或命令稿。
            if key == "byond/directx"
                || key.starts_with("byond/directx/")
                || key.ends_with(".bat")
                || key.ends_with(".cmd")
                || key.ends_with(".ps1")
            {
                continue;
            }
            if entry.is_dir() {
                fs::create_dir_all(path)?;
                continue;
            }
            fs::create_dir_all(path.parent().ok_or_else(mismatch)?)?;
            let mut out = File::create_new(path)?;
            if io::copy(&mut entry.take(size + 1), &mut out)? != size {
                return Err(mismatch());
            }
        }
    }
    checked_file(folder, Path::new(rule.start))?;
    Ok(())
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::super::{read_installed, INFO};
    use super::*;

    #[test]
    fn exact_ids_and_pins_only() -> io::Result<()> {
        let mut seen = HashSet::new();
        for rule in RULES {
            assert!(seen.insert(rule.page));
            let p = rule.package().unwrap();
            checked(&p)?;
            assert!(rule.site.starts_with("https://") && rule.url.starts_with("https://"));
            assert_eq!(rule.hash.len(), 64);
            assert!(rule.hash.bytes().all(|c| c.is_ascii_hexdigit()));
            assert!(rule.linked(&format!("<a href=\"{}\">", rule.href)));
            assert!(!rule.linked(&format!("<a href=\"{}?other\">", rule.href)));
            let mut other = p.clone();
            other.url.push_str("?other");
            assert!(checked(&other).is_err());
            other = p.clone();
            other.source.as_mut().unwrap().start = Path::new(r"..\Other.exe").into();
            assert!(checked(&other).is_err());
            other = p.clone();
            other.id = rule.page.into();
            assert!(checked(&other).is_err());
            other = p.clone();
            other.source.as_mut().unwrap().hash = "f".repeat(64);
            assert!(checked(&other).is_err());
            let mut empty = tempfile::tempfile()?;
            empty.set_len(rule.size)?;
            assert!(rule.check_file(&mut empty).is_err());
        }
        Ok(())
    }

    #[test]
    fn all_rules_can_update_from_old_version_and_report_changed_downloads() -> io::Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let tmp = tempfile::tempdir()?;
        for rule in RULES {
            let p = rule.package().unwrap();
            let app = tmp.path().join(&p.id);
            let start = &p.source.as_ref().unwrap().start;
            fs::create_dir_all(app.join(r"App\AppInfo"))?;
            fs::create_dir_all(app.join(start.parent().unwrap()))?;
            fs::write(app.join(start), b"test")?;
            fs::write(app.join(INFO),format!(
                "[Details]\nAppID={}\n[Version]\nDisplayVersion=0.0\n[Control]\nStart={}\n[PortaNest]\nSource={STANDALONE}\n",p.id,start.display()))?;
        }
        let local = read_installed(tmp.path())?;
        let active = AtomicUsize::new(0);
        let mut updates = vec![];
        let failed = collect(tmp.path(), &local, &mut updates, false, true, |_| {
            assert!(active.fetch_add(1, Ordering::SeqCst) < 4);
            std::thread::sleep(Duration::from_millis(2));
            active.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        });
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(updates.len(), RULES.len());
        for p in &updates {
            assert!(p.update);
            checked(p)?;
        }
        let mut none = vec![];
        let messages = collect(tmp.path(), &local, &mut none, false, true, |_| {
            Err(mismatch())
        });
        assert!(none.is_empty());
        assert_eq!(messages.len(), RULES.len());
        for p in &updates {
            assert!(messages.iter().any(|s| s.contains(&p.name)));
        }
        Ok(())
    }

    #[test]
    fn classic_never_replaces_listary_or_a_portable_installation() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let local = Installed::new();
        let mut pages: Vec<_> = DIRECTORY.lines().filter_map(directory_page).collect();
        let listary = RULES
            .iter()
            .find(|r| r.page == "ListaryClassicPortable")
            .unwrap();
        let id = listary.package().unwrap().id;
        let no_check = |_: &Rule| panic!("非手動更新不得連線");
        assert_eq!(
            collect(root, &local, &mut pages, true, true, no_check).len(),
            0
        );
        assert!(pages.iter().any(|q| q.id == "ListaryPortable"));
        assert!(pages.iter().any(|q| q.id == id));
        assert!(!pages.iter().any(|q| q.id == listary.page));
        fs::create_dir(root.join(listary.page))?;
        let mut second = vec![];
        assert_eq!(
            collect(root, &local, &mut second, true, false, no_check).len(),
            0
        );
        assert!(!second.iter().any(|q| q.id == id));
        Ok(())
    }

    #[test]
    fn quick_rejects_changed_header_or_payload_without_writing() -> io::Result<()> {
        use std::io::Write;
        let tmp = tempfile::tempdir()?;
        let output = tmp.path().join("Test.exe");
        let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        zip.write_all(b"MZtest")?;
        let compressed = zip.finish()?;
        let mut input = tempfile::tempfile()?;
        input.seek(std::io::SeekFrom::Start(57376))?;
        input.write_all(&(0x8000_0000u32 | compressed.len() as u32).to_le_bytes())?;
        input.write_all(&compressed)?;
        let good = format!("{:x}", Sha256::digest(b"MZtest"));
        assert!(unpack_pelles(input.try_clone()?, &output, 6, &good).is_err());
        input.seek(std::io::SeekFrom::Start(57352))?;
        input.write_all(b"PellesC_Inst")?;
        assert!(unpack_pelles(input.try_clone()?, &output, 5, &good).is_err());
        assert!(unpack_pelles(input.try_clone()?, &output, 6, "wrong").is_err());
        assert!(!output.exists());
        unpack_pelles(input, &output, 6, &good)?;
        assert_eq!(fs::read(output)?, b"MZtest");
        Ok(())
    }

    #[test]
    fn manual_updates_check_only_own_installation_and_warn_on_changes() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let r = &RULES[0];
        let p = r.package().unwrap();
        let app = root.join(&p.id);
        let start = &p.source.as_ref().unwrap().start;
        fs::create_dir_all(app.join(r"App\AppInfo"))?;
        fs::create_dir_all(app.join(start.parent().unwrap()))?;
        fs::write(app.join(start), b"test")?;
        let mut packages = vec![];
        for origin in ["ScoopExtras", STANDALONE] {
            fs::write(app.join(INFO),format!(
                "[Details]\nAppID={}\n[Version]\nDisplayVersion=0.0\n[Control]\nStart={}\n[PortaNest]\nSource={origin}\n",
                p.id,start.display()
            ))?;
            let local = read_installed(root)?;
            assert_eq!(
                collect(root, &local, &mut packages, false, false, |_| panic!(
                    "背景不得查詢"
                ))
                .len(),
                0
            );
            assert_eq!(
                collect(
                    root,
                    &local,
                    &mut packages,
                    false,
                    true,
                    |_| Err(mismatch())
                )
                .len(),
                usize::from(origin == STANDALONE)
            );
            assert!(packages.is_empty());
            assert_eq!(
                collect(root, &local, &mut packages, false, true, |_| Ok(())).len(),
                0
            );
            assert_eq!(
                packages.iter().any(|q| q.id == p.id && q.update),
                origin == STANDALONE
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "需要原作者網頁與檔案快照，只解壓至隔離測試資料夾"]
    fn vendor_archives() -> io::Result<()> {
        let base = Path::new("target/qa-73/more");
        for rule in RULES {
            println!("{}", rule.page);
            let id = rule.page.strip_suffix("Portable").unwrap();
            let qa = base.parent().unwrap();
            let (page, sample) = match id {
                "QuickSolitaire" => ("quick.html", "solitaire.exe"),
                "QuickBlackjack" => ("quick1.html", "blackjack.exe"),
                "QuickBridge" => ("quick2.html", "bridge.exe"),
                "QuickCribbage" => ("quick3.html", "cribbage.exe"),
                "QuickPoker" => ("quick4.html", "poker.exe"),
                "WinContig" => ("wing2.html", "WinContig.zip"),
                "SimpleSudoku" => ("sudoku.html", "sudoku.exe"),
                _ => ("", ""),
            };
            let html = fs::read(if page.is_empty() {
                base.join(format!("{id}.html"))
            } else {
                qa.join(page)
            })?;
            assert!(rule.linked(&String::from_utf8_lossy(&html)));
            let input = if id == "ZSoftUninstaller" {
                qa.join("samples/zsoft.bin")
            } else if !sample.is_empty() {
                qa.join("samples").join(sample)
            } else if id == "ListaryClassic" {
                base.parent().unwrap().join("samples/listary.zip")
            } else if id == "SSD-Z" {
                base.parent().unwrap().join("samples/ssdz.zip")
            } else if rule.url.ends_with(".exe") {
                base.join(format!("{id}.exe"))
            } else {
                base.join(format!("{id}.zip"))
            };
            let tmp = tempfile::Builder::new()
                .prefix("繁中 測試 ")
                .tempdir_in(base)?;
            let program = tmp.path().join(r"App\Program");
            let p = rule.package().unwrap();
            extract(&p, File::open(input)?, &program)?;
            let mut header = [0u8; 2];
            File::open(tmp.path().join(&p.source.unwrap().start))?.read_exact(&mut header)?;
            assert_eq!(header, *b"MZ");
            assert!(!program.join(r"byond\directx").exists());
            assert!(!program.join(r"byond\bin\trace.bat").exists());
            assert!(!program.join("NempSafemode.bat").exists());
            if rule.page == ZSOFT {
                assert!(is_packed(&rule.package().unwrap()));
                assert!(!program.join("uninst.exe").exists());
                let languages =
                    fs::read_dir(program.join("lang"))?.collect::<io::Result<Vec<_>>>()?;
                assert_eq!(languages.len(), 15);
                assert!(languages
                    .iter()
                    .all(|f| f.path().extension().is_some_and(|s| s == "lng")
                        && f.metadata().is_ok_and(|m| m.len() > 0)));
                assert!(program.join(r"lang\Chinese (Traditional).lng").is_file());
            }
        }
        Ok(())
    }
}
