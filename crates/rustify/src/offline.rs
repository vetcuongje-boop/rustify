use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Height of the download status above the open library.
pub const DOWNLOAD_HEADER: f32 = 44.;

pub struct ActiveDownload {
    pub uri: String,
    pub title: String,
    pub done: usize,
    pub total: usize,
    pub canceling: bool,
    pub cancel: Arc<AtomicBool>,
}

impl Desk {
    pub fn is_downloaded(&self, uri: &str) -> bool {
        self.downloads.get(uri).is_some()
    }

    pub fn start_download(&mut self, ctx: &mut Context, uri: &str) {
        let uri = canonical_uri(uri);
        let downloadable = uri.starts_with("spotify:playlist:")
            || uri.starts_with("spotify:album:")
            || uri == LIKED;
        if !downloadable {
            return;
        }
        if self.is_downloaded(&uri) {
            return;
        }
        if self.download.is_some() {
            ctx.toast(Some(Icon::Info), tr("A download is already in progress."));
            return;
        }
        let snapshot = match self.pages.get(&Route::item(&uri)).map(AsRef::as_ref) {
            Some(Page::List(l)) => Some(OfflinePlaylist::from(l)),
            Some(Page::Album(a)) => Some(OfflinePlaylist::from_album(a)),
            _ => None,
        };
        let title = snapshot.as_ref().map(|p| p.title.clone()).unwrap_or_default();
        let total = snapshot.as_ref().map_or(0, |p| p.download_uris().len());
        let cancel = Arc::new(AtomicBool::new(false));
        self.download = Some(ActiveDownload {
            uri: uri.clone(),
            title: title.clone(),
            done: 0,
            total,
            canceling: false,
            cancel: cancel.clone(),
        });
        self.jobs.download_playlist(uri, snapshot, cancel);
        let msg = if title.is_empty() {
            tr("Downloading…").to_string()
        } else {
            tf("Downloading {name}", &[("name", &title)])
        };
        ctx.toast(Some(Icon::Download), &msg);
        ctx.request_repaint();
    }

    pub fn cancel_download(&mut self, ctx: &mut Context, uri: &str) {
        let uri = canonical_uri(uri);
        let Some(job) = self.download.as_mut().filter(|d| d.uri == uri) else {
            return;
        };
        if !job.canceling {
            job.canceling = true;
            job.cancel.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        }
    }

    pub fn remove_download(&mut self, ctx: &mut Context, uri: &str) {
        if self.download.is_some() {
            ctx.toast(Some(Icon::Info), tr("A download is already in progress."));
            return;
        }
        let cache = AudioCache::default_dir();
        let uri = canonical_uri(uri);
        if self
            .downloads
            .remove_playlist_and_unpin(&uri, &cache)
            .is_some()
        {
            let _ = self.downloads.save_default();
            ctx.toast(Some(Icon::Trash), tr("Download removed"));
            ctx.request_repaint();
        }
    }

    pub fn download_progress(
        &mut self,
        ctx: &mut Context,
        uri: &str,
        title: &str,
        done: usize,
        total: usize,
    ) {
        if let Some(job) = self.download.as_mut().filter(|d| d.uri == uri) {
            if !title.is_empty() {
                job.title = title.to_string();
            }
            job.done = done;
            job.total = total;
            ctx.request_repaint();
        }
    }

    pub fn download_done(&mut self, ctx: &mut Context, uri: &str, outcome: DownloadOutcome) {
        if self.download.as_ref().is_some_and(|d| d.uri == uri) {
            self.download = None;
        }
        match outcome {
            DownloadOutcome::Done(playlist) => {
                let name = if playlist.title.is_empty() {
                    playlist.uri.clone()
                } else {
                    playlist.title.clone()
                };
                let mut next = self.downloads.clone();
                next.insert(*playlist);
                match next.save_default() {
                    Ok(()) => {
                        self.downloads = next;
                        let msg = tf("Downloaded {name}", &[("name", &name)]);
                        ctx.toast(Some(Icon::Check), &msg);
                    }
                    Err(_) => {
                        let cache = AudioCache::default_dir();
                        self.downloads.cleanup_orphans(&cache);
                        ctx.toast(Some(Icon::Warning), tr("Couldn't save the download."));
                    }
                }
            }
            DownloadOutcome::Cancelled => {
                ctx.toast(Some(Icon::Info), tr("Download canceled"));
            }
            DownloadOutcome::Failed(message) => {
                ctx.toast(Some(Icon::Warning), &message);
            }
        }
        ctx.request_repaint();
    }

    /// Status at the top of the open library while a download runs. Returns how far
    /// the rest of the panel moves down for it.
    pub fn spotify_download_header(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        let show = ui
            .ctx
            .animate_bool(Id::new("library-download"), self.download.is_some(), Tuning::SMOOTH)
            .clamp(0., 1.);
        if show < 0.001 {
            return 0.;
        }
        let shift = DOWNLOAD_HEADER * show;
        let Some(d) = self.download.as_ref() else {
            return shift;
        };
        let (done, total, canceling) = (d.done, d.total, d.canceling);
        let target = if total > 0 {
            (done as f32 / total as f32).clamp(0., 1.)
        } else {
            0.
        };
        let bar = ui.ctx.animate(Id::new("library-download-bar"), target, Tuning::SMOOTH).clamp(0., 1.);
        ui.ctx.request_repaint_after(Duration::from_millis(33));
        let title = tr("Downloading");
        let count = if total > 0 {
            tf("{done} of {total}", &[("done", &done.to_string()), ("total", &total.to_string())])
        } else {
            String::new()
        };
        let clip = rect(a.left(), a.top(), a.width(), shift);
        let opacity = ui.opacity;
        ui.in_rect("download-status", clip, |ui| {
            ui.clip = ui.clip.intersect(clip);
            ui.opacity = opacity * show;
            let inner = rect(a.left() + 16., a.top() + 12., a.width() - 32., 26.);
            text(ui, inner, title, 14., Weight::Bold, WHITE);
            if !count.is_empty() {
                right(ui, inner, &count, 13., Weight::Semibold, WHITE);
            }
            let track = rect(inner.left(), a.top() + 38., inner.width(), 4.);
            ui.painter().fill(track, Corner::Capsule, Color::white(0.11));
            let w = track.width() * bar;
            if w > 0.5 {
                let fill = rect(track.left(), track.top(), w.max(4.), track.height());
                ui.painter().fill(fill, Corner::Capsule, SPOTIFY_GREEN.fade(if canceling { 0.45 } else { 1. }));
            }
        });
        shift
    }

    /// Compact ring above the covers of the folded rail while a download runs.
    /// Returns how far the covers move down for it.
    pub fn spotify_rail_download(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        let show = ui
            .ctx
            .animate_bool(Id::new("library-download"), self.download.is_some(), Tuning::SMOOTH)
            .clamp(0., 1.);
        if show < 0.001 {
            return 0.;
        }
        let shift = 34. * show;
        let Some((uri, done, total, canceling)) = self
            .download
            .as_ref()
            .map(|d| (d.uri.clone(), d.done, d.total, d.canceling))
        else {
            return shift;
        };
        let (label, tip) = (DownloadButton::Active { done, total, canceling }).labels();
        let b = sub(a, a.width() * 0.5 - 16., 56., 32., 32.);
        let id = ui.make_id("rail-download");
        let r = ui.interact(id, b, Sense::Click);
        if r.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer
        }
        ui.ctx.focusable(id);
        if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Button, b) {
            n.label(&label);
        }
        let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
        let d = press(ui, &r);
        ui.focus_ring(id, b, 12.);
        if r.hovered {
            tooltip(ui.ctx, r.id, r.rect, &tip);
        }
        let progress = if total > 0 {
            ui.ctx
                .animate(id.with("progress"), (done as f32 / total as f32).clamp(0., 1.), Tuning::SMOOTH)
                .clamp(0., 1.)
        } else {
            0.
        };
        ui.ctx.request_repaint_after(Duration::from_millis(33));
        let spin = ui.ctx.time as f32 * 2.4;
        let ink = text_color();
        let opacity = ui.opacity;
        ui.opacity = opacity * show;
        let mid = b.center();
        let scale = 1. + 0.04 * h - 0.08 * d;
        let mut p = ui.painter();
        download_ring(&mut p, mid, 13. * scale, 2.6, progress, total, spin, canceling);
        p.fill(
            Rect::from_center_size(mid, Vec2::splat(5.6 * scale)),
            1.3,
            ink.fade(if canceling { 0.65 } else { 1. }),
        );
        drop(p);
        ui.opacity = opacity;
        if r.clicked() {
            self.cancel_download(ui.ctx, &uri);
        }
        shift
    }
}
