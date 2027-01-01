use crate::{catalog::App, manage};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr::{copy_nonoverlapping, null_mut},
    sync::Arc,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    UI::{
        Controls::{ImageList_Add, HIMAGELIST},
        Shell::ExtractIconExW,
        WindowsAndMessaging::*,
    },
};

const LIMIT: usize = 32 * 1024 * 1024;
const MAGIC: &[u8; 4] = b"PNI1";
const OVERHEAD: usize = 8 + 32; // 版本、尺寸與檔案摘要
type Key = [u8; 32];
type Cache = BTreeMap<Key, Arc<[u8]>>;

#[derive(Default)]
pub struct Stats {
    pub hits: usize,
    pub extracted: usize,
    pub failed: usize,
    pub write: &'static str,
}

pub fn size() -> i32 {
    unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(1, 256)
}

fn pixels(size: i32) -> usize {
    (size * size * 4) as usize
}

fn path(platform: &Path) -> io::Result<PathBuf> {
    manage::directory(platform)?;
    let data = platform.join("Data");
    if !data.try_exists()? {
        fs::create_dir(&data)?;
    }
    manage::directory(&data)?;
    let file = data.join("PortaNest.icons");
    match fs::symlink_metadata(&file) {
        Ok(m) if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
            Err(io::Error::other("圖示快取不能是目錄或連結。"))
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(file),
    }
}

fn read(platform: &Path, size: i32) -> Option<Cache> {
    let mut data = Vec::new();
    fs::File::open(path(platform).ok()?)
        .ok()?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut data)
        .ok()?;
    let stride = 32 + pixels(size);
    if !(OVERHEAD..=LIMIT).contains(&data.len())
        || &data[..4] != MAGIC
        || data[4..8] != size.to_le_bytes()
        || !(data.len() - OVERHEAD).is_multiple_of(stride)
    {
        return None;
    }
    let (body, digest) = data.split_at(data.len() - 32);
    if Sha256::digest(body)[..] != *digest {
        return None;
    }
    let mut cache = Cache::new();
    for record in body[8..].chunks_exact(stride) {
        let (key, image) = record.split_at(32);
        if cache.insert(key.try_into().ok()?, image.into()).is_some() {
            return None;
        }
    }
    Some(cache)
}

fn write(platform: &Path, size: i32, cache: &Cache) -> io::Result<()> {
    let file = path(platform)?;
    let mut tmp = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
    let mut digest = Sha256::new();
    let mut append = |bytes: &[u8]| {
        digest.update(bytes);
        tmp.write_all(bytes)
    };
    append(MAGIC)?;
    append(&size.to_le_bytes())?;
    for (key, image) in cache {
        append(key)?;
        append(image)?;
    }
    tmp.write_all(&digest.finalize())?;
    tmp.as_file().sync_all()?;
    tmp.persist(file)?;
    Ok(())
}

fn source(root: &Path, app: &App) -> Option<(Key, PathBuf)> {
    let file = app.icon(root)?;
    let metadata = file.metadata().ok()?;
    let mut hash = Sha256::new();
    hash.update(file.strip_prefix(root).ok()?.as_os_str().as_encoded_bytes());
    hash.update(metadata.file_size().to_le_bytes());
    hash.update(metadata.last_write_time().to_le_bytes());
    Some((hash.finalize().into(), file))
}

pub fn load(
    platform: &Path,
    apps: &[App],
    size: i32,
    cancelled: impl Fn() -> bool,
    mut send: impl FnMut(usize, Arc<[u8]>) -> bool,
) -> Stats {
    let root = platform.parent().unwrap();
    let mut stats = Stats {
        write: "unchanged",
        ..Default::default()
    };
    let cached = read(platform, size);
    let mut changed = cached.is_none();
    let mut old = cached.unwrap_or_default();
    let mut next = Cache::new();
    let mut pending = Vec::new();
    // 先送出命中項目，避免單一慢速 EXE 擋住其他圖示。
    for (index, app) in apps.iter().enumerate() {
        if cancelled() {
            return stats;
        }
        let Some((key, file)) = source(root, app) else {
            stats.failed += 1;
            continue;
        };
        if let Some(image) = old.remove(&key) {
            if !send(index, image.clone()) {
                return stats;
            }
            stats.hits += 1;
            next.insert(key, image);
        } else {
            pending.push((index, key, file));
        }
    }
    let capacity = (LIMIT - OVERHEAD) / (32 + pixels(size));
    for (index, key, file) in pending {
        if cancelled() {
            return stats;
        }
        let Some(image) = (unsafe { extract(&file, size) }) else {
            stats.failed += 1;
            continue;
        };
        if !send(index, image.clone()) {
            return stats;
        }
        stats.extracted += 1;
        if next.len() < capacity {
            next.insert(key, image);
            changed = true;
        }
    }
    if (changed || !old.is_empty()) && !cancelled() {
        stats.write = if write(platform, size, &next).is_ok() {
            "updated"
        } else {
            "unavailable"
        };
    }
    stats
}

unsafe fn bitmap(size: i32) -> (HBITMAP, *mut u8) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    let image = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (image, bits.cast())
}

unsafe fn extract(file: &Path, size: i32) -> Option<Arc<[u8]>> {
    let path = file
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut icon = null_mut();
    if file.extension()?.eq_ignore_ascii_case("ico") {
        icon = LoadImageW(
            null_mut(),
            path.as_ptr(),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        );
    } else {
        ExtractIconExW(path.as_ptr(), 0, null_mut(), &mut icon, 1);
    }
    if icon.is_null() {
        return None;
    }
    let (image, bits) = bitmap(size);
    let dc = CreateCompatibleDC(null_mut());
    let mut result = None;
    if !image.is_null() && !dc.is_null() {
        let previous = SelectObject(dc, image);
        if !previous.is_null() {
            let draw = |flags| {
                bits.write_bytes(0, pixels(size));
                if DrawIconEx(dc, 0, 0, icon, size, size, 0, null_mut(), flags) == 0
                    || GdiFlush() == 0
                {
                    return None;
                }
                Some(std::slice::from_raw_parts(bits, pixels(size)).to_vec())
            };
            result = draw(DI_NORMAL).and_then(|mut bytes| {
                // 舊圖示沒有 Alpha 通道，透明度改由單色遮罩取得。
                if bytes.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
                    let mask = draw(DI_MASK)?;
                    for (pixel, mask) in bytes
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(mask.as_chunks::<4>().0)
                    {
                        pixel[3] = !mask[0];
                    }
                }
                Some(bytes.into())
            });
            SelectObject(dc, previous);
        }
    }
    if !dc.is_null() {
        DeleteDC(dc);
    }
    if !image.is_null() {
        DeleteObject(image);
    }
    DestroyIcon(icon);
    result
}

pub unsafe fn add(list: HIMAGELIST, size: i32, bytes: &[u8]) -> i32 {
    if bytes.len() != pixels(size) {
        return 0;
    }
    let (image, bits) = bitmap(size);
    if image.is_null() {
        return 0;
    }
    copy_nonoverlapping(bytes.as_ptr(), bits, bytes.len());
    let index = ImageList_Add(list, image, null_mut());
    DeleteObject(image);
    index.max(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    #[test]
    fn exe_cache_survives_moving_the_library() -> io::Result<()> {
        let dir = tempfile::tempdir_in("target")?;
        let root = dir.path().join("測試庫");
        fs::create_dir_all(root.join("PortaNest"))?;
        fs::create_dir_all(root.join("普通 程式"))?;
        fs::copy(std::env::current_exe()?, root.join(r"普通 程式\run.exe"))?;
        let run = |root: &Path| {
            let catalog = Catalog::read(&root.join("PortaNest")).unwrap();
            load(&catalog.platform, &catalog.apps, 28, || false, |_, _| true)
        };
        assert_eq!(run(&root).extracted, 1);
        let moved = dir.path().join("另一個位置");
        fs::rename(root, &moved)?;
        assert_eq!(run(&moved).hits, 1);
        fs::File::options()
            .write(true)
            .open(moved.join(r"普通 程式\run.exe"))?
            .set_modified(std::time::SystemTime::UNIX_EPOCH)?;
        assert_eq!(run(&moved).extracted, 1);
        Ok(())
    }

    #[test]
    fn portable_cache_refreshes_only_changed_sources() -> io::Result<()> {
        let dir = tempfile::tempdir_in("target")?;
        let root = dir.path().join("圖示 測試");
        let platform = root.join("PortaNest");
        let info = root.join(r"工具\App\AppInfo");
        fs::create_dir_all(&platform)?;
        fs::create_dir_all(&info)?;
        fs::write(info.join("appinfo.ini"), "[Control]\nStart=run.exe")?;
        fs::write(root.join(r"工具\run.exe"), [])?;
        let ico = info.join("appicon.ico");
        let bytes = include_bytes!("../assets/PortaNest.ico");
        fs::write(&ico, bytes)?;
        let catalog = Catalog::read(&platform)?;
        let run = |size| {
            load(
                &platform,
                &catalog.apps,
                size,
                || false,
                |_, image| {
                    assert_eq!(image.len(), pixels(size));
                    let pixels = image.as_chunks::<4>().0;
                    assert!(pixels.iter().any(|p| p[3] == 0));
                    assert!(pixels.iter().any(|p| p[3] != 0));
                    true
                },
            )
        };
        let first = run(16);
        assert_eq!((first.extracted, first.write), (1, "updated"));
        let cache = path(&platform)?;
        let saved = fs::read(&cache)?;
        assert_eq!(saved.len(), OVERHEAD + 32 + pixels(16));
        let warm = run(16);
        assert_eq!((warm.hits, warm.write), (1, "unchanged"));
        assert_eq!(run(28).extracted, 1);
        let mut changed = bytes.to_vec();
        changed.push(0);
        fs::write(&ico, changed)?;
        assert_eq!(run(28).extracted, 1);
        let mut damaged = saved.clone();
        damaged[50] ^= 1;
        fs::write(&cache, &damaged)?;
        assert_eq!(run(16).extracted, 1);
        fs::write(&cache, &saved[..10])?;
        let lock = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&cache)?;
        let blocked = run(16);
        assert_eq!((blocked.extracted, blocked.write), (1, "unavailable"));
        drop(lock);
        assert_eq!(run(16).write, "updated");
        fs::remove_file(ico)?;
        assert_eq!(run(16).failed, 1);
        assert_eq!(fs::metadata(&cache)?.len(), OVERHEAD as u64);
        assert_eq!(run(16).write, "unchanged");
        Ok(())
    }
}
