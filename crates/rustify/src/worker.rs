//! Network and blocking work live outside the render loop. Each signed-in
//! session owns a separate channel, so a late reply cannot reach a new account.
use super::*;
use native::decode_canvas;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum DownloadOutcome {
    Done(Box<OfflinePlaylist>),
    Cancelled,
    Failed(String),
}

pub enum Event {
    Outputs(Vec<(String, String)>),
    Account(String, String),
    Saved(String, u64, bool),
    Page(Route, u64, Result<Arc<Page>, &'static str>),
    /// `Err(true)` if the server does not have the picture. The bool is true
    /// when the bytes came from a local/disk cache and should show without a fade.
    Art(String, Result<(u32, u32, Vec<u8>, u32, Vec<u8>), bool>, bool),
    SearchMore(Route, SearchGroup, u64, Result<SearchData, &'static str>),
    YtSearch(String, Vec<YtVideo>),
    Canvas(String, u64, Result<Option<canvas::CanvasInfo>, ()>),
    Movie(String, u64, Vec<Arc<Vec<u8>>>),
    History(Option<Vec<RecentItem>>),
    Changed(Result<Option<String>, &'static str>),
    Picked(Option<String>),
    PickedFiles(Vec<String>),
    Scanned(bool),
    Cache(Option<u64>),
    ArtistYear(String, Option<u32>),
    DjAccess(Option<bool>),
    Radio(String, String, u64, Result<Vec<Track>, &'static str>),
    LibraryFolder(String, u64, Result<Vec<LibraryItem>, &'static str>),
    Credits(String, Result<TrackCredits, &'static str>),
    ConnectTracks(Vec<String>, Vec<Track>),
    DownloadProgress(String, String, usize, usize),
    DownloadDone(String, DownloadOutcome),
}
#[derive(Clone)]
pub struct Jobs {
    pub api: ApiClient,
    pub user: String,
    pub tx: mpsc::Sender<Event>,
    pub limit: Arc<tokio::sync::Semaphore>,
    pub tracks: Arc<std::sync::Mutex<HashMap<String, Track>>>,
}
impl Jobs {
    pub fn send(&self, event: Event) {
        let _ = self.tx.send(event);
    }
    pub fn dj_access(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let available = rustify_core::dj::available(&j.api).await;
            j.send(Event::DjAccess(available))
        });
    }
    pub fn artist_year(&self, uri: String, total: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let year = rustify_core::catalog::load_artist_first_year(&pf, &uri, total).await;
            j.send(Event::ArtistYear(uri, year));
        });
    }
    pub fn load(&self, r: Route, id: u64) {
        let j = self.clone();
        if r == Route::Profile {
            let profile = self.clone();
            tokio::spawn(async move {
                if let Ok((plan, market)) = actions::account_summary(&profile.api).await {
                    profile.send(Event::Account(plan, market))
                }
            });
        }
        tokio::spawn(async move {
            let data = tokio::time::timeout(Duration::from_secs(40), j.fetch(&r))
                .await
                .map_err(|_| tr("Request timed out. Try again."))
                .and_then(|x| x.map(Arc::new).map_err(|e| friendly(&e.to_string())));
            j.send(Event::Page(r, id, data));
        });
    }
    pub fn search_more(&self, r: Route, query: String, group: SearchGroup, offset: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let data = tokio::time::timeout(
                Duration::from_secs(40),
                load_search_page(&pf, &query, group, offset),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| x.map_err(|e| friendly(&e.to_string())));
            j.send(Event::SearchMore(r, group, offset, data));
        });
    }
    pub fn yt_search(&self, q: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let found = tokio::time::timeout(std::time::Duration::from_secs(25), yt::search(&q))
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            j.send(Event::YtSearch(q, found));
        });
    }
    pub(crate) async fn fetch(&self, r: &Route) -> Result<Page, SpotifyError> {
        #[cfg(feature = "lab")]
        if let Some(page) = lab::fixture::page(r).await {
            return page;
        }
        match self.fetch_online(r).await {
            Ok(page) => Ok(page),
            Err(e) => {
                let offline = OfflineManifest::load_default();
                match r {
                    Route::Item(u, _) => offline
                        .get(u)
                        .map(|p| Page::List(p.to_page()))
                        .ok_or(e),
                    Route::Library(f) if f.is_empty() && !offline.is_empty() => {
                        Ok(Page::Library(offline.library()))
                    }
                    _ => Err(e),
                }
            }
        }
    }

    async fn fetch_online(&self, r: &Route) -> Result<Page, SpotifyError> {
        let api = &self.api;
        let pf = Pathfinder::new(api.clone());
        let sp = SpClient::new(api.clone());
        let user = (!self.user.is_empty()).then_some(self.user.as_str());
        Ok(match r {
            Route::Home(f) => Page::Home(load_home(&pf, f).await?),
            Route::Search(q) if q.is_empty() => Page::Browse(load_browse(&pf).await?),
            Route::Search(q) => {
                Page::Search(load_search(&pf, q).await?)
            }
            Route::Library(f) => Page::Library(if f.is_empty() {
                load_library_v3(&pf, user).await?
            } else {
                load_library_folder(&pf, user, Some(f)).await?
            }),
            Route::Item(u, offset) => match u.split(':').nth(1) {
                Some("album") => Page::Album(load_album(&pf, u).await?),
                Some("artist") => Page::Artist(load_artist(&pf, u).await?),
                Some("show") => {
                    let p = podcast::load_show(&pf, u, *offset, 40).await?;
                    let tracks = p.episodes.iter().map(|e| e.as_track()).collect();
                    Page::Show(p, tracks)
                }
                Some("episode") => Page::Episode(podcast::load_episode(&pf, u).await?),
                Some("track") => Page::Track(load_track(&pf, u).await?),
                Some("collection") if u == LIKED => {
                    Page::List(load_liked_songs_for(&sp, api, user).await?)
                }
                _ => Page::List(load_playlist_for(&sp, api, u, user).await?),
            },
            Route::User(u) => {
                let (profile, follow) = tokio::join!(
                    load_user_profile(&sp, u),
                    actions::is_following_users(api, std::slice::from_ref(u))
                );
                let mut profile = profile?;
                if let Ok(f) = follow {
                    if let Some((_, on)) = f.first() {
                        profile.is_following = *on;
                    }
                }
                Page::User(profile)
            }
            Route::Recents(n) => Page::Recent(load_recents(&pf, *n, 50).await?),
            Route::Profile | Route::Settings => Page::Profile(actions::load_profile(api).await?),
            Route::Files => Page::Files(
                tokio::task::spawn_blocking(local_files::all_tracks)
                    .await
                    .unwrap_or_default(),
            ),
            Route::Lyrics(u) => Page::Lyrics(lyrics::load_lyrics(api, u).await?),
            Route::Video(id) => Page::Video(yt::watch(id).await),
        })
    }
    /// The file of a cover, whether it is missing for good, and whether it was at hand.
    async fn cover_file(&self, url: &str) -> (Option<Vec<u8>>, bool, bool) {
        fn local_cover_bytes(url: &str) -> Option<Vec<u8>> {
            use std::path::Component;
            let raw = url.strip_prefix("rustify-cover:")?;
            let path = PathBuf::from(raw);
            let covers = rustify_core::user_data::data_dir().join("covers");
            if !path.is_absolute()
                || !path.starts_with(&covers)
                || path.components().any(|c| c == Component::ParentDir)
            {
                return None;
            }
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if !meta.file_type().is_file() || meta.len() > 8 * 1024 * 1024 {
                return None;
            }
            std::fs::read(&path).ok()
        }
        if let Some(bytes) = local_cover_bytes(url).or_else(|| cover_cache::load(url)) {
            return (Some(bytes), false, true);
        }
        let data = tokio::time::timeout(
            Duration::from_secs(14),
            self.api
                .get_public_bytes(url, &[("User-Agent", "Spotify/1.3.14.3042")]),
        )
        .await;
        let gone = matches!(&data, Ok(Err(SpotifyError::Status { status: 404, .. })));
        let data = data.ok().and_then(Result::ok);
        if let Some(bytes) = &data {
            cover_cache::store(url, bytes);
        }
        #[cfg(feature = "lab")]
        let data = data.or_else(|| lab::fixture::image(url));
        (data, gone, false)
    }
    /// Puts the file of a cover into `out`, for the lock screen.
    #[cfg(target_os = "ios")]
    pub fn cover_for_system(&self, url: String, out: Arc<std::sync::Mutex<Option<(String, Vec<u8>)>>>) {
        let j = self.clone();
        tokio::spawn(async move {
            if let Some(bytes) = j.cover_file(&url).await.0 {
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some((url, bytes))
            }
        });
    }
    /// `full` keeps up to 1280 pixels instead of [`COVER_PX`].
    pub fn image(&self, url: String, avatar: bool, full: bool) {
        let j = self.clone();
        tokio::spawn(async move {
            // The profile photo has its own slot, even while Home is fetching covers.
            let _slot = if avatar {
                None
            } else {
                let Ok(slot) = j.limit.acquire().await else {
                    return;
                };
                Some(slot)
            };
            let (data, gone, cached) = j.cover_file(&url).await;
            let img = tokio::task::spawn_blocking(move || {
                let data = data?;
                let img = image::load_from_memory(&data).ok()?;
                drop(data);
                // Shown at most 512 points wide: resize first (the fast
                // thumbnail path, not a full Lanczos pass over the original),
                // then take the average colour and the blurred backdrop from
                // the small image. Both are blurred or one pixel anyway, so
                // this reads the same and skips two passes over the source.
                // The big player at a scale of 2. Larger originals only cost memory.
                let most = if full { 1280 } else { COVER_PX };
                let img = if img.width().max(img.height()) > most {
                    img.thumbnail(most, most)
                } else {
                    img
                };
                let avg = img.thumbnail_exact(1, 1).to_rgb8().get_pixel(0, 0).0;
                let mut backdrop = img.thumbnail_exact(80, 80).blur(3.2).to_rgba8().into_raw();
                // Lift dark covers and preserve the original hue under the contrast scrim.
                for px in backdrop.chunks_exact_mut(4) {
                    let l = (px[0] as f32 + px[1] as f32 + px[2] as f32) / 3.;
                    for c in &mut px[..3] {
                        *c = (l * 1.12 + (*c as f32 - l) * 1.62).clamp(0., 255.) as u8
                    }
                }
                Some((
                    img.width(),
                    img.height(),
                    img.into_rgba8().into_raw(),
                    u32::from_be_bytes([0, avg[0], avg[1], avg[2]]),
                    backdrop,
                ))
            })
            .await
            .ok()
            .flatten();
            j.send(Event::Art(url, img.ok_or(gone), cached));
        });
    }
    pub fn tempos(&self, uris: Vec<String>, tx: mpsc::Sender<mixer::Loaded>) {
        let sp = SpClient::new(self.api.clone());
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let _ = tx.send(mixer::Loaded::Tempos(Some(lab::fixture::tempos(&uris))));
                return;
            }
            // What has arrived stays, also when a later request of a long list fails.
            for batch in uris.chunks(rustify_core::mix::TEMPO_BATCH) {
                let tempos = sp.tempos(batch).await.ok();
                let failed = tempos.is_none();
                let _ = tx.send(mixer::Loaded::Tempos(tempos));
                if failed {
                    break;
                }
            }
        });
    }
    pub fn grid(&self, uri: String, tx: mpsc::Sender<mixer::Loaded>) {
        let sp = SpClient::new(self.api.clone());
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let grid = lab::fixture::grid(&uri);
                let _ = tx.send(mixer::Loaded::Grid(uri, Some(grid)));
                return;
            }
            let grid = sp.grid(&uri).await.ok();
            let _ = tx.send(mixer::Loaded::Grid(uri, grid));
        });
    }
    pub fn outputs(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::Outputs(Player::outputs())));
    }
    pub fn scan(&self, dirs: Vec<String>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let paths: Vec<_> = dirs.into_iter().map(PathBuf::from).collect();
            j.send(Event::Scanned(
                local_files::scan_and_register(&paths).is_ok(),
            ));
        });
    }
    pub fn pick_folder(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::Picked(native::pick_folder())));
    }
    pub fn pick_files(&self) {
        #[cfg(target_os = "ios")]
        {
            // Presenting the picker must happen on the main thread, where
            // press handling runs; the answer is collected on a worker.
            rust_glass::pick_audio_files();
            let j = self.clone();
            tokio::task::spawn_blocking(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(120));
                if let Some(paths) = rust_glass::take_picked_files() {
                    let _ = j.send(Event::PickedFiles(paths));
                    break;
                }
            });
        }
        #[cfg(not(target_os = "ios"))]
        {
            let j = self.clone();
            tokio::task::spawn_blocking(move || {
                let _ = j.send(Event::PickedFiles(native::pick_files()));
            });
        }
    }
    /// Copies picked files into the destination folder, then rescans every
    /// folder so the new songs show up in local files.
    pub fn import_files(&self, srcs: Vec<String>, dest: String, dirs: Vec<String>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let dest_dir = PathBuf::from(&dest);
            let _ = std::fs::create_dir_all(&dest_dir);
            for s in &srcs {
                let src = PathBuf::from(s);
                let Some(ext) = src.extension().and_then(|e| e.to_str()) else {
                    continue;
                };
                if ext.eq_ignore_ascii_case("zip") {
                    extract_zip(&src, &dest_dir);
                    continue;
                }
                if !["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac", "mp4", "m4v"]
                    .iter()
                    .any(|x| ext.eq_ignore_ascii_case(x))
                {
                    continue;
                }
                let Some(name) = src.file_name() else { continue };
                if src.parent() == Some(dest_dir.as_path()) {
                    continue;
                }
                let mut target = dest_dir.join(name);
                if target.exists() {
                    let same = std::fs::metadata(&target).ok().map(|m| m.len())
                        == std::fs::metadata(&src).ok().map(|m| m.len());
                    if same {
                        continue;
                    }
                    let stem = src.file_stem().and_then(|x| x.to_str()).unwrap_or("track");
                    let mut n = 2;
                    loop {
                        let cand = dest_dir.join(format!("{stem} ({n}).{ext}"));
                        if !cand.exists() {
                            target = cand;
                            break;
                        }
                        n += 1;
                    }
                }
                let _ = std::fs::copy(&src, &target);
            }
            let paths: Vec<PathBuf> = dirs.iter().map(PathBuf::from).collect();
            let _ = j.send(Event::Scanned(local_files::scan_and_register(&paths).is_ok()));
        });
    }
    pub fn cache(&self, clear: bool) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let cache = AudioCache::default_dir();
            let res = (|| -> std::io::Result<u64> {
                let mut bytes = 0;
                if cache.dir().is_dir() {
                    for entry in std::fs::read_dir(cache.dir())? {
                        let entry = entry?;
                        let p = entry.path();
                        if !entry.file_type()?.is_file()
                            || p.extension().and_then(|x| x.to_str()) != Some("ogg")
                            || !p.with_extension("fmt").is_file()
                        {
                            continue;
                        }
                        if clear {
                            std::fs::remove_file(&p)?;
                            std::fs::remove_file(p.with_extension("fmt"))?
                        } else {
                            bytes += entry.metadata()?.len()
                        }
                    }
                }
                if clear {
                    cover_cache::clear()?;
                } else if let Ok(cover_bytes) = cover_cache::bytes() {
                    bytes = bytes.saturating_add(cover_bytes);
                }
                Ok(bytes)
            })();
            j.send(Event::Cache(res.ok()))
        });
    }
    pub fn history(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let searches = tokio::time::timeout(Duration::from_secs(40), load_recent_searches(&pf))
                .await
                .ok()
                .and_then(Result::ok);
            j.send(Event::History(searches));
        });
    }
    pub fn remove_recent_searches(&self, uris: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let _ = remove_recent_searches(&pf, &uris).await;
        });
    }
    pub fn save_recent_search(&self, uri: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let _ = save_recent_searches(&pf, &[uri]).await;
        });
    }
    pub fn radio(&self, label: String, context: String, seed: String, request: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let sp = SpClient::new(j.api.clone());
            let pf = Pathfinder::new(j.api.clone());
            let mut seed = seed;
            if seed.is_empty() && context.starts_with("spotify:artist:") {
                if let Ok(artist) = load_artist(&pf, &context).await {
                    seed = artist
                        .top_tracks
                        .first()
                        .map(|t| t.uri.clone())
                        .unwrap_or_default();
                }
            }
            if seed.is_empty() {
                seed = context.clone();
            }
            let result = load_autoplay(&sp, &j.api, &context, &seed)
                .await
                .map_err(|_| tr("Couldn't start radio. Try again."));
            j.send(Event::Radio(label, context, request, result));
        });
    }
    pub fn library_folder(&self, folder: String, request: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let user = (!j.user.is_empty()).then_some(j.user.as_str());
            let result = tokio::time::timeout(
                Duration::from_secs(40),
                load_library_folder(&pf, user, Some(&folder)),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| {
                x.map(|library| library.items)
                    .map_err(|_| tr("Couldn't load this folder."))
            });
            j.send(Event::LibraryFolder(folder, request, result));
        });
    }
    pub fn credits(&self, uri: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let result = tokio::time::timeout(
                Duration::from_secs(40),
                load_track_credits(&pf, &uri),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| x.map_err(|_| tr("Couldn't load credits.")));
            j.send(Event::Credits(uri, result));
        });
    }
    pub fn connect_tracks(&self, uris: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let mut out = Vec::new();
            let tracks: Vec<String> = uris
                .iter()
                .filter(|u| u.starts_with("spotify:track:"))
                .cloned()
                .collect();
            if !tracks.is_empty() {
                out.extend(
                    load_tracks(&j.api, &tracks)
                        .await
                        .into_iter()
                        .filter(|t| t.playable && t.title != "Unavailable track"),
                );
            }
            let pf = Pathfinder::new(j.api.clone());
            for uri in uris.iter().filter(|u| u.starts_with("spotify:episode:")) {
                if let Ok(ep) = podcast::load_episode(&pf, uri).await {
                    out.push(ep.as_track());
                }
            }
            if let Ok(mut cache) = j.tracks.lock() {
                for track in &out {
                    cache.insert(track.uri.clone(), track.clone());
                }
            }
            j.send(Event::ConnectTracks(uris, out));
        });
    }
    pub fn canvas_meta(&self, u: String, token: u64) -> tokio::task::JoinHandle<()> {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let result = canvas::load_canvas(&pf, &u).await.map_err(|_| ());
            j.send(Event::Canvas(u, token, result));
        })
    }
    pub fn movie(
        &self,
        u: String,
        info: canvas::CanvasInfo,
        token: u64,
    ) -> tokio::task::JoinHandle<()> {
        let j = self.clone();
        tokio::spawn(async move {
            let frames = async {
                let bytes = canvas::download_canvas(&j.api, &info).await.ok()?;
                if bytes.len() > 24 * 1024 * 1024 {
                    return None;
                }
                tokio::task::spawn_blocking(move || decode_canvas(bytes))
                    .await
                    .ok()?
            }
            .await
            .unwrap_or_default();
            j.send(Event::Movie(u, token, frames));
        })
    }
    pub fn download_playlist(
        &self,
        uri: String,
        snapshot: Option<OfflinePlaylist>,
        cancel: Arc<AtomicBool>,
    ) {
        let j = self.clone();
        tokio::spawn(async move {
            let cache = AudioCache::default_dir();
            let result = download_playlist_job(&j, &uri, snapshot, &cache, &cancel).await;
            if matches!(result, DownloadOutcome::Cancelled | DownloadOutcome::Failed(_)) {
                let manifest = OfflineManifest::load_default();
                manifest.cleanup_orphans(&cache);
            }
            j.send(Event::DownloadDone(uri, result));
        });
    }
}

async fn wait_or_cancel<F: std::future::Future>(
    fut: F,
    cancel: &AtomicBool,
) -> Option<F::Output> {
    tokio::pin!(fut);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        tokio::select! {
            out = &mut fut => return Some(out),
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
        }
    }
}

async fn download_playlist_job(
    j: &Jobs,
    uri: &str,
    snapshot: Option<OfflinePlaylist>,
    cache: &AudioCache,
    cancel: &AtomicBool,
) -> DownloadOutcome {
    let playlist = match snapshot {
        Some(p) => p,
        None => {
            let sp = SpClient::new(j.api.clone());
            let viewer = (!j.user.is_empty()).then_some(j.user.as_str());
            let loaded: Option<Result<OfflinePlaylist, SpotifyError>> =
                if uri.starts_with("spotify:album:") {
                    let pf = Pathfinder::new(j.api.clone());
                    wait_or_cancel(load_album(&pf, uri), cancel)
                        .await
                        .map(|r| r.map(|a| OfflinePlaylist::from_album(&a)))
                } else {
                    let fut = async {
                        if uri == LIKED {
                            load_liked_songs_for(&sp, &j.api, viewer).await
                        } else {
                            load_playlist_for(&sp, &j.api, uri, viewer).await
                        }
                    };
                    wait_or_cancel(fut, cancel)
                        .await
                        .map(|r| r.map(|p| OfflinePlaylist::from(&p)))
                };
            match loaded {
                None => return DownloadOutcome::Cancelled,
                Some(Ok(p)) => p,
                Some(Err(e)) => return DownloadOutcome::Failed(download_error(&e)),
            }
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }
    let uris = playlist.download_uris();
    if uris.is_empty() {
        return DownloadOutcome::Failed(tr("No playable tracks in this playlist.").into());
    }
    let total = uris.len();
    j.send(Event::DownloadProgress(
        playlist.uri.clone(),
        playlist.title.clone(),
        0,
        total,
    ));
    // Four tracks at a time: a whole playlist lands in about a quarter of
    // the time of the old one-by-one march, without flooding the CDN.
    let mut done = 0usize;
    for chunk in uris.chunks(4) {
        if cancel.load(Ordering::Relaxed) {
            return DownloadOutcome::Cancelled;
        }
        let mut handles = Vec::with_capacity(chunk.len());
        for track_uri in chunk {
            if cache.is_pinned(track_uri) {
                continue;
            }
            let sp = SpClient::new(j.api.clone());
            let cache = cache.clone();
            let track_uri = track_uri.clone();
            handles.push(tokio::spawn(async move {
                download_track(&sp, &cache, &track_uri).await
            }));
        }
        for handle in handles {
            match handle.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if cancel.load(Ordering::Relaxed) {
                        return DownloadOutcome::Cancelled;
                    }
                    return DownloadOutcome::Failed(download_error(&e));
                }
                Err(e) => {
                    return DownloadOutcome::Failed(download_error(&SpotifyError::Io(
                        std::io::Error::other(e.to_string()),
                    )))
                }
            }
        }
        done = (done + chunk.len()).min(total);
        j.send(Event::DownloadProgress(
            playlist.uri.clone(),
            playlist.title.clone(),
            done,
            total,
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }
    DownloadOutcome::Done(Box::new(playlist))
}

async fn download_track(
    sp: &SpClient,
    cache: &AudioCache,
    track_uri: &str,
) -> Result<(), SpotifyError> {
    let resolved = sp
        .resolved_track_uri(track_uri)
        .await
        .unwrap_or_else(|| track_uri.to_string());
    if let Some((format, data)) = cache.get(track_uri) {
        return cache.put_pinned(track_uri, format, &data);
    }
    if resolved != track_uri {
        if let Some((format, data)) = cache.get(&resolved) {
            return cache.put_pinned(track_uri, format, &data);
        }
    }
    let (format, data) = sp.fetch_decrypted_ogg(&resolved).await?;
    cache.put_pinned(track_uri, format, &data)
}

fn download_error(e: &SpotifyError) -> String {
    let s = e.to_string();
    if s.contains("http status 429") || s.contains("rate-limited") {
        tr("Spotify rate limit reached. Wait a minute and try again.").into()
    } else if s.contains("http status 403") {
        tr("Some tracks can’t be downloaded on your account.").into()
    } else {
        tr("Couldn't download this playlist. Check your connection and try again.").into()
    }
}

// Only short public Canvas clips. No audio, network protocols or persistent files.
// Native NV12 uploads reuse one GPU texture for the whole loop.
pub const VW: u32 = 288;
pub const VH: u32 = 512;
pub const FPS: f64 = 20.;


/// Copies the audio entries of a zip archive flat into `dest`, so music
/// that arrives zipped can be added like the files inside it. Entries are
/// read through the central directory (sizes live there reliably); audio
/// that is not stored or deflated, and anything past a few gigabytes in
/// total, is skipped.
fn extract_zip(src: &std::path::Path, dest: &std::path::Path) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(src) else { return };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return };
    if len < 22 {
        return;
    }
    let u16le = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
    let u32le =
        |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let tail_start = len.saturating_sub(65_557);
    let tail_len = (len - tail_start) as usize;
    let mut tail = vec![0u8; tail_len];
    if file.seek(SeekFrom::Start(tail_start)).is_err() || file.read_exact(&mut tail).is_err() {
        return;
    }
    let mut eocd = None;
    for i in (0..tail_len.saturating_sub(21)).rev() {
        if tail[i..].starts_with(&[0x50, 0x4b, 0x05, 0x06]) {
            eocd = Some(i);
            break;
        }
    }
    let Some(e) = eocd else { return };
    let cd_size = u32le(&tail, e + 12) as u64;
    if cd_size == 0 || cd_size > 1 << 26 {
        return;
    }
    let cd_off = u32le(&tail, e + 16) as u64;
    if cd_off + cd_size > len || file.seek(SeekFrom::Start(cd_off)).is_err() {
        return;
    }
    let mut cd = vec![0u8; cd_size as usize];
    if file.read_exact(&mut cd).is_err() {
        return;
    }
    let mut budget: u64 = 4 << 30;
    let mut p = 0usize;
    let mut seen = 0usize;
    while p + 46 <= cd.len() && seen < 100_000 {
        if !cd[p..].starts_with(&[0x50, 0x4b, 0x01, 0x02]) {
            break;
        }
        seen += 1;
        let method = u16le(&cd, p + 10);
        let mut comp = u32le(&cd, p + 20) as u64;
        let mut uncomp = u32le(&cd, p + 24) as u64;
        let name_len = u16le(&cd, p + 28) as usize;
        let extra_len = u16le(&cd, p + 30) as usize;
        let comment_len = u16le(&cd, p + 32) as usize;
        let mut local_off = u32le(&cd, p + 42) as u64;
        let name_end = p + 46 + name_len;
        if name_end > cd.len() {
            break;
        }
        let extra_end = (name_end + extra_len).min(cd.len());
        let extra = &cd[name_end..extra_end];
        if comp == 0xFFFF_FFFF || uncomp == 0xFFFF_FFFF || local_off == 0xFFFF_FFFF {
            zip64_sizes(extra, &mut uncomp, &mut comp, &mut local_off);
        }
        let raw_name = String::from_utf8_lossy(&cd[p + 46..name_end]).into_owned();
        p = name_end + extra_len + comment_len;
        let base = raw_name.rsplit('/').next().unwrap_or("").trim();
        let Some(dot) = base.rfind('.') else { continue };
        let ext = &base[dot + 1..];
        if !["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac", "mp4", "m4v"]
            .iter()
            .any(|x| ext.eq_ignore_ascii_case(x))
        {
            continue;
        }
        if budget == 0 {
            break;
        }
        if file.seek(SeekFrom::Start(local_off)).is_err() {
            continue;
        }
        let mut lh = [0u8; 30];
        if file.read_exact(&mut lh).is_err() || !lh.starts_with(&[0x50, 0x4b, 0x03, 0x04]) {
            continue;
        }
        let lname = u16::from_le_bytes([lh[26], lh[27]]) as usize;
        let lextra = u16::from_le_bytes([lh[28], lh[29]]) as usize;
        if file
            .seek(SeekFrom::Start(local_off + 30 + lname as u64 + lextra as u64))
            .is_err()
        {
            continue;
        }
        let Some(target) = zip_target(dest, base, uncomp) else { continue };
        let Ok(mut out) = std::fs::File::create(&target) else { continue };
        let written = match method {
            0 => std::io::copy(&mut (&mut file).take(comp.min(budget)), &mut out),
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new((&mut file).take(comp));
                std::io::copy(&mut dec.take(budget), &mut out)
            }
            _ => continue,
        };
        match written {
            Ok(n) => budget = budget.saturating_sub(n),
            Err(_) => {
                let _ = std::fs::remove_file(&target);
            }
        }
    }
}

fn zip64_sizes(extra: &[u8], uncomp: &mut u64, comp: &mut u64, off: &mut u64) {
    let mut q = 0usize;
    while q + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[q], extra[q + 1]]);
        let size = u16::from_le_bytes([extra[q + 2], extra[q + 3]]) as usize;
        let body = &extra[q + 4..(q + 4 + size).min(extra.len())];
        if id == 1 {
            let mut at = 0usize;
            for cur in [&mut *uncomp, &mut *comp, &mut *off] {
                if *cur == 0xFFFF_FFFF && at + 8 <= body.len() {
                    *cur = u64::from_le_bytes(body[at..at + 8].try_into().unwrap());
                    at += 8;
                }
            }
        }
        q += 4 + size;
    }
}

/// Where a zip entry lands: flat in `dest`, skipping an identical file
/// already there and numbering collisions the usual way.
fn zip_target(dest: &std::path::Path, base: &str, size: u64) -> Option<std::path::PathBuf> {
    let target = dest.join(base);
    if !target.exists() {
        return Some(target);
    }
    if std::fs::metadata(&target).map(|m| m.len()).ok() == Some(size) {
        return None;
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) => (s, e),
        None => (base, ""),
    };
    for n in 2..1000 {
        let cand = dest.join(format!("{stem} ({n}).{ext}"));
        if !cand.exists() {
            return Some(cand);
        }
    }
    None
}

#[cfg(test)]
mod zip_tests {
    use super::extract_zip;
    use std::io::Write;

    fn le16(v: &mut Vec<u8>, x: u16) {
        v.extend_from_slice(&x.to_le_bytes());
    }
    fn le32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    fn build(entries: &[(&str, u16, &[u8], &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, method, stored, raw) in entries {
            let off = out.len() as u32;
            let nb = name.as_bytes();
            le32(&mut out, 0x0403_4b50);
            le16(&mut out, 20);
            le16(&mut out, 0);
            le16(&mut out, *method);
            le16(&mut out, 0);
            le16(&mut out, 0);
            le32(&mut out, 0);
            le32(&mut out, stored.len() as u32);
            le32(&mut out, raw.len() as u32);
            le16(&mut out, nb.len() as u16);
            le16(&mut out, 0);
            out.extend_from_slice(nb);
            out.extend_from_slice(stored);
            le32(&mut central, 0x0201_4b50);
            le16(&mut central, 20);
            le16(&mut central, 20);
            le16(&mut central, 0);
            le16(&mut central, *method);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, stored.len() as u32);
            le32(&mut central, raw.len() as u32);
            le16(&mut central, nb.len() as u16);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, off);
            central.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&central);
        le32(&mut out, 0x0605_4b50);
        le16(&mut out, 0);
        le16(&mut out, 0);
        le16(&mut out, entries.len() as u16);
        le16(&mut out, entries.len() as u16);
        le32(&mut out, central.len() as u32);
        le32(&mut out, cd_off);
        le16(&mut out, 0);
        out
    }

    #[test]
    fn zip_extracts_audio_flat() {
        let raw_flac = b"fLaC".repeat(400);
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&raw_flac).unwrap();
        let packed_flac = enc.finish().unwrap();
        let mp3 = b"ID3-".repeat(50);
        let bytes = build(&[
            ("sub/song.mp3", 0, &mp3, &mp3),
            ("big.flac", 8, &packed_flac, &raw_flac),
            ("notes.txt", 0, b"hello", b"hello"),
        ]);
        let dir = std::env::temp_dir().join(format!("rustify-zip-test-{}", std::process::id()));
        let dest = dir.join("out");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dest).unwrap();
        let src = dir.join("in.zip");
        std::fs::write(&src, &bytes).unwrap();
        extract_zip(&src, &dest);
        assert_eq!(std::fs::read(dest.join("song.mp3")).unwrap(), mp3);
        assert_eq!(std::fs::read(dest.join("big.flac")).unwrap(), raw_flac);
        assert!(!dest.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
