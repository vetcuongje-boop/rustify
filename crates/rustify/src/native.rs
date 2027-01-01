//! Native platform services: folder picker and Canvas frame decoding.
//! Windows uses shell/Media Foundation; other desktops use desktop dialogs and
//! the cross-platform Canvas decoder (`canvas_codec`).
use super::Arc;

#[cfg(windows)]
use super::worker::{FPS, VH, VW};
#[cfg(windows)]
use windows::{
    core::Interface,
    Win32::{Media::MediaFoundation::*, System::Com::*, UI::Shell::*},
};

/// Every track needs a few short-lived buffers of many megabytes. After the
/// first ones glibc raises its mmap threshold and serves the rest from
/// per-thread arenas, which rarely shrink. A fixed threshold keeps large
/// buffers in their own mappings, returned to the system when freed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn tune_allocator() {
    extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
    }
    const M_MMAP_THRESHOLD: i32 = -3;
    unsafe {
        mallopt(M_MMAP_THRESHOLD, 1 << 20);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn tune_allocator() {}

#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
pub fn pick_folder() -> Option<String> {
    use std::process::Command;
    for (bin, args) in [
        ("zenity", vec!["--file-selection", "--directory"]),
        ("kdialog", vec!["--getexistingdirectory", "."]),
    ] {
        let Ok(out) = Command::new(bin).args(args).output() else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() {
            return Some(path);
        }
    }
    None
}

/// The songs in here can be loaded again, so they do not belong into the iCloud backup of a phone.
#[cfg(target_os = "ios")]
pub fn keep_out_of_backups(dir: &std::path::Path) {
    use objc2_foundation::{NSNumber, NSString, NSURLIsExcludedFromBackupKey, NSURL};
    let _ = std::fs::create_dir_all(dir);
    let url = NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()));
    let yes = NSNumber::numberWithBool(true);
    // SAFETY: this key takes a boolean number.
    let _ = unsafe { url.setResourceValue_forKey_error(Some(&yes), NSURLIsExcludedFromBackupKey) };
}

/// A phone has no terminal. The reason of a crash goes to where the Files app shows it, as
/// `rustify-crash.txt`. Only the last few are kept.
#[cfg(target_os = "ios")]
pub fn note_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(folder) = pick_folder() {
            let path = std::path::Path::new(&folder).join("rustify-crash.txt");
            let old = std::fs::read_to_string(&path).unwrap_or_default();
            let trace = std::backtrace::Backtrace::force_capture();
            let mut all = format!("Rustify {}\n{info}\n{trace}\n\n{old}", env!("CARGO_PKG_VERSION"));
            all.truncate((0..=all.len().min(60_000)).rev().find(|n| all.is_char_boundary(*n)).unwrap_or(0));
            let _ = std::fs::write(path, all);
        }
        usual(info)
    }));
}

/// The folder that the Files app and Finder show for Rustify. An app sees no other files.
#[cfg(target_os = "ios")]
pub fn pick_folder() -> Option<String> {
    let folder = std::path::Path::new(&std::env::var_os("HOME")?).join("Documents");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder.to_string_lossy().into_owned())
}

#[cfg(target_os = "ios")]
pub fn pick_image() -> Option<String> {
    None
}

/// Where picked music files are copied to before the scan registers them.
#[cfg(target_os = "ios")]
pub fn import_folder() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var_os("HOME").unwrap_or_default()).join("Documents")
}

#[cfg(not(target_os = "ios"))]
pub fn import_folder() -> std::path::PathBuf {
    rustify_core::user_data::data_dir().join("imported")
}

/// Audio files picked with the system dialog. Empty when cancelled. On iOS
/// the picker is presented by the UI layer instead (see `worker::Jobs`).
#[cfg(not(target_os = "ios"))]
pub fn pick_files() -> Vec<String> {
    #[cfg(windows)]
    {
        return pick_files_windows();
    }
    #[cfg(target_os = "macos")]
    {
        return pick_files_macos();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        return pick_files_linux();
    }
}

#[cfg(windows)]
fn pick_files_windows() -> Vec<String> {
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(
                FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    // FOS_ALLOWMULTILINGSELECT: in windows 0.62 it lives in
                    // the feature-gated Shell::Common module, outside the
                    // Shell glob used here, so pass its bit (0x200) directly.
                    | FILEOPENDIALOGOPTIONS(0x0000_0200),
            )
            .ok()?;
        dialog.Show(None).ok()?;
        let results: IShellItemArray = dialog.GetResults().ok()?;
        let mut out = Vec::new();
        // Past the last item the array answers with an error, which ends
        // the walk without depending on a count call.
        for i in 0..100_000u32 {
            let Ok(item) = results.GetItemAt(i) else { break };
            let item: IShellItem = item;
            let Ok(path) = item.GetDisplayName(SIGDN_FILESYSPATH) else { continue };
            if let Ok(text) = path.to_string() {
                out.push(text);
            }
            CoTaskMemFree(Some(path.0.cast()));
        }
        if out.is_empty() { None } else { Some(out) }
    })
    .join()
    .ok()
    .flatten()
    .unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn pick_files_macos() -> Vec<String> {
    use std::process::Command;
    let prompt = crate::i18n::tr("Choose music files");
    let script = format!("set files to choose file with prompt \"{prompt}\" with multiple selections allowed\nset out to \"\"\nrepeat with f in files\nset out to out & POSIX path of f & linefeed\nend repeat\nreturn out");
    let Ok(out) = Command::new("osascript").args(["-e", script.as_str()]).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
fn pick_files_linux() -> Vec<String> {
    use std::process::Command;
    let zenity_filter = "--file-filter=Audio | *.mp3 *.flac *.ogg *.oga *.wav *.m4a *.aac *.mp4 *.m4v *.zip".to_string();
    for (bin, args) in [
        ("zenity", vec!["--file-selection", "--multiple", "--separator=\n", zenity_filter.as_str()]),
        ("kdialog", vec!["--getopenfilename", ".", "Audio (*.mp3 *.flac *.ogg *.oga *.wav *.m4a *.aac *.mp4 *.m4v *.zip)"]),
    ] {
        let Ok(out) = Command::new(bin).args(&args).output() else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let paths: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    Vec::new()
}

#[cfg(target_os = "macos")]
pub fn pick_folder() -> Option<String> {
    use std::process::Command;
    let script = format!(
        r#"POSIX path of (choose folder with prompt "{}")"#,
        crate::i18n::tr("Choose a music folder")
    );
    let out = Command::new("osascript")
        .args(["-e", script.as_str()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

#[cfg(not(windows))]
pub fn decode_canvas(bytes: Vec<u8>) -> Option<Vec<Arc<Vec<u8>>>> {
    use super::worker::{FPS, VH, VW};
    super::canvas_codec::decode(&bytes, VW as usize, VH as usize, FPS)
}

/// IANA name of the time zone set in Windows.
#[cfg(windows)]
pub fn time_zone() -> Option<String> {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    // `load_home` runs on a worker thread, which WinRT needs initialized.
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let calendar = windows::Globalization::Calendar::new().ok()?;
    Some(calendar.GetTimeZone().ok()?.to_string())
}

#[cfg(windows)]
struct Apartment;
#[cfg(windows)]
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
#[cfg(windows)]
struct Media;
#[cfg(windows)]
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

#[cfg(windows)]
pub fn pick_folder() -> Option<String> {
    // A fresh STA avoids inheriting a media worker's MTA.
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .ok()?;
        dialog.Show(None).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(windows)]
pub fn pick_image() -> Option<String> {
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apt = Apartment;
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
            .ok()?;
        dialog.Show(None).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
pub fn pick_image() -> Option<String> {
    use std::process::Command;
    for (bin, args) in [
        ("zenity", vec!["--file-selection", "--file-filter=Images | *.png *.jpg *.jpeg"]),
        ("kdialog", vec!["--getopenfilename", ".", "*.png *.jpg *.jpeg"]),
    ] {
        let Ok(out) = Command::new(bin).args(args).output() else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub fn pick_image() -> Option<String> {
    use std::process::Command;
    let script = r#"POSIX path of (choose file with prompt "Choose cover image")"#;
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

#[cfg(windows)]
pub fn decode_canvas(bytes: Vec<u8>) -> Option<Vec<Arc<Vec<u8>>>> {
    // The source is an in-memory Canvas MP4, never an episode video or URL.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _apt = Apartment;
        MFStartup(MF_VERSION, MFSTARTUP_FULL).ok()?;
        let _mf = Media;
        let mem = SHCreateMemStream(Some(&bytes))?;
        let stream = MFCreateMFByteStreamOnStream(&mem).ok()?;
        let reader = MFCreateSourceReaderFromByteStream(&stream, None).ok()?;
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mt = MFCreateMediaType().ok()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).ok()?;
        reader.SetCurrentMediaType(video, None, &mt).ok()?;
        let dims = reader
            .GetCurrentMediaType(video)
            .ok()?
            .GetUINT64(&MF_MT_FRAME_SIZE)
            .ok()?;
        let (w, h) = ((dims >> 32) as usize, dims as u32 as usize);
        if !(2..=4096).contains(&w) || !(2..=4096).contains(&h) || w % 2 != 0 || h % 2 != 0 {
            return None;
        }
        let mut tmp = vec![0; w * h * 3 / 2];
        let mut frames = Vec::new();
        let mut origin = None;
        for _ in 0..900 {
            let (mut flags, mut ts, mut sample) = (0, 0, None);
            reader
                .ReadSample(
                    video,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )
                .ok()?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || frames.len() >= 180 {
                break;
            }
            let Some(s) = sample else { continue };
            let elapsed = ts.saturating_sub(*origin.get_or_insert(ts)) as f64 / 10_000_000.;
            let index = (elapsed * FPS).round() as usize;
            if index < frames.len() {
                continue;
            }
            let buf = s.ConvertToContiguousBuffer().ok()?;
            let plane = buf.cast::<IMF2DBuffer>().ok();
            let len = match &plane {
                Some(p) => p.GetContiguousLength().ok()?,
                None => buf.GetCurrentLength().ok()?,
            } as usize;
            let (pitch, rows) = layout(w, h, len)?;
            tmp.resize(len, 0);
            if let Some(plane) = plane {
                plane.ContiguousCopyTo(&mut tmp).ok()?;
            } else {
                let mut ptr = std::ptr::null_mut();
                let mut size = 0;
                buf.Lock(&mut ptr, None, Some(&mut size)).ok()?;
                let valid = !ptr.is_null() && size as usize == len;
                if valid {
                    tmp.copy_from_slice(std::slice::from_raw_parts(ptr, len))
                }
                buf.Unlock().ok()?;
                if !valid {
                    return None;
                }
            }
            let frame = Arc::new(scale(&tmp, w, h, pitch, rows));
            while frames.len() < index.min(179) {
                frames.push(frames.last().cloned().unwrap_or_else(|| frame.clone()))
            }
            frames.push(frame);
        }
        Some(frames)
    }
}
// MF may expose coded macroblocks (e.g. 1088 wide) around a 1080px picture.
#[cfg(windows)]
fn layout(w: usize, h: usize, len: usize) -> Option<(usize, usize)> {
    for align in [1, 2, 4, 8, 16, 32, 64, 128, 256] {
        let pitch = w.next_multiple_of(align);
        for rows in [
            h,
            h.next_multiple_of(16),
            h.next_multiple_of(32),
            h.next_multiple_of(64),
        ] {
            if pitch * rows * 3 / 2 == len {
                return Some((pitch, rows));
            }
        }
    }
    None
}
#[cfg(windows)]
#[test]
fn padded_frames() {
    assert_eq!(layout(1080, 1920, 3133440), Some((1088, 1920)));
    assert_eq!(layout(1080, 1920, 42), None);
}
#[cfg(windows)]
fn scale(src: &[u8], w: usize, h: usize, pitch: usize, rows: usize) -> Vec<u8> {
    let (dw, dh) = (VW as usize, VH as usize);
    let (cw, ch) = (w.min(h * dw / dh) & !1, h.min(w * dh / dw) & !1);
    let (ox, oy) = (((w - cw) / 2) & !1, ((h - ch) / 2) & !1);
    let mut out = vec![0; dw * dh * 3 / 2];
    for y in 0..dh {
        let sy = oy + y * ch / dh;
        for x in 0..dw {
            let sx = ox + x * cw / dw;
            out[y * dw + x] = src[sy * pitch + sx];
            if (x | y) & 1 == 0 {
                let a = pitch * rows + (sy / 2) * pitch + (sx & !1);
                let b = dw * dh + (y / 2) * dw + x;
                out[b..b + 2].copy_from_slice(&src[a..a + 2])
            }
        }
    }
    out
}
