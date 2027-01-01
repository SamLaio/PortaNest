use crate::catalog::category;

pub(super) fn classify(id: &str, name: &str, description: &str) -> &'static str {
    let id = id.to_ascii_lowercase();
    let id = id.strip_prefix("portanest.").unwrap_or(&id);
    let name = name.to_ascii_lowercase();
    let key = known(id)
        .or_else(|| known(&name.replace([' ', '-', '_'], "")))
        .or_else(|| by_words(&name))
        .or_else(|| by_words(&description.to_ascii_lowercase()))
        .unwrap_or("Other");
    category(key)
}

// RSS 的 AppID 以 Portable 結尾，Scoop 使用資訊清單的檔名。
fn known(id: &str) -> Option<&'static str> {
    Some(match id.strip_suffix("portable").unwrap_or(id) {
        "nvda" | "workrave" => "Accessibility",
        "86box" | "macintosh.js" | "qtemu" | "windows95" | "wsl2-distro-manager" | "wslmanager" => {
            "Operating Systems"
        }
        "ente-auth" | "keepass" | "keepasspro" | "keepassxc" | "keeweb" | "keystore-explorer"
        | "passwordsafe" | "pwgen" | "pwsafe" | "veracrypt" | "winauth" | "wpd" | "xca" => {
            "Security"
        }
        "amule" | "aria-ng-gui" | "beebeep" | "chromium" | "dashbeam" | "dukto" | "emule"
        | "ferdium" | "filezilla" | "firefox" | "fluent-reader" | "goofcord" | "googlechrome"
        | "hostsman" | "httrack" | "iron" => "Internet",
        "lagrange"
        | "ldap-admin"
        | "librewolf"
        | "links"
        | "lynx"
        | "mattermost"
        | "mboxviewer"
        | "microsip"
        | "mirandang"
        | "mumble"
        | "nheko"
        | "opentrace"
        | "putty"
        | "qbittorrent"
        | "qbittorrentenhanced"
        | "qtox" => "Internet",
        "qutebrowser" | "r3dfox" | "rssguard" | "sabnzbd" | "seamonkey" | "serverbox"
        | "sharik" | "sshfs-win-manager" | "supermium" | "telegramdesktop" | "transmission"
        | "varia" | "vieb" | "vrcx" | "whalebird" | "winbox" => "Internet",
        "winmtr" | "winscp" | "xpipe" | "yakyak" => "Internet",
        "audacious" | "audacity" | "avspmod" | "briskplayer" | "furnace" | "gmkvextractgui"
        | "handbrake" | "losslesscut" | "mediainfo" | "mediainfo.net" | "mixxx" | "mkvtoolnix"
        | "mpc-be" | "mpc-hc" | "mpc-qt" | "musescore" => "Music & Video",
        "musikcube" | "namida" | "obs" | "obsstudio" | "opennbs" | "openshot" | "qmmp"
        | "shotcut" | "soundnode" | "spek" | "spek-x" | "tageditor" | "virtualdub" | "vlc"
        | "vuplayer" | "wiliwili" => "Music & Video",
        "yesplaymusic" => "Music & Video",
        "bforartists" | "blender" | "blender-launcher" | "cadcraft" | "color-cop" | "darktable"
        | "drawpen" | "drawpile" | "exiftoolgui" | "fiji" | "freecad" | "gifcam" | "gimp"
        | "inkscape" | "kicad" | "krita" => "Graphics & Pictures",
        "ksnip" | "laigter" | "lazpaint" | "librecad" | "libresprite" | "magicavoxel"
        | "material-maker" | "materialcraft" | "meshroom" | "milton" | "pinta" | "pixelformer"
        | "pixelorama" | "pixieditor" | "rawtherapee" | "sharex" => "Graphics & Pictures",
        "spacescape" | "synfig-studio" | "tikzit" | "vtfedit" => "Graphics & Pictures",
        "android-performance-analyzer"
        | "android-studio"
        | "appium-inspector"
        | "archi"
        | "arduino"
        | "cc-switch"
        | "codeblocks"
        | "codetrack"
        | "codiff"
        | "confuser-ex"
        | "cppcheck"
        | "cudatext"
        | "cutter"
        | "dbeaver"
        | "debugtron"
        | "debugviewpp" => "Development",
        "dependencies"
        | "depends"
        | "detectiteasy"
        | "diffmerge"
        | "dnspy"
        | "dnspyex"
        | "emacs"
        | "exe-explorer"
        | "foxe"
        | "fvim"
        | "gb-studio"
        | "godot-manager"
        | "godot-version-manager"
        | "godothub"
        | "godots"
        | "goneovim" => "Development",
        "gtoolkit" | "gvim" | "hourglass-godot" | "ilspy" | "inky" | "jmstoolbox" | "kafkio"
        | "kitematic" | "lapce" | "lite-xl" | "liteide" | "logexpert" | "love" | "mancy"
        | "mongodb-compass" | "mtuner" => "Development",
        "ndm" | "neovim-qt" | "notepad++" | "notepad--" | "notepadnext" | "notepadplusplus"
        | "nsis" | "nswagstudio" | "oras" | "pe-bear" | "peid" | "processing" | "pspad"
        | "rehex" | "risoheditor" | "robo3t" => "Development",
        "roslynpad" | "roughgrep" | "scite" | "sqldeveloper" | "superpowers-app" | "swiprolog"
        | "textadept" | "tracy" | "tura" | "tweakstyle" | "uiforetw" | "uivonim" | "uwamp"
        | "vidi" | "windiff" | "winmerge" => "Development",
        "wxformbuilder" | "wxhexeditor" | "zed" | "zed-opengl" | "zedis" | "zeebe-modeler"
        | "zeebemodeler" | "zonvie" => "Development",
        "appflowy" | "bitcoin" | "calibre" | "cherrytree" | "deckcraft" | "freemind"
        | "freeplane" | "gnucash" | "gridcraft" | "homebank" | "jabref" | "joplin"
        | "libreoffice" | "logseq" | "logseq-og" | "marktext" => "Office",
        "moneymanagerex"
        | "mupdf"
        | "naps2"
        | "pdfarranger"
        | "pdfsam"
        | "phraseexpress"
        | "portfolio-performance"
        | "qalculate"
        | "qownnotes"
        | "scribus"
        | "sigil"
        | "sumatrapdf"
        | "tiddlydesktop"
        | "xournal++"
        | "xournalpp"
        | "zettlr" => "Office",
        "zim" | "zotero" => "Office",
        "ape" | "boinc" | "coppeliasim" | "foldingathome" | "gramps" | "jamovi" | "orange"
        | "paraview" | "qucs-s" | "scopy" | "siril" | "stellarium" | "ugene" | "veusz"
        | "vosviewer" => "Education",
        "armagetronadvanced" | "battleforwesnoth" | "freeciv" | "lucaschess" | "ludusavi"
        | "openttd" | "pokerth" | "powdertoy" | "puzzlecollection" | "redeclipse"
        | "rocksndiamonds" | "stella" | "stone-soup" | "supertux" | "tremulous" | "warzone2100" => {
            "Games"
        }
        "wesnoth" => "Games",
        "7-zip" | "7zip" | "apps2samsung" | "as-ssd" | "auto-dark-mode" | "babelmap"
        | "balenaetcher" | "bambu-studio" | "bleachbit" | "bloatynosy" | "bugn" | "caffeine"
        | "choeazycopy" | "color-sustainer" | "colorcontrol" | "consolez" => "Utilities",
        "copyq"
        | "cpu-v"
        | "crystaldiskinfo"
        | "crystaldiskmark"
        | "czkawka-gui"
        | "deltapatcher"
        | "dont-sleep"
        | "driverstoreexplorer"
        | "etcher"
        | "ezunlock"
        | "fluenttaskscheduler"
        | "gcfscape"
        | "gimagex"
        | "hibit-system-information"
        | "hwmonitor"
        | "innounpacker" => "Utilities",
        "kando"
        | "krokiet"
        | "kudu"
        | "micaforeveryone"
        | "nvidia-profile-inspector"
        | "openhardwaremonitor"
        | "openlogi"
        | "openrgb"
        | "orcaslicer"
        | "outlook-window-hook"
        | "pastebar"
        | "patchcleaner"
        | "peazip"
        | "prusaslicer"
        | "qefi-entry-manager"
        | "qflipper" => "Utilities",
        "rapidee"
        | "rbtray"
        | "remove-empty-directories"
        | "restic-browser"
        | "rufus"
        | "runcat"
        | "secureuxtheme"
        | "sidebar-diagnostics"
        | "slic3r"
        | "smartcontextmenu"
        | "snapmaker-orcaslicer"
        | "superslicer"
        | "symlinker"
        | "sysinternals"
        | "systeminformer"
        | "tacky-borders" => "Utilities",
        "taskt"
        | "testdisk"
        | "thisiswin11"
        | "tileiconifier"
        | "touchcursor"
        | "unicodia"
        | "universal-gcode-sender"
        | "unlocker"
        | "ventoy"
        | "vial"
        | "virgo"
        | "windirstat"
        | "windows-virtualdesktop-helper"
        | "windows11-context-menu-manager"
        | "windowsterminalquake"
        | "windowtextextractor" => "Utilities",
        "winfile"
        | "winmute"
        | "wto"
        | "wtowindowsterminalquake"
        | "wtq"
        | "wtqwindowsterminalquake"
        | "xb1cbi"
        | "xb1controllerbatteryindicator"
        | "xdelta3-cross-gui"
        | "xkill" => "Utilities",
        "blink1control2" | "dn-tool-container" | "dreamset" | "minilpa" | "mission-planner"
        | "ocauxiliarytools" | "shaderglass" | "weylus" => "Utilities",
        "hosts-file-editor" | "syncmlviewer" | "twitchtest" | "weblogic-remote-console" => {
            "Internet"
        }
        "goose" => "Development",
        "sorayomi" => "Office",
        "synology-surveillance-station" => "Security",
        _ => return None,
    })
}

// 只比對完整用途詞，避免 digital、videochat、side 等字串誤中 git、video、ide。
fn by_words(text: &str) -> Option<&'static str> {
    let mut previous = "";
    for word in text
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        let key = match (previous, word) {
            ("screen", "reader") | (_, "accessibility" | "magnifier") => "Accessibility",
            ("virtual", "machine") | ("operating", "system") => "Operating Systems",
            (
                _,
                "password" | "passwords" | "encryption" | "encrypt" | "authenticator" | "privacy"
                | "antivirus" | "malware" | "certificate" | "firewall",
            ) => "Security",
            ("code" | "hex" | "source" | "text", "editor")
            | ("version", "control")
            | ("game", "engine" | "maker")
            | (
                _,
                "ide" | "debugger" | "compiler" | "programming" | "developer" | "developers"
                | "git" | "sql" | "database" | "redis" | "neovim" | "vim" | "kubernetes"
                | "decompiler" | "sdk" | "javascript" | "python" | "json",
            ) => "Development",
            (
                _,
                "chat" | "messaging" | "browser" | "ftp" | "ssh" | "sftp" | "email" | "network"
                | "torrent" | "bittorrent" | "rss" | "irc" | "vpn" | "proxy" | "downloader"
                | "messenger" | "discord" | "http" | "vnc" | "videochat",
            ) => "Internet",
            ("disk" | "usb", "image")
            | ("file", "manager")
            | (
                _,
                "clipboard" | "taskbar" | "hotkey" | "hotkeys" | "utility" | "utilities"
                | "battery" | "backup" | "keyboard" | "mouse" | "wallpaper" | "uninstaller"
                | "terminal" | "launcher" | "filesystem" | "disk" | "folders",
            ) => "Utilities",
            (
                _,
                "photo" | "photos" | "image" | "images" | "graphics" | "drawing" | "screenshot"
                | "screenshots" | "animation" | "painting" | "cad" | "png" | "svg" | "photography"
                | "pictures",
            ) => "Graphics & Pictures",
            (
                _,
                "audio" | "video" | "videos" | "multimedia" | "music" | "movie" | "movies"
                | "ffmpeg" | "mp3" | "sound" | "midi" | "spotify" | "subtitles" | "audiobook"
                | "podcast" | "streaming",
            ) => "Music & Video",
            (
                _,
                "pdf" | "markdown" | "notes" | "note" | "notetaking" | "notebook" | "writing"
                | "spreadsheet" | "ebook" | "epub" | "office" | "finance" | "accounting"
                | "calendar" | "dictionary" | "translator" | "translation" | "presentation"
                | "wallet" | "diagram" | "productivity" | "todo" | "bibliography",
            ) => "Office",
            (
                _,
                "education" | "educational" | "science" | "scientific" | "mathematics" | "math"
                | "algebra" | "statistics" | "astronomy" | "physics",
            ) => "Education",
            ("game", _) | (_, "games" | "gaming" | "chess" | "roguelike" | "rpg" | "puzzle") => {
                "Games"
            }
            _ => {
                previous = word;
                continue;
            }
        };
        return Some(key);
    }
    (previous == "game").then_some("Games")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_app_ids_need_no_description() {
        for (expected, ids) in [
            ("安全", "VeraCrypt PWGen PasswordSafe"),
            ("辦公", "Zettlr QOwnNotes"),
            ("開發工具", "gVim"),
            ("音樂和影片", "OBS MediaInfo"),
            ("網路工具", "qBittorrentEnhanced qBittorrent MicroSIP Lagrange WinSCP RSSGuard TelegramDesktop Chromium"),
        ] {
            for id in ids.split_whitespace() {
                assert_eq!(classify(&format!("{id}Portable"), "", ""), expected, "{id}");
            }
        }
    }

    #[test]
    fn scoop_titles_and_ids_have_consistent_categories() {
        for (id, title, expected) in [
            ("workrave", "Workrave", "無障礙協助工具"),
            ("wpd", "WPD", "安全"),
            ("wsl2-distro-manager", "WSL Manager", "作業系統"),
            ("wtq", "WTQ - Windows Terminal Quake", "實用工具"),
            ("wxformbuilder", "wxFormBuilder", "開發工具"),
            ("xb1cbi", "XB1ControllerBatteryIndicator", "實用工具"),
            ("xca", "XCA", "安全"),
            ("xkill", "XKill", "實用工具"),
            ("xournalpp", "Xournal++", "辦公"),
            ("xpipe", "XPipe", "網路工具"),
            ("yakyak", "YakYak", "網路工具"),
            ("yesplaymusic", "YesPlayMusic", "音樂和影片"),
            ("zed", "Zed", "開發工具"),
            ("zedis", "Zedis", "開發工具"),
            ("zeebe-modeler", "Zeebe Modeler", "開發工具"),
            ("zettlr", "Zettlr", "辦公"),
            ("zonvie", "Zonvie", "開發工具"),
        ] {
            assert_eq!(classify(id, "Notes", "Image viewer"), expected, "{id}");
            assert_eq!(
                classify("unknown", title, "Image viewer"),
                expected,
                "{title}"
            );
        }
    }

    #[test]
    fn scoop_ids_cover_tools_without_distinct_keywords() {
        for (id, expected) in [
            ("android-performance-analyzer", "開發工具"),
            ("godot-version-manager", "開發工具"),
            ("auto-dark-mode", "實用工具"),
            ("aria-ng-gui", "網路工具"),
            ("color-cop", "圖像和圖片"),
            ("gridcraft", "辦公"),
            ("mpc-qt", "音樂和影片"),
            ("qucs-s", "教育"),
            ("gooseberry", "其他"),
        ] {
            assert_eq!(classify(id, "", ""), expected, "{id}");
        }
    }

    #[test]
    fn metadata_matches_words_not_substrings_or_package_formats() {
        assert_eq!(classify("PortaNest.zed-opengl", "", ""), "開發工具");
        assert_eq!(classify("", "Mock PDF", "A music player"), "辦公");
        for (description, expected) in [
            ("A cross-platform CODE-editor for Windows", "開發工具"),
            ("Small password manager", "安全"),
            ("A podcast player", "音樂和影片"),
            ("An RSS reader", "網路工具"),
            ("A 2D drawing program", "圖像和圖片"),
            ("Free screen reader", "無障礙協助工具"),
            ("Run a virtual machine", "作業系統"),
            ("Science toolkit", "教育"),
            ("Fast puzzle game", "遊戲"),
            ("A file manager", "實用工具"),
            ("Handwriting and note-taking", "辦公"),
            ("digital; side-by-side; musical; reimagined", "其他"),
            ("Portable ZIP (.paf.exe)", "其他"),
            ("可攜套件", "其他"),
            ("", "其他"),
        ] {
            assert_eq!(
                classify("szed", "Unknown", description),
                expected,
                "{description}"
            );
        }
    }
}
