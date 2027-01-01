use super::{download, newer, sf, Package};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) const ID: &str = "LibreOfficePortable";
const ROOT: &str = "https://download.documentfoundation.org/libreoffice/portable/";
const LIMIT: u64 = 512 * 1024 * 1024;

fn latest_version(html: &str) -> Option<&str> {
    if !html.contains("<h1>Index of /libreoffice/portable</h1>") {
        return None;
    }
    html.split("<a href=\"")
        .skip(1)
        .filter_map(|link| {
            let version = link.split_once("/\">")?.0;
            let mut parts = version.split('.');
            let mut key = [0u32; 3];
            for n in &mut key {
                let part = parts.next()?;
                *n = part.parse().ok()?;
                if n.to_string() != part {
                    return None;
                }
            }
            parts.next().is_none().then_some((key, version))
        })
        .max()
        // 不接受早於已核對版本的舊目錄。
        .filter(|(key, v)| {
            *key >= [26, 2, 4] && html.contains(&format!("<a href=\"{v}/\">{v}/</a>"))
        })
        .map(|(_, version)| version)
}

fn latest_with(query: impl Fn(&str) -> io::Result<String>) -> io::Result<Package> {
    let root = query(ROOT)?;
    let v = latest_version(&root).ok_or_else(|| io::Error::other("無法核對 LibreOffice 最新版"))?;
    let dir = format!("{ROOT}{v}/");
    let html = query(&dir)?;
    if !html.contains(&format!("<h1>Index of /libreoffice/portable/{v}</h1>")) {
        return Err(io::Error::other("無法核對 LibreOffice 最新版目錄"));
    }
    let file = ["_MultilingualAll", ""]
        .into_iter()
        .map(|suffix| format!("{ID}_{v}{suffix}.paf.exe"))
        .find(|file| html.contains(&format!("<a href=\"{file}\">{file}</a>")))
        .ok_or_else(|| io::Error::other("找不到 LibreOffice 最新版完整套件"))?;
    Ok(Package {
        id: ID.into(),
        name: "LibreOffice Portable".into(),
        category: "辦公".into(),
        version: v.into(),
        url: format!("{dir}{file}"),
        size: String::new(),
        date: String::new(),
        installed: None,
        update: false,
        upstream: false,
        bundled: false,
        source: None,
    })
}

pub(super) fn latest() -> io::Result<Package> {
    latest_with(|url| {
        let mut html = String::new();
        download(url, 512 * 1024, 8)?.read_to_string(&mut html)?;
        Ok(html)
    })
}

fn matches_latest(p: &Package, live: &Package) -> bool {
    p.id == ID
        && p.name == live.name
        && p.version == live.version
        && p.url == live.url
        && p.installed
            .as_ref()
            .map_or(!p.update, |v| p.update && newer(&p.version, v))
}

fn checksum<'a>(text: &'a str, filename: &str) -> io::Result<&'a str> {
    let mut lines = text.lines();
    if let Some((hash, name)) = lines.next().and_then(|line| line.split_once("  ")) {
        if name == filename
            && lines.next().is_none()
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Ok(hash);
        }
    }
    Err(io::Error::other("LibreOffice SHA-256 清單格式或檔名不符"))
}

fn verify_hash(mut input: impl Read, expected: &str) -> io::Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)?;
    if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected) {
        return Err(io::Error::other("LibreOffice SHA-256 不符，已停止安裝"));
    }
    Ok(())
}

fn prepare(p: &Package, dir: &Path) -> io::Result<(PathBuf, File)> {
    let live = latest()?;
    if !matches_latest(p, &live) {
        return Err(io::Error::other("LibreOffice 套件或版本已變更，請重新查詢"));
    }
    let filename = live.url.rsplit('/').next().unwrap();
    let mut text = String::new();
    download(&format!("{}.sha256", live.url), 1024, 8)?.read_to_string(&mut text)?;
    let expected = checksum(&text, filename)?;
    sf::check_space(dir, 2 * LIMIT)?;
    let exe = dir.join(filename);
    let mut src = download(&live.url, LIMIT, 600)?;
    io::copy(&mut src, &mut File::create_new(&exe)?)?;
    drop(src);
    // 簽章內的 OriginalFilename 不含下載檔名的語言後綴。
    let lock = sf::verify(&exe, &format!("{ID}_{}.paf.exe", live.version))?;
    verify_hash(&lock, expected)?;
    Ok((exe, lock))
}

pub(super) fn install(platform: &Path, p: &Package) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let (exe, _lock) = prepare(p, dir.path())?;
    sf::run_verified(platform, p, &exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = r#"<h1>Index of /libreoffice/portable</h1>
        <a href="26.10.1/">26.10.1/</a><a href="26.2.4/">26.2.4/</a>
        <a href="27.1.0.0/">27.1.0.0/</a><a href="27.2.0-rc/">27.2.0-rc/</a>"#;
    const RELEASE: &str = r#"<h1>Index of /libreoffice/portable/26.10.1</h1>
        <a href="LibreOfficePortable_26.10.1_MultilingualAll.paf.exe">LibreOfficePortable_26.10.1_MultilingualAll.paf.exe</a>"#;

    fn sample(release: &str) -> io::Result<Package> {
        latest_with(|url| {
            if url == ROOT {
                return Ok(INDEX.into());
            }
            assert_eq!(url, format!("{ROOT}26.10.1/"));
            Ok(release.into())
        })
    }

    #[test]
    fn checksum_binds_one_filename_to_exact_contents() -> io::Result<()> {
        let name = "LibreOfficePortable_26.2.4_MultilingualAll.paf.exe";
        let line = format!("{:x}  {name}\r\n", Sha256::digest(b"sample"));
        let hash = checksum(&line, name)?;
        verify_hash(&b"sample"[..], hash)?;
        assert!(verify_hash(&b"changed"[..], hash).is_err());
        assert!(checksum(&line, "LibreOfficePortable_26.2.4.paf.exe").is_err());
        assert!(checksum(&line.repeat(2), name).is_err());
        assert!(checksum(&line[1..], name).is_err());
        assert!(checksum(&format!("x{}", &line[1..]), name).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "連線核對最新版、下載並驗證雜湊與簽章，不執行安裝程式。"]
    fn live_libreoffice_download() -> io::Result<()> {
        let p = latest()?;
        let dir = tempfile::tempdir()?;
        let (exe, lock) = prepare(&p, dir.path())?;
        assert!(File::options().write(true).open(&exe).is_err());
        println!("已核對 {}，共 {} 位元組", p.url, lock.metadata()?.len());
        Ok(())
    }

    #[test]
    fn exact_plain_filename_and_multilingual_preference() -> io::Result<()> {
        let plain = RELEASE.replace("_MultilingualAll", "");
        let live = sample(&plain)?;
        let filename = "LibreOfficePortable_26.10.1.paf.exe";
        assert_eq!(live.url, format!("{ROOT}26.10.1/{filename}"));
        let line = format!("{:x}  {filename}\n", Sha256::digest(b"sample"));
        assert!(checksum(&line, filename).is_ok());
        let both = sample(&format!("{plain}\n{RELEASE}"))?;
        assert_eq!(both.url, sample(RELEASE)?.url);
        assert!(!matches_latest(&live, &both));
        assert!(checksum(&line, both.url.rsplit('/').next().unwrap()).is_err());
        for bad in [
            plain.replace("_26.10.1", "_26.2.4"),
            plain.replacen(".paf.exe", "_MultilingualAll.paf.exe", 1),
            plain.replace(".paf.exe", "_patch.paf.exe"),
            plain.replace("href=\"", "href=\"../"),
            plain.replace("/26.10.1", "/26.2.4"),
        ] {
            assert!(sample(&bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn only_latest_full_release() {
        let live = sample(RELEASE).unwrap();
        assert_eq!(
            live.url,
            format!("{ROOT}26.10.1/LibreOfficePortable_26.10.1_MultilingualAll.paf.exe")
        );
        assert!(matches_latest(&live, &live));
        let mut selected = live.clone();
        selected.url = selected.url.replace("https:", "http:");
        assert!(!matches_latest(&selected, &live));
        selected = live.clone();
        selected.update = true;
        selected.installed = Some("26.2.4".into());
        assert!(matches_latest(&selected, &live));
        selected.installed = Some("26.10.2".into());
        assert!(!matches_latest(&selected, &live));
        assert!(latest_version(&INDEX.replace("26.", "25.")).is_none());
        assert!(latest_version(&INDEX.replace(">26.10.1/", ">26.2.4/")).is_none());
        for bad in [
            RELEASE.replace("/26.10.1", "/26.2.4"),
            RELEASE.replace("_26.10.1_", "_26.2.4_"),
            RELEASE.replace("MultilingualAll", "MultilingualStandard"),
            RELEASE.replace("Portable_", "PortableLegacy_"),
            RELEASE.replace(".paf.exe", "_patch.paf.exe"),
            RELEASE.replace("href=\"", "href=\"../"),
        ] {
            assert!(sample(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn catalog_keeps_web_fallback_and_matches_installed_version() -> io::Result<()> {
        use super::super::{catalog, read_installed, INFO};
        use std::fs;
        let root = tempfile::tempdir()?;
        let list = |packages| -> io::Result<Vec<Package>> {
            Ok(catalog(
                root.path(),
                &read_installed(root.path())?,
                packages,
                None,
                Some(&[]),
            )?
            .into_iter()
            .filter(|p| p.id == ID)
            .collect())
        };
        let pages = list(vec![])?;
        assert_eq!(pages.len(), 1);
        assert!(pages[0].upstream);
        let live = sample(RELEASE)?;
        let add = list(vec![live.clone()])?;
        assert_eq!(add.len(), 1);
        assert!(!add[0].upstream && add[0].installed.is_none());
        let dir = root.path().join(ID);
        fs::create_dir_all(dir.join(r"App\AppInfo"))?;
        fs::write(
            dir.join(INFO),
            format!("[Details]\nAppID={ID}\n[Version]\nDisplayVersion=26.2.4"),
        )?;
        let updates = list(vec![live])?;
        assert_eq!(updates.len(), 1);
        assert!(updates[0].update);
        assert!(list(vec![])?.is_empty());
        Ok(())
    }
}
