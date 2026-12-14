use crate::config::Config;
use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::open_url;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
pub struct FftabEntry {
    #[serde(default)]
    pub ref_id: String,
    #[serde(rename = "ref", default)]
    pub ref_str: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub current: bool,
    #[serde(rename = "favIconUrl", default)]
    pub favicon_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FirefoxPlace {
    pub title: String,
    pub url: String,
    pub is_bookmark: bool,
    pub visit_count: i64,
}

pub fn fetch_fftabs() -> Vec<FftabEntry> {
    let Ok(out) = Command::new("fftabs").args(["list", "--json"]).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    serde_json::from_slice::<Vec<FftabEntry>>(&out.stdout).unwrap_or_default()
}

pub fn fftab_to_item(tab: &FftabEntry, score: i64) -> SearchItem {
    let tab_ref = if !tab.ref_str.is_empty() {
        tab.ref_str.clone()
    } else {
        tab.ref_id.clone()
    };

    let icon = tab
        .favicon_url
        .as_deref()
        .and_then(resolve_fftabs_favicon)
        .map(IconSource::FilePath)
        .unwrap_or_else(|| IconSource::ThemeName("firefox".into()));

    let prof_part = if tab.profile.is_empty() {
        String::new()
    } else {
        format!("[{}] ", tab.profile)
    };
    let active = if tab.current { " · current" } else { "" };
    let payload = serde_json::json!({
        "kind": "tab",
        "ref": tab_ref,
        "url": tab.url,
    })
    .to_string();

    SearchItem {
        id: format!("fftab:{tab_ref}"),
        provider_id: "firefox",
        badge: "FF TAB",
        title: if tab.title.is_empty() {
            tab.url.clone()
        } else {
            tab.title.clone()
        },
        subtitle: format!("{prof_part}{}{active}", tab.url),
        icon,
        copy_value: Some(tab.url.clone()),
        payload,
        score,
        preview: PreviewContent::Text {
            heading: tab.title.clone(),
            body: tab.url.clone(),
            meta: vec![
                ("Profile".into(), tab.profile.clone()),
                ("Tab Ref".into(), tab_ref),
            ],
        },
        actions: vec![
            ActionSpec {
                id: "switch".into(),
                label: "Switch Tab".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy_url".into(),
                label: "Copy URL".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "close_tab".into(),
                label: "Close Tab".into(),
                shortcut: "Alt+D".into(),
                closes_launcher: false,
            },
        ],
    }
}

fn resolve_fftabs_favicon(favicon_url: &str) -> Option<String> {
    if favicon_url.is_empty() {
        return None;
    }
    let cache_base = dirs::cache_dir()?.join("fftabs/icons");
    if !cache_base.is_dir() {
        return None;
    }
    let key = sha1_hex(favicon_url.as_bytes());
    for ext in ["png", "svg", "jpg", "gif", "ico"] {
        let cand = cache_base.join(format!("{key}.{ext}"));
        if cand.is_file() {
            return Some(cand.to_string_lossy().to_string());
        }
    }
    None
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    format!(
        "{:08x}{:08x}{:08x}{:08x}{:08x}",
        h[0], h[1], h[2], h[3], h[4]
    )
}

pub fn query_places_db(query: &str, limit: usize) -> Vec<FirefoxPlace> {
    let mut places = Vec::new();
    let Some(home) = dirs::home_dir() else {
        return places;
    };
    let moz_dir = home.join(".mozilla/firefox");
    let Ok(entries) = fs::read_dir(&moz_dir) else {
        return places;
    };

    let tmp_copy = dirs::runtime_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("krono-ff-places.sqlite");

    for entry in entries.flatten() {
        let db = entry.path().join("places.sqlite");
        if !db.is_file() {
            continue;
        }
        // Snapshot copy avoids SQLite lock contention while Firefox is running
        if fs::copy(&db, &tmp_copy).is_err() {
            continue;
        }
        let Ok(conn) = Connection::open_with_flags(
            &tmp_copy,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            continue;
        };

        let like = format!("%{}%", query.trim());
        let sql = "SELECT COALESCE(b.title, p.title, p.url) AS title, p.url, \
                   CASE WHEN b.id IS NOT NULL THEN 1 ELSE 0 END AS is_bm, \
                   p.visit_count \
                   FROM moz_places p \
                   LEFT JOIN moz_bookmarks b ON b.fk = p.id \
                   WHERE (p.title LIKE ?1 OR p.url LIKE ?1 OR b.title LIKE ?1) \
                   AND p.url NOT LIKE 'place:%' \
                   ORDER BY is_bm DESC, p.frecency DESC \
                   LIMIT ?2";

        if let Ok(mut stmt) = conn.prepare(sql) {
            if let Ok(rows) = stmt.query_map((&like, limit as i64), |row| {
                Ok(FirefoxPlace {
                    title: row.get::<_, String>(0)?,
                    url: row.get::<_, String>(1)?,
                    is_bookmark: row.get::<_, i64>(2)? == 1,
                    visit_count: row.get::<_, i64>(3)?,
                })
            }) {
                for r in rows.flatten() {
                    places.push(r);
                }
            }
        }
        break;
    }

    places
}

pub fn place_to_item(p: &FirefoxPlace, score: i64) -> SearchItem {
    let badge = if p.is_bookmark { "FF BM" } else { "FF HIST" };
    let payload = serde_json::json!({
        "kind": "open",
        "url": p.url,
    })
    .to_string();

    SearchItem {
        id: format!("ffplace:{}", p.url),
        provider_id: "firefox",
        badge,
        title: p.title.clone(),
        subtitle: p.url.clone(),
        icon: IconSource::ThemeName("firefox".into()),
        copy_value: Some(p.url.clone()),
        payload,
        score,
        preview: PreviewContent::Text {
            heading: p.title.clone(),
            body: p.url.clone(),
            meta: vec![
                (
                    "Source".into(),
                    if p.is_bookmark { "Bookmark" } else { "History" }.into(),
                ),
                ("Visits".into(), p.visit_count.to_string()),
            ],
        },
        actions: vec![
            ActionSpec {
                id: "open".into(),
                label: "Open in Firefox".into(),
                shortcut: "Enter".into(),
                closes_launcher: true,
            },
            ActionSpec {
                id: "copy_url".into(),
                label: "Copy URL".into(),
                shortcut: "Ctrl+C".into(),
                closes_launcher: true,
            },
        ],
    }
}

pub fn web_search_items(query: &str, cfg: &Config) -> Vec<SearchItem> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }

    let (engine_label, url_tpl, clean_q) = if let Some(rest) = q.strip_prefix("aw ") {
        ("ArchWiki", "https://wiki.archlinux.org/index.php?search={query}", rest.trim())
    } else if let Some(rest) = q.strip_prefix("gh ") {
        ("GitHub", "https://github.com/search?q={query}", rest.trim())
    } else if let Some(rest) = q.strip_prefix("yt ") {
        ("YouTube", "https://www.youtube.com/results?search_query={query}", rest.trim())
    } else if let Some(rest) = q.strip_prefix("g ") {
        ("Google", "https://www.google.com/search?q={query}", rest.trim())
    } else if let Some(rest) = q.strip_prefix("ddg ") {
        ("DuckDuckGo", "https://duckduckgo.com/?q={query}", rest.trim())
    } else {
        ("Web Search", cfg.web_search_url.as_str(), q)
    };

    if clean_q.is_empty() {
        return Vec::new();
    }

    let encoded = url_encode(clean_q);
    let url = url_tpl.replace("{query}", &encoded);
    let payload = serde_json::json!({
        "kind": "open",
        "url": url,
    })
    .to_string();

    vec![SearchItem {
        id: format!("web:{engine_label}:{clean_q}"),
        provider_id: "firefox",
        badge: "WEB",
        title: format!("Search {engine_label}: {clean_q}"),
        subtitle: url.clone(),
        icon: IconSource::ThemeName("firefox".into()),
        copy_value: Some(url),
        payload,
        score: 35,
        preview: PreviewContent::None,
        actions: vec![ActionSpec {
            id: "open".into(),
            label: "Search in Firefox".into(),
            shortcut: "Enter".into(),
            closes_launcher: true,
        }],
    }]
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn execute_firefox(payload: &str, action: &str) -> Result<ExecOutcome, String> {
    let v: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("open");
    let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
    let tab_ref = v.get("ref").and_then(|x| x.as_str()).unwrap_or("");

    if action == "copy_url" {
        return Ok(ExecOutcome::CopyText(url.to_string()));
    }

    if kind == "tab" && !tab_ref.is_empty() {
        if action == "close_tab" {
            let _ = Command::new("fftabs").args(["close", tab_ref]).output();
            return Ok(ExecOutcome::KeepOpenAndRefresh);
        }
        let status = Command::new("fftabs")
            .args(["switch", tab_ref])
            .status()
            .map_err(|e| format!("fftabs switch failed: {e}"))?;
        if status.success() {
            return Ok(ExecOutcome::Close);
        }
    }

    if !url.is_empty() {
        if Command::new("fftabs").args(["open", url]).spawn().is_err() {
            open_url(url)?;
        }
    }
    Ok(ExecOutcome::Close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_standard_vector() {
        assert_eq!(
            sha1_hex(b"https://archlinux.org/favicon.ico"),
            "197f078aa358a86bbfb2665c9def050b12ed87ea"
        );
        assert_eq!(
            sha1_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }
}
