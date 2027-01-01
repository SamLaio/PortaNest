# 開發與測試

使用 Windows x64、Rust MSVC 工具鏈與 Windows SDK。本專案用 Rust 2021、windows-sys 與內嵌的 Windows Common Controls v6 資訊。建置腳本使用 MSVC 連結器選項。驗證環境是 rustc 1.98.0、Cargo 1.98.0，未測試較舊的工具鏈。

## 建置

程式圖示原稿在 `assets/PortaNest.svg`。`assets/PortaNest.ico` 收錄 16、20、24、32、40、48、64、96、128 和 256 像素的透明 PNG。更新原稿時同步匯出 ICO。建置腳本使用 Windows SDK 的 x64 `rc.exe` 編譯 `src/PortaNest.rc`，以群組 ID 101 嵌入 EXE。執行時不用另附圖檔。

在專案根目錄使用 PowerShell 執行下列命令。保留 Cargo.lock，版本以 Cargo.toml 的 package.version 為準。

```powershell
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=/rust-build" + [char]31 + "--remap-path-prefix=$PWD=/PortaNest"
cargo build --locked --release
Remove-Item Env:CARGO_ENCODED_RUSTFLAGS
Get-FileHash -Algorithm SHA256 -LiteralPath .\target\release\PortaNest.exe
```

建置檔為 `target\release\PortaNest.exe`。本機驗收後，將同一份 EXE 和 `release-notes.md` 放在 `release\<版本>\`，核對建置檔與交付檔的 SHA-256。專案根目錄不另放 EXE。

需要部署到本機時，從 `release\<版本>\` 複製 `PortaNest.exe` 到軟體庫的 `PortaNest` 目錄（本機為 `C:\PortableApps\PortaNest\`）。版本目錄須保留 EXE 和 `release-notes.md`。部署後核對建置檔、版本目錄和使用中目錄的 EXE，三者的 SHA-256 須一致。

含有 `Cargo.toml` 與 `src\main.rs` 的專案目錄會拒絕掃描。目前沒有設定 Authenticode 簽署。不要把憑證放在專案中。

在新的 PowerShell 工作階段執行上述建置。路徑替換可避免將個人目錄寫進執行檔。公開前檢查 EXE 的路徑字串、授權及雜湊。若變更相依套件或 Rust 版本，同步核對 `THIRD-PARTY-NOTICES.txt`。套件版本與校驗碼見 `Cargo.lock`，可在解開原始碼後以 `cargo fetch --locked` 取得相依套件。

## 獨立版封裝測試

使用 Cargo.lock 中的 `inno 0.7.6` 讀取 Inno，五款 Quick 使用既有的 `flate2`。其他需要外部解壓工具的項目只使用系統程式目錄下的 7-Zip。請勿以執行下載內容取代格式驗證。MSI 僅開啟唯讀資料表，無須執行安裝精靈。

一般測試不要求網路與實檔。另以 `cargo test --locked -- --include-ignored` 驗證樣本與即時來源。此命令會下載大型檔案，須先備齊各測試所列的本機樣本、目錄快照及環境變數。獨立版樣本放在 `target/qa-73` 下的 `samples` 與 `more`，另有 Foxit.msi 和各下載頁快照。可使用 `cargo test --locked store::standalone:: -- --include-ignored` 單獨測試。樣本不得納入發行檔。

每次更新固定版本時，先核對作者來源、檔案大小、SHA-256、程式位置與實際版號，再以隔離庫舊版替身測試檢查更新、替換及備份。CintaNotes 下載頁逾時上限 30 秒，其餘固定來源 12 秒，單項含檔案查核共 65 秒。

## 自訂掃描位置

圖形介面讀取與 EXE 同目錄的 `PortaNest.scan`。內容是 UTF-8 單行絕對路徑，指向軟體庫根目錄。沒有有效設定時，必須經過選擇器確認才能載入程式庫。安裝、更新、啟動與管理沿用當前 `Catalog.platform`。切換時先驗證路徑與載入新庫，成功後才替換設定檔。該檔含本機路徑，不隨 EXE 交付。測試時從外置目錄和內置平台各啟動一次，驗證首次選擇、取消、切換、重新開啟、失效提示及排除自身。

建置腳本以 Cargo 版號產生 Windows 版本資源。驗收時另核對 `(Get-Item .\target\release\PortaNest.exe).VersionInfo` 的 FileVersion 和 ProductVersion。

## 發行說明與附件

從 [CHANGELOG](../CHANGELOG.md) 擷取當版變更，寫入 `release/<版本>/release-notes.md`。附上該版本標籤下的 `LICENSE` 與 `THIRD-PARTY-NOTICES.txt` 連結。在末尾的「檔案校驗」註明檔名、架構及簽章狀態，並將最終 EXE 的完整 SHA-256 單獨放在純文字程式碼區塊。

GitHub Release 沿用同一份說明，只上傳 `PortaNest.exe`。確認 GitHub 自動產生的 ZIP 與 tar.gz 都含授權文件，並從公開下載連結核對 EXE 的 SHA-256。

## 唯讀掃描

將下列路徑換成要讀取的既有平台資料夾。`--check` 和 `--cache-icons` 都以命令列明確指定的位置為準，不讀取自訂掃描位置。透過管線等待 GUI 子系統程式輸出。唯讀掃描不開啟選單、不啟動軟體，也不寫入設定。

```powershell
.\target\release\PortaNest.exe --check 'C:\PortableApps\PortaNest' | Out-Host
```

apps 是掃描到的入口總數，包含 hidden；favorites 是最愛數。skipped 記錄掃描時略過的異常項目，不代表沒有尚未支援的套件格式。elapsed_ms 僅計入資料讀取與清單整理，不包含繪製、圖示載入、子程序或網路耗時。

## 預建圖示快取

在隔離庫可用同一份 EXE 連續執行兩次下列指令。第一次應擷取可用的圖示，第二次應命中快取。這個指令會寫入指定平台目錄的 `Data\PortaNest.icons`，不啟動清單內的程式。

```powershell
.\target\release\PortaNest.exe --cache-icons 'D:\測試庫\PortableApps\PortaNest' | Out-Host
```

快取以來源相對路徑、檔案大小及最後寫入時間識別圖示，另核對格式版本、像素尺寸與檔案摘要。整份檔案上限為 32 MiB。修改單一圖示後再執行，確認其他項目仍可重用。再測試快取損毀、無法寫入、重新整理及篩選。效能紀錄區分圖示處理、唯讀掃描與介面繪製。

## 隔離驗證

1. 在隔離目錄建立 `PortableApps\PortaNest\Data`。將同一份候選 EXE 放在 `PortaNest`，只在 `Data` 放入合成設定。測試無原廠目錄及兩個平台並存的情況。
2. 在同層建立標準套件及一般程式資料夾。使用只記錄自身名稱、參數及指定語系與目錄變數的測試程式。比較原版與候選輸出，不記錄整份環境。
3. 不放原廠 EXE 或 App 資源，測試分類、摺疊、搜尋、重新整理、啟動、設定儲存、重新載入和原版設定雜湊。測試新裝及更新時使用合成套件和替身，另測取消、下載失敗、簽章與雜湊不符、路徑越界、重複套件和備份還原。
4. 需額外連線時可執行 `cargo test --locked live_signed_download -- --ignored --nocapture`。此測試取得近期清單並下載實際套件驗簽，不執行安裝程式。`isolated_publisher_check` 需要測試當日的 RSS 和 WinSCP 6.7.2 樣本，位於 `target/qa-groups/sf.xml` 和 `sf-winscp.paf.exe`。樣本不提交。
5. 使用 Everything 的 `-create-file-list` 產生合成庫基準。對照一般及已篩選的 EFU 啟動檔列，確認逗號、空白、繁中路徑、時間和屬性完整，取消不會改寫舊檔。
6. 交付時記錄同一候選的雜湊與實測缺口。詳見[驗證紀錄](verification.md)與[相容範圍](compatibility.md)。

## 下載與驗證

`src/store/portable.tsv` 是內嵌的新安裝補充清單。2026-12-31 從 [SourceForge 公開目錄](https://sourceforge.net/projects/portableapps/files/) 核對[各資料夾的 RSS](https://sourceforge.net/projects/portableapps/rss?path=/7-Zip%20Portable)，保留 358 筆符合檔名、版本及大小限制的套件。日期不能代替簽章驗證。

更新清單時使用 UTF-8 無表頭，每行依序以定位字元分隔 AppID、資料夾名稱、檔名中的版本字串、位元組數、發行日期（YYYY-MM-DD）與用途分類。同一 AppID 只列一筆，核對其最新的安裝檔及連結。保留 `_Rev_3`、`_English` 等原始後綴，另行計算顯示版本。Firefox、Thunderbird 與 SeaMonkey 使用固定顯示名稱對應兩層目錄，只接受最新穩定版的 `_TradChinese`。XN Resource Editor 僅接受同一版本目錄下的英文檔。新版不支援時請勿回填舊版。更新比對仍用線上來源。連線測試 `live_bundled_download` 和 `live_putty_download` 只下載驗簽，不執行安裝檔。

`src/store/directory.tsv` 收錄新安裝頁的備用網頁，四欄依序為 AppID、顯示名稱、用途分類、HTTPS 網頁。名稱及識別碼參照公開專案資料夾及本機平台隨附的應用圖示檔名，未封裝圖示。文字定位連結由產品名稱建立。只在使用者確認後開啟瀏覽器。另以 `index.rs` 讀取公開檔案頁的 `net.sf.files` JSON，核對名稱、根目錄與編碼網址，僅新增未收錄的網頁。網頁格式改變時應保留內建項目並提示來源異常。

手動檢查會查詢未出現在近期清單的內建套件，要求已裝 AppID 與目錄相符、已知本機版本，四路並行，每個請求最多 8 秒，32 秒後停止派發新查詢。查詢失敗及逾時未處理的筆數會顯示於警告。內嵌資料不可單獨作為更新依據。`isolated_catalog_feeds` 使用 `target/qa-sort`、`target/qa-shop`、`target/qa-resolve/rss` 的 RSS 樣本。`live_installed_refresh` 連線核對兩個公開目錄。可設定 `PORTANEST_SAMPLE_ID=USBSudokuPortable` 再執行 `live_historical_download` 下載指定歷史樣本驗章。

x64 的 `src/store/vendor.rs` 僅對列名的原作者 ZIP 讀取 Extras 版本、下載位置、雜湊和啟動路徑等必要欄位。網址必須符合固定範本。禁止執行外部腳本，設定檔不自動遷移。無法配對時保留網頁入口。既有 PAF 不會切換來源。

系統目錄的 curl 僅允許 HTTPS 和 HTTPS 重新導向。一般套件單檔上限為 512 MiB。Sauerbraten、Stellarium、SuperTuxKart、Xonotic 的完整 PAF 上限為 1,280 MiB，暫存空間須容納兩份下載上限並另留 5 GiB。ZIP 以 SHA-256 核對來源清單，拒絕連結、越界及超限內容，不執行安裝指令。解壓上限為 2 GiB 和五萬個項目。可攜套件透過 Windows PowerShell 核對 Authenticode、發行者憑證 SHA-256 及 OriginalFilename。憑證輪替時要以可信的新樣本重新驗證再更新程式，不能略過檢查。此檢查用在目錄下載的套件，使用者自行選取的本機安裝檔須另行確認來源。

### 原作者來源與測試

- `libreoffice.rs` 限定文件基金會的 HTTPS 路徑。先取最高三段數字版號的子目錄，再核對完整多語版、同名 .sha256、原始檔名與發行者。此產品簽署時的檔名不含 `_MultilingualAll`。連線測試 `live_libreoffice_download` 實際下載並驗證，不啟動安裝。
- `signed.tsv` 使用 UTF-8，七欄依序為備用網頁 AppID、固定 HTTPS 下載網址、ZIP 根目錄內的執行檔、簽章內原始檔名、檔案版本、ZIP SHA-256、簽章憑證 SHA-256。每款都要用實檔核對，限制 24 MiB ZIP。手動查詢限已裝且來源為 DirectZip 的項目，共用 32 秒，個別下載最多 12 秒。檔案已換版時必須是同一憑證、原始檔名相符、檔案版本提高的有效 Authenticode。安裝前再核對使用者所確認版本的雜湊與簽章。初次安裝若來源已變動，必須先更新內建清單。
- `vendor_archives`、`vendor_signatures` 需要 `target/qa-128/vendor/<AppID 去掉 Portable>.zip` 樣本。合成 ZIP 測試涵蓋來源隔離與備份。

### 發行憑證核對

下表列出由公開專案下載、Windows Authenticode 有效且原始檔名相符的 Rare Ideas 樣本。前 14 張的完整 SHA-256 在 `src/store/publishers.txt`，每行一個大寫十六進位值。現用憑證在 `sf.rs`。前綴只用來辨識紀錄，驗章比對完整憑證雜湊。逐一比對 38 份實檔，14 張歷史憑證都至少對應到一份現行清單上的最新樣本。簽章時間、憑證過期後的時間戳記與撤銷狀態依 Windows 信任判定，不略過驗章，也未另保證每次均能連線查詢憑證撤銷狀態。

| 憑證效期 | SHA-256 前綴 | 核對樣本 |
|---|---|---|
| 2010-02-16 ～ 2011-02-17 | 2BFB0153E58D | `XNResourceEditorPortable_3.0.0.1_English.paf.exe` |
| 2011-02-15 ～ 2012-02-16 | 8B8D4ACE0CBD | `MP3GainPortable_1.2.5.paf.exe` |
| 2012-02-16 ～ 2013-02-16 | 980D74B6DE95 | `winMd5SumPortable_1.0.1.55_Rev_4_English.paf.exe` |
| 2013-02-15 ～ 2014-02-16 | 6B7537229689 | `WackGetPortable_1.2.4_Rev_2_English.paf.exe` |
| 2014-02-19 ～ 2015-02-20 | B660868CC250 | `xpyPortable_1.3.8.paf.exe` |
| 2015-02-24 ～ 2016-02-25 | 9B31B9AD2CCB | `T-3Portable_4.12.20_Rev_2_English.paf.exe` |
| 2016-02-23 ～ 2017-02-23 | 0FE111502A6C | `TileWorldPortable_1.3.2_English.paf.exe` |
| 2017-02-19 ～ 2018-02-20 | 17A2B42259FD | `Notepad2-modPortable_4.2.25.998_English.paf.exe` |
| 2018-02-20 ～ 2019-02-21 | B995D0A61035 | `On-ScreenKeyboardPortable_2.1.paf.exe` |
| 2019-02-21 ～ 2022-02-21 | 5FC56FC4796E | `FastCopyPortable_3.63.paf.exe` |
| 2022-02-16 ～ 2023-02-17 | BCD2B6F3A571 | `RBTrayPortable_4.14_English.paf.exe` |
| 2023-02-15 ～ 2024-02-16 | 785580A648CE | `TextifyPortable_1.10.4_English.paf.exe` |
| 2024-02-17 ～ 2025-02-17 | AC8AFCE5FFAF | `StackNotesPortable_1.0.4.6.1.paf.exe` |
| 2025-02-17 ～ 2026-03-20 | 755BA63B21C8 | `RapidCRCUnicodePortable_0.3.41_English.paf.exe` |
| 2026-03-12 ～ 2027-04-20 | D131717D52AC | `GoogleChromePortable_159.0.8154.113_online.paf.exe` |

## 獨立來源與本機套件測試

- `src/store/vendor.rs` 中的 AIMP、HWiNFO、ReNamer 及兩個單檔項目需要精確核對清單格式。不可執行 Scoop 指令。更新來源分別為 `ScoopExtras` 和 `ScoopExe`。單檔只存放在允許的啟動路徑，須符合清單 SHA-256 和 PE 格式。
- `src/store/wise.rs` 依原作者下載頁的版本、核對過的安裝檔及 `wise.tsv` 比對檔案。清單欄位為產品代號、相對檔名、PE 機型位元組、憑證指紋、原始檔名、固定檔案雜湊。遇到新增檔案、資源異動或新憑證，先取得可信樣本再更新規則。隔離快照置於 `target/qa-93/wise.html`，壓縮檔置於 `target/qa-128/vendor/<去掉 Portable 的 AppID>.zip`。執行 `cargo test --locked store::wise::tests::vendor_ -- --ignored --test-threads=1` 可檢查解壓與 Windows 簽章。
- `src/store/inbox.rs` 僅掃描 PortaNest 直屬的 Packages。限 4,096 個目錄項目、單檔 1,280 MiB、已收錄的 AppID、原始簽章檔名及可比較的數字版本。支援 Rev、Release、English、Multilingual 與 online 後綴。用 `PORTANEST_INBOX_SAMPLE` 指向已授權的原始簽署 PAF 檔，執行 `cargo test --locked store::inbox::tests::isolated_signed_inbox -- --ignored --exact`。此測試不啟動安裝精靈。執行環境可能連線查詢憑證狀態。
