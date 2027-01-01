use super::*;
use crate::store::{self, Package};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, VecDeque},
    thread,
};

pub(super) const SHOP_TITLE: usize = 201;
pub(super) const SHOP_SEARCH: usize = 202;
pub(super) const SHOP_RELOAD: usize = 203;
pub(super) const SHOP_LIST: usize = 204;
pub(super) const SHOP_STATUS: usize = 205;
pub(super) const SHOP_ALL: usize = 206;
pub(super) const SHOP_BACK: usize = 207;
pub(super) const SHOP_GO: usize = 208;
pub(super) const SHOP_PREV: usize = 209;
pub(super) const SHOP_NEXT: usize = 210;
pub(super) const SHOP_PAGE: usize = 211;
pub(super) const SHOP_CATEGORY: usize = 212;
pub(super) const SHOP_FORMAT: usize = 213;
pub(super) const SHOP_CATEGORY_LABEL: usize = 214;
pub(super) const SHOP_FORMAT_LABEL: usize = 215;
const PAGE_SIZE: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    All,
    Portable,
    Installable,
    Website,
    Zip,
}

impl Format {
    fn includes(self, mode: usize, package: &Package) -> bool {
        self.accepts(mode, package.is_zip(), package.upstream)
            || (mode == ADD
                && matches!(self, Self::Portable | Self::Installable)
                && package.vendor_page().is_some())
    }

    fn accepts(self, mode: usize, zip: bool, upstream: bool) -> bool {
        match self {
            Self::All => true,
            Self::Portable => !zip && (mode == ADD || !upstream),
            Self::Installable => mode == ADD && !zip && !upstream,
            Self::Website => mode == ADD && upstream,
            Self::Zip => zip,
        }
    }

    fn initial(mode: usize, portable: usize, zip: usize) -> Self {
        if mode == ADD && portable > 0 {
            Self::Portable
        } else if mode == ADD && zip > 0 {
            Self::Zip
        } else {
            Self::All
        }
    }
}

type FetchResult = io::Result<(Vec<Package>, String)>;
#[derive(Default)]
pub(super) struct Shop {
    mode: usize,
    notice: String,
    current: usize,
    fetch: Option<JoinHandle<FetchResult>>,
    fetch_mode: usize,
    packages: Vec<Package>,
    formats: Vec<Format>,
    categories: Vec<String>,
    matches: Vec<usize>,
    sort: Option<(usize, bool)>,
    page: usize,
    checked: HashSet<usize>,
    pending: VecDeque<usize>,
    install: Option<JoinHandle<io::Result<()>>>,
    finished: usize,
    links: usize,
    stopping: bool,
}

impl Shop {
    fn selected_links(&self) -> usize {
        self.checked
            .iter()
            .filter(|&&i| self.packages[i].upstream)
            .count()
    }

    fn select_sort(&mut self, column: usize) {
        self.sort = Some((column, self.sort == Some((column, false))));
        self.page = 0;
    }

    fn page_rows(&self) -> &[usize] {
        let start = (self.page * PAGE_SIZE).min(self.matches.len());
        &self.matches[start..(start + PAGE_SIZE).min(self.matches.len())]
    }

    fn selectable_page(&self) -> Vec<usize> {
        self.page_rows()
            .iter()
            .copied()
            .filter(|&i| self.mode != ADD || !self.packages[i].upstream)
            .collect()
    }

    fn toggle_page(&mut self) {
        let rows = self.selectable_page();
        let all = rows.iter().all(|i| self.checked.contains(i));
        for i in rows {
            if all {
                self.checked.remove(&i);
            } else {
                self.checked.insert(i);
            }
        }
    }

    pub(super) fn visible(&self) -> bool {
        matches!(self.mode, ADD | UPDATE)
    }

    pub(super) fn column_widths(&self) -> [i32; 6] {
        // 新安裝沒有已安裝版本，將欄寬留給用途分類與名稱。
        let (category, installed) = if self.mode == ADD {
            (128, 0)
        } else {
            (104, 74)
        };
        [category, installed, 80, 66, 102, 76]
    }
}

fn eligible(mode: usize, installed: bool, update: bool) -> bool {
    match mode {
        ADD => !installed,
        UPDATE => installed && update,
        _ => false,
    }
}

fn matches_search(query: &str, selected: Option<&str>, name: &str, cat: &str, id: &str) -> bool {
    let label = category(cat);
    selected.is_none_or(|s| s == label)
        && (query.is_empty()
            || format!("{name}\n{label}\n{cat}\n{id}")
                .to_lowercase()
                .contains(query))
}

fn package_name(p: &Package) -> String {
    if p.is_single_exe() {
        format!("[EXE] {}", p.name)
    } else if p.is_packed() {
        format!("[封裝] {}", p.name)
    } else if p.is_zip() {
        format!("[ZIP] {}", p.name)
    } else {
        p.name.clone()
    }
}

fn shop_values(p: &Package, mode: usize) -> [&str; 7] {
    [
        &p.name,
        category(&p.category),
        p.installed.as_deref().unwrap_or("—"),
        if p.version.trim().is_empty() {
            "—"
        } else {
            &p.version
        },
        &p.size,
        &p.date,
        if p.upstream {
            "查看官網"
        } else if mode == UPDATE {
            "更新"
        } else {
            "安裝"
        },
    ]
}

fn version_key(text: &str) -> (Vec<(usize, String)>, u64) {
    let (release, revision) = text.split_once(" Rev ").unwrap_or((text, "0"));
    let mut rest = release.trim_start_matches(['v', 'V']);
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let numeric = rest.as_bytes()[0].is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != numeric)
            .unwrap_or(rest.len());
        let token = &rest[..end];
        if numeric {
            // 先比有效位數，再比數字字串，避免長版本號溢位。
            let n = token.trim_start_matches('0');
            parts.push((n.len(), n.to_owned()));
        } else {
            let label = token.trim_matches(|c: char| !c.is_alphanumeric());
            if !label.is_empty() {
                parts.push((0, label.to_lowercase()));
            }
        }
        rest = &rest[end..];
    }
    while parts.last().is_some_and(|(_, n)| n.is_empty()) {
        parts.pop();
    }
    (parts, revision.parse().unwrap_or(0))
}

fn order_rows<'a>(
    rows: &mut [usize],
    column: usize,
    descending: bool,
    value: impl Fn(usize) -> &'a str,
) {
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Key {
        Version((Vec<(usize, String)>, u64)),
        Size(u64),
        Text(String),
    }
    let key = |&i: &usize| {
        let text = value(i).trim();
        if text.is_empty() || text == "—" {
            return None;
        }
        match column {
            2 | 3 => Some(Key::Version(version_key(text))),
            4 => text.split_whitespace().next()?.parse().ok().map(Key::Size),
            _ => Some(Key::Text(text.to_lowercase())),
        }
    };
    // 同值保持目錄順序，缺值在兩個方向都放最後。
    if descending {
        rows.sort_by_cached_key(|i| Reverse(key(i)));
    } else {
        rows.sort_by_cached_key(|i| {
            let k = key(i);
            (k.is_none(), k)
        });
    }
}

fn centered(start: i32, end: i32, size: i32, min: i32, max: i32) -> i32 {
    (start + (end - start - size) / 2).clamp(min, (max - size).max(min))
}

unsafe extern "system" fn center_update_prompt(
    dialog: HWND,
    msg: u32,
    _: WPARAM,
    _: LPARAM,
    owner: isize,
) -> i32 {
    if msg != TDN_CREATED as u32 {
        return S_OK;
    }
    let owner = owner as HWND;
    let mut parent = RECT::default();
    let mut prompt = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // 系統的相對定位可能偏上，只在建立時依兩個完整視窗的螢幕座標校正一次。
    if GetWindowRect(owner, &mut parent) != 0
        && GetWindowRect(dialog, &mut prompt) != 0
        && GetMonitorInfoW(
            MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
    {
        let work = monitor.rcWork;
        let width = prompt.right - prompt.left;
        let height = prompt.bottom - prompt.top;
        SetWindowPos(
            dialog,
            null_mut(),
            centered(parent.left, parent.right, width, work.left, work.right),
            centered(parent.top, parent.bottom, height, work.top, work.bottom),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    S_OK
}

fn https_url(url: &str) -> bool {
    url.strip_prefix("https://").is_some_and(|s| {
        let host = s.split('/').next().unwrap_or_default();
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            && !s
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"'))
    })
}

impl Ui {
    pub(super) unsafe fn create_shop(&self) {
        self.msg(
            SHOP_SEARCH,
            EM_SETCUEBANNER,
            1,
            wide("搜尋軟體名稱或分類").as_ptr() as isize,
        );
        self.msg(
            SHOP_LIST,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_CHECKBOXES | LVS_EX_DOUBLEBUFFER | LVS_EX_FULLROWSELECT | LVS_EX_LABELTIP)
                as isize,
        );
        SetWindowTheme(self.control(SHOP_LIST), wide("Explorer").as_ptr(), null());
        for (index, label) in [
            "軟體名稱",
            "分類",
            "已安裝",
            "目錄版本",
            "大小",
            "日期",
            "動作",
        ]
        .iter()
        .enumerate()
        {
            let mut title = wide(label);
            let mut col = LVCOLUMNW {
                mask: LVCF_TEXT,
                pszText: title.as_mut_ptr(),
                ..Default::default()
            };
            self.msg(
                SHOP_LIST,
                LVM_INSERTCOLUMNW,
                index,
                &mut col as *mut _ as isize,
            );
        }
    }

    unsafe fn show_shop(&self, show: bool) {
        if show {
            self.layout();
            self.shop_sort_arrow();
        }
        for id in SEARCH..=ACTIVITY {
            let control = self.control(id);
            if !control.is_null() {
                ShowWindow(control, if show { SW_HIDE } else { SW_SHOW });
            }
        }
        for id in SHOP_TITLE..=SHOP_FORMAT_LABEL {
            ShowWindow(
                self.control(id),
                if show && !(SHOP_PREV..=SHOP_PAGE).contains(&id) {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
        }
        SetFocus(self.control(if show { SHOP_SEARCH } else { SEARCH }));
    }

    unsafe fn shop_enabled(&self, enabled: bool) {
        EnableWindow(self.control(SHOP_RELOAD), enabled as i32);
        for id in [
            SHOP_LIST,
            SHOP_ALL,
            SHOP_SEARCH,
            SHOP_CATEGORY,
            SHOP_FORMAT,
            SHOP_PREV,
            SHOP_NEXT,
        ] {
            EnableWindow(
                self.control(id),
                (enabled && !self.shop.formats.is_empty()) as i32,
            );
        }
        EnableWindow(
            self.control(SHOP_GO),
            (enabled && !self.shop.checked.is_empty()) as i32,
        );
        self.set(
            SHOP_BACK,
            if self.shop.install.is_some() {
                "停止後續"
            } else {
                "返回"
            },
        );
    }

    pub(super) unsafe fn open_shop(&mut self, mode: usize) -> io::Result<()> {
        if self.shop.install.is_some() {
            return Ok(());
        }
        // 安裝、手動更新與啟動檢查的查詢範圍不同，不能互用背景結果。
        if self.shop.fetch.is_none() || self.shop.fetch_mode != mode {
            let platform = self.catalog.platform.clone();
            self.shop.fetch = Some(
                thread::Builder::new()
                    .spawn(move || store::fetch(&platform, mode == ADD, mode == UPDATE))?,
            );
            self.shop.fetch_mode = mode;
        }
        self.shop.mode = mode;
        if mode == AUTO_CHECK {
            self.set(ACTIVITY, "正在檢查更新…");
        } else {
            self.set(ACTIVITY, "");
            self.set(
                SHOP_TITLE,
                if mode == UPDATE {
                    "檢查更新"
                } else {
                    "安裝新軟體"
                },
            );
            self.set(
                SHOP_GO,
                if mode == UPDATE {
                    "更新所選"
                } else {
                    "安裝所選"
                },
            );
            self.set(SHOP_SEARCH, "");
            self.shop.formats.clear();
            self.shop.categories.clear();
            for id in [SHOP_CATEGORY, SHOP_FORMAT] {
                self.msg(id, CB_RESETCONTENT, 0, 0);
            }
            self.set(
                SHOP_STATUS,
                if mode == ADD {
                    "正在查詢可攜套件、官網與獨立版軟體，您可以隨時返回。"
                } else {
                    "正在查詢已安裝軟體的個別公開套件目錄，您可以隨時返回。"
                },
            );
            self.shop.notice.clear();
            self.shop.checked.clear();
            self.shop.packages.clear();
            self.shop.matches.clear();
            self.shop.page = 0;
            self.msg(SHOP_LIST, LVM_DELETEALLITEMS, 0, 0);
            self.show_shop(true);
            self.shop_enabled(false);
            SetFocus(self.control(SHOP_BACK));
        }
        Ok(())
    }

    unsafe fn shop_count(&self) {
        let n = self.shop.checked.len();
        let visible = self.shop.matches.len();
        let total = self.shop.packages.len();
        let mut msg = format!("符合 {visible} / {total} 項，共勾選 {n} 項");
        let links = self.shop.selected_links();
        let too_many_links = self.shop.mode == ADD && links > 1;
        if too_many_links {
            msg.push_str("\n一次只能查看一個官網，請取消多餘的勾選。");
        } else if !self.shop.notice.is_empty() {
            msg.push_str("\n部分查詢未完成，點此查看詳情。");
        } else if self.shop.mode == ADD && self.shop.packages.iter().any(|p| p.upstream) {
            msg.push_str("\n「查看官網」只開啟網頁，不會自動安裝。");
        } else if self.shop.mode == ADD
            && total > 0
            && !self.shop.formats.contains(&Format::Portable)
        {
            msg.push_str("\n無可新增的可攜套件，僅列獨立版軟體。");
        } else if total == 0 {
            msg = if self.shop.mode == UPDATE {
                "已檢查支援的軟體，沒有可用更新。".to_string()
            } else {
                "目錄中沒有可新增的軟體。".to_string()
            };
        } else if self.shop.packages.iter().any(|p| p.upstream) {
            msg.push_str("\n「查看官網」僅為上游版本提示，不代表可攜版已更新。");
        }
        self.set(SHOP_STATUS, &msg);
        if self.shop.mode == ADD {
            self.set(
                SHOP_GO,
                if links == 0 {
                    "安裝所選"
                } else if links == n {
                    "查看官網"
                } else {
                    "執行所選"
                },
            );
        }
        EnableWindow(self.control(SHOP_GO), (n > 0 && !too_many_links) as i32);
        let selectable = self.shop.selectable_page();
        EnableWindow(self.control(SHOP_ALL), (!selectable.is_empty()) as i32);
        let all =
            !selectable.is_empty() && selectable.iter().all(|i| self.shop.checked.contains(i));
        let has_links = selectable.len() != self.shop.page_rows().len();
        self.set(
            SHOP_ALL,
            if has_links && all {
                "取消可安裝項"
            } else if has_links {
                "勾選可安裝"
            } else if all {
                "取消勾選本頁"
            } else {
                "全選本頁"
            },
        );
    }

    unsafe fn shop_formats(&mut self) {
        let packages = &self.shop.packages;
        let count = |format: Format| {
            packages
                .iter()
                .filter(|p| format.includes(self.shop.mode, p))
                .count()
        };
        let portable = count(Format::Portable);
        let zip = count(Format::Zip);
        let initial = Format::initial(self.shop.mode, portable, zip);
        self.msg(SHOP_FORMAT, CB_RESETCONTENT, 0, 0);
        self.shop.formats.clear();
        for (format, label, count) in [
            (Format::All, "全部格式", packages.len()),
            (Format::Portable, "可攜套件", portable),
            (
                Format::Installable,
                "可直接安裝",
                count(Format::Installable),
            ),
            (Format::Website, "查看官網", count(Format::Website)),
            (Format::Zip, "獨立版", zip),
        ] {
            if count > 0 || format == Format::All {
                let text = wide(&format!("{label} ({count})"));
                self.msg(SHOP_FORMAT, CB_ADDSTRING, 0, text.as_ptr() as isize);
                if format == initial {
                    self.msg(SHOP_FORMAT, CB_SETCURSEL, self.shop.formats.len(), 0);
                }
                self.shop.formats.push(format);
            }
        }
    }

    unsafe fn selected_category(&self) -> Option<&str> {
        let index = self.msg(SHOP_CATEGORY, CB_GETCURSEL, 0, 0) as usize;
        self.shop
            .categories
            .get(index.checked_sub(1)?)
            .map(String::as_str)
    }

    unsafe fn shop_categories(&mut self, format: Format) {
        let keep = self.selected_category().map(str::to_owned);
        let mut counts = BTreeMap::new();
        for p in &self.shop.packages {
            if format.includes(self.shop.mode, p) {
                *counts.entry(category(&p.category)).or_insert(0usize) += 1;
            }
        }
        self.msg(SHOP_CATEGORY, CB_RESETCONTENT, 0, 0);
        let total = counts.values().sum::<usize>();
        self.msg(
            SHOP_CATEGORY,
            CB_ADDSTRING,
            0,
            wide(&format!("全部分類 ({total})")).as_ptr() as isize,
        );
        self.shop.categories.clear();
        let mut selected = 0;
        for (name, count) in counts {
            let text = wide(&format!("{name} ({count})"));
            self.msg(SHOP_CATEGORY, CB_ADDSTRING, 0, text.as_ptr() as isize);
            self.shop.categories.push(name.to_owned());
            if keep.as_deref() == Some(name) {
                selected = self.shop.categories.len();
            }
        }
        self.msg(SHOP_CATEGORY, CB_SETCURSEL, selected, 0);
    }

    unsafe fn shop_sort_arrow(&self) {
        let header = self.msg(SHOP_LIST, LVM_GETHEADER, 0, 0) as HWND;
        for column in 0..7 {
            let mut item = HDITEMW {
                mask: HDI_FORMAT,
                ..Default::default()
            };
            if SendMessageW(header, HDM_GETITEMW, column, &mut item as *mut _ as isize) != 0 {
                item.fmt &= !(HDF_SORTUP | HDF_SORTDOWN);
                if let Some((selected, descending)) = self.shop.sort {
                    if column == selected {
                        item.fmt |= if descending { HDF_SORTDOWN } else { HDF_SORTUP };
                    }
                }
                SendMessageW(header, HDM_SETITEMW, column, &item as *const _ as isize);
            }
        }
    }

    pub(super) unsafe fn sort_shop(&mut self, column: i32) {
        if !(0..7).contains(&column) || self.shop.fetch.is_some() || self.shop.install.is_some() {
            return;
        }
        self.shop.select_sort(column as usize);
        self.shop_sort_arrow();
        self.filter_shop(false);
    }

    pub(super) unsafe fn filter_shop(&mut self, format_changed: bool) {
        if self.shop.fetch.is_some() || self.shop.install.is_some() {
            return;
        }
        let index = self.msg(SHOP_FORMAT, CB_GETCURSEL, 0, 0) as usize;
        let Some(&format) = self.shop.formats.get(index) else {
            return;
        };
        if format_changed {
            self.shop_categories(format);
        }
        let query = get_text(self.control(SHOP_SEARCH)).trim().to_lowercase();
        self.shop.page = 0;
        let selected = self.selected_category();
        self.shop.matches = self
            .shop
            .packages
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                (format.includes(self.shop.mode, p)
                    && matches_search(&query, selected, &p.name, &p.category, &p.id))
                .then_some(i)
            })
            .collect();
        if let Some((column, descending)) = self.shop.sort {
            order_rows(&mut self.shop.matches, column, descending, |i| {
                shop_values(&self.shop.packages[i], self.shop.mode)[column]
            });
        }
        self.draw_shop_page();
    }

    // 原生清單只建立當頁的列，搜尋與勾選仍使用完整目錄索引。
    unsafe fn draw_shop_page(&self) {
        let pages = self.shop.matches.len().div_ceil(PAGE_SIZE);
        for id in [SHOP_PREV, SHOP_NEXT, SHOP_PAGE] {
            ShowWindow(self.control(id), if pages > 1 { SW_SHOW } else { SW_HIDE });
        }
        EnableWindow(self.control(SHOP_PREV), (self.shop.page > 0) as i32);
        EnableWindow(self.control(SHOP_NEXT), (self.shop.page + 1 < pages) as i32);
        self.set(
            SHOP_PAGE,
            &format!("{} / {}", self.shop.page + 1, pages.max(1)),
        );
        self.msg(SHOP_LIST, WM_SETREDRAW, 0, 0);
        self.msg(SHOP_LIST, LVM_DELETEALLITEMS, 0, 0);
        for (row, &idx) in self.shop.page_rows().iter().enumerate() {
            let p = &self.shop.packages[idx];
            let name = package_name(p);
            let mut values = shop_values(p, self.shop.mode);
            values[0] = &name;
            for (col, value) in values.iter().enumerate() {
                let mut title = wide(value);
                let mut item = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: row as i32,
                    iSubItem: col as i32,
                    pszText: title.as_mut_ptr(),
                    ..Default::default()
                };
                self.msg(
                    SHOP_LIST,
                    if col == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    },
                    row,
                    &mut item as *mut _ as isize,
                );
            }
            if self.shop.checked.contains(&idx) {
                let mut item = LVITEMW {
                    stateMask: LVIS_STATEIMAGEMASK,
                    state: 2 << 12,
                    ..Default::default()
                };
                self.msg(
                    SHOP_LIST,
                    LVM_SETITEMSTATE,
                    row,
                    &mut item as *mut _ as isize,
                );
            }
        }
        self.msg(SHOP_LIST, WM_SETREDRAW, 1, 0);
        InvalidateRect(self.control(SHOP_LIST), null(), 1);
        self.shop_count();
    }

    pub(super) unsafe fn shop_checked(&mut self, change: &NMLISTVIEW) {
        if self.shop.install.is_some()
            || ((change.uOldState ^ change.uNewState) & LVIS_STATEIMAGEMASK) == 0
        {
            return;
        }
        if let Some(&index) = self.shop.page_rows().get(change.iItem as usize) {
            if change.uNewState & LVIS_STATEIMAGEMASK == 2 << 12 {
                self.shop.checked.insert(index);
            } else {
                self.shop.checked.remove(&index);
            }
            self.shop_count();
        }
    }

    pub(super) unsafe fn stop_install(&mut self) -> bool {
        if self.shop.install.is_none() {
            return false;
        }
        self.shop.stopping = true;
        self.shop.pending.clear();
        self.set(SHOP_STATUS, "正在等待本項安裝安全結束，後續項目已取消。");
        true
    }

    unsafe fn leave_shop(&mut self) {
        self.show_shop(false);
        // 查詢中的背景執行緒只讀取目錄，返回後直接忽略結果。
        self.shop = Shop {
            fetch: self.shop.fetch.take(),
            fetch_mode: self.shop.fetch_mode,
            ..Default::default()
        };
    }

    pub(super) unsafe fn shop_action(&mut self, id: usize) -> io::Result<()> {
        if id == SHOP_BACK {
            if !self.stop_install() {
                self.leave_shop();
            }
            return Ok(());
        }
        if self.shop.fetch.is_some() || self.shop.install.is_some() {
            return Ok(());
        }
        match id {
            SHOP_STATUS if !self.shop.notice.is_empty() => {
                MessageBoxW(
                    self.window,
                    wide(&self.shop.notice).as_ptr(),
                    wide("查詢詳情").as_ptr(),
                    MB_ICONINFORMATION | MB_OK,
                );
            }
            SHOP_RELOAD => self.open_shop(self.shop.mode)?,
            SHOP_PREV if self.shop.page > 0 => {
                self.shop.page -= 1;
                self.draw_shop_page();
            }
            SHOP_NEXT if self.shop.page + 1 < self.shop.matches.len().div_ceil(PAGE_SIZE) => {
                self.shop.page += 1;
                self.draw_shop_page();
            }
            SHOP_ALL => {
                self.shop.toggle_page();
                self.draw_shop_page();
            }
            SHOP_GO if !self.shop.checked.is_empty() => {
                let selected: Vec<_> = self
                    .shop
                    .packages
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| self.shop.checked.contains(i))
                    .collect();
                let links = selected.iter().filter(|(_, p)| p.upstream).count();
                if self.shop.mode == ADD && links > 1 {
                    return Err(io::Error::other("一次只能查看一個官網，請取消多餘的勾選。"));
                }
                let mut prompt = format!(
                    "共勾選 {} 項（包含其他頁及目前篩選之外的項目）。",
                    selected.len()
                );
                if selected.len() > links {
                    prompt.push_str(&format!(
                        "\n將安裝 {} 項。請先關閉相關程式。",
                        selected.len() - links
                    ));
                    if selected.iter().any(|(_, p)| p.is_local_paf()) {
                        prompt.push_str("\n[本機] 將使用已驗證的本機 PAF 安裝檔。");
                    }
                    if selected.iter().any(|(_, p)| p.is_single_exe()) {
                        prompt.push_str("\n[EXE] 僅儲存單一執行檔，安裝時不會啟動該檔。");
                    }
                    if selected.iter().any(|(_, p)| p.is_packed()) {
                        prompt.push_str("\n[封裝] 僅解開套件，不啟動下載的安裝程式。");
                    }
                    if selected
                        .iter()
                        .any(|(_, p)| p.vendor_page() == Some("WinContigPortable"))
                    {
                        prompt
                            .push_str("\n啟動 WinContig 時，請按右鍵選「以系統管理員身分執行」。");
                    }
                    if selected.iter().any(|(_, p)| p.is_zip()) {
                        prompt.push_str(
                            "\n獨立版會保留原有 PAF。更新會備份舊版，設定可能需要手動搬回。",
                        );
                    }
                }
                if links > 0 && self.shop.mode == ADD {
                    prompt.push_str(&format!(
                        "\n將開啟 {links} 個官方網頁，這些項目需自行下載安裝。"
                    ));
                } else if links > 0 {
                    prompt.push_str(&format!("\n將開啟 {links} 個上游網站。這些項目僅供查詢版本，需自行取得相符的可攜版。"));
                }
                if let Some(note) = selected.iter().find_map(|(_, p)| p.gpu_notice()) {
                    prompt.push_str(&format!("\n{note}"));
                }
                for (_, p) in selected.iter().take(10) {
                    let action = if p.upstream { "（查看官網）" } else { "" };
                    prompt.push_str(&format!("\n• {}  {}{action}", package_name(p), p.version));
                }
                if selected.len() > 10 {
                    prompt.push_str("\n…");
                }
                prompt.push_str("\n\n確定繼續？");
                if MessageBoxW(
                    self.window,
                    wide(&prompt).as_ptr(),
                    wide("確認所選軟體").as_ptr(),
                    MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2,
                ) != IDYES
                {
                    return Ok(());
                }
                self.shop.pending = selected.into_iter().map(|(i, _)| i).collect();
                self.next_package()?;
            }
            _ => {}
        }
        Ok(())
    }

    unsafe fn next_package(&mut self) -> io::Result<()> {
        while let Some(index) = self.shop.pending.pop_front() {
            let p = self.shop.packages[index].clone();
            if p.upstream {
                if !https_url(&p.url)
                    || ShellExecuteW(
                        self.window,
                        wide("open").as_ptr(),
                        wide(&p.url).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    ) as isize
                        <= 32
                {
                    return self.install_done(Some(format!("無法開啟 {} 的網站。", p.name)));
                }
                self.shop.links += 1;
                continue;
            }
            let platform = self.catalog.platform.clone();
            self.shop.current = index;
            let current = self.shop.finished + self.shop.links + 1;
            let name = package_name(&p);
            match thread::Builder::new().spawn(move || store::install(&platform, &p)) {
                Ok(job) => self.shop.install = Some(job),
                Err(e) => return self.install_done(Some(e.to_string())),
            }
            self.shop_enabled(false);
            self.set(
                SHOP_STATUS,
                &format!(
                    "正在驗證並安裝  {current} / {}\n{name}",
                    self.shop.checked.len()
                ),
            );
            return Ok(());
        }
        self.install_done(None)
    }

    unsafe fn install_done(&mut self, error: Option<String>) -> io::Result<()> {
        let mut summary = format!("已完成 {} 項安裝", self.shop.finished);
        if self.shop.links > 0 {
            summary.push_str(&format!("，開啟 {} 個網站", self.shop.links));
        }
        if self.shop.stopping {
            summary.push_str("，已停止後續項目");
        }
        let before = self.catalog.apps.iter().map(|a| a.rel.clone()).collect();
        self.leave_shop();
        self.rescan(&before, &summary)?;
        if let Some(message) = error {
            return Err(io::Error::other(format!(
                "{summary}，未繼續其餘項目。\n{message}"
            )));
        }
        Ok(())
    }

    pub(super) unsafe fn poll_shop(&mut self) -> io::Result<()> {
        if self
            .shop
            .install
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let result = self
                .shop
                .install
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("安裝工作意外中止。")));
            if let Err(e) = result {
                let name = self.shop.packages[self.shop.current].name.clone();
                return self.install_done(Some(format!("{name}\n{e}")));
            }
            self.shop.finished += 1;
            return self.next_package();
        }
        if !self
            .shop
            .fetch
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            return Ok(());
        }
        // 保留完成的工作，等主視窗能顯示提示再取出結果。
        if self.shop.mode == AUTO_CHECK
            && (IsWindowVisible(self.window) == 0 || IsIconic(self.window) != 0)
        {
            return Ok(());
        }
        let result = self
            .shop
            .fetch
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("取得目錄的工作意外中止。")));
        if self.shop.mode == 0 {
            return Ok(());
        }
        self.set(ACTIVITY, "");
        let silent = self.shop.mode == AUTO_CHECK;
        let (mut packages, notice) = match result {
            Ok(data) => data,
            Err(e) => {
                if silent {
                    self.shop.mode = 0;
                    if self.catalog.startup_errors() {
                        return Err(e);
                    }
                } else {
                    self.shop_enabled(true);
                    self.shop.notice = e.to_string();
                    self.set(
                        SHOP_STATUS,
                        "無法載入目錄，點此查看詳情。\n請檢查網路後按「重新整理」。",
                    );
                }
                return Ok(());
            }
        };
        let mode = if silent { UPDATE } else { self.shop.mode };
        packages.retain(|p| eligible(mode, p.installed.is_some(), p.update));
        packages.sort_by_cached_key(|p| (p.upstream, p.name.to_lowercase()));
        if silent {
            self.shop.mode = 0;
            let n = packages.iter().filter(|p| p.update && !p.upstream).count();
            if n == 0
                || !self.catalog.auto_update()
                || self.child.is_some()
                || self.management.is_some()
            {
                return Ok(());
            }
            let title = wide("PortaNest");
            let message = wide(&format!("有 {n} 項軟體可更新。要查看清單嗎？"));
            let dialog = TASKDIALOGCONFIG {
                cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
                hwndParent: self.window,
                dwFlags: TDF_POSITION_RELATIVE_TO_WINDOW,
                pfCallback: Some(center_update_prompt),
                lpCallbackData: self.window as isize,
                dwCommonButtons: TDCBF_YES_BUTTON | TDCBF_NO_BUTTON,
                nDefaultButton: IDNO,
                pszWindowTitle: title.as_ptr(),
                pszContent: message.as_ptr(),
                Anonymous1: TASKDIALOGCONFIG_0 {
                    pszMainIcon: TD_INFORMATION_ICON,
                },
                ..Default::default()
            };
            let mut answer = IDNO;
            if TaskDialogIndirect(&dialog, &mut answer, null_mut(), null_mut()) < 0 {
                return Err(io::Error::other(
                    "無法顯示更新提示，請按「檢查更新」查看清單。",
                ));
            }
            if answer != IDYES {
                return Ok(());
            }
            self.shop.mode = UPDATE;
            self.set(SHOP_TITLE, "檢查更新");
            self.set(SHOP_GO, "更新所選");
            self.set(SHOP_SEARCH, "");
            self.show_shop(true);
        }
        self.shop.packages = packages;
        self.shop.notice = notice;
        self.shop_formats();
        self.shop_enabled(true);
        self.filter_shop(true);
        SetFocus(self.control(SHOP_SEARCH));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn columns_compare_numbers_text_and_dates_and_leave_unknowns_last() {
        let check = |column, values: [&str; 5]| {
            let mut rows = [0, 1, 2, 3, 4];
            order_rows(&mut rows, column, false, |i| values[i]);
            assert_eq!(rows, [2, 0, 3, 1, 4], "升冪欄 {column}");
            order_rows(&mut rows, column, true, |i| values[i]);
            assert_eq!(rows, [0, 3, 2, 1, 4], "降冪欄 {column}");
        };
        check(0, ["zoo", "—", "Alpha", "Zoo", ""]);
        check(1, ["辦公", "", "安全", "辦公", "—"]);
        check(2, ["v1.10", "", "1.2", "1.10.0", "—"]);
        check(3, ["2.1 Rev 10", "—", "2.1 Rev 2", "2.1 Rev 10", ""]);
        check(4, ["100 MB", "—", "9 MB", "100 MB", ""]);
        check(5, ["2026-10-02", "—", "2026-02-28", "2026-10-02", ""]);
        check(6, ["查看官網", "", "安裝", "查看官網", "—"]);
        assert!(version_key("1.0a10") < version_key("1.0b2"));
        assert!(version_key("2.0beta3") < version_key("2.0beta12"));
    }

    #[test]
    fn sorting_uses_all_pages_without_moving_selection() {
        let names: Vec<_> = (0..81).map(|i| format!("App{i:02}")).collect();
        let mut s = Shop {
            page: 2,
            matches: (0..81).collect(),
            checked: HashSet::from([80]),
            ..Default::default()
        };
        s.select_sort(0);
        assert_eq!(s.sort, Some((0, false)));
        s.select_sort(0);
        assert_eq!(s.sort, Some((0, true)));
        assert_eq!(s.page, 0);
        let (column, desc) = s.sort.unwrap();
        order_rows(&mut s.matches, column, desc, |i| &names[i]);
        assert_eq!(s.page_rows()[0], 80);
        assert!(s.checked.contains(&s.page_rows()[0]));
        s.matches = vec![1, 14, 52];
        order_rows(&mut s.matches, column, desc, |i| &names[i]);
        assert_eq!(s.matches, [52, 14, 1]);
        assert_eq!(s.checked, HashSet::from([80]));
        s.select_sort(4);
        assert_eq!(s.sort, Some((4, false)));
    }

    #[test]
    fn shop_columns_follow_install_and_update_modes() {
        let mut shop = Shop {
            mode: ADD,
            ..Default::default()
        };
        assert_eq!(&shop.column_widths()[..2], &[128, 0]);
        shop.mode = UPDATE;
        assert_eq!(&shop.column_widths()[..2], &[104, 74]);
    }

    #[test]
    fn formats_default_to_portable_for_add_and_all_for_updates() {
        assert_eq!(Format::initial(ADD, 3, 410), Format::Portable);
        assert_eq!(Format::initial(ADD, 3, 0), Format::Portable);
        assert_eq!(Format::initial(ADD, 0, 410), Format::Zip);
        assert_eq!(Format::initial(ADD, 0, 0), Format::All);
        assert_eq!(Format::initial(UPDATE, 3, 410), Format::All);
        assert_eq!(Format::initial(UPDATE, 0, 410), Format::All);
        assert!(Format::Portable.accepts(ADD, false, true));
        assert!(!Format::Portable.accepts(UPDATE, false, true));
        assert!(Format::All.accepts(UPDATE, false, true));
        assert!(Format::Website.accepts(ADD, false, true));
        assert!(!Format::Website.accepts(UPDATE, false, true));
        assert!(!Format::Installable.accepts(ADD, false, true));
        assert!(!Format::Installable.accepts(ADD, true, false));
        assert!(Format::Installable.accepts(ADD, false, false));
    }

    #[test]
    fn combined_filters_keep_checks_outside_current_results() {
        let rows = [
            ("Tool", "Office", false),
            ("Tool", "辦公", true),
            ("Tool", "Graphics", false),
            ("Editor", "Office", false),
        ];
        let filter = |format: Format, selected: Option<&str>, query: &str| {
            rows.iter()
                .enumerate()
                .filter_map(|(i, &(name, cat, zip))| {
                    (format.accepts(ADD, zip, false)
                        && matches_search(query, selected, name, cat, ""))
                    .then_some(i)
                })
                .collect::<Vec<_>>()
        };
        let mut s = Shop {
            matches: filter(Format::Portable, Some("辦公"), "tool"),
            ..Default::default()
        };
        assert_eq!(s.matches, [0]);
        s.toggle_page();
        s.matches = filter(Format::Zip, Some("辦公"), "tool");
        assert_eq!(s.matches, [1]);
        s.toggle_page();
        assert_eq!(s.checked, HashSet::from([0, 1]));
        assert_eq!(filter(Format::All, None, "辦公"), [0, 1, 3]);
        assert!(matches_search("editor", None, "軟體", "Office", "MyEditor"));
    }

    #[test]
    fn centers_prompt_within_the_owner_monitor() {
        assert_eq!(centered(0, 806, 354, 0, 1920), 226);
        assert_eq!(centered(0, 634, 124, 0, 1000), 255);
        assert_eq!(centered(-1280, -480, 351, -1920, 0), -1056);
        assert_eq!(centered(-200, 100, 124, 40, 1000), 40);
        assert_eq!(centered(800, 1100, 124, 0, 1000), 876);
    }

    #[test]
    fn updates_and_new_packages_are_distinct() {
        assert!(eligible(ADD, false, false));
        assert!(!eligible(ADD, true, false));
        assert!(eligible(UPDATE, true, true));
        assert!(!eligible(UPDATE, true, false));
        assert!(!eligible(UPDATE, false, false));
    }
    #[test]
    fn catalog_paging_and_checkboxes_use_original_indexes() {
        let mut s = Shop {
            matches: (0..428).collect(),
            ..Default::default()
        };
        assert_eq!(s.page_rows(), (0..40).collect::<Vec<_>>());
        s.toggle_page();
        s.page = 10;
        assert_eq!(s.page_rows(), (400..428).collect::<Vec<_>>());
        s.toggle_page();
        assert_eq!(s.checked.len(), 68);
        s.matches = vec![16, 52, 422];
        s.page = 0;
        assert!(s.checked.contains(&s.page_rows()[2]));
        s.toggle_page();
        assert_eq!(s.checked.len(), 69);
        s.toggle_page();
        assert_eq!(s.checked.len(), 66);
        assert!(!s.checked.contains(&422));
        assert!(s.checked.contains(&427));
        s.matches.clear();
        assert!(s.page_rows().is_empty());
    }

    #[test]
    fn website_only_accepts_https() {
        assert!(https_url("https://example.org/download"));
        for url in [
            "https://",
            "http://example.org",
            "file:///C:/bad",
            "https://x\\x",
            "https://x @z",
            "javascript:alert()",
        ] {
            assert!(!https_url(url));
        }
    }
}
