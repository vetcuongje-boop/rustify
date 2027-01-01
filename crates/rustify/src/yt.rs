//! YouTube search and watch sources, through the Innertube endpoints
//! the web player talks to. A watched video downloads as one
//! progressive MP4: its sound plays through the local-file path and
//! its picture decodes frame by frame in `canvas_codec` on the page.
use super::*;
use rustify_core::catalog::{ImageSet, ImageSource};
use rustify_core::local_files::{self, LocalFile};
use serde_json::{json, Value};

// The public web player key.
const KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCiI8kDawjiAivQ";
const MAX_MP4: usize = 48 * 1024 * 1024;

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1")
        .build()
        .unwrap_or_default()
}

async fn innertube(client: &reqwest::Client, path: &str, body: Value) -> Result<Value, String> {
    let url = format!("https://www.youtube.com/youtubei/v1/{path}?key={KEY}");
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    resp.json().await.map_err(|e| e.to_string())
}

fn runs(v: &Value) -> String {
    v.get("runs")
        .and_then(Value::as_array)
        .map(|rs| {
            rs.iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

fn thumb_image(url: &str) -> ImageSet {
    ImageSet {
        sources: vec![ImageSource {
            url: url.to_owned(),
            width: Some(480),
            height: Some(360),
        }],
    }
}

fn parse_video(v: &Value) -> Option<YtVideo> {
    let id = v.get("videoId")?.as_str()?.to_owned();
    let title = runs(v.get("title")?);
    if title.is_empty() {
        return None;
    }
    let channel = v.get("longBylineText").map(runs).unwrap_or_default();
    let length = v
        .get("lengthText")
        .and_then(|x| x.get("simpleText"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let views = v
        .get("viewCountText")
        .and_then(|x| x.get("simpleText"))
        .and_then(Value::as_str)
        .or_else(|| {
            v.get("shortViewCountText")
                .and_then(|x| x.get("simpleText"))
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .to_owned();
    let mut thumb = String::new();
    if let Some(ts) = v
        .get("thumbnail")
        .and_then(|t| t.get("thumbnails"))
        .and_then(Value::as_array)
    {
        if let Some(t) = ts.last() {
            thumb = t.get("url").and_then(Value::as_str).unwrap_or("").to_owned();
        }
    }
    if thumb.is_empty() {
        thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
    }
    Some(YtVideo {
        id,
        title,
        channel,
        length,
        views,
        thumb: thumb_image(&thumb),
    })
}

/// Videos matching `query`, best first.
pub async fn search(query: &str) -> Result<Vec<YtVideo>, String> {
    let client = http();
    let body = json!({
        "context": {"client": {"clientName": "WEB", "clientVersion": "2.20240709.09.00", "hl": "en", "gl": "US"}},
        "query": query
    });
    let data = innertube(&client, "search", body).await?;
    let items = data
        .pointer("/contents/twoColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out: Vec<YtVideo> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut take = |v: &YtVideo, out: &mut Vec<YtVideo>| {
        if !seen.contains(&v.id) {
            seen.push(v.id.clone());
            out.push(v.clone());
        }
    };
    for item in &items {
        if let Some(vs) = item
            .get("itemSectionRenderer")
            .and_then(|s| s.get("contents"))
            .and_then(Value::as_array)
        {
            for v in vs {
                if let Some(vr) = v.get("videoRenderer") {
                    if let Some(video) = parse_video(vr) {
                        take(&video, &mut out);
                    }
                }
                if let Some(vr) = v.get("compactVideoRenderer") {
                    if let Some(video) = parse_video(vr) {
                        take(&video, &mut out);
                    }
                }
            }
        }
        if let Some(vr) = item.get("videoRenderer") {
            if let Some(video) = parse_video(vr) {
                take(&video, &mut out);
            }
        }
    }
    Ok(out)
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Saves the downloaded MP4 into the local-files registry so the
/// player can sound it like any other file, and returns its URI.
fn register(id: &str, page: &VideoPage) -> String {
    let uri = format!(
        "spotify:local:{}:YouTube:{}:{}",
        enc(&page.channel),
        enc(&page.title),
        page.duration_ms
    );
    let dir = rustify_core::user_data::data_dir().join("yt");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{id}.mp4"));
    if std::fs::write(&path, &*page.mp4).is_err() {
        return String::new();
    }
    let mut files = local_files::load_registry();
    files.retain(|f| f.uri != uri);
    files.push(LocalFile {
        uri: uri.clone(),
        path,
        title: page.title.clone(),
        artist: page.channel.clone(),
        album: "YouTube".into(),
        duration_ms: page.duration_ms,
        format: "MP4".into(),
        bitrate_kbps: 0,
        size_bytes: page.mp4.len() as u64,
        art: String::new(),
    });
    let _ = local_files::save_registry(&files);
    uri
}

/// Everything the watch page needs. Failures come back as a page with
/// `error` set and no picture data, so the page can say so politely.
pub async fn watch(id: &str) -> VideoPage {
    let mut page = VideoPage {
        id: id.to_owned(),
        title: id.to_owned(),
        channel: String::new(),
        views: String::new(),
        duration_ms: 0,
        thumb: thumb_image(&format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
        related: Vec::new(),
        mp4: Arc::new(Vec::new()),
        local_uri: String::new(),
        error: String::new(),
    };
    let client = http();
    let body = json!({
        "context": {"client": {"clientName": "TVHTML5", "clientVersion": "7.20240709", "platform": "TV", "hl": "en"}},
        "videoId": id,
        "playbackContext": {"contentPlaybackContext": {"vis": 0, "splay": false, "autoplay": false, "lac": 0}}
    });
    let data = match innertube(&client, "player", body).await {
        Ok(d) => d,
        Err(e) => {
            page.error = e;
            return page;
        }
    };
    let details = data.get("videoDetails").cloned().unwrap_or(Value::Null);
    page.title = details
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_owned();
    page.channel = details
        .get("author")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    page.views = details
        .get("viewCount")
        .and_then(Value::as_str)
        .map(|v| format!("{v} views"))
        .unwrap_or_default();
    page.duration_ms = details
        .get("lengthSeconds")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
        * 1000;
    if let Some(ts) = details
        .pointer("/thumbnail/thumbnails")
        .and_then(Value::as_array)
    {
        if let Some(t) = ts
            .last()
            .and_then(|t| t.get("url"))
            .and_then(Value::as_str)
        {
            page.thumb = thumb_image(t);
        }
    }
    // A muxed MP4 (picture and sound in one file), smallest itag
    // first: itag 18 is the 360p file every client can sound.
    let formats = data
        .pointer("/streamingData/formats")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let url = formats
        .iter()
        .filter(|f| {
            f.get("mimeType")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("video/mp4"))
                && f.get("url").is_some()
        })
        .min_by_key(|f| f.get("itag").and_then(Value::as_u64).unwrap_or(u64::MAX))
        .and_then(|f| f.get("url"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let url = match url {
        Some(u) => u,
        None => {
            page.error = "no playable format".into();
            return page;
        }
    };
    let bytes = match client.get(&url).send().await {
        Ok(r) => match r.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) => {
                page.error = e.to_string();
                return page;
            }
        },
        Err(e) => {
            page.error = e.to_string();
            return page;
        }
    };
    if bytes.len() > MAX_MP4 {
        page.error = "video too large".into();
        return page;
    }
    page.mp4 = Arc::new(bytes);
    page.local_uri = register(id, &page);
    if let Ok(mut rel) = search(&page.title).await {
        rel.retain(|v| v.id != id);
        rel.truncate(12);
        page.related = rel;
    }
    page
}
