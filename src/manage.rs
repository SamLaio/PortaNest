use crate::catalog::{is_platform, Catalog};
use std::{
    fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{CopyFileW, MoveFileW, FILE_ATTRIBUTE_REPARSE_POINT};

#[derive(Clone, Copy)]
pub enum Action {
    Backup,
    Restore,
    Reset,
    Uninstall,
}

fn checked(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(format!(
            "拒絕處理連結或重解析點 {}",
            path.display()
        )));
    }
    Ok(meta)
}

pub(crate) fn directory(path: &Path) -> io::Result<()> {
    if !checked(path)?.is_dir() {
        return Err(io::Error::other("預期的資料夾受到檔案占用"));
    }
    Ok(())
}

// 使用拒絕覆寫的檔案 API，避免把其他程序剛建立的資料替換掉。
pub(crate) fn transfer(src: &Path, dst: &Path, copy: bool) -> io::Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(src), wide(dst));
    let ok = unsafe {
        if copy {
            CopyFileW(from.as_ptr(), to.as_ptr(), 1)
        } else {
            MoveFileW(from.as_ptr(), to.as_ptr())
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn inspect_tree(src: &Path, copy_to: Option<&Path>) -> io::Result<()> {
    let mut stack = vec![src.to_owned()];
    while let Some(current) = stack.pop() {
        let meta = checked(&current)?;
        let dst = copy_to.map(|d| d.join(current.strip_prefix(src).unwrap()));
        if meta.is_dir() {
            if let Some(path) = dst {
                fs::create_dir(path)?;
            }
            for entry in fs::read_dir(current)? {
                stack.push(entry?.path());
            }
        } else if let Some(path) = dst {
            transfer(&current, &path, true)?;
        }
    }
    Ok(())
}

pub fn apply(platform: &Path, rel: &Path, action: Action) -> io::Result<PathBuf> {
    let Some(Component::Normal(folder)) = rel.components().next() else {
        return Err(io::Error::other("套件路徑無效"));
    };
    if is_platform(folder) {
        return Err(io::Error::other("無法管理平台本身"));
    }
    if rel.components().any(|part| {
        !matches!(part, Component::Normal(s) if !s.to_string_lossy().contains(':')
            && !s.to_string_lossy().ends_with([' ', '.']))
    }) {
        return Err(io::Error::other("套件路徑無效"));
    }
    let root = platform
        .parent()
        .ok_or_else(|| io::Error::other("找不到軟體目錄"))?;
    directory(root)?;
    directory(platform)?;
    let app = root.join(folder);
    directory(&app)?;
    if app.canonicalize()? == platform.canonicalize()? {
        return Err(io::Error::other("無法管理平台本身"));
    }
    directory(&app.join("App"))?;
    directory(&app.join(r"App\AppInfo"))?;
    if !checked(&app.join(r"App\AppInfo\appinfo.ini"))?.is_file() {
        return Err(io::Error::other("找不到套件說明檔"));
    }
    let id = Catalog::read(platform)?
        .apps
        .into_iter()
        .find(|entry| entry.rel == rel)
        .and_then(|entry| entry.id)
        .filter(|id| !id.ends_with('.'))
        .ok_or_else(|| io::Error::other("僅支援具有 AppID 的標準套件，請重新整理清單"))?;
    let data = app.join("Data");
    let has_data = match directory(&data) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if !has_data && matches!(action, Action::Backup | Action::Reset) {
        return Err(io::Error::other("這個套件尚無 Data 資料夾"));
    }

    let mut base = platform.to_owned();
    for part in [
        Path::new("Backups"),
        Path::new(folder),
        Path::new(&format!("app-{id}")),
    ] {
        base.push(part);
        match fs::create_dir(&base) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => directory(&base)?,
            result => result?,
        }
    }
    // 僅完成的備份才命名為 Data。中斷的複本、已移出的程式均不參與還原。
    let mut last = 0_u64;
    let mut latest = None;
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        let Ok(seq) = entry.file_name().to_string_lossy().parse::<u64>() else {
            continue;
        };
        directory(&entry.path())?;
        last = last.max(seq);
        let saved = entry.path().join("Data");
        if matches!(action, Action::Restore) && latest.as_ref().is_none_or(|(prev, _)| seq > *prev)
        {
            match directory(&saved) {
                Ok(()) => latest = Some((seq, saved)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
    }
    let slot = base.join(
        last.checked_add(1)
            .ok_or_else(|| io::Error::other("備份序號超出範圍"))?
            .to_string(),
    );
    let saved = slot.join("Data");
    let staging = slot.join("Pending");
    match action {
        Action::Backup => {
            fs::create_dir(&slot)?;
            inspect_tree(&data, Some(&staging))?;
            transfer(&staging, &saved, false)?;
        }
        Action::Reset => {
            inspect_tree(&data, None)?;
            fs::create_dir(&slot)?;
            transfer(&data, &saved, false)?;
        }
        Action::Restore => {
            let (_, source) = latest.ok_or_else(|| io::Error::other("找不到可還原的 Data 備份"))?;
            if has_data {
                inspect_tree(&data, None)?;
            }
            fs::create_dir(&slot)?;
            inspect_tree(&source, Some(&staging))?;
            if has_data {
                transfer(&data, &saved, false)?;
            }
            if let Err(e) = transfer(&staging, &data, false) {
                if has_data && transfer(&saved, &data, false).is_err() {
                    return Err(io::Error::other(format!(
                        "還原失敗，原資料保留在 {}。{e}",
                        saved.display()
                    )));
                }
                return Err(e);
            }
            if !has_data {
                return Ok(data);
            }
        }
        Action::Uninstall => {
            inspect_tree(&app, None)?;
            fs::create_dir(&slot)?;
            let removed = slot.join("Removed");
            fs::create_dir(&removed)?;
            let dst = removed.join(folder);
            transfer(&app, &dst, false)?;
            return Ok(dst);
        }
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    const REL: &str = r"測試 工具\run.exe";
    const FILE: &str = r"設定\原文.txt";

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir_in("target").unwrap();
        let root = dir.path();
        let platform = root.join("PortableApps.com");
        let app = root.join("測試 工具");
        fs::create_dir_all(&platform).unwrap();
        fs::create_dir_all(app.join(r"App\AppInfo")).unwrap();
        fs::write(
            app.join(r"App\AppInfo\appinfo.ini"),
            "[Details]\nAppID=Demo\n[Control]\nStart=run.exe",
        )
        .unwrap();
        fs::write(root.join(REL), "").unwrap();
        fs::create_dir_all(app.join(r"Data\設定")).unwrap();
        fs::write(app.join("Data").join(FILE), "原文").unwrap();
        (dir, platform, app)
    }

    #[test]
    fn data_and_package_recovery() {
        let (_dir, platform, app) = fixture();
        let run = |action| apply(&platform, Path::new(REL), action).unwrap();
        let data = app.join("Data");
        assert!(apply(&platform, Path::new(REL), Action::Restore).is_err());
        let first = run(Action::Backup);
        fs::write(data.join(FILE), "新內容").unwrap();
        let before = run(Action::Restore);
        assert_eq!(fs::read_to_string(before.join(FILE)).unwrap(), "新內容");
        assert_eq!(fs::read_to_string(data.join(FILE)).unwrap(), "原文");
        fs::write(data.join(FILE), "最新").unwrap();
        let reset = run(Action::Reset);
        assert!(!data.exists());
        assert_eq!(run(Action::Restore), data);
        assert_eq!(fs::read_to_string(reset.join(FILE)).unwrap(), "最新");
        let removed = run(Action::Uninstall);
        assert!(!app.exists());
        assert_eq!(
            fs::read_to_string(removed.join("Data").join(FILE)).unwrap(),
            "最新"
        );
        assert_eq!(fs::read_to_string(first.join(FILE)).unwrap(), "原文");
        assert!(removed.join("run.exe").is_file());
    }

    #[test]
    fn interrupted_copy_is_not_restored() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, platform, app) = fixture();
        let run = |action| apply(&platform, Path::new(REL), action);
        let live = app.join("Data").join(FILE);
        let first = run(Action::Backup).unwrap();
        fs::write(&live, "未備份").unwrap();
        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&live)
            .unwrap();
        assert!(run(Action::Backup).is_err());
        drop(lock);
        let old = run(Action::Restore).unwrap();
        assert_eq!(fs::read_to_string(old.join(FILE)).unwrap(), "未備份");
        assert_eq!(fs::read_to_string(live).unwrap(), "原文");
        assert_eq!(fs::read_to_string(first.join(FILE)).unwrap(), "原文");
    }

    #[test]
    fn rejects_non_packages_and_collisions() {
        let (_dir, platform, app) = fixture();
        let standalone = platform.with_file_name("PortaNest");
        fs::create_dir_all(standalone.join(r"App\AppInfo")).unwrap();
        fs::write(
            standalone.join(r"App\AppInfo\appinfo.ini"),
            "[Details]\nAppID=Demo\n[Control]\nStart=run.exe",
        )
        .unwrap();
        fs::write(standalone.join("run.exe"), "").unwrap();
        let plain = platform.parent().unwrap().join("一般");
        fs::create_dir(&plain).unwrap();
        fs::write(plain.join("run.exe"), "保留").unwrap();
        for path in [
            r"一般\run.exe",
            r"PortableApps.com\run.exe",
            r"PortaNest\run.exe",
            r"..\run.exe",
            r"測試 工具\other.exe",
        ] {
            assert!(apply(&platform, Path::new(path), Action::Uninstall).is_err());
        }
        assert!(transfer(&app.join("run.exe"), &plain.join("run.exe"), true).is_err());
        assert!(transfer(&app, &plain, false).is_err());
        assert_eq!(fs::read_to_string(plain.join("run.exe")).unwrap(), "保留");
        fs::write(platform.join("Backups"), "佔用").unwrap();
        assert!(apply(&platform, Path::new(REL), Action::Reset).is_err());
        assert_eq!(
            fs::read_to_string(app.join("Data").join(FILE)).unwrap(),
            "原文"
        );
    }
}
