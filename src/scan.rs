use crate::{
    catalog::{is_platform, normal_path, Catalog},
    manage::directory,
};
use std::{
    fs,
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const SETTING: &str = "PortaNest.scan";

pub fn suggested_root(home: &Path) -> Option<&Path> {
    home.parent()
        .filter(|_| home.file_name().is_some_and(is_platform) && !project(home))
}

fn project(path: &Path) -> bool {
    path.join("Cargo.toml").is_file() && path.join(r"src\main.rs").is_file()
}

fn regular_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => Ok(true),
        Ok(_) => Err(io::Error::other(format!(
            "設定檔不得是連結或資料夾。{}",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// 指定路徑會同時成為安裝、備份與移除的根目錄。重開時也要重新驗證。
fn open(home: &Path, root: &Path, create: bool) -> io::Result<Catalog> {
    if !root.is_absolute()
        || root.parent().is_none()
        || root.components().any(|part| match part {
            Component::Prefix(p) => !matches!(p.kind(), Prefix::Disk(_)),
            Component::RootDir => false,
            Component::Normal(s) => s.to_string_lossy().contains(':'),
            _ => true,
        })
    {
        return Err(io::Error::other(
            "請選擇磁碟內的軟體資料夾，不能使用磁碟根目錄或相對路徑。",
        ));
    }
    for path in root.ancestors() {
        directory(path)?;
    }
    let root = normal_path(&root.canonicalize()?);
    let home = normal_path(&home.canonicalize()?);
    if root.file_name().is_some_and(is_platform) || project(&root) {
        return Err(io::Error::other(
            "請選擇與各軟體資料夾相鄰的上層目錄，不能選擇平台或專案原始碼。",
        ));
    }
    let adjacent = suggested_root(&home);
    if adjacent.is_some() && root.starts_with(&home) {
        return Err(io::Error::other("不能掃描平台內部的資料夾。"));
    }
    // 只有明確選取舊平台的上層時，才沿用它的設定。
    let platform = if adjacent == Some(&root) {
        home
    } else {
        root.join("PortaNest")
    };
    if create && !platform.try_exists()? {
        fs::create_dir(&platform)?;
    }
    directory(&platform)?;
    let data = platform.join("Data");
    if data.try_exists()? {
        directory(&data)?;
        regular_file(&data.join("PortaNest.ini"))?;
        regular_file(&data.join("PortableAppsMenu.ini"))?;
    }
    Catalog::read(&platform)
}

pub fn startup(home: &Path) -> io::Result<Option<Catalog>> {
    let path = home.join(SETTING);
    if !regular_file(&path)? {
        return Ok(None);
    }
    let text = fs::read_to_string(path)?;
    let root = text
        .trim_start_matches('\u{feff}')
        .trim_end_matches(['\r', '\n']);
    if root.trim().is_empty() {
        return Ok(None);
    }
    open(home, Path::new(root), false)
        .map(Some)
        .map_err(|e| io::Error::other(format!("無法讀取掃描資料夾 {root}\n{e}")))
}

pub fn choose(home: &Path, root: &Path) -> io::Result<Catalog> {
    let path = home.join(SETTING);
    regular_file(&path)?;
    let mut tmp = tempfile::NamedTempFile::new_in(home)?;
    let catalog = open(home, root, true)?;
    let root = catalog
        .platform
        .parent()
        .unwrap()
        .to_str()
        .ok_or_else(|| io::Error::other("無法將掃描資料夾路徑轉為 UTF-8。"))?;
    tmp.write_all(root.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::command;

    #[test]
    fn selected_root_follows_launch_export_and_local_settings() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join(r"預設 庫\PortaNest");
        let root = temp.path().join("另一 庫");
        fs::create_dir_all(&home)?;
        for path in [home.parent().unwrap(), &root] {
            fs::create_dir_all(path.join("同名"))?;
            fs::write(path.join(r"同名\run.exe"), b"stub")?;
        }
        assert!(startup(&home)?.is_none());
        assert_eq!(choose(&home, home.parent().unwrap())?.platform, home);
        let picked = choose(&home, &root)?;
        assert_eq!(picked.platform, root.join("PortaNest"));
        assert!(!picked.platform.join("PortaNest.exe").exists());
        let mut active = startup(&home)?.unwrap();
        let launch = command(active.platform.parent().unwrap(), &active.apps[0].rel)?;
        assert_eq!(launch.get_program(), root.join(r"同名\run.exe"));
        let file = temp.path().join("清單.efu");
        active.export_efu(&[0], &file)?;
        let text = fs::read_to_string(file)?;
        assert!(text.contains(root.join(r"同名\run.exe").to_str().unwrap()));
        assert!(!text.contains("預設 庫"));
        active.toggle_auto_update()?;
        assert!(active.platform.join(r"Data\PortaNest.ini").is_file());
        assert!(!home.join(r"Data\PortaNest.ini").exists());
        fs::rename(&root, temp.path().join("移走"))?;
        assert!(startup(&home).is_err());
        assert_eq!(
            fs::read_to_string(home.join(SETTING))?,
            root.to_str().unwrap()
        );
        Ok(())
    }

    #[test]
    fn first_start_requires_a_choice_even_beside_a_legacy_menu() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("舊 程式庫");
        let home = root.join("PortableApps.com");
        fs::create_dir_all(home.join("Data"))?;
        let menu = home.join(r"Data\PortableAppsMenu.ini");
        let original = "[DisplayOptions]\nGlobalHotKey=CTRL-ALT-SPACE";
        fs::write(&menu, original)?;
        let config = home.join(SETTING);
        assert_eq!(suggested_root(&home), Some(root.as_path()));
        assert!(startup(&home)?.is_none());
        assert!(!config.exists());
        for empty in ["", "\u{feff}  \r\n\t"] {
            fs::write(&config, empty)?;
            assert!(startup(&home)?.is_none());
            assert_eq!(fs::read_to_string(&config)?, empty);
        }
        assert!(choose(&home, &root)?.hotkey());
        assert_eq!(startup(&home)?.unwrap().platform, home);
        assert!(!root.join("PortaNest").exists());
        assert_eq!(fs::read_to_string(menu)?, original);
        Ok(())
    }

    #[test]
    fn external_start_and_failed_selection_preserve_last_choice() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join(r"release\0.1");
        let root = temp.path().join("軟體庫");
        fs::create_dir_all(&home)?;
        fs::create_dir(&root)?;
        assert!(startup(&home)?.is_none());
        assert!(!home.join(SETTING).exists());
        choose(&home, &root)?;
        let config = home.join(SETTING);
        let saved = fs::read(&config)?;
        let project = temp.path().join("原始碼");
        fs::create_dir_all(project.join("src"))?;
        fs::write(project.join("Cargo.toml"), b"")?;
        fs::write(project.join(r"src\main.rs"), b"")?;
        for bad in [
            Path::new(r"..\軟體庫"),
            root.ancestors().last().unwrap(),
            &root.join(".."),
            &root.join("PortaNest"),
            &root.join("不存在"),
            &project,
        ] {
            assert!(choose(&home, bad).is_err(), "{}", bad.display());
            assert_eq!(fs::read(&config)?, saved);
        }
        fs::rename(&root, temp.path().join("移走"))?;
        assert!(startup(&home).is_err());
        assert!(!root.exists());
        assert_eq!(fs::read(config)?, saved);
        assert!(choose(&home, home.parent().unwrap())?.apps.is_empty());
        Ok(())
    }
}
