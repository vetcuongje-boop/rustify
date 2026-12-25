//! Local audio files: folder scanning, `spotify:local:` URI registry and
//! conversion to playable [`Track`] values. Decoding itself lives in
//! `rustify-audio::decode_file` (Symphonia: MP3/AAC/FLAC/Ogg/WAV).

use crate::catalog::{AlbumRef, ArtistRef, ImageSet, ImageSource, Track};
use crate::error::SpotifyError;
use crate::user_data::data_dir;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const AUDIO_EXTS: &[&str] = &["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac", "mp4", "m4v"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalFile {
    pub uri: String,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    /// Container written upper-case ("MP3", "FLAC", …). Empty on registries
    /// written before the badge existed; filled lazily by [`backfill`].
    #[serde(default)]
    pub format: String,
    /// Estimated bitrate in kbit/s from file size and duration. 0 is unknown.
    #[serde(default)]
    pub bitrate_kbps: u32,
    #[serde(default)]
    pub size_bytes: u64,
    /// `rustify-cover:<path>` source of artwork extracted from the file, or
    /// empty when the file carries none.
    #[serde(default)]
    pub art: String,
}

/// The short quality badge of a file, e.g. "MP3 320 kbps": the format, plus
/// its bitrate rounded to the nearest standard tier, so the best and the
/// weakest copies in a folder are told apart at a glance.
pub fn quality_badge(format: &str, bitrate_kbps: u32) -> String {
    if format.is_empty() {
        return String::new();
    }
    if bitrate_kbps == 0 || matches!(format, "FLAC" | "WAV") {
        return format.to_string();
    }
    const TIERS: [u32; 6] = [320, 256, 192, 160, 128, 96];
    let nearest = TIERS
        .iter()
        .min_by_key(|t| t.abs_diff(bitrate_kbps))
        .copied()
        .unwrap_or(bitrate_kbps);
    let shown = if nearest.abs_diff(bitrate_kbps) * 8 <= nearest {
        nearest
    } else {
        bitrate_kbps
    };
    format!("{format} {shown} kbps")
}

fn file_facts(path: &Path, duration_ms: u64) -> (String, u32, u64) {
    let format = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase())
        .unwrap_or_default();
    let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let bitrate_kbps = if duration_ms > 0 && size_bytes > 0 {
        ((size_bytes * 8) / duration_ms).min(u32::MAX as u64) as u32
    } else {
        0
    };
    (format, bitrate_kbps, size_bytes)
}

/// Writes the artwork embedded in `path` into the covers folder once and
/// returns its `rustify-cover:` source. `None` when the file has none.
fn extract_art(path: &Path) -> Option<String> {
    let covers = data_dir().join("covers");
    let target = covers.join(format!("local-{}.img", path_hash(path)));
    if target.is_file() {
        return Some(format!("rustify-cover:{}", target.display()));
    }
    // Files without artwork keep their answer in a marker, so a folder of
    // bare rips is probed once, not on every visit.
    let marker = covers.join(format!("local-{}.none", path_hash(path)));
    if marker.is_file() {
        return None;
    }
    let bytes = rustify_audio::local::probe_embedded_cover(path);
    match bytes {
        Some(bytes) if !bytes.is_empty() && bytes.len() <= 8 * 1024 * 1024 => {
            fs::create_dir_all(&covers).ok()?;
            fs::write(&target, bytes).ok()?;
            Some(format!("rustify-cover:{}", target.display()))
        }
        _ => {
            let _ = fs::create_dir_all(&covers);
            let _ = fs::write(&marker, b"");
            None
        }
    }
}

/// Fills the badge facts and artwork of entries scanned before they existed.
/// Returns whether anything changed.
fn backfill(files: &mut [LocalFile]) -> bool {
    let mut changed = false;
    for f in files {
        if f.format.is_empty() {
            (f.format, f.bitrate_kbps, f.size_bytes) = file_facts(&f.path, f.duration_ms);
            changed = true;
        }
        if f.art.is_empty() {
            if let Some(art) = extract_art(&f.path) {
                f.art = art;
                changed = true;
            }
        }
    }
    changed
}

impl LocalFile {
    pub fn as_track(&self) -> Track {
        let artists = if self.artist.is_empty() {
            Vec::new()
        } else {
            vec![ArtistRef {
                uri: String::new(),
                name: self.artist.clone(),
            }]
        };
        let badge = quality_badge(&self.format, self.bitrate_kbps);
        // The subtitle leads with the format badge, so a folder of mixed
        // copies reads MP3 320 next to MP3 128 at a glance. "Local Files" is
        // the filename parser's shrug for an unknown artist, not a name.
        let unknown = self.artist.is_empty() || self.artist == "Local Files";
        let artist_names = match (unknown, badge.is_empty()) {
            (true, true) => "Unknown artist".to_string(),
            (true, false) => badge.clone(),
            (false, true) => self.artist.clone(),
            (false, false) => format!("{badge} · {}", self.artist),
        };
        let album_name = if badge.is_empty() {
            self.album.clone()
        } else if self.album.is_empty() {
            badge.clone()
        } else {
            format!("{} · {badge}", self.album)
        };
        Track {
            uri: self.uri.clone(),
            title: self.title.clone(),
            artists,
            artist_names,
            album: if album_name.is_empty() {
                None
            } else {
                Some(AlbumRef {
                    uri: String::new(),
                    name: album_name,
                })
            },
            duration_ms: self.duration_ms,
            art: if self.art.is_empty() {
                ImageSet::default()
            } else {
                ImageSet {
                    sources: vec![ImageSource {
                        url: self.art.clone(),
                        width: None,
                        height: None,
                    }],
                }
            },
            color: None,
            playable: true,
            explicit: false,
            track_number: 0,
            disc_number: 0,
            playcount: None,
            added_at: String::new(),
            narration: None,
        }
    }
}

pub fn registry_path() -> PathBuf {
    data_dir().join("local_files.json")
}

pub fn load_registry_from(path: &Path) -> Vec<LocalFile> {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn load_registry() -> Vec<LocalFile> {
    #[allow(unused_mut)]
    let mut files = load_registry_from(&registry_path());
    #[cfg(target_os = "ios")]
    for f in &mut files {
        f.path = crate::user_data::moved(&f.path.to_string_lossy()).into();
        if let Some(inner) = f.art.strip_prefix("rustify-cover:") {
            f.art = format!("rustify-cover:{}", crate::user_data::moved(inner));
        }
    }
    files
}

pub fn save_registry_to(path: &Path, files: &[LocalFile]) -> Result<(), SpotifyError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(files)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn save_registry(files: &[LocalFile]) -> Result<(), SpotifyError> {
    save_registry_to(&registry_path(), files)
}

fn enc_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn path_hash(path: &Path) -> String {
    let mut h = DefaultHasher::new();
    path.to_string_lossy().hash(&mut h);
    format!("{:08x}", h.finish() as u32)
}

fn parse_stem(stem: &str) -> (String, String) {
    if let Some((artist, title)) = stem.split_once(" - ") {
        let artist = artist.trim();
        let title = title.trim();
        if !artist.is_empty() && !title.is_empty() {
            return (artist.to_string(), title.to_string());
        }
    }
    ("Local Files".to_string(), stem.trim().to_string())
}

fn make_uri(artist: &str, album: &str, title: &str, duration_ms: u64) -> String {
    format!(
        "spotify:local:{}:{}:{}:{}",
        enc_component(artist),
        enc_component(album),
        enc_component(title),
        duration_ms
    )
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() { continue; }
        #[cfg(windows)]
        if kind.is_dir() {
            use std::os::windows::fs::MetadataExt;
            // Do not descend into directory junctions (including loops).
            if entry.metadata().is_ok_and(|m| m.file_attributes() & 0x400 != 0) { continue; }
        }
        if kind.is_dir() {
            collect_files(&path, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if AUDIO_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
                out.push(path);
            }
        }
    }
}

fn local_file_from_path(path: &Path, existing: &HashSet<String>) -> LocalFile {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown")
        .to_string();
    let (file_artist, file_title) = parse_stem(&stem);
    // The file's own tags win over the filename: plenty of folders name
    // their rips by track number alone.
    let (tag_title, tag_artist, tag_album) = rustify_audio::probe_tags(path);
    let title = tag_title.unwrap_or(file_title);
    let artist = tag_artist.unwrap_or(file_artist);
    let album = tag_album.unwrap_or_else(|| {
        path.parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Local Files")
            .to_string()
    });
    let duration_ms = rustify_audio::probe_duration_ms(path).unwrap_or(0);
    let (format, bitrate_kbps, size_bytes) = file_facts(path, duration_ms);
    let mut uri = make_uri(&artist, &album, &title, duration_ms);
    if existing.contains(&uri) {
        uri = format!("{uri}:{}", path_hash(path));
    }
    LocalFile {
        uri,
        path: path.to_path_buf(),
        title,
        artist,
        album,
        duration_ms,
        format,
        bitrate_kbps,
        size_bytes,
        art: extract_art(path).unwrap_or_default(),
    }
}

/// Scans `folders` recursively, replaces registry entries for those folders and
/// persists the merged registry. Returns the complete updated registry.
pub fn scan_and_register(folders: &[PathBuf]) -> Result<Vec<LocalFile>, SpotifyError> {
    let mut existing = load_registry();
    let mut paths: Vec<PathBuf> = Vec::new();
    for folder in folders {
        // A disconnected drive should not erase the previous index.
        fs::read_dir(folder)?;
        collect_files(folder, &mut paths);
    }
    paths.sort();
    paths.dedup();
    // Remove old entries that belong to the rescanned folders.
    existing.retain(|f| {
        !folders
            .iter()
            .any(|folder| f.path.starts_with(folder))
    });
    let mut ids: HashSet<_> = existing.iter().map(|f| f.uri.clone()).collect();
    for path in paths {
        let entry = local_file_from_path(&path, &ids);
        ids.insert(entry.uri.clone());
        existing.push(entry);
    }
    existing.sort_by(|a, b| {
        a.artist
            .to_lowercase()
            .cmp(&b.artist.to_lowercase())
            .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    save_registry(&existing)?;
    Ok(existing)
}

pub fn path_for_uri(uri: &str) -> Option<PathBuf> {
    load_registry()
        .into_iter()
        .find(|f| f.uri == uri)
        .map(|f| f.path)
}

pub fn entry_for_uri(uri: &str) -> Option<LocalFile> {
    load_registry().into_iter().find(|f| f.uri == uri)
}

pub fn track_for_uri(uri: &str) -> Option<Track> {
    entry_for_uri(uri).map(|f| f.as_track())
}

pub fn all_tracks() -> Vec<Track> {
    let mut files = load_registry();
    if backfill(&mut files) {
        let _ = save_registry(&files);
    }
    files.iter().map(LocalFile::as_track).collect()
}

/// Probe embedded artwork only on a caller-selected local path.
pub fn embedded_cover(path: &Path) -> Option<Vec<u8>> {
    rustify_audio::local::probe_embedded_cover(path)
}

/// Read an optional bounded user-provided local lyric sidecar using the
/// guarded local-artwork file policy. No network or folder scan.
pub fn lyric_sidecar(path: &Path) -> Option<(bool, Vec<u8>)> {
    rustify_audio::local::read_lyric_sidecar(path)
}

/// True for local-file URIs handled without any Spotify network request.
pub fn is_local_uri(uri: &str) -> bool {
    uri.starts_with("spotify:local:")
}

/// True for local-file URIs or `file://` paths.
pub fn is_playable_local(uri: &str) -> bool {
    is_local_uri(uri) || uri.starts_with("file://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_artist_title_and_makes_uri() {
        let (artist, title) = parse_stem("Daft Punk - Instant Crush");
        assert_eq!(artist, "Daft Punk");
        assert_eq!(title, "Instant Crush");
        assert_eq!(parse_stem("Untitled"), ("Local Files".into(), "Untitled".into()));
        assert_eq!(
            make_uri("A B", "Alb", "T:1", 1234),
            "spotify:local:A%20B:Alb:T%3A1:1234"
        );
        assert!(is_local_uri("spotify:local:A:Alb:T:1234"));
    }

    #[test]
    fn registry_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rustify-local-test-{}", std::process::id()));
        let path = dir.join("local_files.json");
        let _ = fs::remove_dir_all(&dir);
        let files = vec![LocalFile {
            uri: "spotify:local:A:Alb:T:100".into(),
            path: PathBuf::from("C:/music/a.mp3"),
            title: "T".into(),
            artist: "A".into(),
            album: "Alb".into(),
            duration_ms: 100,
            format: "MP3".into(),
            bitrate_kbps: 320,
            size_bytes: 4000,
            art: String::new(),
        }];
        save_registry_to(&path, &files).unwrap();
        let loaded = load_registry_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].uri, "spotify:local:A:Alb:T:100");
        let _ = fs::remove_dir_all(&dir);
    }
}
