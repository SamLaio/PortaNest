use crate::{catalog::*, icons, manage, scan};
use std::thread::JoinHandle;
#[path = "shop.rs"]
mod shop;
use shop::*;
use std::{
    cell::RefCell,
    collections::HashSet,
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    sync::{mpsc, Arc},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Controls::{Dialogs::*, *},
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{
            SHBrowseForFolderW, SHGetPathFromIDListEx, ShellExecuteW, Shell_NotifyIconW,
            BFFM_INITIALIZED, BFFM_SETSELECTIONW, BFFM_VALIDATEFAILEDW, BIF_EDITBOX,
            BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BIF_VALIDATE, BROWSEINFOW, GPFIDL_DEFAULT,
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        },
        WindowsAndMessaging::*,
    },
};

const SEARCH: usize = 101;
const FILTER: usize = 102;
const LIST: usize = 103;
const TITLE: usize = 104;
const NAME_EDIT: usize = 105;
const CATEGORY_EDIT: usize = 106;
const STAR: usize = 107;
const HIDE: usize = 108;
const SAVE: usize = 109;
const RESET: usize = 110;
const LAUNCH: usize = 111;
const ADD: usize = 112;
const UPDATE: usize = 113;
const INSTALL: usize = 114;
const EXPORT_EFU: usize = 115;
const REFRESH: usize = 116;
const FILE: usize = 117;
const STATUS: usize = 118;
const NAME_LABEL: usize = 119;
const CAT_LABEL: usize = 120;
const DETAILS: usize = 121;
const HINT: usize = 122;
const MORE: usize = 123;
const OPEN_DIR: usize = 126;
const ADMIN: usize = 127;
const BACKUP: usize = 124;
const RESTORE: usize = 125;
const FACTORY_RESET: usize = 129;
const UNINSTALL: usize = 130;
const STARTUP: usize = 132;
const TRAY: u32 = WM_APP + 1;
const ACTIVITY: usize = 133;
const AUTO_OPTION: usize = 134;
const AUTO_CHECK: usize = 135;
const SCAN_FOLDER: usize = 136;
const CHECK_ON_OPEN: u32 = WM_APP + 2;
const ICON_READY: u32 = WM_APP + 3;
const MIN_WIDTH: i32 = 740;
const MIN_HEIGHT: i32 = 530;

// 視窗尺寸以 96 DPI 定義，先換成實際像素再與工作區比較。
fn initial_size(dpi: i32, work: RECT) -> POINT {
    let fit = |preferred: i32, minimum: i32, available: i32| {
        (preferred * dpi / 96).min(available.max(minimum * dpi / 96))
    };
    POINT {
        x: fit(830, MIN_WIDTH, work.right - work.left),
        y: fit(640, MIN_HEIGHT, work.bottom - work.top),
    }
}

fn restored_placement(
    [left, top, width, height, saved_dpi, maximized]: [i32; 6],
    dpi: i32,
    monitor: impl FnOnce(&RECT) -> Option<MONITORINFO>,
) -> Option<WINDOWPLACEMENT> {
    if width <= 0 || height <= 0 || saved_dpi <= 0 || !matches!(maximized, 0 | 1) {
        return None;
    }
    let scaled_width = width.checked_mul(dpi)? / saved_dpi;
    let scaled_height = height.checked_mul(dpi)? / saved_dpi;
    let info = monitor(&RECT {
        left,
        top,
        right: left.checked_add(width)?,
        bottom: top.checked_add(height)?,
    })?;
    // WINDOWPLACEMENT 的工作區原點在螢幕左上角，排除上方或左側工作列的位移。
    let fit = |pos: i32, size: i32, minimum: i32, start: i32, available: i32| {
        let size = size.min(available).max(minimum * dpi / 96);
        let pos = pos.clamp(start, start + (available - size).max(0));
        (pos, pos + size)
    };
    let work = info.rcWork;
    let (left, right) = fit(
        left,
        scaled_width,
        MIN_WIDTH,
        info.rcMonitor.left,
        work.right - work.left,
    );
    let (top, bottom) = fit(
        top,
        scaled_height,
        MIN_HEIGHT,
        info.rcMonitor.top,
        work.bottom - work.top,
    );
    Some(WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        showCmd: if maximized == 1 {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        } as u32,
        ptMinPosition: POINT { x: -1, y: -1 },
        ptMaxPosition: POINT { x: -1, y: -1 },
        rcNormalPosition: RECT {
            left,
            top,
            right,
            bottom,
        },
        ..Default::default()
    })
}

#[test]
fn restores_normal_bounds_in_monitor_workspace() {
    let restore = |values, dpi| {
        restored_placement(values, dpi, |_| {
            Some(MONITORINFO {
                rcMonitor: RECT {
                    left: -1600,
                    top: 0,
                    right: 0,
                    bottom: 1000,
                },
                rcWork: RECT {
                    left: -1560,
                    top: 40,
                    right: 0,
                    bottom: 1000,
                },
                ..Default::default()
            })
        })
    };
    for (values, dpi, bounds, show) in [
        (
            [-1500, 60, 830, 640, 96, 1],
            96,
            (-1500, 60, -670, 700),
            SW_SHOWMAXIMIZED,
        ),
        (
            [-1500, 60, 830, 640, 96, 0],
            144,
            (-1500, 0, -255, 960),
            SW_SHOWNORMAL,
        ),
        (
            [2500, -800, 2000, 500, 96, 0],
            96,
            (-1600, 0, -40, 530),
            SW_SHOWNORMAL,
        ),
    ] {
        let p = restore(values, dpi).unwrap();
        let r = p.rcNormalPosition;
        assert_eq!((r.left, r.top, r.right, r.bottom), bounds);
        assert_eq!(p.showCmd, show as u32);
    }
    for values in [
        [i32::MAX, 0, 830, 640, 96, 0],
        [-1000, 0, i32::MAX, 640, 96, 0],
        [0, 0, 830, -1, 96, 0],
        [0, 0, 830, 640, 0, 0],
        [0, 0, 830, 640, 96, 2],
    ] {
        assert!(restore(values, 96).is_none());
    }
}

unsafe fn remember_window(ui: &Ui) {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if GetWindowPlacement(ui.window, &mut placement) != 0 {
        let r = placement.rcNormalPosition;
        let maximized = IsZoomed(ui.window) != 0 || placement.flags & WPF_RESTORETOMAXIMIZED != 0;
        // 關閉時若設定檔已變動或無法寫入，保留現有檔案並照常結束。
        let _ = ui.catalog.save_window_placement([
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            ui.dpi,
            maximized as i32,
        ]);
    }
}

#[test]
fn compact_window_scales_and_fits_the_work_area() {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1000,
    };
    for (dpi, width, height) in [(96, 830, 640), (144, 1245, 960), (168, 1452, 1000)] {
        let size = initial_size(dpi, work);
        assert_eq!((size.x, size.y), (width, height));
    }
    let small = initial_size(
        96,
        RECT {
            right: 768,
            bottom: 560,
            ..work
        },
    );
    assert_eq!((small.x, small.y), (768, 560));
}

unsafe fn app_icon(size: i32) -> HICON {
    let width = GetSystemMetrics(size);
    LoadImageW(
        GetModuleHandleW(null()),
        101usize as *const u16,
        IMAGE_ICON,
        width,
        width,
        LR_SHARED,
    )
}

unsafe fn tray(window: HWND, operation: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: app_icon(SM_CXSMICON),
        ..Default::default()
    };
    let tip = wide("PortaNest  ·  可攜軟體管理");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(operation, &data) != 0
}

unsafe fn toggle(hwnd: HWND, can_hide: bool) {
    if can_hide && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
        ShowWindow(hwnd, SW_HIDE);
    } else {
        ShowWindow(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(hwnd);
        let target = if IsWindowVisible(GetDlgItem(hwnd, SHOP_LIST as i32)) != 0 {
            SHOP_SEARCH
        } else {
            SEARCH
        };
        SetFocus(GetDlgItem(hwnd, target as i32));
    }
}

unsafe fn tray_menu(hwnd: HWND) {
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return;
    }
    AppendMenuW(popup, MF_STRING, 1, wide("顯示／隱藏 PortaNest").as_ptr());
    AppendMenuW(popup, MF_STRING, 2, wide("結束").as_ptr());
    let mut point = POINT::default();
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let choice = TrackPopupMenu(
        popup,
        TPM_RETURNCMD | TPM_RIGHTALIGN,
        point.x,
        point.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(popup);
    match choice {
        1 => toggle(hwnd, true),
        2 => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        _ => {}
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("PortaNest").as_ptr(),
            MB_ICONERROR,
        );
    }
}

unsafe fn get_text(hwnd: HWND) -> String {
    let mut text = vec![0; GetWindowTextLengthW(hwnd) as usize + 1];
    let n = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
    String::from_utf16_lossy(&text[..n as usize])
}

unsafe fn pick_library(owner: HWND, current: Option<&Path>) -> io::Result<Option<PathBuf>> {
    unsafe extern "system" fn browse(hwnd: HWND, msg: u32, _: LPARAM, initial: LPARAM) -> i32 {
        if msg == BFFM_INITIALIZED && initial != 0 {
            SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, initial);
        }
        if msg == BFFM_VALIDATEFAILEDW {
            MessageBoxW(
                hwnd,
                wide("找不到資料夾，請確認路徑。").as_ptr(),
                wide("PortaNest").as_ptr(),
                MB_ICONWARNING,
            );
            return 1;
        }
        0
    }
    let initial = current.map(|p| wide(&p.to_string_lossy()));
    let title = wide(
        "請選擇程式庫資料夾，例如 C:\\PortableApps，然後按「確定」。\n掃描、安裝、更新與備份都會使用此位置。",
    );
    let info = BROWSEINFOW {
        hwndOwner: owner,
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | BIF_NEWDIALOGSTYLE | BIF_VALIDATE,
        lpfn: Some(browse),
        lParam: initial.as_ref().map_or(0, |s| s.as_ptr() as isize),
        ..Default::default()
    };
    if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
        return Err(io::Error::other("無法初始化資料夾選擇器。"));
    }
    let item = SHBrowseForFolderW(&info);
    let mut path = vec![0u16; 32768];
    let valid = !item.is_null()
        && SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, GPFIDL_DEFAULT) != 0;
    CoTaskMemFree(item.cast());
    CoUninitialize();
    if item.is_null() {
        return Ok(None);
    }
    if !valid {
        return Err(io::Error::other("請選擇有效的本機資料夾。"));
    }
    let len = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&path[..len]))))
}

unsafe fn startup_library(home: &Path) -> io::Result<Option<Catalog>> {
    let mut result = scan::startup(home);
    loop {
        match result {
            Ok(Some(catalog)) => return Ok(Some(catalog)),
            Err(e) => {
                if MessageBoxW(
                    null_mut(),
                    wide(&format!(
                        "{e}\n\n按「確定」重新選擇程式庫，或「取消」結束。"
                    ))
                    .as_ptr(),
                    wide("無法開啟程式庫").as_ptr(),
                    MB_OKCANCEL | MB_ICONWARNING,
                ) != IDOK
                {
                    return Ok(None);
                }
            }
            Ok(None) => {}
        }
        let Some(root) = pick_library(null_mut(), scan::suggested_root(home))? else {
            return Ok(None);
        };
        result = scan::choose(home, &root).map(Some);
    }
}

unsafe fn efu_destination(owner: HWND) -> io::Result<Option<PathBuf>> {
    let mut buffer = wide("PortaNest.efu");
    buffer.resize(32768, 0);
    let filter = wide("Everything 檔案清單 (*.efu)\0*.efu\0");
    let extension = wide("efu");
    let title = wide("匯出 EFU");
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_NOTESTFILECREATE,
        ..Default::default()
    };
    if GetSaveFileNameW(&mut ofn) == 0 {
        let code = CommDlgExtendedError();
        if code != 0 {
            return Err(io::Error::other(format!("無法選擇匯出位置（{code}）")));
        }
        return Ok(None);
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..len]))))
}

unsafe fn installer(owner: HWND) -> io::Result<Option<Child>> {
    let mut buffer = vec![0u16; 32768];
    let filter = wide("PortableApps 安裝檔 (*.paf.exe)\0*.paf.exe\0");
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
        ..Default::default()
    };
    if GetOpenFileNameW(&mut ofn) == 0 {
        let code = CommDlgExtendedError();
        if code != 0 {
            return Err(io::Error::other(format!("無法選取檔案（{code}）")));
        }
        return Ok(None);
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(OsString::from_wide(&buffer[..len]));
    if !path.is_absolute()
        || !path.is_file()
        || !path.to_string_lossy().to_lowercase().ends_with(".paf.exe")
    {
        return Err(io::Error::other("請選取 .paf.exe 安裝檔。"));
    }
    let message = format!(
        "即將執行安裝程式，請確認來源可信並在精靈中核對目標位置。\n\n{}\n\n確定執行？",
        path.display()
    );
    if MessageBoxW(
        owner,
        wide(&message).as_ptr(),
        wide("安裝本機軟體").as_ptr(),
        MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
    ) != IDYES
    {
        return Ok(None);
    }
    Command::new(&path)
        .current_dir(path.parent().unwrap())
        .spawn()
        .map(Some)
}

struct IconJob {
    _active: Arc<()>,
    results: mpsc::Receiver<(usize, Arc<[u8]>)>,
}

struct Ui {
    window: HWND,
    home: PathBuf,
    catalog: Catalog,
    shown: Vec<usize>,
    categories: Vec<String>,
    child: Option<(Child, HashSet<PathBuf>)>,
    shop: Shop,
    management: Option<JoinHandle<io::Result<PathBuf>>>,
    dpi: i32,
    icons: HIMAGELIST,
    icon_job: Option<IconJob>,
    icon_rows: Vec<Option<usize>>,
    loaded: Vec<i32>,
    tray_ready: bool,
    taskbar_created: u32,
    selection: Option<usize>,
}

thread_local! {static UI:RefCell<Option<Ui>>=const{RefCell::new(None)};}

impl Ui {
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    unsafe fn control(&self, id: usize) -> HWND {
        GetDlgItem(self.window, id as i32)
    }
    unsafe fn set(&self, id: usize, text: &str) {
        SetWindowTextW(self.control(id), wide(text).as_ptr());
    }
    unsafe fn msg(&self, id: usize, msg: u32, w: usize, l: isize) -> isize {
        SendMessageW(self.control(id), msg, w, l)
    }
    unsafe fn clear_icons(&mut self) {
        self.icon_job = None;
        self.loaded = vec![0; self.catalog.apps.len()];
        if self.icons == 0 {
            return;
        }
        ImageList_Remove(self.icons, -1);
        ImageList_ReplaceIcon(self.icons, -1, LoadIconW(null_mut(), IDI_APPLICATION));
        let window = self.window as isize;
        let platform = self.catalog.platform.clone();
        let apps = self.catalog.apps.clone();
        let size = icons::size();
        let active = Arc::new(());
        let worker = Arc::downgrade(&active);
        let (sender, results) = mpsc::sync_channel(128);
        // 重建清單時捨棄整個舊通道，延遲回來的圖示不會套在新項目上。
        if std::thread::Builder::new()
            .spawn(move || {
                icons::load(
                    &platform,
                    &apps,
                    size,
                    || worker.strong_count() == 0,
                    |index, image| {
                        if sender.send((index, image)).is_err() {
                            return false;
                        }
                        PostMessageW(window as HWND, ICON_READY, 0, 0);
                        true
                    },
                );
            })
            .is_ok()
        {
            self.icon_job = Some(IconJob {
                _active: active,
                results,
            });
        }
    }

    unsafe fn load_icons(&mut self) {
        let Some(job) = &self.icon_job else {
            return;
        };
        for (index, image) in job.results.try_iter().take(64) {
            self.loaded[index] = icons::add(self.icons, icons::size(), &image);
            if let Some(row) = self.icon_rows[index] {
                let mut item = LVITEMW {
                    mask: LVIF_IMAGE,
                    iItem: row as i32,
                    iImage: self.loaded[index],
                    ..Default::default()
                };
                self.msg(LIST, LVM_SETITEMW, 0, &mut item as *mut _ as isize);
            }
        }
    }

    unsafe fn create(&mut self, normal: HFONT, bold: HFONT) -> io::Result<()> {
        let edit = ES_AUTOHSCROLL as u32;
        let dropdown = CBS_DROPDOWNLIST as u32 | WS_VSCROLL;
        let list = LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | WS_VSCROLL;
        const SS_NOPREFIX: u32 = 0x80;
        const SS_NOTIFY: u32 = 0x100;
        const SS_ENDELLIPSIS: u32 = 0x4000;
        const SS_PATHELLIPSIS: u32 = 0x8000;
        for (id, class, label, style) in [
            (TITLE, "STATIC", "PortaNest", 0),
            (ACTIVITY, "STATIC", "", 0),
            (ADD, "BUTTON", "安裝新軟體", 0),
            (UPDATE, "BUTTON", "檢查更新", 0),
            (INSTALL, "BUTTON", "本機安裝", 0),
            (EXPORT_EFU, "BUTTON", "匯出 EFU", 0),
            (SEARCH, "EDIT", "", edit),
            (FILTER, "COMBOBOX", "", dropdown),
            (REFRESH, "BUTTON", "重新整理", 0),
            (LIST, "SysListView32", "", list),
            (DETAILS, "STATIC", "軟體設定", 0),
            (NAME_LABEL, "STATIC", "顯示名稱", 0),
            (NAME_EDIT, "EDIT", "", edit),
            (CAT_LABEL, "STATIC", "分類", 0),
            (CATEGORY_EDIT, "EDIT", "", edit),
            (STAR, "BUTTON", "我的最愛", BS_AUTOCHECKBOX as u32),
            (HIDE, "BUTTON", "隱藏", BS_AUTOCHECKBOX as u32),
            (SAVE, "BUTTON", "儲存設定", 0),
            (RESET, "BUTTON", "還原顯示", 0),
            (MORE, "BUTTON", "更多 ▾", 0),
            (FILE, "STATIC", "", SS_NOPREFIX | SS_PATHELLIPSIS),
            (LAUNCH, "BUTTON", "啟動軟體", BS_DEFPUSHBUTTON as u32),
            (STATUS, "STATIC", "", SS_NOPREFIX | SS_ENDELLIPSIS),
            (HINT, "STATIC", "", 0),
            (SHOP_TITLE, "STATIC", "", 0),
            (SHOP_SEARCH, "EDIT", "", edit),
            (SHOP_CATEGORY_LABEL, "STATIC", "用途分類", 0),
            (SHOP_CATEGORY, "COMBOBOX", "", dropdown),
            (SHOP_FORMAT_LABEL, "STATIC", "格式", 0),
            (SHOP_FORMAT, "COMBOBOX", "", dropdown),
            (SHOP_PREV, "BUTTON", "上一頁", 0),
            (SHOP_PAGE, "STATIC", "", 1),
            (SHOP_NEXT, "BUTTON", "下一頁", 0),
            (SHOP_RELOAD, "BUTTON", "重新整理", 0),
            (SHOP_LIST, "SysListView32", "", list),
            (SHOP_STATUS, "STATIC", "", SS_NOPREFIX | SS_NOTIFY),
            (SHOP_ALL, "BUTTON", "全選本頁", 0),
            (SHOP_BACK, "BUTTON", "返回", 0),
            (SHOP_GO, "BUTTON", "安裝所選", 0),
        ] {
            let ex = if class == "EDIT" || matches!(id, LIST | SHOP_LIST) {
                WS_EX_CLIENTEDGE
            } else {
                0
            };
            let tab = if class == "STATIC" { 0 } else { WS_TABSTOP };
            let h = CreateWindowExW(
                ex,
                wide(class).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | (if id < SHOP_TITLE { WS_VISIBLE } else { 0 }) | tab | style,
                0,
                0,
                0,
                0,
                self.window,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let font = if matches!(id, TITLE | DETAILS | SHOP_TITLE) {
                bold
            } else {
                normal
            };
            SendMessageW(h, WM_SETFONT, font as usize, 0);
        }
        self.create_shop();
        self.msg(
            SEARCH,
            EM_SETCUEBANNER,
            1,
            wide("搜尋軟體、分類或檔名").as_ptr() as isize,
        );
        self.msg(
            LIST,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as isize,
        );
        SetWindowTheme(self.control(LIST), wide("Explorer").as_ptr(), null());
        for (i, title) in ["軟體名稱", "版本", "次數"].iter().enumerate() {
            let mut text = wide(title);
            let mut col = LVCOLUMNW {
                mask: LVCF_TEXT,
                pszText: text.as_mut_ptr(),
                ..Default::default()
            };
            self.msg(LIST, LVM_INSERTCOLUMNW, i, &mut col as *mut _ as isize);
        }
        // 圖示清單隨 ListView 釋放，背景工作只傳送像素。
        let size = icons::size();
        self.icons = ImageList_Create(size, size, ILC_COLOR32 | ILC_MASK, 16, 16);
        self.msg(LIST, LVM_SETIMAGELIST, LVSIL_SMALL as usize, self.icons);
        self.clear_icons();
        SetTimer(self.window, 2, 125, None);
        self.layout();
        self.categories();
        self.filter();
        Ok(())
    }

    unsafe fn layout(&self) {
        let mut r = RECT::default();
        GetClientRect(self.window, &mut r);
        let width = r.right * 96 / self.dpi;
        let height = r.bottom * 96 / self.dpi;
        let panel = (width / 4 + 16).clamp(210, 246);
        let side = width - panel - 18;
        let place = |id, x, y, w, h| {
            MoveWindow(
                self.control(id),
                self.px(x),
                self.px(y),
                self.px(w),
                self.px(h),
                1,
            );
        };
        place(TITLE, 20, 17, 124, 36);
        place(ACTIVITY, 144, 20, width - 564, 32);
        place(ADD, width - 414, 15, 104, 34);
        place(UPDATE, width - 302, 15, 88, 34);
        place(INSTALL, width - 206, 15, 88, 34);
        place(EXPORT_EFU, width - 110, 15, 92, 34);
        place(SHOP_TITLE, 18, 17, 126, 36);
        place(SHOP_PREV, width - 372, 15, 78, 34);
        place(SHOP_PAGE, width - 293, 21, 76, 28);
        place(SHOP_NEXT, width - 216, 15, 78, 34);
        place(SHOP_RELOAD, width - 130, 15, 112, 34);
        place(SHOP_SEARCH, 18, 62, width - 514, 30);
        place(SHOP_CATEGORY_LABEL, width - 480, 66, 70, 26);
        place(SHOP_CATEGORY, width - 406, 62, 176, 340);
        place(SHOP_FORMAT_LABEL, width - 214, 66, 38, 26);
        place(SHOP_FORMAT, width - 172, 62, 154, 180);
        place(SHOP_LIST, 18, 105, width - 36, height - 183);
        place(SHOP_STATUS, 18, height - 65, width - 417, 60);
        place(SHOP_ALL, width - 391, height - 58, 126, 38);
        place(SHOP_BACK, width - 257, height - 58, 110, 38);
        place(SHOP_GO, width - 139, height - 58, 121, 38);
        place(SEARCH, 18, 66, side - 284, 30);
        place(FILTER, side - 258, 66, 146, 340);
        place(REFRESH, side - 104, 65, 88, 32);
        place(LIST, 18, 108, side - 34, height - 156);
        // 預留邊框與垂直捲軸，剩餘空間全部給軟體名稱。
        let columns = |id, total: i32, rest: &[i32]| {
            let name = total - 24 - rest.iter().sum::<i32>();
            for (i, w) in std::iter::once(name)
                .chain(rest.iter().copied())
                .enumerate()
            {
                self.msg(id, LVM_SETCOLUMNWIDTH, i, self.px(w) as isize);
            }
        };
        columns(LIST, side - 34, &[104, 54]);
        columns(SHOP_LIST, width - 36, &self.shop.column_widths());
        place(DETAILS, side, 65, panel, 36);
        place(NAME_LABEL, side, 110, panel, 24);
        place(NAME_EDIT, side, 135, panel, 30);
        place(CAT_LABEL, side, 181, panel, 24);
        place(CATEGORY_EDIT, side, 206, panel, 30);
        place(STAR, side, 248, panel - 88, 30);
        place(HIDE, side + panel - 80, 248, 80, 30);
        let half = (panel - 8) / 2;
        place(SAVE, side, 293, half, 34);
        place(RESET, side + half + 8, 293, panel - half - 8, 34);
        place(FILE, side, 346, panel, 32);
        place(LAUNCH, side, height - 92, panel - 88, 44);
        place(MORE, side + panel - 80, height - 92, 80, 44);
        place(STATUS, 18, height - 36, width - 355, 24);
        place(HINT, width - 326, height - 36, 315, 24);
    }

    unsafe fn categories(&mut self) {
        let old = self.msg(FILTER, CB_GETCURSEL, 0, 0) as usize;
        let keep = self.categories.get(old).cloned();
        let mut categories = self
            .catalog
            .apps
            .iter()
            .map(|a| a.category.clone())
            .collect::<Vec<_>>();
        categories.sort();
        categories.dedup();
        self.categories = vec!["全部軟體".into(), "我的最愛".into(), "已隱藏".into()];
        self.categories.extend(categories);
        self.msg(FILTER, CB_RESETCONTENT, 0, 0);
        for text in &self.categories {
            self.msg(FILTER, CB_ADDSTRING, 0, wide(text).as_ptr() as isize);
        }
        let index = self
            .categories
            .iter()
            .position(|c| Some(c) == keep.as_ref())
            .unwrap_or(0);
        self.msg(FILTER, CB_SETCURSEL, index, 0);
    }

    unsafe fn selected(&self) -> Option<usize> {
        let row = self.msg(LIST, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let index = self.shown.get(row as usize).copied()?;
        if self.msg(LIST, LVM_ISGROUPVIEWENABLED, 0, 0) != 0 {
            let mut item = LVITEMW {
                mask: LVIF_GROUPID,
                iItem: row as i32,
                ..Default::default()
            };
            self.msg(LIST, LVM_GETITEMW, 0, &mut item as *mut _ as isize);
            if self.msg(
                LIST,
                LVM_GETGROUPSTATE,
                item.iGroupId as usize,
                LVGS_COLLAPSED as isize,
            ) != 0
            {
                return None;
            }
        }
        Some(index)
    }
    unsafe fn sync_selection(&mut self) {
        // 原生群組收合不一定送出 LVN_ITEMCHANGED；只有實際選取變更才重填欄位。
        if self.selection != self.selected() {
            self.details();
        }
    }

    unsafe fn details(&mut self) {
        self.selection = self.selected();
        let app = self.selection.map(|i| &self.catalog.apps[i]);
        for id in [NAME_EDIT, CATEGORY_EDIT, STAR, HIDE, SAVE, RESET, LAUNCH] {
            EnableWindow(
                self.control(id),
                (app.is_some() && self.management.is_none()) as i32,
            );
        }
        self.set(NAME_EDIT, app.map_or("", |a| &a.name));
        self.set(CATEGORY_EDIT, app.map_or("", |a| &a.category));
        self.msg(
            STAR,
            BM_SETCHECK,
            app.is_some_and(|a| a.favorite) as usize,
            0,
        );
        self.msg(HIDE, BM_SETCHECK, app.is_some_and(|a| a.hidden) as usize, 0);
        self.set(
            FILE,
            &app.map_or_else(
                || {
                    if self.shown.is_empty() {
                        "沒有符合的軟體".into()
                    } else {
                        "請選取軟體".into()
                    }
                },
                |a| a.rel.display().to_string(),
            ),
        );
    }

    unsafe fn group_rows(&self) -> bool {
        if self.shown.is_empty() {
            return true;
        }
        if self.msg(LIST, LVM_ENABLEGROUPVIEW, 1, 0) == -1 {
            return false;
        }
        let category = |i: usize| self.catalog.apps[i].category.as_str();
        let mut first = 0;
        for rows in self.shown.chunk_by(|&a, &b| category(a) == category(b)) {
            let mut title = wide(&format!("{}  ({})", category(rows[0]), rows.len()));
            let mut group = LVGROUP {
                cbSize: size_of::<LVGROUP>() as u32,
                mask: LVGF_HEADER | LVGF_GROUPID | LVGF_STATE,
                pszHeader: title.as_mut_ptr(),
                cchHeader: (title.len() - 1) as i32,
                iGroupId: first as i32 + 1,
                stateMask: LVGS_COLLAPSIBLE,
                state: LVGS_COLLAPSIBLE,
                ..Default::default()
            };
            if self.msg(
                LIST,
                LVM_INSERTGROUP,
                usize::MAX,
                &mut group as *mut _ as isize,
            ) == -1
            {
                return false;
            }
            for row in first..first + rows.len() {
                let mut item = LVITEMW {
                    mask: LVIF_GROUPID,
                    iItem: row as i32,
                    iGroupId: group.iGroupId,
                    ..Default::default()
                };
                if self.msg(LIST, LVM_SETITEMW, 0, &mut item as *mut _ as isize) == 0 {
                    return false;
                }
            }
            first += rows.len();
        }
        self.msg(LIST, LVM_ISGROUPVIEWENABLED, 0, 0) != 0
    }

    unsafe fn filter(&mut self) {
        let query = get_text(self.control(SEARCH)).trim().to_lowercase();
        let filter = self.msg(FILTER, CB_GETCURSEL, 0, 0) as usize;
        self.msg(LIST, WM_SETREDRAW, 0, 0);
        self.msg(LIST, LVM_ENABLEGROUPVIEW, 0, 0);
        self.msg(LIST, LVM_REMOVEALLGROUPS, 0, 0);
        self.msg(LIST, LVM_DELETEALLITEMS, 0, 0);
        self.shown = self.catalog.rows(&query, filter, &self.categories);
        self.icon_rows = vec![None; self.catalog.apps.len()];
        for (row, &index) in self.shown.iter().enumerate() {
            self.icon_rows[index] = Some(row);
            let a = &self.catalog.apps[index];
            let name = if a.favorite {
                format!("★ {}", a.name)
            } else {
                a.name.clone()
            };
            for (i, s) in [name.as_str(), a.version.as_str(), &a.runs.to_string()]
                .iter()
                .enumerate()
            {
                let mut text = wide(s);
                let mut item = LVITEMW {
                    mask: if i == 0 {
                        LVIF_TEXT | LVIF_IMAGE
                    } else {
                        LVIF_TEXT
                    },
                    iImage: self.loaded[index],
                    iItem: row as i32,
                    iSubItem: i as i32,
                    pszText: text.as_mut_ptr(),
                    ..Default::default()
                };
                self.msg(
                    LIST,
                    if i == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    },
                    row,
                    &mut item as *mut _ as isize,
                );
            }
        }
        let groups = self.group_rows();
        if !groups {
            self.msg(LIST, LVM_ENABLEGROUPVIEW, 0, 0);
            for (row, &index) in self.shown.iter().enumerate() {
                let mut category = wide(&self.catalog.apps[index].category);
                let mut item = LVITEMW {
                    iSubItem: 1,
                    pszText: category.as_mut_ptr(),
                    ..Default::default()
                };
                self.msg(LIST, LVM_SETITEMTEXTW, row, &mut item as *mut _ as isize);
            }
        }
        let mut title = wide(if groups { "版本" } else { "分類" });
        let mut column = LVCOLUMNW {
            mask: LVCF_TEXT,
            pszText: title.as_mut_ptr(),
            ..Default::default()
        };
        self.msg(LIST, LVM_SETCOLUMNW, 1, &mut column as *mut _ as isize);
        if !self.shown.is_empty() {
            let state = LVIS_SELECTED | LVIS_FOCUSED;
            let mut item = LVITEMW {
                state,
                stateMask: state,
                ..Default::default()
            };
            self.msg(LIST, LVM_SETITEMSTATE, 0, &mut item as *mut _ as isize);
        }
        self.msg(LIST, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.control(LIST), null(), 1);
        let mut status = format!(
            "顯示 {} 項  /  共 {} 項",
            self.shown.len(),
            self.catalog.apps.len()
        );
        if self.catalog.skipped > 0 {
            status.push_str(&format!("    略過 {} 項", self.catalog.skipped));
        }
        self.set(STATUS, &status);
        self.details();
    }

    unsafe fn refresh(&mut self) -> io::Result<()> {
        self.rebuild(Catalog::read(&self.catalog.platform)?);
        Ok(())
    }

    unsafe fn library_settings(&self) {
        let root = self.catalog.platform.parent().unwrap();
        SetWindowTextW(
            self.window,
            wide(&format!(
                "PortaNest  ·  可攜軟體管理  ·  {}",
                root.display()
            ))
            .as_ptr(),
        );
        UnregisterHotKey(self.window, 1);
        let hint = if !self.catalog.hotkey() {
            "雙擊啟動    Ctrl+F 搜尋    F5 重新整理"
        } else if RegisterHotKey(
            self.window,
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            VK_SPACE as u32,
        ) != 0
        {
            "Ctrl+Alt+Space 切換    Ctrl+F 搜尋    F5"
        } else {
            "Ctrl+Alt+Space 已被使用    Ctrl+F 搜尋"
        };
        self.set(HINT, hint);
    }

    unsafe fn change_library(&mut self) -> io::Result<()> {
        if self
            .selected()
            .is_some_and(|i| !self.edits(&self.catalog.apps[i]).is_empty())
            && MessageBoxW(
                self.window,
                wide("軟體設定尚未儲存，確定放棄變更並切換掃描資料夾？").as_ptr(),
                wide("PortaNest").as_ptr(),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
            ) != IDYES
        {
            return Ok(());
        }
        let Some(root) = pick_library(self.window, self.catalog.platform.parent())? else {
            return Ok(());
        };
        let next = scan::choose(&self.home, &root)?;
        // 捨棄舊庫的背景查詢，避免沿用舊版號或勾選項目。
        self.shop = Shop::default();
        self.set(ACTIVITY, "");
        self.set(SEARCH, "");
        self.msg(FILTER, CB_SETCURSEL, 0, 0);
        self.shown.clear();
        self.rebuild(next);
        self.library_settings();
        SetFocus(self.control(SEARCH));
        Ok(())
    }

    unsafe fn rebuild(&mut self, catalog: Catalog) {
        let previous = self.selected().map(|i| self.catalog.apps[i].rel.clone());
        self.catalog = catalog;
        self.clear_icons();
        self.categories();
        self.filter();
        if let Some(row) = self
            .shown
            .iter()
            .position(|&i| Some(&self.catalog.apps[i].rel) == previous.as_ref())
        {
            self.focus_row(row);
        }
    }

    unsafe fn focus_row(&mut self, row: usize) {
        let state = LVIS_FOCUSED | LVIS_SELECTED;
        let mut item = LVITEMW {
            state,
            stateMask: state,
            ..Default::default()
        };
        self.msg(LIST, LVM_SETITEMSTATE, row, &mut item as *mut _ as isize);
        self.msg(LIST, LVM_ENSUREVISIBLE, row, 0);
        self.details();
    }

    unsafe fn popup(&self, point: POINT) -> usize {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        let selected = self.selected().map(|i| &self.catalog.apps[i]);
        for (action, label) in [
            (LAUNCH, "啟動軟體"),
            (OPEN_DIR, "開啟所在資料夾"),
            (ADMIN, "以系統管理員身分執行"),
            (0, ""),
            (BACKUP, "備份軟體資料…"),
            (RESTORE, "還原最近備份…"),
            (FACTORY_RESET, "重設軟體資料…"),
            (UNINSTALL, "移除軟體並保留備份…"),
            (0, ""),
            (AUTO_OPTION, "啟動時檢查更新"),
            (STARTUP, "執行自動啟動清單…"),
            (0, ""),
            (SCAN_FOLDER, "選擇掃描資料夾…"),
        ] {
            let disabled = match action {
                LAUNCH | OPEN_DIR | ADMIN => selected.is_none(),
                STARTUP => !self.catalog.apps.iter().any(|a| a.auto_start),
                SCAN_FOLDER => self.child.is_some(),
                BACKUP | RESTORE | FACTORY_RESET | UNINSTALL => {
                    self.child.is_some() || selected.is_none_or(|a| a.id.is_none())
                }
                _ => false,
            };
            AppendMenuW(
                menu,
                if action == 0 {
                    MF_SEPARATOR
                } else if disabled {
                    MF_GRAYED
                } else if action == AUTO_OPTION && self.catalog.auto_update() {
                    MF_CHECKED
                } else {
                    MF_STRING
                },
                action,
                wide(label).as_ptr(),
            );
        }
        let action = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTALIGN,
            point.x,
            point.y,
            0,
            self.window,
            null(),
        );
        DestroyMenu(menu);
        action as usize
    }

    unsafe fn edits(&self, app: &App) -> Vec<(&'static str, Option<String>)> {
        let mut changes = Vec::new();
        for (key, ctrl, orig) in [
            (NAME, NAME_EDIT, &app.name),
            (CATEGORY, CATEGORY_EDIT, &app.category),
        ] {
            let value = get_text(self.control(ctrl));
            if &value != orig {
                changes.push((key, Some(value)));
            }
        }
        for (key, ctrl, orig) in [(FAVORITE, STAR, app.favorite), (HIDDEN, HIDE, app.hidden)] {
            let value = self.msg(ctrl, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
            if value != orig {
                changes.push((key, Some(value.to_string())));
            }
        }
        changes
    }

    unsafe fn tool_finished(&mut self) -> io::Result<()> {
        let Some((child, _)) = self.child.as_mut() else {
            return Ok(());
        };
        let exit = child.try_wait();
        if matches!(exit, Ok(None)) {
            return Ok(());
        }
        let (_, before) = self.child.take().unwrap();
        KillTimer(self.window, 1);
        self.set(ACTIVITY, "");
        for id in [ADD, UPDATE, INSTALL] {
            EnableWindow(self.control(id), 1);
        }
        let exit = exit?;
        self.rescan(&before, "本機安裝程式已結束")?;
        if let Some(exit) = exit {
            if !exit.success() {
                return Err(io::Error::other(format!(
                    "本機安裝程式回報 {exit}，可能已取消或未完成。"
                )));
            }
        }
        Ok(())
    }

    unsafe fn rescan(&mut self, before: &HashSet<PathBuf>, status: &str) -> io::Result<()> {
        let next = Catalog::read(&self.catalog.platform)
            .map_err(|e| io::Error::other(format!("工具已結束，無法重新整理軟體清單。\n{e}")))?;
        if self.catalog.apps == next.apps && self.catalog.skipped == next.skipped {
            self.catalog = next;
        } else if self
            .selected()
            .is_some_and(|i| !self.edits(&self.catalog.apps[i]).is_empty())
        {
            self.set(
                STATUS,
                &format!("{status}，清單有變動，儲存編輯後將重新整理。"),
            );
            return Ok(());
        } else {
            self.rebuild(next);
        }
        let new_items = self
            .catalog
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| !before.contains(&a.rel));
        let new_visible = new_items
            .clone()
            .find(|(_, a)| !a.hidden)
            .map(|(index, _)| index);
        let count = new_items.count();
        let mut cleared = false;
        if let Some(index) = new_visible {
            if !self.shown.contains(&index) {
                self.set(SEARCH, "");
                self.msg(FILTER, CB_SETCURSEL, 0, 0);
                self.filter();
                cleared = true;
            }
            if let Some(row) = self.shown.iter().position(|&i| i == index) {
                self.focus_row(row);
            }
        }

        let suffix = if cleared {
            "，已清除篩選"
        } else if count > 0 && new_visible.is_none() {
            "，請查看已隱藏"
        } else {
            ""
        };
        self.set(
            STATUS,
            &format!("{status}，已重新整理，新增 {count} 項{suffix}"),
        );
        Ok(())
    }

    unsafe fn manage(&mut self, id: usize) -> io::Result<()> {
        let Some(index) = self.selected() else {
            return Ok(());
        };
        let app = &self.catalog.apps[index];
        if app.id.is_none() {
            return Err(io::Error::other("此操作僅支援具備 AppID 的標準套件。"));
        }
        let (action, summary) = match id {
            BACKUP => (manage::Action::Backup, "備份這個套件的 Data 資料夾。"),
            RESTORE => (
                manage::Action::Restore,
                "以最近備份還原套件的 Data 資料夾，並保留目前資料。",
            ),
            FACTORY_RESET => (
                manage::Action::Reset,
                "移出 Data 資料夾至備份區。下次啟動此套件將使用預設設定。",
            ),
            UNINSTALL => (
                manage::Action::Uninstall,
                "將整個套件和資料移至備份區，同一套件的所有啟動項目都會從清單移除。",
            ),
            _ => return Ok(()),
        };
        let message = format!(
            "{}\n{}\n\n{summary}\n請先關閉這個套件的所有程式。確定繼續？",
            app.name,
            app.rel.display()
        );
        if MessageBoxW(
            self.window,
            wide(&message).as_ptr(),
            wide("管理軟體").as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) != IDYES
        {
            return Ok(());
        }
        let rel = app.rel.clone();
        let platform = self.catalog.platform.clone();
        self.management = Some(
            std::thread::Builder::new().spawn(move || manage::apply(&platform, &rel, action))?,
        );
        self.set(ACTIVITY, "正在處理軟體資料…");
        self.set(STATUS, "操作完成前，請勿啟動此軟體或移除磁碟。");
        for button in [
            MORE, ADD, UPDATE, INSTALL, LAUNCH, SAVE, RESET, REFRESH, EXPORT_EFU,
        ] {
            EnableWindow(self.control(button), 0);
        }
        Ok(())
    }

    unsafe fn poll_management(&mut self) -> io::Result<()> {
        if !self
            .management
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            return Ok(());
        }
        let result = self
            .management
            .take()
            .unwrap()
            .join()
            .map_err(|_| io::Error::other("管理工作異常結束。"));
        self.set(ACTIVITY, "");
        for button in [MORE, ADD, UPDATE, INSTALL, REFRESH, EXPORT_EFU] {
            EnableWindow(self.control(button), 1);
        }
        self.details();
        let path = result??;
        self.refresh()?;
        self.set(STATUS, "已完成管理操作並重新整理清單。");
        MessageBoxW(
            self.window,
            wide(&format!("操作完成。資料位置\n{}", path.display())).as_ptr(),
            wide("管理軟體").as_ptr(),
            MB_ICONINFORMATION,
        );
        Ok(())
    }

    unsafe fn action(&mut self, id: usize) -> io::Result<()> {
        if self.management.is_some() {
            return Ok(());
        }
        if self.shop.visible() {
            return self.shop_action(id);
        }
        let id = if id == MORE {
            let mut r = RECT::default();
            GetWindowRect(self.control(MORE), &mut r);
            self.popup(POINT {
                x: r.right,
                y: r.bottom,
            })
        } else {
            id
        };
        match id {
            REFRESH => self.refresh()?,
            SCAN_FOLDER if self.child.is_none() => self.change_library()?,
            EXPORT_EFU => {
                if self.shown.is_empty() {
                    self.set(STATUS, "目前清單沒有可匯出的軟體。");
                } else if let Some(path) = efu_destination(self.window)? {
                    self.catalog
                        .export_efu(&self.shown, &path)
                        .map_err(|e| io::Error::other(format!("匯出 EFU 失敗。{e}")))?;
                    self.set(
                        STATUS,
                        &format!("已匯出 {} 筆軟體至 EFU 清單。", self.shown.len()),
                    );
                } else {
                    self.set(STATUS, "已取消匯出 EFU。");
                }
            }
            AUTO_OPTION => {
                self.catalog.toggle_auto_update()?;
                self.set(
                    STATUS,
                    if self.catalog.auto_update() {
                        "下次啟動將檢查更新。"
                    } else {
                        "已關閉啟動時檢查更新。"
                    },
                );
            }
            STARTUP => {
                let mut list = String::from("確定要啟動下列程式？\n");
                let mut indexes = Vec::new();
                for (index, app) in self.catalog.apps.iter().enumerate() {
                    if app.auto_start {
                        list.push_str(&format!("\n{}", app.rel.display()));
                        indexes.push(index);
                    }
                }
                if !indexes.is_empty()
                    && MessageBoxW(
                        self.window,
                        wide(&list).as_ptr(),
                        wide("自動啟動清單").as_ptr(),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    ) == IDYES
                {
                    for index in indexes {
                        self.catalog.launch(index)?;
                    }
                    self.filter();
                }
            }
            ADD | UPDATE | AUTO_CHECK if self.child.is_none() => self.open_shop(id)?,
            BACKUP | RESTORE | FACTORY_RESET | UNINSTALL if self.child.is_none() => {
                self.manage(id)?
            }
            INSTALL if self.child.is_none() => {
                if let Some(process) = installer(self.window)? {
                    self.child = Some((
                        process,
                        self.catalog.apps.iter().map(|a| a.rel.clone()).collect(),
                    ));
                    for btn in [ADD, UPDATE, INSTALL] {
                        EnableWindow(self.control(btn), 0);
                    }
                    self.set(ACTIVITY, "本機安裝執行中…");
                    self.set(STATUS, "請在安裝精靈中選擇安裝位置。結束後會重新整理清單。");
                    SetTimer(self.window, 1, 500, None);
                } else {
                    self.set(STATUS, "已取消選取或執行安裝檔。");
                }
            }
            OPEN_DIR | ADMIN => {
                let Some(index) = self.selected() else {
                    return Ok(());
                };
                let cmd = command(
                    self.catalog.platform.parent().unwrap(),
                    &self.catalog.apps[index].rel,
                )?;
                let dir = cmd.get_current_dir().unwrap().as_os_str();
                let (verb, path) = if id == ADMIN {
                    ("runas", cmd.get_program())
                } else {
                    ("open", dir)
                };
                let path = path.encode_wide().chain([0]).collect::<Vec<_>>();
                let dir = dir.encode_wide().chain([0]).collect::<Vec<_>>();
                if ShellExecuteW(
                    self.window,
                    wide(verb).as_ptr(),
                    path.as_ptr(),
                    null(),
                    dir.as_ptr(),
                    SW_SHOWNORMAL,
                ) as isize
                    <= 32
                {
                    return Err(io::Error::other("操作已取消或 Windows 無法開啟。"));
                }
            }
            LAUNCH | SAVE | RESET => {
                let Some(index) = self.selected() else {
                    return Ok(());
                };
                if id == LAUNCH {
                    self.catalog.launch(index)?;
                    self.set(STATUS, &format!("已啟動 {}", self.catalog.apps[index].name));
                    let row = self.msg(LIST, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                    let mut text = wide(&self.catalog.apps[index].runs.to_string());
                    let mut item = LVITEMW {
                        iSubItem: 2,
                        pszText: text.as_mut_ptr(),
                        ..Default::default()
                    };
                    self.msg(
                        LIST,
                        LVM_SETITEMTEXTW,
                        row as usize,
                        &mut item as *mut _ as isize,
                    );
                } else {
                    let app = self.catalog.apps[index].clone();
                    let changes = if id == RESET {
                        [NAME, CATEGORY, FAVORITE, HIDDEN]
                            .into_iter()
                            .map(|key| (key, None))
                            .collect()
                    } else {
                        self.edits(&app)
                    };
                    self.catalog.update(&app, &changes)?;
                    self.refresh()?;
                    self.set(
                        STATUS,
                        if id == RESET {
                            "已還原預設顯示設定"
                        } else {
                            "已儲存至 PortaNest"
                        },
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_CTLCOLORSTATIC {
        SetBkColor(w as _, GetSysColor(COLOR_WINDOW));
        if matches!(
            GetDlgCtrlID(l as HWND) as usize,
            TITLE | DETAILS | ACTIVITY | SHOP_TITLE
        ) {
            SetTextColor(w as _, GetSysColor(COLOR_HOTLIGHT));
        }
        return GetSysColorBrush(COLOR_WINDOW) as isize;
    }
    if msg == WM_CLOSE
        && UI.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else {
                return true;
            };
            let Some(ui) = state.as_mut() else {
                return false;
            };
            if ui.management.is_some() || ui.child.is_some() {
                ui.set(STATUS, "安裝或資料管理尚未完成。請等候操作結束後再關閉。");
                return true;
            }
            if ui.stop_install() {
                return true;
            }
            remember_window(ui);
            false
        })
    {
        return 0;
    }
    if msg == WM_DESTROY {
        UnregisterHotKey(hwnd, 1);
        tray(hwnd, NIM_DELETE);
        PostQuitMessage(0);
        return 0;
    }
    if msg == WM_GETMINMAXINFO {
        let info = &mut *(l as *mut MINMAXINFO);
        let dpi = GetDpiForSystem() as i32;
        info.ptMinTrackSize = POINT {
            x: MIN_WIDTH * dpi / 96,
            y: MIN_HEIGHT * dpi / 96,
        };
        return 0;
    }
    let result: io::Result<()> = UI.with(|state| {
        // 控制項會在 SendMessageW 期間同步回報其他通知，略過重複回呼。
        let Ok(mut borrow) = state.try_borrow_mut() else {
            return Ok(());
        };
        let Some(ui) = borrow.as_mut() else {
            return Ok(());
        };
        match msg {
            CHECK_ON_OPEN if ui.catalog.auto_update() => ui.action(AUTO_CHECK)?,
            ICON_READY => ui.load_icons(),
            WM_HOTKEY if w == 1 => toggle(hwnd, ui.tray_ready),
            TRAY if l as u32 == WM_LBUTTONUP => toggle(hwnd, true),
            TRAY if l as u32 == WM_RBUTTONUP => tray_menu(hwnd),
            WM_TIMER if w == 2 => {
                // 對話框開啟期間可能略過通知，補取通道中留下的結果。
                ui.load_icons();
                if !ui.shop.visible() {
                    ui.sync_selection();
                }
                ui.poll_management()?;
                ui.poll_shop()?;
            }
            _ if msg != 0 && msg == ui.taskbar_created => {
                ui.tray_ready = tray(hwnd, NIM_ADD);
                if !ui.tray_ready {
                    toggle(hwnd, false);
                }
            }
            WM_SIZE if w != SIZE_MINIMIZED as usize => ui.layout(),
            WM_COMMAND => {
                let id = w & 0xffff;
                let event = (w >> 16) as u32;
                if ui.shop.visible()
                    && ((id == SHOP_SEARCH && event == EN_CHANGE)
                        || (matches!(id, SHOP_CATEGORY | SHOP_FORMAT) && event == CBN_SELCHANGE))
                {
                    ui.filter_shop(id == SHOP_FORMAT);
                } else if (id == SEARCH && event == EN_CHANGE)
                    || (id == FILTER && event == CBN_SELCHANGE)
                {
                    ui.filter()
                } else if event == BN_CLICKED {
                    ui.action(id)?
                }
            }
            WM_NOTIFY if l != 0 => {
                let header = &*(l as *const NMHDR);
                if header.idFrom == SHOP_LIST {
                    match header.code {
                        LVN_ITEMCHANGED => ui.shop_checked(&*(l as *const NMLISTVIEW)),
                        LVN_COLUMNCLICK => ui.sort_shop((*(l as *const NMLISTVIEW)).iSubItem),
                        _ => {}
                    }
                }
                if header.idFrom == LIST {
                    match header.code {
                        LVN_ITEMCHANGED => ui.sync_selection(),
                        NM_RCLICK
                            if ui.selected().is_some()
                                && ui
                                    .shown
                                    .get((*(l as *const NMITEMACTIVATE)).iItem as usize)
                                    .copied()
                                    == ui.selected() =>
                        {
                            let mut point = POINT::default();
                            GetCursorPos(&mut point);
                            let action = ui.popup(point);
                            ui.action(action)?;
                        }
                        NM_DBLCLK
                            if ui.selected().is_some()
                                && ui
                                    .shown
                                    .get((*(l as *const NMITEMACTIVATE)).iItem as usize)
                                    .copied()
                                    == ui.selected() =>
                        {
                            ui.action(LAUNCH)?
                        }
                        _ => {}
                    }
                }
            }
            WM_TIMER if w == 1 => ui.tool_finished()?,
            _ => {}
        }
        Ok(())
    });
    if let Err(e) = result {
        let message = e.to_string();
        SetWindowTextW(
            GetDlgItem(hwnd, STATUS as i32),
            wide(message.lines().next().unwrap_or("操作未完成。")).as_ptr(),
        );
        MessageBoxW(
            hwnd,
            wide(&message).as_ptr(),
            wide("PortaNest").as_ptr(),
            MB_ICONERROR,
        );
    }
    DefWindowProcW(hwnd, msg, w, l)
}

pub fn run() -> io::Result<()> {
    unsafe {
        let home = std::env::current_exe()?.parent().unwrap().to_owned();
        let Some(catalog) = startup_library(&home)? else {
            return Ok(());
        };
        let instance = GetModuleHandleW(null());
        let class = wide("PortaNest");
        let wc = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(procedure),
            lpszClassName: class.as_ptr(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app_icon(SM_CXICON),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(io::Error::last_os_error());
        }
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        if InitCommonControlsEx(&init) == 0 {
            return Err(io::Error::last_os_error());
        }
        let dpi = GetDpiForSystem() as i32;
        let mut work = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
            work.right = GetSystemMetrics(SM_CXSCREEN);
            work.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        let size = initial_size(dpi, work);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("PortaNest  ·  可攜軟體管理").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            size.x,
            size.y,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        SendMessageW(
            window,
            WM_SETICON,
            ICON_SMALL as usize,
            app_icon(SM_CXSMICON) as isize,
        );
        let mut ui = Ui {
            window,
            home,
            catalog,
            shown: Vec::new(),
            categories: Vec::new(),
            child: None,
            shop: Shop::default(),
            management: None,
            icons: 0,
            icon_job: None,
            icon_rows: Vec::new(),
            loaded: Vec::new(),
            tray_ready: false,
            selection: None,
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            dpi,
        };
        let font = |size, weight| {
            CreateFontW(
                -ui.px(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Microsoft JhengHei UI").as_ptr(),
            )
        };
        let normal = font(16, 400);
        let bold = font(22, 700);
        ui.create(normal, bold)?;
        ui.tray_ready = tray(window, NIM_ADD);
        ui.library_settings();
        let search = ui.control(SEARCH);
        let placement = ui.catalog.window_placement().and_then(|values| {
            restored_placement(values, dpi, |rect| {
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
                (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
            })
        });
        UI.with(|s| s.replace(Some(ui)));
        if placement.is_none_or(|p| SetWindowPlacement(window, &p) == 0) {
            ShowWindow(window, SW_SHOWNORMAL);
        }
        SetFocus(search);
        UpdateWindow(window);
        PostMessageW(window, CHECK_ON_OPEN, 0, 0);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN {
                let focus = GetDlgCtrlID(GetFocus()) as usize;
                let shopping = IsWindowVisible(GetDlgItem(window, SHOP_LIST as i32)) != 0;
                let search = if shopping {
                    GetDlgItem(window, SHOP_SEARCH as i32)
                } else {
                    search
                };
                match msg.wParam as u16 {
                    VK_ESCAPE
                        if matches!(focus, SHOP_CATEGORY | SHOP_FORMAT)
                            && SendMessageW(GetFocus(), CB_GETDROPPEDSTATE, 0, 0) != 0 => {}
                    VK_ESCAPE if shopping => {
                        SendMessageW(window, WM_COMMAND, SHOP_BACK, 0);
                        continue;
                    }
                    VK_F5 if shopping => {
                        SendMessageW(window, WM_COMMAND, SHOP_RELOAD, 0);
                        continue;
                    }
                    VK_DOWN | VK_RETURN if focus == SHOP_SEARCH => {
                        SetFocus(GetDlgItem(window, SHOP_LIST as i32));
                        continue;
                    }
                    VK_F if GetKeyState(VK_CONTROL as i32) < 0 => {
                        SetFocus(search);
                        SendMessageW(search, EM_SETSEL, 0, -1);
                        continue;
                    }
                    VK_ESCAPE => {
                        SetWindowTextW(search, wide("").as_ptr());
                        SetFocus(search);
                        continue;
                    }
                    VK_F5 => {
                        SendMessageW(window, WM_COMMAND, REFRESH, 0);
                        continue;
                    }
                    VK_RETURN if [SEARCH, LIST, NAME_EDIT, CATEGORY_EDIT].contains(&focus) => {
                        let id = if [SEARCH, LIST].contains(&focus) {
                            LAUNCH
                        } else {
                            SAVE
                        };
                        SendMessageW(window, WM_COMMAND, id, 0);
                        continue;
                    }
                    VK_DOWN if focus == SEARCH => {
                        SetFocus(GetDlgItem(window, LIST as i32));
                        continue;
                    }
                    _ => {}
                }
            }
            if IsDialogMessageW(window, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        UI.with(|s| s.replace(None));
        DeleteObject(normal);
        DeleteObject(bold);
    }
    Ok(())
}
