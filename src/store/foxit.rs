use super::{packed, safe_path, sf, system32, Package, Value, ZipSource};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) const ID: &str = "PortaNest.foxit-reader";
const EXE: &str = "FoxitPDFReader.exe";
const MIB: u64 = 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::other("Foxit Reader 套件結構、路徑或檔案大小不符")
}

fn url(v: &str) -> Option<String> {
    if v.split('.').count() != 3
        || !v
            .split('.')
            .all(|n| (1..=4).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some(format!("https://cdn06.foxitsoftware.com/product/reader/desktop/win/{v}/FoxitPDFReader{}_L10N_Setup_Prom_x64.exe",v.replace('.',"")))
}

pub(super) fn source(j: &Value) -> Option<(String, String, ZipSource)> {
    let arch = &j["architecture"]["64bit"];
    let hash = arch["hash"].as_str()?;
    let url = url(j["version"].as_str()?)?;
    if !cfg!(target_arch = "x86_64")
        || arch.as_object()?.len() != 2
        || arch["url"] != url
        || hash.len() != 64
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        || j["bin"] != EXE
        || j["shortcuts"] != serde_json::json!([[EXE, "Foxit PDF Reader"]])
        || j.get("depends").is_some()
        || packed::tool().is_err()
    {
        return None;
    }
    Some((
        "Foxit Reader".into(),
        url,
        ZipSource {
            hash: hash.into(),
            start: Path::new(r"App\Program").join(EXE),
            page: Some("FoxitReaderPortable"),
        },
    ))
}

// 外層是兩個 CAB。只讀取安裝資料所在的第二個，絕不啟動外層 EXE。
fn attached(mut input: File, path: &Path) -> io::Result<()> {
    let len = input.metadata()?.len();
    let mut bytes = Vec::new();
    input.by_ref().take(16 * MIB).read_to_end(&mut bytes)?;
    let offset = bytes
        .windows(8)
        .enumerate()
        .filter(|(_, b)| *b == b"MSCF\0\0\0\0")
        .nth(1)
        .ok_or_else(invalid)?
        .0;
    let size = u64::from(u32::from_le_bytes(
        bytes
            .get(offset + 8..offset + 12)
            .ok_or_else(invalid)?
            .try_into()
            .unwrap(),
    ));
    if size == 0 || size > 512 * MIB || offset as u64 + size > len {
        return Err(invalid());
    }
    input.seek(SeekFrom::Start(offset as u64))?;
    if io::copy(&mut input.take(size), &mut File::create_new(path)?)? != size {
        return Err(invalid());
    }
    Ok(())
}

fn member(tool: &Path, archive: &Path, key: &str, dest: &Path, limit: u64) -> io::Result<()> {
    packed::stream_member(tool, archive, false, Some(key), |input| {
        let size = io::copy(&mut input.take(limit + 1), &mut File::create_new(dest)?)?;
        if size == 0 || size > limit {
            return Err(invalid());
        }
        Ok(())
    })
}

// Windows Installer 僅唯讀查詢三張資料表，不開啟安裝工作階段或執行動作。
fn tables(msi: &Path) -> io::Result<String> {
    let ps = system32()?.join(r"WindowsPowerShell\v1.0");
    let out = Command::new(ps.join("powershell.exe"))
        .current_dir(&ps)
        .env("PSModulePath", ps.join("Modules"))
        .env("PORTANEST_MSI", std::path::absolute(msi)?)
        .creation_flags(0x08000000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-NoLogo",
            "-Command",
            r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$db=(New-Object -ComObject WindowsInstaller.Installer).OpenDatabase($env:PORTANEST_MSI,0)
$limit=0
foreach($table in 'Directory','Component','File'){
    $view=$db.OpenView('SELECT * FROM '+$table)
    $view.Execute()
    while($r=$view.Fetch()){
        $fields=@($table,$r.StringData(1),$r.StringData(2),$r.StringData(3))
        if($table -eq 'File'){$fields+=$r.IntegerData(4)}
        if($fields -match '[\x00-\x1f]'){throw 'field'}
        $line=$fields -join [char]9
        $limit+=$line.Length+2
        if($limit -gt 4194304){throw 'size'}
        [Console]::WriteLine($line)
    }
    $view.Close()
}
"#,
        ])
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other("無法唯讀查詢 Foxit MSI 資料表"));
    }
    String::from_utf8(out.stdout).map_err(|_| invalid())
}

fn long_name(name: &str) -> io::Result<&str> {
    let name = name.split_once('|').map_or(name, |(_, long)| long);
    if name.contains(['/', '\\']) || !safe_path(name) {
        return Err(invalid());
    }
    Ok(name)
}

fn layout(text: &str) -> io::Result<HashMap<&str, (Option<PathBuf>, u64)>> {
    let mut dirs = HashMap::new();
    let mut components = HashMap::new();
    let mut files = HashMap::new();
    let mut seen = HashSet::new();
    for row in text.lines() {
        match row.split('\t').collect::<Vec<_>>().as_slice() {
            ["Directory", id, parent, name] if dirs.insert(*id, (*parent, *name)).is_none() => {}
            ["Component", id, _, dir] if components.insert(*id, *dir).is_none() => {}
            ["File", id, component, name, size] => {
                let mut dir = *components.get(component).ok_or_else(invalid)?;
                let mut parts = vec![long_name(name)?];
                let mut dest = None;
                for _ in 0..32 {
                    if dir == "SUBDIRECTORY" {
                        let path: PathBuf = parts.into_iter().rev().collect();
                        if !seen.insert(path.to_string_lossy().to_lowercase()) {
                            return Err(invalid());
                        }
                        dest = Some(path);
                        break;
                    }
                    if dir == "TARGETDIR" || dir == "INSTALLLOCATION" {
                        break;
                    }
                    let (parent, entry) = *dirs.get(dir).ok_or_else(invalid)?;
                    let target = entry.split(':').next().unwrap_or_default();
                    if target != "." {
                        parts.push(long_name(target)?);
                    }
                    dir = parent;
                }
                if dest.is_none() && !matches!(dir, "TARGETDIR" | "INSTALLLOCATION") {
                    return Err(invalid());
                }
                let size = size.parse().map_err(|_| invalid())?;
                if files.insert(*id, (dest, size)).is_some() {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    if dirs.get("SUBDIRECTORY").map(|v| v.0) != Some("INSTALLLOCATION")
        || !seen.contains(&EXE.to_ascii_lowercase())
    {
        return Err(invalid());
    }
    Ok(files)
}

pub(super) fn extract(p: &Package, input: File, folder: &Path) -> io::Result<()> {
    let source = p.source.as_ref().ok_or_else(invalid)?;
    if p.id != ID
        || url(&p.version).as_deref() != Some(&p.url)
        || source.page != Some("FoxitReaderPortable")
        || source.start != Path::new(r"App\Program").join(EXE)
    {
        return Err(invalid());
    }
    let tool = packed::tool()?;
    fs::create_dir_all(folder)?;
    sf::check_space(folder, 2 * 1024 * MIB)?;
    let tmp = tempfile::tempdir_in(folder.parent().ok_or_else(invalid)?)?;
    let cab = tmp.path().join("attached.cab");
    let msi = tmp.path().join("Foxit.msi");
    attached(input, &cab)?;
    member(&tool, &cab, "a17", &msi, 512 * MIB)?;
    let text = tables(&msi)?;
    let mut files = layout(&text)?;
    let mut left = 1024 * MIB;
    for key in ["Core.cab", "PluginModules.cab", "LangResource.cab"] {
        let path = tmp.path().join(key);
        member(&tool, &msi, key, &path, 256 * MIB)?;
        let entries = packed::stream(&tool, &path, true, |input| {
            let mut text = String::new();
            if input.take(MIB + 1).read_to_string(&mut text)? > MIB as usize {
                return Err(invalid());
            }
            packed::listing(&text, false)
        })?;
        packed::stream(&tool, &path, false, |input| {
            for (key, size) in entries {
                let (dest, expected) = files.remove(key.as_str()).ok_or_else(invalid)?;
                if expected != size || size > left {
                    return Err(invalid());
                }
                left -= size;
                let mut chunk = input.take(size);
                let n = if let Some(rel) = dest {
                    let target = folder.join(rel);
                    fs::create_dir_all(target.parent().ok_or_else(invalid)?)?;
                    io::copy(&mut chunk, &mut File::create_new(target)?)?
                } else {
                    io::copy(&mut chunk, &mut io::sink())?
                };
                if n != size {
                    return Err(invalid());
                }
            }
            if input.read(&mut [0])? != 0 {
                return Err(invalid());
            }
            Ok(())
        })?;
    }
    if files.values().any(|(path, _)| path.is_some()) {
        return Err(invalid());
    }
    super::checked_file(folder, Path::new(EXE))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn only_safe_unique_msi_targets() {
        let rows="Directory\tSUBDIRECTORY\tINSTALLLOCATION\tReader\nDirectory\tSub\tSUBDIRECTORY\t.\nComponent\tViewer\t\tSub\nFile\tmain\tViewer\tfox.exe|FoxitPDFReader.exe\t30\n";
        let files = layout(rows).unwrap();
        assert_eq!(files["main"].0.as_deref(), Some(Path::new(EXE)));
        for name in [
            "..",
            "a/b",
            "a:stream",
            "dir\\x",
            "CON",
            "foxitpdfreader.exe",
        ] {
            assert!(layout(&format!("{rows}File\tx\tViewer\t{name}\t1")).is_err());
        }
        assert!(layout(&rows.replace("Sub\tSUBDIRECTORY", "Sub\tSub")).is_err());
        assert!(layout(&rows.replace("INSTALLLOCATION", "OTHER")).is_err());
    }

    #[test]
    #[ignore = "僅核對本機 Foxit MSI 三張資料表，不啟動安裝。"]
    fn foxit_msi_tables() -> io::Result<()> {
        let text = tables(Path::new("target/qa-73/Foxit.msi"))?;
        let files = layout(&text)?;
        println!(
            "MSI 共 {} 筆，程式資料夾 {} 筆。",
            files.len(),
            files.values().filter(|(dest, _)| dest.is_some()).count()
        );
        Ok(())
    }

    #[test]
    #[ignore = "需本機 Extras 及 Foxit 樣本。只核對雜湊與隔離解壓，不啟動任何套件。"]
    fn isolated_foxit_extract() -> io::Result<()> {
        let qa = Path::new("target/qa-73");
        let root = tempfile::tempdir_in(qa)?;
        let packages = super::super::catalog(
            root.path(),
            &Default::default(),
            vec![],
            Some(File::open("target/qa-groups/extras.zip")?),
            Some(&[]),
        )?;
        let p = packages.iter().find(|p| p.id == ID).ok_or_else(invalid)?;
        let mut sample = File::open(qa.join("samples/foxit-reader"))?;
        let mut hash = Sha256::new();
        io::copy(&mut sample, &mut hash)?;
        assert_eq!(
            format!("{:x}", hash.finalize()),
            p.source.as_ref().unwrap().hash
        );
        sample.rewind()?;
        let folder = root.path().join(r"App\Program");
        extract(p, sample, &folder)?;
        let file = super::super::checked_file(&folder, Path::new(EXE))?;
        println!(
            "{} {}，主程式 {} 位元組。",
            p.name,
            p.version,
            fs::metadata(file)?.len()
        );
        Ok(())
    }
}
