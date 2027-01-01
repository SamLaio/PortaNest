use super::{categories, directory_page, download, Package};
use serde_json::{Deserializer, Map, Value};
use std::{
    collections::HashSet,
    io::{self, Read},
};

const ROOT: &str = "https://sourceforge.net/projects/portableapps/files/";

pub(super) fn discover() -> io::Result<Vec<Package>> {
    let mut html = String::new();
    download(ROOT, 3 * 1024 * 1024, 15)?.read_to_string(&mut html)?;
    parse(
        &html,
        include_str!("portable.tsv"),
        include_str!("directory.tsv"),
    )
}

fn parse(html: &str, portable: &str, directory: &str) -> io::Result<Vec<Package>> {
    // 只反序列化指定位置的第一個 JSON 物件，不解讀網頁程式碼。
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "SourceForge 公開目錄沒有有效的應用程式資料夾",
        )
    };
    let (_, data) = html.split_once("net.sf.files = ").ok_or_else(invalid)?;
    let entries = Deserializer::from_str(data)
        .into_iter::<Map<String, Value>>()
        .next()
        .ok_or_else(invalid)??;

    let mut seen = HashSet::new();
    for line in portable.lines().chain(directory.lines()) {
        let mut fields = line.split('\t');
        if let (Some(id), Some(name)) = (fields.next(), fields.next()) {
            seen.insert(id.to_ascii_lowercase());
            seen.insert(name.to_ascii_lowercase());
        }
        if let Some(url) = fields.nth(1).filter(|s| s.starts_with(ROOT)) {
            seen.insert(url.to_ascii_lowercase());
        }
    }

    let mut pages = vec![];
    let mut valid = false;
    for (name, item) in entries {
        if let Some(page) = page(&name, &item) {
            valid = true;
            if !seen.contains(&name.to_ascii_lowercase())
                && !seen.contains(&page.url.to_ascii_lowercase())
                && seen.insert(page.id.to_ascii_lowercase())
            {
                pages.push(page);
            }
        }
    }
    // 完整目錄可能全都已有內建資料，這仍是成功的查詢。
    valid.then_some(pages).ok_or_else(invalid)
}

fn page(name: &str, item: &Value) -> Option<Package> {
    let title = name.strip_suffix(" Portable")?;
    if item["type"] != "d"
        || item["path"] != ""
        || item["name"] != name
        || !title.starts_with(|c: char| c.is_ascii_alphanumeric())
        || title.ends_with([' ', '.'])
        || title.contains("..")
        || name.len() > 120
        || !title
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" .+-".contains(&b))
    {
        return None;
    }

    // 排除平台、共用執行環境、附加套件、開發預覽及已退場的專案資料夾。
    const EXCLUDE: &[&str] = &[
        "platform",
        "plugin",
        "plugins",
        "addon",
        "addons",
        "extension",
        "extensions",
        "extras",
        "help",
        "fonts",
        "codec",
        "codecs",
        "themes",
        "language",
        "launcher",
        "installer",
        "template",
        "suite",
        "runtime",
        "jre",
        "jdk",
        "java",
        "openjdk",
        "gtk",
        "ghostscript",
        "gpg",
        "test",
        "testing",
        "alpha",
        "beta",
        "nightly",
        "preview",
        "legacy",
        "old",
        "oldfiles",
        "history",
        "archive",
        "archives",
        "deprecated",
        "source",
    ];
    let lower = title.to_ascii_lowercase();
    if lower.starts_with("portableapps")
        || lower
            .split([' ', '.', '-', '+'])
            .any(|word| EXCLUDE.contains(&word))
        || matches!(
            lower.as_str(),
            "mozilla firefox developer"
                | "pidgin-otr"
                | "pidgin-encryption"
                | "gaim"
                | "miranda im"
                | "diashapes"
                | "mplayer"
                | "nvu"
                | "bonkenc"
                | "instantbird"
                | "songbird"
                | "todolist"
                | "tweetdeck"
                | "winroll"
                | "amsn"
        )
    {
        return None;
    }
    let folder = name.replace(' ', "%20").replace('+', "%2B");
    let url = format!("{ROOT}{folder}/");
    if item["url"].as_str()? != url.strip_prefix("https://sourceforge.net")? {
        return None;
    }

    let id = name.replace([' ', '.'], "").replace('+', "Plus");
    let category = categories::classify(&id, name, "");
    directory_page(&format!("{id}\t{name}\t{category}\t{url}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> Value {
        let path = name.replace(' ', "%20").replace('+', "%2B");
        json!({"name": name, "type": "d", "path": "", "url": format!("/projects/portableapps/files/{path}/")})
    }

    #[test]
    fn accepts_only_public_folder_pages() {
        let name = "Notes.C++ Portable";
        let data = json!({(name): folder(name)});
        let html = format!("<script>net.sf.files = {data}; other();</script>");
        let pages = parse(&html, "", "").unwrap();
        assert_eq!(pages.len(), 1);
        let p = &pages[0];
        assert_eq!(p.id, "NotesCPlusPlusPortable");
        assert_eq!(p.category, "辦公");
        assert!(p.upstream && !p.is_zip() && !p.update && p.version.is_empty());
        assert_eq!(p.url, format!("{ROOT}Notes.C%2B%2B%20Portable/"));
    }

    #[test]
    fn rejects_missing_malformed_or_empty_indexes() {
        for html in [
            "",
            "net.sf.files = ",
            "net.sf.files = {broken",
            "net.sf.files = []",
            "net.sf.files = {}",
        ] {
            assert!(parse(html, "", "").is_err());
        }
    }

    #[test]
    fn ignores_untrusted_links_non_apps_and_invalid_names() {
        let name = "Demo Portable";
        for (key, value) in [
            ("name", "Other Portable"),
            ("type", "f"),
            ("path", "sub"),
            ("url", "https://example.com/"),
            ("url", "/projects/portableapps/files/Other%20Portable/"),
            (
                "url",
                "/projects/portableapps/files/Demo%20Portable/download",
            ),
        ] {
            let mut item = folder(name);
            item[key] = json!(value);
            assert!(page(name, &item).is_none());
        }
        for bad in [
            "Demo",
            "Demo..App Portable",
            ".Hidden Portable",
            "Foo/Bar Portable",
            "Foo\tBar Portable",
            "中文 Portable",
            "PortableApps.com Platform Portable",
            "GPG Plugin Portable",
            "Demo Beta Portable",
            "OpenJDK Portable",
            "OldFiles Portable",
            "BonkEnc Portable",
            "Instantbird Portable",
            "Songbird Portable",
            "ToDoList Portable",
            "TweetDeck Portable",
            "WinRoll Portable",
            "aMSN Portable",
        ] {
            assert!(page(bad, &folder(bad)).is_none(), "{bad}");
        }
    }

    #[test]
    fn bundled_names_ids_and_urls_win_over_discovery() {
        let name = "Demo Portable";
        let data = json!({(name): folder(name)});
        let html = format!("net.sf.files = {data};");
        for (portable, directory) in [
            ("APortable\tDemo Portable\t1.0\t1\t2026-01-01\t辦公", ""),
            ("", "demoportable\tOther\t辦公\thttps://example.com/"),
            ("", "BPortable\tB\t辦公\thttps://sourceforge.net/projects/portableapps/files/Demo%20Portable/"),
        ] {
            assert!(parse(&html, portable, directory).unwrap().is_empty());
        }
    }
}
