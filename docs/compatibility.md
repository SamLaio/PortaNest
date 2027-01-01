# PortableApps.com 30.7 動作對照

受測主程式為 Windows x86 的 PortableAppsPlatform.exe，SHA-256 為 `dcf0a1824bb929a5dd6d75f6de586d5b6b3f7b88454ffca29bf7f7ea004338ee`。下列位址均為這一版的靜態虛擬位址（映像基址 0x400000）。改版時要重查，不能拿這些位址呼叫原程式。

## 取得證據的方法

以 REA 查 PE 匯入、資源和字串，從 TFRMMENU 的事件綁定對照 Delphi 方法表，再以 PE 區段對映核對直接呼叫、分支及字串引用。原版 Updater 是 NSIS Unicode 封裝，取其 LZMA 標頭後再用 REA 查參數。以下只描述觀察到的範圍，事件名稱與靜態引用無法證明所有分支都實際走過。

| 動作 | 原版入口 | 查到的原版行為 |
|---|---|---|
| 建立選單 | FormCreate 0x699DC8、掃描 0x6B6CA0 | 找同層各資料夾的 App\\AppInfo\\appinfo.ini，讀 Details、Control、Version。找不到時轉往該層 *.exe 分支，排除 uninstall.exe。 |
| 重新整理 | 右鍵 0x6A6CB8、管理 0x6B24F8 | 兩者依序呼叫 0x6C0694、0x6B6CA0、0x6BD09C、0x6BE7AC、0x6BFE5C。 |
| 搜尋 | edtLiveSearchChange 0x6C03BC、KeyDown 0x6C0468 | 選單內即時搜尋有獨立事件。搜尋電腦、磁碟和網頁另有入口。 |
| 點選、執行、以管理員身分執行 | 0x69F2C8、0x6A7C64、0x6A7B68 | 三處都呼叫 StartPortableApp 0x6C6860。原版引用 open、runas、.pap.ini、Parameters 與 ShellExecuteW，還有額外的相依性及檔案檢查。 |
| 瀏覽此處、說明、網站、捐助 | 0x6A5CE4、0x6A5D88、0x6A69D8、0x6A5C70 | 各自有入口。瀏覽此處呼叫 ShellExecuteW。 |
| 重新命名、分類 | 0x6A73F8、0x6A5760 | 分別引用 AppsRenamed、AppsRecategorized。原版用相對路徑作鍵，起始的左方括號可寫成 -BeginBracket-。 |
| 隱藏、顯示隱藏 | 0x6A5E6C、0x6A7D4C、0x6B2534 | 隱藏事件引用 AppsHidden、AppsRenamed。另有兩個顯示隱藏圖示的入口。 |
| 最愛、自動啟動、次數 | 0x6A6A4C、0x6A54F0、0x6B6CA0 | AppsFavorite、AppsAutoStart、TimesRun。隔離實測原版開啟後會啟動指定的測試程式。 |
| 取得更多軟體 | GetMoreAppsClick 0x6B1B70 | PortableAppsUpdater.exe 的 /MODE=ADD。四個入口共用此事件，以 /ORDER=category、title、new 或 updated 區分。 |
| 檢查更新 | 0x6B25BC、啟動呼叫點 0x6A4708 | 同一更新器，手動用 /STARTUP=false /MODE=UPDATE，啟動時用 /STARTUP=true。 |
| 重新安裝 | 0x6A6CF4 | 事件引用 /STARTUP=false /MODE=INSTALL 與 /APPID=。未對正式套件重裝。 |
| 手動安裝 | 0x6A9418 | 檔案對話框篩選 *.paf.exe，原版查 InstallerVersion，部分路徑含靜默參數，完成後再掃描。與依 AppID 重裝分開。 |
| 重設、卸除 | 0x6A7778、0x6A7DD4 | 重設引用套件的 Data 及 RESET 警告，卸除引用 UNINSTALL 警告後有重新掃描流程。沒有從這些字串推定安全刪除邊界。 |
| 備份、還原 | 0x6A81D8、0x6A86DC | 分別開啟 PortableAppsBackup.exe、PortableAppsBackupRestore.exe，引用 PortableAppsBackup.ini。 |
| 加入開始、釘選工作列 | 0x6A508C、0x6A61F8 | 引用 mkshortcut.exe、pttb.exe 等工具。 |
| 文件、音樂、圖片、影片、檔案 | 0x6A0704、0x6A0B04、0x6A1058、0x6A12C4、0x6A07EC | 各有按鈕事件，平台另設定文件和媒體目錄環境變數。 |
| 平台選項、系統匣、退出、退出裝置 | 0x6A0C38、0x6A2FE8、0x6AA06C、0x6A1DAC | 系統匣及退出裝置有獨立事件，不等於關閉一般視窗。 |

## 0.1.1 掃描資料夾

**原版靜態證據**　重新用 REA 核對同一份 30.7 主程式。FormCreate（`ev_40b9bf8f4011d021c158cea125f6286600645ef791831a8ff092837225432b2e`）與上表的掃描入口相符。此版的檔案位移 2865332 可見 `App\AppInfo\appinfo.ini`，2868274 附近有 `*.exe` 與 `uninstall.exe`。另可見 `Data\PortableAppsMenu.ini`。這些字串和既有隔離紀錄支持原版的預設目錄配置，未據此推定原版支援指定掃描位置的參數。

**PortaNest 隔離實測**　自訂掃描是 PortaNest 新增的選項。從軟體庫外啟動時可選含各程式子資料夾的目錄。以兩個含同名程式的測試庫切換，實際啟動替身的工作目錄及 `PortableApps.comApps` 均指向所選庫，執行次數分開儲存。未指定或設定空白時，必須先選擇程式庫。從標準平台目錄啟動時，上一層只作為建議，取消就結束。混放 0.1.0 和已改名的 0.1.1 時，清單及唯讀掃描均只列出另外三個工具。商店以當前庫比對版本，本機安裝精靈的目的位置仍由使用者確認。

## 隔離實測與差異

以同雜湊的原版主程式、App 資源及合成 INI 啟動。把指定自動開啟的軟體及更新器替換為只記錄參數的本機測試程式。繁中測試的 LanguageCode 為 zh-tw、LocaleID 為 1028，帶 _INTERNAL 的兩個值相同。PortableApps.comRoot 指向 PortableApps 上層，Apps 指向 PortableApps，Documents 指向根目錄下的 Documents。DisableSplash 為 true，PlatformVersion 為 30.7.0.0。更新器收到 /STARTUP=true、/MODE=UPDATE、/KEYBOARDFRIENDLY=false、/REMOVEEXTRALANGUAGES=true、/HIDEPORTABLE=true、/BETA=false、/CONNECTION=Automatic、/INSTALL32BITDUALMODE=always。

在原廠更新器的隔離副本中，手動檢查列出 qBittorrent 5.3.2、WinSCP 6.7.2。只核對並取消，沒有更新正式軟體。這是與獨立版比較的基準。

## 30.7 更新器的目錄與下載位置

以 REA 重新核對 `PortableAppsUpdater.exe`（SHA-256 `bc73b09f09de160cdf4f0c5792c73f9146fae07b7d9a5ba8d239b0cc7768268d`）解出的 NSIS 標頭。字串證據 `ev_8f0f14ef2492842bb56593d4bcbbe48c32c83be3563cb6393af17dfdfe929ba5`。另依 [NSIS 指令格式](https://github.com/kichik/nsis/blob/master/Source/exehead/fileform.h) 與 [執行器](https://github.com/kichik/nsis/blob/master/Source/exehead/exec.c) 對照這份樣本的 7,323 筆指令。以 0 為起點，第 n 筆在標頭位移 16964 + 28n，字串位移為 222008 + 2 × 索引。以下是靜態交叉核對，未動態走過全部分支。

| 指令索引 | 觀察到的引數與資料流 |
|---|---|
| 1510、1568–1569、3211–3213 | 將 `updater/update.php` 位置放進變數 155，搭配暫存的 `update.7z`，用平台隨附的 `App\7-Zip\7za.exe` 解壓並檢查 `Update.ini`。 |
| 3646–3734、3809–3819 | 目錄區段由變數 79 指定。讀取下載檔名、路徑、大小、`PackageVersion` 和更新日期。讀取本機 `[Version]` 的 `PackageVersion` 至變數 111，和目錄值 91 一起送入版本比較子程序。 |
| 5400–5479 | 變數 93 為檔名，94 為路徑。5406–5410 區分平台及測試通道的 `Hash256` 與一般套件的 `Hash`，另有語系檔名和雜湊分支。路徑有預設值。5474 的本機位置為軟體庫下的 `<AppID>\App\AppInfo\AppInfo.ini`。 |
| 5480–5499、5635–5637 | 用已裝版本組出 `UpdateFrom-<版本>-DownloadFile`、`-DownloadPath`、`-Hash`，原值作預設。下載引數將 94 和 93 直接串接，另傳暫存目錄下的檔名。 |

僅對既有目錄快照做欄位統計。前次 93 筆網頁項目中，88 個同名 AppID 有 DownloadPath、DownloadFile、PackageVersion、UpdateDate 及 64 字元的 Hash，這批未見 UpdateFrom 或語系覆寫。DShutdown、Red Eclipse、SIW、TidyTabs、World Clock 沒有同名 AppID，未推定原因。原廠目錄檔頭限定平台及原更新器使用。PortaNest 不讀取該資料庫，不內建其中的連結或雜湊，也不呼叫原廠更新器。ZIP、單檔及自備套件的版本由各自來源提供，無法據此判定同名原版 PAF 的最新版本。

## 特殊封裝與更新方式

再以 REA 讀取 30.7 更新器同一份標頭的 242700–244099 位元組（`ev_7ef429b022642a9d51206763b4a308eb329997652cfa32586ecbdea977fe981b`）。再次定位 DownloadFile、DownloadPath、PackageVersion、本機 appinfo.ini 與 UpdateFrom。原廠版本及差分流程見前節。以下封裝解析均屬 PortaNest 的獨立來源，未使用平台專用資料庫及其連結。

| 來源 | 靜態證據與獨立處理 |
|---|---|
| Opera、Opera GX、Zoom、PotPlayer | Opera 樣本有 `7zS.sfx.exe`（`ev_f6c13b138e18c55c5bc3911360a12118203cc223efc4f75fb09f5daa96c148ae`）。核對實際封裝並由系統安裝的 7-Zip 串流解壓。Zoom 另有 ZoomFull.cab 和 win10rt.7z，不改通訊協定。 |
| Foxit Reader | 樣本兩個 CAB 的起點為 1230848 及 3954016。另對第二個 CAB 的 a17 取得 MSI，用 Windows Installer 唯讀核對 2714 筆檔案與資料夾對照，只處理程式目錄中的 2707 筆。上述位移只適用於這份樣本。 |
| Attribute Changer、Listary 6、Simple Sudoku | REA 觀察到 Inno 7.0.0.3、6.1.0 Unicode、5.2.3。依序為 `ev_e89c579284224188da67ac78a16907ab77b902be672dd4279af37e9272f7a5ab`、`ev_e06f2b5c4c37eb22993d75e5f7835ef8cdabb7e275ab2457666a4985e4acb1d9`、`ev_9333c1e9517b8338d61977858850bf2a9ce5492262e4fb980720a4d7cb6cb64a`。逐檔比對目的地，不執行原安裝器。Attribute Changer 取自原作者可攜版。 |
| ZSoft Uninstaller | 兩次從 [ZSoft 下載頁](https://www.zsoft.dk/index/software_get/4) 取得 2.5，NSIS 檔案未簽署，SHA-256 均為 `993cfb9712137c1da2b96d7b2ae82b48ddb95bc197c3ee696d2db1af619f023b`。以 REA 查驗主程式 Uninstaller.exe 的產品名稱（`ev_e0f40e7e59a3127fb983a2cae22af22658397a6a3fd36b7070c1e0cab3053f1f`），另核對 Windows 版本資源 2.5.0.0。排除安裝器外掛和 uninst.exe，並保留繁中語系。 |
| 五款 Quick | Quick Solitaire 樣本為 Pelles Installer（`ev_57b334c36cf90ff335490c6ab4167a5aaedecd5e5829f1e27ebc9f863352bc25`）。五份樣本均在 57352 有標記，57380 起的首個 zlib 壓縮段是主程式。只接受整包與主程式兩份固定雜湊。 |
| PCI-Z、SnapTimer、SSD-Z、GPU-Z | 前兩款舊清單的 SHA-1 均與樣本相符，另固定 SHA-256。SSD-Z 以 [FileEagle ZIP](https://www.fileeagle.com/software/1567/SSD-Z) 與 [Chocolatey 16.09.09](https://community.chocolatey.org/packages/ssd-z.portable/16.09.09) 清單的 SHA-256 交叉核對。GPU-Z 僅用 Scoop 版號及雜湊核對本機下載檔，不自動存取原作者表單。 |

安裝檔、啟動檔位置與資料夾核對可證明解壓方式。未用這些結果推論所有軟體都能在新機器上執行，或設定一定能跟著磁碟移動。獨立版的版本不等同原版 PAF 包裝版本。對固定雜湊的來源，查到未經核實的版本會停下來，須重新核對來源後才能更新。

## PortaNest 的獨立流程

### 取得軟體目錄

- **靜態證據**　再次以 REA 核對 30.7 的主程式與更新器。原版新增入口見上表。從更新器的 NSIS 資料解出 469,488 位元組標頭，SHA-256 為 `29aa482bb52e1c131c9e811e142b83402507c39e4b7d68d5848e2753e4584933`。可見 `portableapps.com/updater/update.php`、`update.7z`、`Update.ini` 與 `App\AppInfo\appinfo.ini`。這些線索未證實各網路分支實際採用的協定與參數。
- **隔離實測**　同雜湊原廠更新器在空白軟體庫以 `/STARTUP=false /MODE=ADD /ORDER=category /CONNECTION=Automatic` 啟動。獨立暫存出現 `update.7z`、`update.ini`、`AppList.ini`、`AppList.ini.Apps.ini` 及 `AppList.ini.Icons.ini`。畫面依類別列出名稱、用途、下載及安裝大小，未勾選即取消。檔案區段數不等於可安裝數量。
- **判讀與差異**　原版在本機從平台資料庫建立商店清單。先前只用近期 RSS 和少量固定版本會漏掉較早發行、語系、修訂和多版本共用資料夾的項目。PortaNest 不取用原廠更新資料庫或下載連結。新安裝另查 SourceForge 公開專案的頂層資料夾，未核實安裝檔的項目只提供網頁入口。網頁入口不代表最新、仍有維護或可自動安裝。

### 2026-12-31 再查原廠的差分與線上安裝

- **靜態證據**　重新核對本機 30.7 更新器及前次隔離副本的 SHA-256，均為 `bc73b09f09de160cdf4f0c5792c73f9146fae07b7d9a5ba8d239b0cc7768268d`。REA 讀取同一 NSIS 標頭，位移 239454 見 PackageVersion，243838 至 243952 附近見 UpdateFrom- 與 -DownloadSize，249122 見 Hash256，252708 見 /DESTINATION。另有 /MODE=、Update.ini、DownloadURL 與不同版本相關的欄位。這些欄位支持原廠按版本挑選來源的判讀，未執行或證實所有分支。
- **安裝器證據**　從公開 SF 下載五個線上安裝檔，只解出 NSIS 標頭交 REA 離線讀取。CDex 2.24、Kaspersky TDSSKiller 3.1.0.28、uTorrent 3.5.5.45988 可見 HTTP 下載位置，McAfee Stinger 13.0.0.110 有兩個不同架構的下載位置，ZoomIt 4.52 Release 2 有另取 ZIP 的位置。只驗證第一層安裝檔無法證明第二層下載的版本與內容。未執行這些舊安裝檔。
- **本機實測與設計差異**　檢視已簽章的 CoolPlayerPlusPortable 及 ExplorerPlusPlusPortable，檔名用 Plus，AppID 分別為 CoolPlayer+Portable 與 Explorer++Portable。僅限這兩個名稱轉換。QuteCom 2.2.1 Rev 2 在差分項目後可見完全相同版號的完整檔，PortaNest 只選完整檔。LibreOffice 從[文件基金會公開目錄](https://download.documentfoundation.org/libreoffice/portable/)核對完整多語版。獨立工具取自原作者，採自己的目錄與更新來源，不把 PAF 直接換成 ZIP。未實施原平台的差分套用，未取用原廠服務專用的套件資料庫。
- **查詢範圍**　背景只查共用清單。按「檢查更新」才對已安裝的新來源補查個別公開專案、文件基金會目錄或原作者 ZIP。第三方可能知道查詢的是哪款軟體。外部查詢未傳入本機位置與已裝版本。實測結果詳見[驗證紀錄](verification.md)。

### 個別套件與獨立 ZIP

- **靜態證據**　REA 重新檢視相同原版更新器的 NSIS 標頭，見 `/MODE=`、`Update.ini`、`PackageVersion`、`AppInfo\appinfo.ini` 與 `Hash256`。這些字串無法證明完整的版本優先順序或各套件的安裝參數。
- **隔離實測**　PortaNest 以合成舊版查到 Ant Renamer、USB Sudoku、WinSCP、qBittorrent 及獨立 ZIP 版 WizTree 的更新。版本取自公開 RSS 或 Extras，測試未更新使用者的軟體。
- **差異**　PortaNest 使用顯示版本和個別套件的格式規則。歷史版本仍必須通過 Windows 驗章、核准的憑證與安裝檔原名檢查。原作者 ZIP 另有自己的版本與目錄，不接管已裝的 PAF，也不套用 Scoop 的安裝或設定腳本。舊的線上安裝引導程式、差分檔、未支援的版本和超限檔案可能只提供官網。

### 其他相容範圍

- REA 複核同版主程式的 `\Data\PortableAppsMenu.ini`、`AppsRecategorized`、`AppsRenamed` 字串，配合前述掃描、改名與分類入口核對。PortaNest 使用自己的目錄作為基準，允許缺少原廠設定。搬移時可保留一份選單設定快照，之後的覆寫只寫入該目錄的 `Data\PortaNest.ini`。舊目錄仍可使用。兩種平台目錄都排除在軟體清單外。
- 原版設定為唯讀基準，個人設定另存。未安裝原廠平台仍可掃描、啟動及管理套件。繁中語系檔缺失時可從設定取得語言名稱，使用內建對照。沒有原平台版本檔時不假報版本。自動啟動清單須手動確認。
- REA 在主程式檔案位移 2768692、2822848、2825180 分別找到啟動更新、加入及手動更新選項。2831560、2831696 為 UpdateAutomatically、ShowStartupModeErrors。2866800 為 AppsRecategorized。這些字串配合事件表及隔離測試核對。PortaNest 讀取啟動檢查選項，後續可自行切換，背景檢查不會自動安裝。
- 原版更新器 SHA-256 為 `bc73b09f09de160cdf4f0c5792c73f9146fae07b7d9a5ba8d239b0cc7768268d`。解壓後的 NSIS 標頭檔案位移 237912、238036、239454、249122、251064 可見更新服務、壓縮檔、PackageVersion、Hash256 與 sha256。原版資料庫標頭限制第三方使用，網站也有[自動擷取限制](https://portableapps.com/forums/guidelines)。產品不抓取該站頁面或內部資料庫，也不呼叫原廠工具。
- REA 靜態複核同版主程式的 `/MODE=ADD` 及 `/ORDER=category`、`title`、`new`、`updated` 參數。這些選項是原版排序入口的線索。PortaNest 自行實作用途與格式篩選，未驗證兩邊有相同的分類、排序或完整收錄範圍。
- 獨立目錄以 [SourceForge RSS](https://sourceforge.net/projects/portableapps/rss) 和 [Scoop Extras](https://github.com/ScoopInstaller/Extras) 公開清單在本機比對。啟動檢查只讀取共用清單。手動檢查另以內嵌的公開資料夾名稱向 SourceForge 查詢未出現在近期清單的已安裝項目，服務端因而能推知部分軟體名稱。安裝前重新查詢該目錄的 RSS。ZIP 依識別碼、名稱及說明推估用途。既有套件優先使用 AppInfo 內有效的分類。更新按 AppID 和數字版本比對，無法涵蓋原版的語系、測試版、架構、代理、自訂安裝和特殊修訂規則。上游版本僅作提示。
- 原更新器標頭位移 252708 的 /DESTINATION 尾端帶反斜線。對照 WinSCP Portable 6.7.2 安裝包（SHA-256 `75bab8ae38fb9626fa726bad482eb13ec84cb6962b9f038b733418415cdbe391`），解壓後標頭位移 124272 及 NSIS 指令 990、1001 可見目的地後串接 WinSCPPortable。據此傳入含尾端反斜線的 PortableApps 資料夾，保留互動精靈。此為靜態判讀，安裝完成另以目標資料夾、AppID 及版本確認。
- 僅針對個別標準套件的 Data 做備份、重設和還原。移除會保留完整套件。未涵蓋整顆磁碟備份、系統整合、退出裝置、依 AppID 強制重裝、.pap.ini 參數和特定套件相依性。原廠啟動捷徑不會自動改指向 PortaNest。

## Everything 檔案清單

- 靜態查核使用 Everything 1.4.1.1032，SHA-256 為 `F191F756996A14A11E5445FA7103D302EFD510CF2FBF920E6C0C8ED51D512E36`。REA 在檔案位移 1200000 起的區段找到 `create-file-list`、EFU 篩選器與五欄標題。這些字串只能確認介面線索。
- 依 [voidtools 檔案清單說明](https://www.voidtools.com/support/everything/file_lists/)，以 `Everything.exe -create-file-list "輸出.efu" "測試目錄"` 對合成目錄實測。輸出為無 BOM 的 UTF-8，使用 CRLF，標題為 `Filename,Size,Date Modified,Date Created,Attributes`。絕對路徑用雙引號包住，含逗號、空白及繁中字元的路徑可保留。數值依次為位元組、修改與建立的 Windows FILETIME、檔案屬性位元遮罩。
- Everything 的目錄命令會列出子目錄及其內容。PortaNest 以目前篩選的啟動檔為範圍，直接輸出 EFU，不呼叫外部程式。

## REA 查核索引

以下是本次分析識別碼。重現時以產品版本、雜湊、事件入口和檔案位移為準。

- 主程式 PE 匯入 `ev_15f31795cb644a2fdc3d7c1f199cc6e80aaede7da4bf4689ae3bd6bde2b70026`
- 主程式 PE 資源 `ev_ef86a2f5e2c02a7115a77bd0f5daf3684ac0b21b140dfa3623ce1d0c7407ee04`
- TFRMMENU 資源，檔案位移 3966568，長度 150983 `ev_71ccd86f667c8884ff79028ee819abb6bd343e25dec8e1b27e779b9eecbf4253`
- Delphi 事件名稱 `ev_a99dda44505f8f5caeddfbfd020792d64ef95abdfd3c7180ed652733e3e795ef`
- 掃描區段字串 `ev_df98bd93220abf05d2e941b4bcca524d37382898a8e17068ca656fe642791c29`
- 選單動作及工具參數 `ev_448acddb5ca5fbc445665fe598929ca46a79917bfb158fb3cbbef5c118311b86`
- Updater 封裝位置 `ev_0cf8ff18ecfea47d30af8bf5eabfaf5785c485bcc6b1feb9678825d860bb0319`
- 更新器安裝與版本欄位複核 `ev_af8946b8de899044a93e1533d779e8ca4a8bde6f42393c5972d4f81882201fe1`
- Updater 解壓後 469488 位元組標頭 `ev_b61fb6a391b7e1224443f6350a82183f68650fe4670c9ec6f6311f9ce2e5e1e4`

- 主程式分類及操作字串 `ev_7c920455225ed38461a4546b3167bd22df82415734b5fc72ff8f2f1430eeb3b7`
- 啟動更新字串 `ev_8bc9a80a60f8a1b7711f5f6013cb4f6f80aee7891195e4490f8cabee1ae78e00`
- WinSCP Portable 6.7.2 安裝程式解壓後標頭 `ev_c647ba5ce0b2314f064d9fb58f4c5a78fc3517961bd95ce859806519c42ab0f8`

- 線上安裝器 NSIS 標頭，依 CDex、Kaspersky TDSSKiller、McAfee Stinger、uTorrent、ZoomIt 順序列出
  - `ev_c7ca27026a2bbd6ca1543b1eb402b1241b3b52ac2c8733dc6850beec619bb710`
  - `ev_622543cd628aa468d2ce154153a86335f3a8577faa168fcc7b448339fb44778c`
  - `ev_41e09c26d8753e060bbe44977e57c290cfc36c47899904acc2f383f129c06cdb`
  - `ev_fb0a1f434828a2183d8b4347372cf20676436455567619121044fd869477fb21`
  - `ev_cfc4c70e2c97be9be6f53abca94eac4cea616da5d8fb74fd9d3ea86c2bc99f22`
