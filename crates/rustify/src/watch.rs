//! The watch page: a YouTube video played like on YouTube — the
//! picture full width with tap-to-pause, a scrub bar, ten-second
//! skips, a like button, fullscreen, and what to watch next. Its
//! sound rides the normal player through the downloaded MP4.
use super::*;

impl Desk {
    /// One video as a search result: thumbnail, title, channel.
    pub fn yt_row(&mut self, ui: &mut Ui, v: &YtVideo) {
        let w = ui.available_width();
        let th = (w * 0.34).clamp(108., 176.);
        let a = row(ui, th * 9. / 16. + 14.);
        let img = sub(a, 0., 7., th, th * 9. / 16.);
        self.cover_plain(ui, img, &v.thumb, Icon::Play);
        let tx = img.right() + 12.;
        let tw = (a.right() - tx).max(40.);
        let title = clamp(ui, &v.title, 14., Weight::Semibold, tw, 2);
        ui.painter().text(vec2(tx, a.top() + 9.), &title, text_color());
        let line = [v.channel.clone(), v.views.clone(), v.length.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  •  ");
        let l = clamp(ui, &line, 12., Weight::Regular, tw, 1);
        ui.painter()
            .text(vec2(tx, a.top() + 9. + title.size.y + 5.), &l, muted_color());
        if hit(ui, ("yt-row", &v.id), a, &v.title).0.clicked() {
            self.go(Route::Video(v.id.clone()));
        }
    }

    /// The YouTube block at the foot of the combined search page.
    pub fn yt_section(&mut self, ui: &mut Ui) {
        if self.v.yt_query.is_empty() {
            return;
        }
        ui.space(24.);
        section_title(ui, tr("YouTube"));
        ui.space(8.);
        if self.v.yt_loading && self.v.yt_results.is_empty() {
            let l = clamp(
                ui,
                tr("Searching YouTube…"),
                13.,
                Weight::Regular,
                ui.available_width(),
                1,
            );
            let at = ui.next_pos();
            ui.painter().text(at, &l, muted_color());
            ui.space(l.size.y);
            return;
        }
        let videos = self.v.yt_results.clone();
        for v in &videos {
            self.yt_row(ui, v);
        }
    }

    /// The video page itself.
    pub fn video_page(&mut self, ui: &mut Ui, p: &VideoPage) {
        ui.spacing = 0.;
        let w = ui.available_width();
        let vh = w * 9. / 16.;
        let a = row(ui, vh);
        // Start the sound once per video, through its local copy.
        if !p.local_uri.is_empty() && self.watch.started != p.id {
            self.watch.started = p.id.clone();
            self.player.play_track(Track {
                uri: p.local_uri.clone(),
                title: p.title.clone(),
                artist_names: p.channel.clone(),
                duration_ms: p.duration_ms,
                art: p.thumb.clone(),
                playable: true,
                ..Default::default()
            });
        }
        let playable = !p.local_uri.is_empty()
            && self
                .audio
                .now_playing
                .as_ref()
                .is_some_and(|t| t.uri == p.local_uri);
        ui.painter().fill(a, 12., Color::BLACK);
        self.cover_plain(ui, a, &p.thumb, Icon::Play);
        if !p.mp4.is_empty() {
            self.watch
                .draw(ui, a, p, if playable { self.audio.position_ms } else { 0 });
        }
        if hit(ui, ("yt-screen", &p.id), a, tr("Play or pause")).0.clicked() {
            if playable {
                self.player.toggle_pause();
            } else if !p.local_uri.is_empty() {
                self.watch.started = String::new();
            }
        }
        if playable && self.audio.paused {
            let mut pp = ui.painter();
            pp.fill(a, 12., Color::black(0.4));
            pp.icon(a.center(), 76., Icon::Play, WHITE.alpha(0.92));
        }
        // Scrub bar, like the player's own seek bar.
        let duration = if playable {
            self.audio.duration_ms.max(1)
        } else {
            p.duration_ms.max(1)
        };
        let mut pos = (self.audio.position_ms.min(duration) as f32) / duration as f32;
        if let Some(s) = self.v.yt_seek {
            pos = s;
        }
        let bar = row(ui, 34.);
        let pad = 54.;
        let b = sub(bar, pad, 2., (bar.width() - 2. * pad).max(40.), 30.);
        let r = ui.in_rect("yt-seek", b, |ui| {
            ui.add(
                Slider::new(&mut pos, 0.0..=1.0)
                    .tracking()
                    .scale(0.52)
                    .width(b.width())
                    .tint(WHITE)
                    .track_color(Color::white(0.18)),
            )
        });
        if r.held {
            self.v.yt_seek = Some(pos);
        }
        if (r.released || r.changed && !r.held) && self.v.yt_seek.is_some() {
            self.v.yt_seek = None;
            if playable {
                self.seek_active((duration as f32 * pos) as u64);
            }
        }
        center(
            ui,
            sub(bar, 0., 3., pad, 28.),
            &format_ms((duration as f32 * pos) as u64),
            12.,
            Weight::Medium,
            MUTED,
        );
        center(
            ui,
            sub(bar, bar.width() - pad, 3., pad, 28.),
            &format_ms(duration),
            12.,
            Weight::Medium,
            MUTED,
        );
        // Transport: play, back ten, forward ten, like, fullscreen.
        let btns = row(ui, 46.);
        let toggle = |d: &mut Desk| {
            if playable {
                d.player.toggle_pause();
            } else if !p.local_uri.is_empty() {
                d.watch.started = String::new();
            }
        };
        if play(ui, ("yt-play", &p.id), sub(btns, 0., 5., 40., 36.), self.audio.is_playing(), false) {
            toggle(self);
        }
        if chip(ui, "yt-back10", sub(btns, 54., 7., 66., 32.), "−10s", 13., false) && playable {
            self.seek_active(self.audio.position_ms.saturating_sub(10_000));
        }
        if chip(ui, "yt-fwd10", sub(btns, 128., 7., 66., 32.), "+10s", 13., false) && playable {
            self.seek_active((self.audio.position_ms + 10_000).min(duration));
        }
        let liked = self.v.yt_liked.contains(&p.id);
        if icon(
            ui,
            ("yt-like", &p.id),
            sub(btns, 204., 7., 38., 32.),
            Icon::Heart,
            tr("Like"),
            liked,
        ) {
            if liked {
                self.v.yt_liked.remove(&p.id);
            } else {
                self.v.yt_liked.insert(p.id.clone());
            }
        }
        if icon(
            ui,
            ("yt-full", &p.id),
            sub(btns, btns.width() - 46., 7., 38., 32.),
            Icon::Expand,
            tr("Fullscreen"),
            false,
        ) {
            let mode = if ui.ctx.screen.width() >= ui.ctx.screen.height() {
                1
            } else {
                2
            };
            ui.ctx
                .host_commands
                .push(rust_glass::context::HostCommand::SetOrientation(mode));
        }
        ui.space(8.);
        let t = clamp(ui, &p.title, 17., Weight::Bold, w, 2);
        let at = ui.next_pos();
        ui.painter().text(at, &t, text_color());
        ui.space(t.size.y + 6.);
        let meta = [p.channel.clone(), p.views.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  •  ");
        let m = clamp(ui, &meta, 13., Weight::Regular, w, 1);
        let at = ui.next_pos();
        ui.painter().text(at, &m, muted_color());
        ui.space(m.size.y + 14.);
        if p.mp4.is_empty() {
            let e = clamp(ui, tr("Couldn't load this video"), 14., Weight::Regular, w, 2);
            let at = ui.next_pos();
            ui.painter().text(at, &e, muted_color());
            ui.space(e.size.y + 14.);
        }
        if !p.related.is_empty() {
            section_title(ui, tr("Up next"));
            ui.space(8.);
            let related = p.related.clone();
            for v in &related {
                self.yt_row(ui, v);
            }
        }
        if self.audio.is_playing() {
            ui.ctx.request_repaint();
        }
    }
}
