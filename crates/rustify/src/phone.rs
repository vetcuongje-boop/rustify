//! The layout of a phone: one page at a time, with the player and three tabs below it. Pages,
//! menus and the big player are those of the wide layouts. What opens next to a page there comes
//! up as a sheet here.
use super::*;
use rust_glass::geometry::lerp;
use shell::SLIDE;

/// In a narrower window there is no room for anything next to a page.
const WIDEST: f32 = 600.;
const SIDE: f32 = 16.;
const TOP: f32 = 52.;
const PLAYER: f32 = 60.;
const TABS: f32 = 52.;
/// How far from the left edge a finger has to come to go back.
const SWIPE: f32 = 56.;

/// Whether a window gets the layout of a phone. Real phones take the
/// wide window layout in both orientations now, the way the turned
/// phone always drew it; the one-column phone layout remains for the
/// lab captures that walk it at phone sizes.
pub fn fits(screen: Rect) -> bool {
    cfg!(feature = "lab") && (screen.width() < WIDEST || screen.height() < 540.)
}

/// How much the bottom bars of the wide layout take above the
/// safe-area bottom, so the floating tab pill can sit right above
/// the player bar (shared with the shell's side panels).
pub fn mobile_under(width: f32, gap: f32) -> f32 {
    if css::spotify() {
        spotify::BAR
    } else if width < 700. {
        104. + gap
    } else {
        76. + gap
    }
}

impl Desk {
    pub fn phone_layout(&mut self, ctx: &mut Context) {
        let (s, safe, flat) = (ctx.screen, ctx.safe, css::spotify());
        self.v.library_typing = false;
        // The library is a page here, never a column.
        (self.v.rail, self.v.library_narrow, self.v.library_open) = (true, true, false);
        let slide = |ctx: &mut Context, name: &str, on: bool| ctx.animate_bool(Id::new(name), on, SLIDE).clamp(0., 1.);
        let sheet = self.v.pane != Pane::None;
        if sheet {
            self.v.last_pane = self.v.pane
        }
        let pane = slide(ctx, "inspector", sheet);
        let expand = slide(ctx, "expand", self.v.expanded);
        // The keyboard takes half of the screen. The page needs the rest.
        let typing = s.bottom() - safe.bottom() > 120. && (self.v.kb_up || ctx.ime_area.is_some());

        // A short screen is a phone lying sideways: the bars squeeze so
        // the page keeps the height it has, instead of losing a quarter
        // of it to chrome designed for standing up.
        let compact = s.height() < 540.;
        let (top_h, tall) = if compact { (44., 96.) } else { (TOP, PLAYER + TABS) };
        let low = (s.bottom() - safe.bottom()) * 0.4;
        let bars = rect(8., s.bottom() - low.max(8.) - tall, s.width() - 16., tall);
        let end = if typing { safe.bottom() } else { bars.top() - 8. };
        let page = Rect { min: vec2(SIDE, safe.top() + top_h), max: vec2(s.right() - SIDE, if flat { end } else { s.bottom() }) };
        let shown = (1. - expand * 2.).max(0.);
        if flat {
            self.content(ctx, page, shown, (8., 24.), (0., 0.), 1., 0.);
            let all = Rect { min: s.min, max: vec2(s.right(), end) };
            self.page_panel(ctx, all, 0., page.top() + 8. - spotify::SIDE, 1. - expand)
        } else {
            self.content(ctx, page, shown, (8., s.bottom() - end + 16.), (10., 72.), 1., 0.)
        }
        self.v.page_targets = self.v.right_targets.len();
        // The round button of the DJ lies above panels, so it leaves before one covers its place.
        let bare = expand < 0.3 && pane < 0.3;
        if expand < 0.999 {
            self.phone_top(ctx, rect(0., safe.top(), s.width(), top_h), shown, bare);
            if !typing {
                self.phone_bars(ctx, bars, 1. - expand)
            }
        }
        if !bare {
            self.dj_button(rect(-99., -99., 32., 32.))
        }
        if expand > 0.001 {
            {
                let song = self.audio.now_playing.clone();
                let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
                let black = Color::hex(0);
                let (lift, deep) = if flat { (0.35, 0.82) } else { (0.62, 0.92) };
                ctx.background().gradient(s, 0., color.lerp(black, lift).fade(expand), color.lerp(black, deep).fade(expand), vec2(0., 1.));
            }
            self.stage(ctx, Rect { min: vec2(22., safe.top() + 4.), max: vec2(s.right() - 22., safe.bottom() - 4.) }, expand)
        }
        let top = lerp(s.bottom(), safe.top() + 6., pane);
        let area = Rect { min: vec2(0., top), max: vec2(s.right(), top.max(s.bottom())) };
        if pane > 0.001 {
            let panel = if flat { spotify::slab("inspector", area) } else { Panel::new("inspector", area).padding(0.) };
            panel.corner(if flat { 12. } else { self.look.radius }).order(rust_glass::context::Order::Window).show(ctx, |ui| {
                ui.clip = ui.clip.intersect(area);
                let inside = Rect { min: area.min + vec2(SIDE, 14.), max: vec2(area.right() - SIDE, area.top() + safe.bottom() - safe.top() - 6.) };
                ui.in_rect("sheet", inside, |ui| self.inspector(ui))
            })
        }
        self.v.floating = [
            if typing || expand > 0.5 { Rect::default() } else { Rect { min: vec2(0., bars.top()), max: s.max } },
            if sheet { area } else { Rect::default() },
        ];
        if !sheet && expand < 0.001 {
            self.swipe_back(ctx, rect(0., page.top(), 14., end - page.top()))
        }
        self.recent_searches(ctx);
        self.library_menu(ctx);
        self.more_menu(ctx, f32::MAX);
        self.v.kb_up = ctx.ime_area.is_some();
    }
    /// Whether the open page is one that a tab opens. Those have nothing to go back to.
    fn at_a_tab(&self) -> bool {
        match &self.route {
            Route::Home(_) | Route::Search(_) => true,
            r => *r == Route::library(),
        }
    }
    fn phone_top(&mut self, ctx: &mut Context, a: Rect, shown: f32, bare: bool) {
        region(ctx, "top-bar", a, |ui| {
            ui.opacity = shown;
            ui.enabled = shown > 0.5;
            let w = a.width();
            let mut left = SIDE;
            if !self.at_a_tab() && !self.v.past.is_empty() {
                if icon(ui, "Back", sub(a, 6., 6., 40., 40.), Icon::ChevronLeft, tr("Back"), false) {
                    self.history_back()
                }
                left = 50.
            }
            let mut x = w - SIDE - 32.;
            self.me(ui, sub(a, x, 10., 32., 32.));
            if matches!(self.route, Route::Search(_)) {
                if bare {
                    self.dj_button(rect(-99., -99., 32., 32.))
                }
                let field = x - 12. - left;
                ui.in_rect("find", sub(a, left, 6., field, 40.), |ui| {
                    let usual = std::mem::replace(&mut ui.ctx.theme.control_height, 40.);
                    self.search_box(ui, field, tr("What do you want to play?"));
                    ui.ctx.theme.control_height = usual
                });
                return;
            }
            for (i, label, route) in [(Icon::Clock, "Recents", Route::Recents(0)), (Icon::Folder, "Local files", Route::Files)] {
                x -= 44.;
                if icon(ui, label, sub(a, x, 6., 40., 40.), i, tr(label), self.route == route) {
                    self.visit(route)
                }
            }
            if bare {
                self.dj_button(sub(a, x - 40., 8., 36., 36.))
            }
        })
    }
    fn phone_bars(&mut self, ctx: &mut Context, a: Rect, shown: f32) {
        let player_h = if a.height() < PLAYER + TABS { 52. } else { PLAYER };
        let player = sub(a, 0., 0., a.width(), player_h);
        let tabs = sub(a, 0., player_h, a.width(), a.height() - player_h);
        if css::spotify() {
            let song = self.audio.now_playing.clone();
            let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color))).lerp(Color::hex(0x181818), 0.35);
            region(ctx, "player", a, |ui| {
                ui.opacity = shown;
                ui.enabled = shown > 0.5;
                ui.painter().fill(player, 8., color);
                self.phone_player(ui, player);
                self.tabs(ui, tabs)
            })
        } else {
            let dense = Material { dark_range: (0.05, 0.2), ..ctx.theme.thick };
            Panel::new("player", a).padding(0.).corner(self.look.radius).material(dense).presence(shown).show(ctx, |ui| {
                ui.enabled = shown > 0.5;
                self.phone_player(ui, player);
                self.tabs(ui, tabs)
            })
        }
    }
    /// What plays, in one line. A press on it opens the big player.
    fn phone_player(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width();
        // The drag is registered first and the tap hit after it, the same
        // order the big player's cover uses: what registers later sits on
        // top, so a drag registered last swallows the tap that should
        // open the big player. A flick sideways changes song instead,
        // and a quick swipe up opens the player too.
        let drag_id = ui.make_id("expand").with("swipe");
        let drag = ui.interact(drag_id, sub(a, 0., 0., w - 100., a.height()), Sense::Drag);
        let mut st: ArtSwipe = ui.ctx.get(drag_id);
        if drag.pressed {
            if let Some(p) = drag.pointer {
                st = ArtSwipe { active: true, x: p.x, y: p.y, dx: 0., dy: 0., at: ui.ctx.time };
            }
        }
        if drag.held {
            if let Some(p) = drag.pointer {
                st.dx = p.x - st.x;
                st.dy = p.y - st.y;
            }
        }
        let swiped = st.active && st.dx.abs() > 24.;
        let mut open = false;
        if drag.released && st.active {
            let quick = ui.ctx.time - st.at < 0.45;
            if st.dx.abs() >= 64. && quick {
                self.skip(if st.dx < 0. { 1 } else { -1 });
            } else if quick && st.dy < -48. && st.dy.abs() >= st.dx.abs() {
                open = true;
            }
            st.active = false;
        }
        ui.ctx.set(drag_id, st);
        let (r, h) = hit(ui, "expand", sub(a, 0., 0., w - 100., a.height()), tr("Expand player"));
        ui.painter().fill(a, 8., Color::white(0.05 * h));
        self.now_cover(ui, sub(a, 9., 9., 42., 42.));
        let song = self.audio.now_playing.clone();
        let (title, by) = match &song {
            Some(t) if t.title.is_empty() => (tr("Untitled"), i18n::label(&t.artist_names)),
            Some(t) => (item_title(&t.uri, &t.title), i18n::label(&t.artist_names)),
            None => (tr("Nothing playing"), tr("Press play for Liked Songs")),
        };
        text(ui, sub(a, 62., 10., w - 62. - 104., 21.), title, 14.5, Weight::Semibold, WHITE);
        text(ui, sub(a, 62., 31., w - 62. - 104., 19.), by, 13., Weight::Regular, if css::spotify() { WHITE.fade(0.75) } else { MUTED });
        let busy = self.audio.audio_loading || self.v.pending_play.is_some();
        if play(ui, "play", sub(a, w - 96., 11., 38., 38.), self.audio.is_playing(), busy) {
            self.toggle()
        }
        if icon(ui, "next", sub(a, w - 50., 10., 40., 40.), if css::spotify() { Icon::SkipForward } else { Icon::Forward }, tr("Next"), false) {
            self.skip(1)
        }
        let done = (self.audio.position_ms as f32 / self.audio.duration_ms.max(1) as f32).clamp(0., 1.);
        let line = sub(a, 9., a.height() - 2., w - 18., 2.);
        ui.painter().fill(line, 1., Color::white(0.16));
        ui.painter().fill(sub(line, 0., 0., line.width() * done, 2.), 1., WHITE);
        if open || (r.clicked() && !swiped) {
            self.expand_player()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
    }
    fn tabs(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width() / 3.;
        let all = [
            (Icon::Home, "Home", Route::home(), matches!(self.route, Route::Home(_))),
            (Icon::Search, "Search", Route::Search(String::new()), matches!(self.route, Route::Search(_))),
            (Icon::Library, "Library", Route::library(), matches!(self.route, Route::Library(_))),
        ];
        for (n, (i, label, route, on)) in all.into_iter().enumerate() {
            let b = sub(a, n as f32 * w, 0., w, a.height());
            let (r, h) = hit(ui, label, b, tr(label));
            let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP);
            let color = muted_color().lerp(text_color(), h.max(t));
            let squeeze = a.height() < 50.;
            let (icon_y, icon_z, label_y, label_h) = if squeeze { (14., 20., 26., 14.) } else { (18., 23., 32., 15.) };
            ui.painter().icon(vec2(b.center().x, b.top() + icon_y), icon_z, i, color);
            center(ui, sub(b, 0., label_y, w, label_h), tr(label), 11., Weight::Medium, color);
            if !r.clicked() {
                continue;
            }
            // A second press on the search begins a new one.
            self.v.focus_search = on && i == Icon::Search;
            self.v.pane = Pane::None;
            if !self.v.focus_search {
                self.visit(route)
            }
        }
    }
    fn swipe_back(&mut self, ctx: &mut Context, edge: Rect) {
        if self.at_a_tab() || self.v.past.is_empty() {
            return;
        }
        let id = Id::new("swipe-back");
        let layer = ctx.layer(id, rust_glass::context::Order::Bar);
        let r = ctx.interact(id, edge, Rect::EVERYTHING, layer, Sense::Drag);
        if r.pressed {
            self.v.library_pull = 0.
        } else if r.held {
            self.v.library_pull += r.delta.x
        }
        if r.released && self.v.library_pull > SWIPE {
            self.history_back()
        }
    }
}


impl Desk {
    /// The floating three-tab pill of the wide layout on a phone,
    /// drawn like a liquid-glass tab bar: press it and slide across
    /// the tabs — the glass lens follows the finger on a spring, so
    /// it stretches with speed, rubber-bands at the ends and bounces
    /// into place when let go. Docked at the right edge, it shrinks
    /// after ten idle seconds into a slowly spinning disc. A plain
    /// tap works too.
    pub fn mobile_tabs(&mut self, ctx: &mut Context) {
        if !MOBILE || self.v.phone {
            return;
        }
        let s = ctx.safe;
        // Slides away under the keyboard and the big player instead
        // of vanishing in one frame.
        let id = Id::new("tab-pill");
        // Hysteresis: a settling keyboard inset must not flip the
        // pill up and down around one threshold.
        let kb = ctx.screen.bottom() - s.bottom();
        self.v.tab_want = if self.v.tab_want { kb <= 170. } else { kb <= 110. } && !self.v.expanded;
        let want = self.v.tab_want;
        let vis = ctx.animate_bool(id.with("show"), want, Tuning::SMOOTH);
        if vis < 0.01 && !want {
            return;
        }
        let under = mobile_under(s.width(), self.look.gap);
        let w = (s.width() - 32.).clamp(240., 340.).min((s.width() - 16.).max(120.));
        let h = 58.;
        let bottom = s.bottom() - under - 12.;
        let drop = (1. - vis) * 72.;
        let right = s.right() - 16.;
        let pill = Rect {
            min: vec2(right - w, bottom - h + drop),
            max: vec2(right, bottom + drop),
        };
        let layer = ctx.layer(id, rust_glass::context::Order::Bar);
        let mut ui = Ui::new(ctx, layer, id, pill);
        ui.opacity = vis;
        let now = ui.ctx.time;
        let dt = (now - self.v.tab_lens_at).clamp(0., 0.1) as f32;
        self.v.tab_lens_at = now;
        let r = ui.interact(id.with("hit"), pill, Sense::Drag);
        if r.pressed || r.held {
            self.v.tab_touch_at = now;
        }
        // After ten untouched seconds the pill melts into a disc in
        // the same corner; any touch grows it back.
        let idle = want && !self.extra.tab_disc_off && !r.held && now - self.v.tab_touch_at > 10.;
        let shrink_to = if idle { 1. } else { 0. };
        self.v.tab_shrink += (shrink_to - self.v.tab_shrink) * (1. - (-dt * 7.).exp());
        let e = self.v.tab_shrink;
        if (shrink_to - e).abs() > 0.002 || e > 0.98 {
            ui.ctx.request_repaint();
        }
        let es = e * e * (3. - 2. * e);
        let rect = Rect {
            min: vec2(pill.min.x + (pill.max.x - h - pill.min.x) * es, pill.min.y),
            max: pill.max,
        };
        let tabs: [(Icon, &str, Route); 3] = [
            (Icon::Home, "Home", Route::home()),
            (Icon::Search, "Search", Route::Search(String::new())),
            (Icon::Library, "Library", Route::library()),
        ];
        let active = tabs
            .iter()
            .position(|(_, _, rt)| match rt {
                Route::Home(_) => matches!(self.route, Route::Home(_)),
                Route::Search(_) => matches!(self.route, Route::Search(_)),
                Route::Library(_) => matches!(self.route, Route::Library(_)),
                _ => false,
            })
            .unwrap_or(0);
        let tw = pill.width() / 3.;
        let dragging = want && r.held && r.pointer.is_some() && e < 0.6;
        let (lo, hi) = (pill.left() + tw * 0.5, pill.right() - tw * 0.5);
        let (target, edge_over) = if dragging {
            let x = r.pointer.unwrap().x;
            let over = (lo - x).max(0.) + (x - hi).max(0.);
            let t = if x < lo {
                lo - (lo - x) * 0.35
            } else if x > hi {
                hi + (x - hi) * 0.35
            } else {
                x
            };
            (t, over)
        } else {
            (pill.left() + (active as f32 + 0.5) * tw, 0.)
        };
        if self.v.tab_lens_x == 0. {
            self.v.tab_lens_x = target;
        }
        // Spring: stiff under the finger, loose and underdamped when
        // free, so the lens bounces into its tab when let go.
        let (k, c) = if dragging { (230., 24.) } else { (110., 8.5) };
        let sdt = (dt * 0.5).min(0.03);
        for _ in 0..2 {
            let a = k * (target - self.v.tab_lens_x) - c * self.v.tab_lens_v;
            self.v.tab_lens_v += a * sdt;
            self.v.tab_lens_x += self.v.tab_lens_v * sdt;
        }
        if dragging {
            ui.ctx.request_repaint();
            ui.ctx.request_full_redraw();
        } else if self.v.tab_lens_v.abs() > 0.5 || (target - self.v.tab_lens_x).abs() > 0.05 {
            ui.ctx.request_repaint();
        }
        let lens_i = (((self.v.tab_lens_x - pill.left()) / tw).floor() as usize).min(2);
        let lens_a = (1. - e * 1.6).clamp(0., 1.);
        if css::spotify() {
            let mut p = ui.painter();
            p.fill(rect, Corner::Capsule, Color::hex(0x1b1b1b).alpha(0.96));
            p.stroke(rect, Corner::Capsule, 1., Color::white(0.10));
        } else {
            let m = ui.ctx.theme.thick;
            let mut g = Glass::new(rect, Corner::Capsule, m);
            if dragging {
                if let Some(pt) = r.pointer {
                    let pt = vec2(pt.x.clamp(rect.left(), rect.right()), pt.y.clamp(rect.top(), rect.bottom()));
                    g = g.glow(pt, 0.85);
                }
            }
            let _ = ui.ctx.prepare_glass(id, &mut g, true);
            ui.painter().glass(&g);
        }
        if lens_a > 0.01 {
            let mut lw = tw * 1.02 + (self.v.tab_lens_v.abs() * 0.045).min(tw * 0.3);
            if dragging {
                lw *= 1.22;
            }
            if edge_over > 0. {
                lw *= 1. - (edge_over / tw).min(1.) * 0.25;
            }
            let lens = Rect::from_center_size(
                vec2(self.v.tab_lens_x, pill.center().y),
                vec2(lw, pill.height() - 12.),
            );
            let (hi_c, lo_c) = if css::spotify() { (0.27, 0.15) } else { (0.34, 0.18) };
            ui.painter().shadow(lens, Corner::Capsule, 10., Color::black(0.28 * lens_a));
            ui.painter().gradient(lens, Corner::Capsule, Color::white(hi_c * lens_a), Color::white(lo_c * lens_a), vec2(0., 1.));
            ui.painter().stroke(lens, Corner::Capsule, 1., Color::white(0.30 * lens_a));
            ui.painter().gradient(
                sub(lens, 12., 2., (lens.width() - 24.).max(4.), 7.),
                Corner::Capsule,
                Color::white(0.35 * lens_a),
                Color::white(0.),
                vec2(0., 1.),
            );
        }
        let icon_a = (1. - e * 1.5).clamp(0., 1.);
        if icon_a > 0.01 {
            for (n, (icon, label, _)) in tabs.iter().enumerate() {
                let cx = pill.left() + (n as f32 + 0.5) * tw;
                let on = n == active || (dragging && n == lens_i);
                let c = (if on { text_color() } else { muted_color() }).alpha(icon_a);
                ui.painter().icon(vec2(cx, pill.center().y - 9.), if on { 21.5 } else { 19.5 }, *icon, c);
                let cell = sub(pill, n as f32 * tw, 0., tw, pill.height());
                center(
                    &mut ui,
                    sub(cell, 0., pill.height() * 0.5 + 3., tw, 15.),
                    tr(label),
                    10.,
                    Weight::Medium,
                    c,
                );
            }
        }
        if e > 0.45 {
            // The disc: three arcs turning slowly, waveform bars in
            // the middle.
            let da = ((e - 0.45) / 0.55).clamp(0., 1.);
            let c = rect.center();
            let a0 = now as f32 * 0.9;
            for i in 0..3 {
                let start = a0 + i as f32 * std::f32::consts::TAU / 3.;
                ui.painter().arc(c, 19., 2.6, start, 1.45, Color::white(0.6 * da), Color::white(0.12 * da));
            }
            for (i, f) in [0.45f32, 0.8, 1.1, 0.8, 0.45].iter().enumerate() {
                let pulse = 1. + 0.16 * ((now * 3.2 + i as f64 * 0.9).sin()) as f32;
                let bx = c.x + (i as f32 - 2.) * 5.5;
                ui.painter().fill(Rect::from_center_size(vec2(bx, c.y), vec2(2.6, 15. * f * pulse)), Corner::Capsule, accent_color().alpha(da));
            }
        }
        if r.released && want && vis > 0.5 && e < 0.5 {
            // The pointer may already be gone on the release frame; the
            // lens centre is where the finger last showed itself.
            let px = r.pointer.map_or(self.v.tab_lens_x, |pt| pt.x);
            let idx = (((px - pill.left()) / tw).floor() as i32).clamp(0, 2) as usize;
            // A second press on the search begins a new one.
            self.v.focus_search = idx == active && idx == 1;
            self.v.pane = Pane::None;
            if !self.v.focus_search {
                let route = tabs[idx].2.clone();
                self.visit(route);
            }
        }
    }

}
