//! The big player, and what the inspector says about the song and the devices.
use super::*;
use changes::Change;
use menus::Menu;
use std::sync::atomic::Ordering;
/// Height of the title and controls next to the big cover.
const DECK: f32 = 256.;
/// One falling snowflake: a soft dot (0), a drawn six-arm
/// snowflake (1) or a four-point sparkle (2).
struct Flake {
    x: f32,
    y: f32,
    r: f32,
    vy: f32,
    speed: f32,
    sway: f32,
    phase: f32,
    alpha: f32,
    kind: u8,
    rot: f32,
    spin: f32,
    tint: Color,
}

fn f_phase_pick(c: Color) -> f32 {
    (c.to_array()[0] * 61.7 + c.to_array()[1] * 37.3 + c.to_array()[2] * 17.9).fract().abs()
}

fn rand01(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*seed >> 8) as f32 / 16_777_216.
}

#[derive(Default)]
pub struct Stage {
    /// 1 shows the lyrics next to the cover.
    pub mode: usize,
    /// Direction the listener skipped in, until the next track arrives.
    requested: i8,
    /// Smoothed bounce amount for the cover, 0..1.
    bounce_v: f32,
    /// Decaying peaks the raw tap levels are normalized against.
    bounce_peak_full: f32,
    bounce_peak_bass: f32,
    /// Slow average of the normalized full level; beats rise above it.
    bounce_avg: f32,
    /// Decaying pulse fired by each detected onset.
    bounce_pulse: f32,
    bounce_prev: f32,
    /// Last envelope update and last detected beat, in context time.
    bounce_at: f64,
    bounce_beat_at: f64,
    /// Falling snow (bounce modes only): the flakes, settled piles by
    /// surface id, and the surfaces rebuilt every frame.
    snow: Vec<Flake>,
    piles: Vec<f32>,
    pub(crate) surfaces: Vec<(usize, Rect)>,
    snow_at: f64,
    spawn_acc: f32,
    seed: u32,
    /// Snow bank along the bottom edge, one height per column.
    bank: Vec<f32>,
    /// When the current snow generation began; it resets every
    /// five minutes so the pileup starts fresh.
    snow_started_at: f64,
    /// Real spectrum driving the background wave bars.
    wave_spec: Option<rustify_player::Spectrum>,
    wave_levels: Vec<f32>,
    wave_at: f64,
    /// Long-press timing on the wave palette button (direction).
    wave_press_at: f64,
    wave_press_fired: bool,
}
/// Name of a cover-bounce mode (see `Extras::bounce`), for the tool button
/// tooltip and the toast shown when cycling.
/// Label of a playback-speed percent, for the tempo chip and its toast.
fn speed_label(pct: u16) -> &'static str {
    match pct {
        50 => "0.5×",
        75 => "0.75×",
        125 => "1.25×",
        150 => "1.5×",
        200 => "2×",
        _ => "1×",
    }
}

fn bounce_name(mode: u8) -> &'static str {
    match mode {
        1 => "Bounce: Music",
        2 => "Bounce: Bass",
        3 => "Bounce: Beat",
        4 => "Bounce: All",
        _ => "Bounce: Off",
    }
}

fn wave_dir_name(mode: u8) -> &'static str {
    match mode {
        1 => "Wave: Bottom",
        2 => "Wave: Left",
        3 => "Wave: Right",
        _ => "Wave: Auto",
    }
}

fn wave_mode_name(mode: u8) -> &'static str {
    match mode {
        1 => "Cover palette",
        2 => "Accent",
        _ => "Rainbow",
    }
}

pub(crate) fn phase(time: f64, start: f64, duration: f64) -> f32 {
    let x = ((time - start) / duration).clamp(0., 1.) as f32;
    1. - (1. - x).powi(3) * (1. + 3. * x)
}
fn device_icon(kind: connect::DeviceKind) -> Icon {
    use connect::DeviceKind as K;
    match kind {
        K::Computer | K::Chromebook | K::Observer => Icon::Desktop,
        K::Phone | K::Tablet | K::Smartwatch => Icon::Smartphone,
        K::Tv | K::CastVideo | K::CastAudio | K::Stb => Icon::Cast,
        K::Speaker | K::Avr | K::AudioDongle | K::HomeThing => Icon::Volume,
        K::GameConsole => Icon::Grid,
        K::Automobile | K::CarThing => Icon::PointerArrow,
        _ => Icon::Devices,
    }
}
fn draw_connect_active(
    ui: &mut Ui,
    card: Rect,
    dev: &connect::DeviceView,
    alpha: f32,
    dy: f32,
) {
    if alpha <= 0.002 {
        return;
    }
    let old = ui.opacity;
    ui.opacity = old * alpha;
    ui.painter().icon(
        vec2(card.left() + 34., card.center().y + dy),
        34.,
        device_icon(dev.kind),
        accent_color(),
    );
    let tx = card.left() + 68.;
    let tw = (card.right() - tx - 16.).max(60.);
    text(
        ui,
        rect(tx, card.top() + 16. + dy, tw, 24.),
        &ellipsize(&dev.name, 30),
        18.,
        Weight::Bold,
        accent_color(),
    );
    text(
        ui,
        rect(tx, card.top() + 41. + dy, tw, 20.),
        &ellipsize(&dev.subtitle(), 42),
        13.,
        Weight::Medium,
        accent_color().lerp(MUTED, 0.45),
    );
    ui.opacity = old;
}
/// Where a horizontal drag on the artwork lands: about 120 ms of song per
/// point travelled, clamped to the track.
fn scrub_target(position_ms: u64, duration_ms: u64, dx: f32) -> u64 {
    let target = position_ms as i64 + (dx * 120.) as i64;
    target.clamp(0, duration_ms as i64).max(0) as u64
}

impl Desk {
    pub fn skip(&mut self, step: i8) {
        self.v.stage.requested = step;
        if let Some(id) = self.remote_target().map(str::to_owned) {
            self.v.remote_ab.clear();
            self.connect.skip(&id, step);
        } else if step < 0 {
            self.player.previous()
        } else {
            self.player.next()
        }
    }
    pub fn show_mode(&mut self, mode: usize) {
        self.v.stage.mode = mode;
        if self.v.pane == Pane::Lyrics {
            self.v.pane = Pane::None
        }
    }
    pub fn track_transition(&mut self, ctx: &Context, next: &PlayerState) {
        if let Some(media) = &self.media {
            let step = media.direction.swap(0, Ordering::Relaxed);
            if step != 0 {
                self.v.stage.requested = step
            }
        }
        if self.audio.now_playing.as_ref().map(|t| &t.uri)
            != next.now_playing.as_ref().map(|t| &t.uri)
        {
            let sign = if self.v.stage.requested < 0 { -1. } else { 1. };
            self.v.stage.requested = 0;
            self.v.bar_old = self.audio.now_playing.clone();
            self.v.bar_sign = sign;
            self.v.bar_since = ctx.time;
            self.v.seek = None
        } else if self.audio.position_ms > 2000 && next.position_ms < 500 {
            self.v.stage.requested = 0
        }
    }
    pub fn devices(&mut self, ui: &mut Ui) {
        let a = row(ui, 54.);
        surface(ui, a, 16., 0.);
        ui.painter().icon(
            vec2(a.left() + 25., a.center().y),
            23.,
            Icon::Devices,
            accent_color(),
        );
        text(
            ui,
            sub(a, 47., 0., a.width() - 96., 54.),
            tr(THIS_DEVICE),
            16.,
            Weight::Bold,
            WHITE,
        );
        if icon(
            ui,
            "refresh-outputs",
            sub(a, a.width() - 45., 8., 38., 38.),
            Icon::Repeat,
            tr("Refresh outputs"),
            false,
        ) {
            self.v.outputs = None;
            self.jobs.outputs()
        }
        let Some(devices) = &self.v.outputs else {
            spinner(ui, ui.available().center(), 1.);
            return;
        };
        if self
            .extra
            .output
            .as_ref()
            .is_some_and(|id| !devices.iter().any(|(d, _)| d == id))
        {
            para(ui, tr("Output unavailable. Choose a connected device."))
        }
        let mut change = None;
        ScrollArea::new()
            .id("outputs")
            .fade(6., 20.)
            .show(ui, |ui| {
                for (id, name) in std::iter::once((None, tr("System default")))
                    .chain(devices.iter().map(|(d, name)| (Some(d), name.as_str())))
                {
                    let b = row(ui, 54.);
                    let on = self.extra.output.as_ref() == id;
                    let (r, h) = hit(ui, id, b, name);
                    ui.painter()
                        .fill(b, 14., Color::white(if on { 0.12 } else { 0.07 * h }));
                    text(
                        ui,
                        sub(b, 11., 0., b.width() - 50., 54.),
                        name,
                        14.,
                        Weight::Semibold,
                        if on { accent_color() } else { WHITE },
                    );
                    if on {
                        ui.painter().icon(
                            vec2(b.right() - 21., b.center().y),
                            20.,
                            Icon::Check,
                            accent_color(),
                        )
                    }
                    if r.hovered {
                        tooltip(ui.ctx, r.id, b, name)
                    }
                    if r.clicked() && !on {
                        change = Some(id.cloned());
                    }
                }
            });
        if let Some(output) = change {
            self.extra.switch_eq_output(output);
            self.v.eq = Default::default();
            self.player.equalizer().configure(self.extra.eq_config());
            self.player
                .send(PlayerCommand::SetOutput(self.extra.output.clone()));
            self.save();
        }
    }
    pub fn connect_pane(&mut self, ui: &mut Ui) {
        let snap = self.v.connect.clone();
        if self.extra.no_connect || !snap.enabled {
            if state(ui, Icon::Devices, tr("Connect is off"), tr("Plays here, controlled from anywhere"), Some((tr("Turn on Connect"), Icon::Devices))) {
                self.extra.no_connect = false;
                self.connect.enable(true);
                self.save();
            }
            return;
        }
        let Some(cluster) = snap.cluster.clone() else {
            let a = row(ui, 170.);
            spinner(ui, a.center(), 1.);
            center(
                ui,
                sub(a, 0., 96., a.width(), 24.),
                if snap.status.is_empty() {
                    tr("Connecting…")
                } else {
                    tr(&snap.status)
                },
                14.,
                Weight::Medium,
                MUTED,
            );
            let b = row(ui, 42.);
            if !snap.connected
                && pill(
                    ui,
                    "connect-retry",
                    Rect::from_center_size(b.center(), vec2(126., 36.)),
                    tr("Try again"),
                    Some(Icon::Repeat),
                    false,
                )
            {
                self.connect.refresh();
            }
            return;
        };
        let connected = snap.connected;
        let local_id = snap.local_id.clone();
        let active = cluster
            .active()
            .cloned()
            .or_else(|| cluster.device(&local_id).cloned())
            .or_else(|| {
                Some(connect::DeviceView {
                    id: local_id.clone(),
                    name: "Rustify".into(),
                    kind: connect::DeviceKind::Computer,
                    is_self: true,
                    can_play: true,
                    ..Default::default()
                })
            });
        let active_id = active.as_ref().map(|d| d.id.as_str()).unwrap_or_default();
        if self
            .v
            .connect_active
            .as_ref()
            .map(|d| d.id.as_str())
            != Some(active_id)
        {
            self.v.connect_prev_active = self.v.connect_active.take();
            if self.v.connect_prev_active.is_some() {
                self.v.connect_switch_at = ui.ctx.time;
            }
            self.v.connect_active = active.clone();
        } else {
            self.v.connect_active = active.clone();
        }
        let swap = phase(ui.ctx.time, self.v.connect_switch_at, 0.36);
        if swap < 1. {
            ui.ctx.request_repaint();
        }
        let prev_active = if swap < 1. {
            self.v.connect_prev_active.clone()
        } else {
            self.v.connect_prev_active = None;
            None
        };
        let body = ui.available();
        let footer_h = 32.;
        let footer_bottom = 6.;
        let content_h = (body.height() - footer_h - footer_bottom).max(120.);
        let mut transfer: Option<(String, String, bool)> = None;
        let mut open_help = false;
        let content_rect = ui.allocate(vec2(body.width(), content_h));
        ui.in_rect("connect-body", content_rect, |ui| {
            ScrollArea::new()
                .id("connect-scroll")
                .height(content_h)
                .fade(6., 18.)
                .show(ui, |ui| {
                    ui.spacing = 8.;
                    if !connected {
                        let b = row(ui, 30.);
                        surface(ui, b, 12., 0.12);
                        spinner(ui, vec2(b.left() + 19., b.center().y), 0.9);
                        text(
                            ui,
                            sub(b, 40., 0., b.width() - 48., 30.),
                            if snap.status.is_empty() {
                                tr("Reconnecting to Connect…")
                            } else {
                                tr(&snap.status)
                            },
                            12.5,
                            Weight::Medium,
                            MUTED,
                        );
                    }
                    if let Some(dev) = &active {
                        let card = row(ui, 78.);
                        surface(ui, card, 20., 0.18);
                        ui.painter().fill(card, 20., accent_color().fade(0.10));
                        ui.painter().stroke(card, 20., 1., accent_color().fade(0.36));
                        if let Some(prev) = &prev_active {
                            if swap < 1. {
                                draw_connect_active(ui, card, prev, 1. - swap, -4. * swap);
                            }
                        }
                        draw_connect_active(ui, card, dev, swap, (1. - swap) * 6.);
                    }
                    let others: Vec<connect::DeviceView> = cluster
                        .devices
                        .iter()
                        .filter(|d| active.as_ref().is_none_or(|a| a.id != d.id))
                        .cloned()
                        .collect();
                    if !others.is_empty() {
                        ui.space(4.);
                        let h = row(ui, 24.);
                        text(
                            ui,
                            sub(h, 4., 0., h.width() - 8., 24.),
                            tr("DEVICES"),
                            11.5,
                            Weight::Bold,
                            FAINT,
                        );
                        for dev in others {
                            let b = row(ui, 58.);
                            let pending = self
                                .v
                                .connect_pending
                                .as_ref()
                                .is_some_and(|(id, _)| id == &dev.id);
                            let available =
                                connected && dev.can_play && !dev.is_offline && dev.can_transfer;
                            let anim_id = ui.make_id(("connect-row", &dev.id));
                            let sel = ui
                                .ctx
                                .animate_bool(
                                    anim_id.with("sel"),
                                    pending,
                                    Tuning::new(0.34, 0.88),
                                )
                                .clamp(0., 1.);
                            let spin = ui
                                .ctx
                                .animate_bool(anim_id.with("spin"), pending, Tuning::SMOOTH)
                                .clamp(0., 1.);
                            let (r, h) =
                                hit(ui, ("connect-device", &dev.id), b, &dev.name);
                            let hv = if available { h } else { h * 0.35 };
                            ui.painter().fill(
                                b,
                                15.,
                                Color::white(0.075 * hv).lerp(accent_color().fade(0.19), sel),
                            );
                            if hv > 0.1 || sel > 0.01 {
                                ui.painter().stroke(
                                    b,
                                    15.,
                                    1.,
                                    Color::white(0.08 * hv).lerp(accent_color().fade(0.42), sel),
                                );
                            }
                            let base_icon = if dev.is_offline {
                                FAINT
                            } else {
                                muted_color().lerp(WHITE, hv)
                            };
                            ui.painter().icon(
                                vec2(b.left() + 33., b.center().y),
                                28.,
                                device_icon(dev.kind),
                                base_icon.lerp(accent_color(), sel),
                            );
                            text(
                                ui,
                                sub(b, 64., 5., b.width() - 120., 24.),
                                &dev.name,
                                15.5,
                                Weight::Semibold,
                                (if dev.is_offline { MUTED } else { WHITE }).lerp(accent_color(), sel),
                            );
                            text(
                                ui,
                                sub(b, 64., 29., b.width() - 120., 20.),
                                &dev.subtitle(),
                                12.5,
                                Weight::Regular,
                                muted_color().lerp(accent_color(), sel * 0.75),
                            );
                            if spin > 0.01 {
                                spinner(ui, vec2(b.right() - 28., b.center().y), 0.9 * spin);
                            }
                            if spin < 0.99 {
                                let old = ui.opacity;
                                ui.opacity = old * (1. - spin);
                                if dev.is_offline {
                                    center(
                                        ui,
                                        sub(b, b.width() - 86., 0., 74., 58.),
                                        tr("Offline"),
                                        12.,
                                        Weight::Medium,
                                        FAINT,
                                    );
                                } else if available && hv > 0.05 {
                                    ui.painter().icon(
                                        vec2(b.right() - 22., b.center().y),
                                        16.,
                                        Icon::ChevronRight,
                                        muted_color().lerp(WHITE, hv),
                                    );
                                }
                                ui.opacity = old;
                            }
                            if r.clicked() && !pending {
                                if !connected {
                                    ui.ctx.toast(Some(Icon::Warning), tr("Spotify Connect is offline."));
                                } else if dev.is_offline || !available {
                                    ui.ctx.toast(
                                        Some(Icon::Info),
                                        tr("This device can't receive playback."),
                                    );
                                } else if cluster.active_device_id.is_empty() {
                                    ui.ctx.toast(
                                        Some(Icon::Info),
                                        tr("There is no active playback to transfer."),
                                    );
                                } else {
                                    let paused = if cluster.active_device_id == local_id {
                                        self.local.paused || !self.local.is_playing()
                                    } else {
                                        cluster.player.is_paused
                                            || !cluster.player.is_active_playing()
                                    };
                                    transfer = Some((
                                        cluster.active_device_id.clone(),
                                        dev.id.clone(),
                                        paused,
                                    ));
                                }
                            }
                        }
                    }
                });
        });
        let f = rect(
            body.left(),
            body.bottom() - footer_bottom - footer_h,
            body.width(),
            footer_h,
        );
        let (r, h) = hit(ui, "connect-help", f, tr("Don't see your device?"));
        let c = muted_color().lerp(WHITE, h);
        text(
            ui,
            sub(f, 4., 0., f.width() - 34., footer_h),
            tr("Don't see your device?"),
            13.,
            Weight::Medium,
            c,
        );
        ui.painter().icon(
            vec2(f.right() - 13., f.center().y),
            16.,
            Icon::Link,
            c,
        );
        if r.clicked() {
            open_help = true;
        }
        if open_help {
            ui.ctx
                .host_commands
                .push(rust_glass::context::HostCommand::OpenUrl(
                    "https://support.spotify.com/us/article/spotify-connect/".into(),
                ));
        }
        if let Some((from, to, paused)) = transfer {
            self.connect_transfer(ui.ctx, &from, &to, paused);
        }
    }
    /// The big player: cover with its title and controls right beside it. Mode 1 adds the lyrics.
    pub fn stage(&mut self, ctx: &mut Context, area: Rect, t: f32) {
        let playing = self.audio.now_playing.clone();
        let words = self.v.stage.mode == 1 && playing.is_some();
        region(ctx, "stage", area.translate(vec2(0., 12. * (1. - t))), |ui| {
            ui.opacity = t;
            let a = ui.available();
            if icon(ui, "down", sub(a, 0., 0., 40., 40.), Icon::ChevronDown, tr("Close player"), false) {
                self.v.expanded = false;
                self.v.fullscreen = false
            }
            let (label, uri) = (self.audio.context_label.clone(), self.audio.context_uri.clone());
            if !label.is_empty() && link_text_ex(ui, "from", sub(a, 48., 0., a.width() - 96., 40.), &self.source_line(), 14., Weight::Medium, MUTED).0 && !uri.is_empty() {
                self.v.expanded = false;
                self.open(ui.ctx, &uri)
            }
            let b = Rect { min: a.min + vec2(0., 52.), max: a.max - vec2(0., 12.) };
            let (w, h) = (b.width(), b.height());
            let gap = if w < 760. { 28. } else { 48. };
            if words && w < 560. {
                // No room for both: the words take the place of the cover.
                let deck = w.min(480.);
                self.deck(ui, sub(b, (w - deck) * 0.5, h - DECK, deck, DECK));
                if let Some(t) = &playing {
                    self.verse(ui, sub(b, 0., 0., w, h - DECK - 16.), t, self.audio.position_ms, false, false)
                }
            } else if words || w < 560. {
                let col = if words { (w * 0.36).clamp(256., 400.) } else { w };
                let z = col.min(h - DECK - 24.).max(80.);
                let top = (h - z - 24. - DECK) * 0.5;
                self.stage_art(ui, sub(b, if words { 0. } else { (col - z) * 0.5 }, top, z, z));
                self.deck(ui, sub(b, 0., top + z + 16., col, DECK));
                if let (Some(t), true) = (&playing, words) {
                    self.verse(ui, sub(b, col + gap, 0., w - col - gap, h), t, self.audio.position_ms, w >= 760., false)
                }
            } else {
                let z = (w * 0.46).min(h - 24.).min(if h < w { 760. } else { 640. });
                let deck = (w - z - gap).min(if h < w { 560. } else { 440. });
                let x = (w - z - gap - deck) * 0.5;
                self.stage_art(ui, sub(b, x, (h - z) * 0.5, z, z));
                // Most titles take one of the two lines, so the middle of the deck lies lower.
                self.deck(ui, sub(b, x + z + gap, (h - DECK) * 0.5 - 16., deck, DECK))
            }
        });
    }
    /// The Canvas of the current track when it has one and it is wanted, otherwise its cover.
    pub fn now_art(&mut self, ui: &mut Ui, a: Rect) {
        let video = self.extra.canvas && !self.movie.frames.is_empty() && self.audio.now_playing.as_ref().is_some_and(|t| t.uri == self.movie.uri);
        if video {
            let clip = Rect::from_center_size(a.center(), vec2(a.height() * worker::VW as f32 / worker::VH as f32, a.height()));
            ui.painter().shadow(clip, 30., 25., Color::black(0.48));
            self.movie.draw(ui, clip, self.audio.is_playing())
        } else {
            self.now_cover(ui, a)
        }
    }
    /// How strongly the cover bounces right now, 0..1, following the
    /// mode the listener picked (off, music, bass, beat or all of them).
    /// Levels come from the equalizer tap after the EQ, before volume;
    /// a peak-normalized envelope makes quiet and loud songs bounce
    /// alike, and onsets over the slow average fire the beat pulse.
    pub(crate) fn bounce_amount(&mut self, ctx: &mut Context) -> f32 {
        let mode = self.extra.bounce;
        let raw = if mode != 0 && self.audio.is_playing() && !ctx.theme.reduce_motion {
            Some(self.player.equalizer().tap_levels())
        } else {
            None
        };
        let st = &mut self.v.stage;
        let dt = (ctx.time - st.bounce_at).clamp(0.0, 0.1) as f32;
        st.bounce_at = ctx.time;
        let Some((full_raw, bass_raw)) = raw else {
            st.bounce_pulse *= (-dt * 6.0).exp();
            st.bounce_v *= (-dt * 10.0).exp();
            if st.bounce_v < 0.002 {
                st.bounce_v = 0.;
            }
            return st.bounce_v;
        };
        let decay = (-dt * 0.7).exp();
        st.bounce_peak_full = (st.bounce_peak_full * decay).max(full_raw).max(0.02);
        st.bounce_peak_bass = (st.bounce_peak_bass * decay).max(bass_raw).max(0.02);
        let full = (full_raw / st.bounce_peak_full).clamp(0., 1.);
        let bass = (bass_raw / st.bounce_peak_bass).clamp(0., 1.);
        st.bounce_avg += (full - st.bounce_avg) * (1. - (-dt * 2.0).exp());
        if full > st.bounce_avg * 1.3 + 0.05
            && full > st.bounce_prev
            && ctx.time - st.bounce_beat_at > 0.09
        {
            st.bounce_pulse = 1.;
            st.bounce_beat_at = ctx.time;
        }
        st.bounce_prev = full;
        st.bounce_pulse *= (-dt * 5.0).exp();
        let target = match mode {
            1 => full,
            2 => bass,
            3 => st.bounce_pulse * (0.35 + 0.65 * bass),
            _ => (0.45 * full + 0.35 * bass + 0.5 * st.bounce_pulse).clamp(0., 1.),
        };
        let k = 1. - (-dt * if target > st.bounce_v { 24. } else { 8. }).exp();
        st.bounce_v += (target - st.bounce_v) * k;
        if st.bounce_v > 0.003 || st.bounce_pulse > 0.003 {
            ctx.request_repaint();
        }
        st.bounce_v
    }

    /// The artwork of the big player. A tap plays or pauses; a quick flick
    /// left or right changes song; a quick flick up goes to the next song
    /// and a quick flick down to the previous one, like swiping through a
    /// feed; a slower sideways drag scrubs, with the landing time shown on
    /// the cover while it travels; a long drag down closes the player,
    /// like the chevron above it. When the bounce tool is on, the cover
    /// also breathes with the music around its center.
    fn stage_art(&mut self, ui: &mut Ui, a: Rect) {
        let drag_id = ui.make_id("art").with("swipe");
        let drag = ui.interact(drag_id, a, Sense::Drag);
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
            if st.active && (st.dx.abs() > 4. || st.dy.abs() > 4.) {
                ui.ctx.request_repaint();
            }
        }
        // Where the cover is drawn: following the finger on a drag
        // (mostly vertically) and breathing with the bounce around its
        // center. The hit rect above stays unmoved.
        let bounce = self.bounce_amount(ui.ctx);
        let follow = if st.active {
            vec2(
                (st.dx * 0.22).clamp(-a.width() * 0.3, a.width() * 0.3),
                (st.dy * 0.6).clamp(-a.height() * 0.45, a.height() * 0.45),
            )
        } else {
            vec2(0., 0.)
        };
        // Mostly sideways growth, so the cover never reaches the words.
        let art = Rect::from_center_size(
            a.center() + follow,
            vec2(a.width() * (1. + bounce * 0.07), a.height() * (1. + bounce * 0.035)),
        );
        self.v.stage.surfaces.push((0, art));
        if bounce > 0.01 {
            // Cinematic lift: a shadow that spreads and sinks as the
            // cover jumps, deepening the fall, plus a swept highlight.
            let mut p = ui.painter();
            let drop = Rect::from_center_size(
                art.center() + vec2(0., art.height() * 0.36 + bounce * 12.),
                vec2(art.width() * 0.94, art.height() * 0.14),
            );
            p.fill(drop, Corner::Capsule, Color::black(0.30 * bounce));
            p.shadow(art, 22., 16. + bounce * 24., Color::black(0.22 + 0.28 * bounce));
        }
        self.now_art(ui, art);
        if bounce > 0.01 {
            let mut p = ui.painter();
            p.gradient(
                sub(art, 0., 0., art.width(), art.height() * 0.20),
                18.,
                Color::white(0.15 * bounce),
                Color::white(0.),
                vec2(0., 1.),
            );
        }
        if drag.held && st.active && st.dx.abs() > 26. && st.dx.abs() >= st.dy.abs() {
            let target = scrub_target(self.audio.position_ms, self.audio.duration_ms, st.dx);
            let label = format_ms(target);
            let w = ui.ctx.measure(&label, 16., Weight::Semibold).x + 48.;
            let chip = Rect::from_center_size(a.center(), vec2(w, 38.));
            let mut p = ui.painter();
            p.fill(chip, Corner::Capsule, Color::black(0.55));
            p.icon(
                vec2(chip.left() + 17., chip.center().y),
                16.,
                if st.dx > 0. { Icon::SkipForward } else { Icon::SkipBack },
                WHITE,
            );
            center(ui, sub(chip, 26., 0., w - 26., 38.), &label, 16., Weight::Semibold, WHITE);
        }
        let swiped = st.active && (st.dx.abs() > 26. || st.dy.abs() > 26.);
        if drag.released && st.active {
            let quick = ui.ctx.time - st.at < 0.45;
            if quick && st.dy.abs() > 110. && st.dy.abs() >= st.dx.abs() {
                // A quick swipe up is the next song and a quick swipe
                // down the previous one, like swiping through a feed.
                self.skip(if st.dy < 0. { 1 } else { -1 });
            } else if quick && st.dx.abs() >= 110. {
                self.skip(if st.dx < 0. { 1 } else { -1 });
            } else if st.dy > a.height() * 0.35 {
                // A long, slower drag down still closes the player.
                self.v.expanded = false;
                self.v.fullscreen = false;
            } else if st.dx.abs() > 26. {
                self.seek_active(scrub_target(self.audio.position_ms, self.audio.duration_ms, st.dx));
            }
            st.active = false;
        }
        ui.ctx.set(drag_id, st);
        let r = hit(ui, "art", a, if self.audio.is_playing() { tr("Pause") } else { tr("Play") }).0;
        if r.clicked() && !swiped {
            self.toggle()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
    }
    /// The music wave as a secondary background: painted into the
    /// background layer under the whole interface, after the
    /// backdrop, so panels float over it while it tints whatever
    /// shows behind them. Bars are driven by the real spectrum
    /// (bass lifts its end, treble the other, the beat pulse kicks
    /// the bass side) and run long, from the bottom edge up toward
    /// the top or in from a side edge. A halo pass under the bars
    /// is blurred into a glow while the bars themselves stay
    /// crisp; a flowing coloured strip runs along the wave's edge
    /// and brightens with the beat. Orientation: bottom, left or
    /// right (auto follows the aspect); vertical spans keep inside
    /// the safe area, clear of notch and island.
    pub(crate) fn wave_back(&mut self, ctx: &mut Context) {
        if self.extra.bounce == 0 || ctx.theme.reduce_motion || self.audio.now_playing.is_none() {
            return;
        }
        self.bounce_amount(ctx);
        let now = ctx.time;
        let t = now as f32;
        let bands = 64usize;
        let dt = (now - self.v.stage.wave_at).clamp(0., 0.1) as f32;
        self.v.stage.wave_at = now;
        if self.v.stage.wave_levels.len() != bands {
            self.v.stage.wave_levels = vec![0.; bands];
        }
        if self.v.stage.wave_spec.is_none() {
            self.v.stage.wave_spec = Some(rustify_player::Spectrum::default());
        }
        let mut edges = Vec::with_capacity(bands + 1);
        for i in 0..=bands {
            edges.push(28f32 * (17_000f32 / 28f32).powf(i as f32 / bands as f32));
        }
        {
            let spec = self.v.stage.wave_spec.as_mut().unwrap();
            spec.read(self.player.equalizer(), &edges, &mut self.v.stage.wave_levels);
        }
        if !self.audio.is_playing() {
            let d = (-dt * 2.5).exp();
            for l in &mut self.v.stage.wave_levels {
                *l *= d;
            }
        }
        let pulse = self.v.stage.bounce_pulse;
        let cover = self.cover_color(self.audio.now_playing.as_ref().map(|s| (&s.art, s.color)));
        let a = ctx.screen;
        let safe = ctx.safe;
        let edge = match self.extra.wave_dir {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => {
                if a.width() >= a.height() { 1 } else { 0 }
            }
        };
        let lvl_at = |f: f32| {
            let pos = f * (bands - 1) as f32;
            let lo = pos.floor() as usize;
            let frac = pos - lo as f32;
            let levels = &self.v.stage.wave_levels;
            levels[lo] * (1. - frac) + levels[(lo + 1).min(bands - 1)] * frac
        };
        let colors = |f: f32, belly: f32| -> (Color, Color) {
            match self.extra.wave_color {
                1 => (
                    cover.lerp(Color::white(1.), 0.15 + 0.3 * belly).alpha(0.95),
                    cover.fade(0.22),
                ),
                2 => {
                    let ac = accent_color();
                    (ac.lerp(Color::white(1.), 0.1 + 0.25 * belly).alpha(0.95), ac.fade(0.22))
                }
                _ => {
                    let c = Color::from_hsv(((f * 300. + t * 22.) % 360.) / 360., 0.82, 1.);
                    (c.alpha(0.95), c.fade(0.22))
                }
            }
        };
        let glow = 0.72 + 0.28 * pulse;
        let bw = 6.;
        let gap = 4.;
        let mut p = ctx.background();
        if edge == 0 {
            // The bars run the whole screen, top to bottom, on every
            // phone from the first SE to the tallest Pro Max alike:
            // the length is the safe height itself, never a fixed cap.
            let max_h = (a.bottom() - safe.top()).max(60.);
            let band = Rect { min: vec2(a.left(), safe.top()), max: a.max };
            p.gradient(band, 0., Color::black(0.), Color::black(0.14), vec2(0., 1.));
            let n = ((a.width() + gap) / (bw + gap)).floor().max(8.) as usize;
            let total = n as f32 * bw + (n as f32 - 1.) * gap;
            let x0 = a.center().x - total * 0.5;
            let mut bars: Vec<(f32, f32, Color, Color)> = Vec::with_capacity(n);
            for i in 0..n {
                let f = i as f32 / n.max(1) as f32;
                let belly = 0.7 + 0.3 * (f * std::f32::consts::PI).sin();
                let lvl = lvl_at(f);
                let mut h = max_h * lvl.powf(1.35);
                h += pulse * max_h * 0.3 * (-f * 3.5).exp();
                h *= belly;
                let (tip, base) = colors(f, belly);
                bars.push((x0 + i as f32 * (bw + gap), h.max(2.), tip, base));
            }
            for &(x, h, tip, base) in &bars {
                p.gradient(
                    Rect { min: vec2(x - 5., a.bottom() - h - 6.), max: vec2(x + bw + 5., a.bottom()) },
                    Corner::Capsule,
                    tip.alpha(0.16 * glow),
                    base.alpha(0.03),
                    vec2(0., 1.),
                );
            }
            // Blur the halo pass into a glow; the crisp bars land on
            // top of it afterwards, controls above the layer stay
            // sharp.
            p.blur(band, 0., 9.);
            for &(x, h, tip, base) in &bars {
                p.gradient(
                    Rect { min: vec2(x, a.bottom() - h), max: vec2(x + bw, a.bottom()) },
                    Corner::Capsule,
                    tip,
                    base,
                    vec2(0., 1.),
                );
            }
            let y0 = a.bottom() - 11.;
            let mut x = safe.left();
            while x < safe.right() {
                let f = (x - safe.left()) / (safe.width()).max(1.);
                let (tip, _) = colors(f, 1.);
                let ph = (x * 0.012 - t * 1.4).sin() * 0.5 + 0.5;
                p.fill(Rect { min: vec2(x, y0), max: vec2((x + 13.).min(safe.right()), a.bottom()) }, 0., tip.alpha(0.13 * glow * (0.4 + 0.6 * ph)));
                p.fill(Rect { min: vec2(x, a.bottom() - 3.), max: vec2((x + 13.).min(safe.right()), a.bottom()) }, 0., tip.alpha((0.5 + 0.5 * ph) * glow));
                x += 13.;
            }
        } else {
            let left = edge == 1;
            let ex = if left { safe.left() } else { safe.right() };
            let max_len = a.width().max(60.);
            let span = safe.height();
            let n = (span / (bw + gap)).floor().max(8.) as usize;
            let total = n as f32 * bw + (n as f32 - 1.) * gap;
            let y0 = safe.bottom() - (span - total) * 0.5;
            let mut bars: Vec<(f32, f32, Color, Color)> = Vec::with_capacity(n);
            for i in 0..n {
                let f = i as f32 / n.max(1) as f32;
                let belly = 0.7 + 0.3 * (f * std::f32::consts::PI).sin();
                let lvl = lvl_at(f);
                let mut len = max_len * lvl.powf(1.35);
                len += pulse * max_len * 0.3 * (-f * 3.5).exp();
                len *= belly;
                let (tip, base) = colors(f, belly);
                bars.push((y0 + total - (i as f32 + 1.) * (bw + gap) + gap, len.max(2.), tip, base));
            }
            let band = if left {
                Rect { min: vec2(ex, safe.top()), max: vec2(ex + max_len + 24., safe.bottom()) }
            } else {
                Rect { min: vec2(ex - max_len - 24., safe.top()), max: vec2(ex, safe.bottom()) }
            };
            for &(y, len, tip, base) in &bars {
                let (ga, gb) = if left { (ex, ex + len + 6.) } else { (ex - len - 6., ex) };
                p.gradient(
                    Rect { min: vec2(ga, y - 5.), max: vec2(gb, y + bw + 5.) },
                    Corner::Capsule,
                    base.alpha(0.03),
                    tip.alpha(0.16 * glow),
                    vec2(if left { 0. } else { 1. }, 0.),
                );
            }
            p.blur(band, 0., 9.);
            for &(y, len, tip, base) in &bars {
                let (xa, xb) = if left { (ex, ex + len) } else { (ex - len, ex) };
                p.gradient(
                    Rect { min: vec2(xa, y), max: vec2(xb, y + bw) },
                    Corner::Capsule,
                    if left { tip } else { base },
                    if left { base } else { tip },
                    vec2(1., 0.),
                );
            }
            let mut y = safe.top();
            while y < safe.bottom() {
                let f = 1. - (y - safe.top()) / span.max(1.);
                let (tip, _) = colors(f, 1.);
                let ph = (y * 0.012 - t * 1.4).sin() * 0.5 + 0.5;
                if left {
                    p.fill(Rect { min: vec2(ex, y), max: vec2(ex + 11., (y + 13.).min(safe.bottom())) }, 0., tip.alpha(0.13 * glow * (0.4 + 0.6 * ph)));
                    p.fill(Rect { min: vec2(ex, y), max: vec2(ex + 3., (y + 13.).min(safe.bottom())) }, 0., tip.alpha((0.5 + 0.5 * ph) * glow));
                } else {
                    p.fill(Rect { min: vec2(ex - 11., y), max: vec2(ex, (y + 13.).min(safe.bottom())) }, 0., tip.alpha(0.13 * glow * (0.4 + 0.6 * ph)));
                    p.fill(Rect { min: vec2(ex - 3., y), max: vec2(ex, (y + 13.).min(safe.bottom())) }, 0., tip.alpha((0.5 + 0.5 * ph) * glow));
                }
                y += 13.;
            }
        }
    }

    /// The living layer over the whole interface, drawn last by the
    /// shell on every page: the music wave on a screen edge and the
    /// snowfall. The wave is driven by the real spectrum (bass lifts
    /// its end, treble the other, the beat pulse kicks the bass
    /// side), carries a soft halo so it glows without blurring
    /// anything, and runs a flowing coloured strip along its edge
    /// that brightens with the beat. Orientation: bottom, left or
    /// right (auto follows the aspect); bars run long, and vertical
    /// spans keep inside the safe area, clear of notch and island.
    /// Snow falls with sway and spin, settles as caps on the cover
    /// and buttons it crosses, and piles into a smooth bank along
    /// the bottom edge. Both ride the bounce mode.
    pub(crate) fn atmosphere(&mut self, ui: &mut Ui) {
        let a = ui.available();
        if ui.ctx.theme.reduce_motion {
            let st = &mut self.v.stage;
            st.snow.clear();
            st.bank.clear();
            for pile in &mut st.piles {
                *pile = 0.;
            }
            for l in &mut st.wave_levels {
                *l = 0.;
            }
            st.surfaces.clear();
            st.snow_at = ui.ctx.time;
            return;
        }
        let now = ui.ctx.time;
        let t = now as f32;
        // Idle snow (nothing falling, bank melted away, nothing
        // playing) only needs a slow simmer, not a full-rate repaint.
        let idle = self.v.stage.snow.is_empty()
            && self.v.stage.bank.iter().all(|h| *h <= 0.4)
            && self.v.stage.piles.iter().all(|p| *p <= 0.05)
            && !self.audio.is_playing();
        if idle {
            ui.ctx.request_repaint_after(std::time::Duration::from_millis(200));
        } else {
            ui.ctx.request_repaint();
        }
        let floor = ui.ctx.safe.bottom();
        let mut p = ui.painter();
        // ---- snow physics ----
        let st = &mut self.v.stage;
        let dt = (now - st.snow_at).clamp(0., 0.1) as f32;
        st.snow_at = now;
        if st.seed == 0 {
            st.seed = ((now * 1_000_000.) as u32) | 1;
        }
        let bin_w = 16.;
        let bins = ((a.width() / bin_w).ceil() as usize).max(1);
        if st.bank.len() != bins {
            st.bank = vec![0.; bins];
        }
        if st.snow_started_at == 0. {
            st.snow_started_at = now;
        } else if now - st.snow_started_at > 300. {
            // Every five minutes the snow starts over: old flakes,
            // caps and bank melt away and a fresh fall begins.
            st.snow.clear();
            for h in &mut st.bank {
                *h = 0.;
            }
            for pile in &mut st.piles {
                *pile = 0.;
            }
            st.snow_started_at = now;
        }
        st.spawn_acc += dt * 5.;
        while st.spawn_acc >= 1. {
            st.spawn_acc -= 1.;
            if st.snow.len() >= 420 {
                continue;
            }
            let kind_r = rand01(&mut st.seed);
            let kind = if kind_r < 0.45 { 0u8 } else if kind_r < 0.82 { 1 } else { 2 };
            let r = match kind {
                0 => 1.2 + rand01(&mut st.seed) * 2.2,
                1 => 4.5 + rand01(&mut st.seed) * 3.5,
                2 => 4. + rand01(&mut st.seed) * 2.5,
                _ => 6.5 + rand01(&mut st.seed) * 2.5,
            };
            let tint = match (rand01(&mut st.seed) * 5.) as usize {
                0 => Color::white(1.),
                1 => Color::hex(0xdff0ff),
                2 => Color::hex(0xffe9f4),
                3 => Color::hex(0xece4ff),
                _ => Color::hex(0xfff3d9),
            };
            st.snow.push(Flake {
                x: a.left() + rand01(&mut st.seed) * a.width(),
                y: a.top() - r - 4.,
                r,
                vy: 0.,
                speed: match kind {
                    0 => 48. + rand01(&mut st.seed) * 62.,
                    1 => 34. + rand01(&mut st.seed) * 36.,
                    2 => 40. + rand01(&mut st.seed) * 40.,
                    _ => 38. + rand01(&mut st.seed) * 36.,
                },
                sway: 8. + rand01(&mut st.seed) * 16.,
                phase: rand01(&mut st.seed) * 6.2832,
                alpha: 0.6 + rand01(&mut st.seed) * 0.4,
                kind,
                rot: rand01(&mut st.seed) * 6.2832,
                spin: (rand01(&mut st.seed) - 0.5) * 2.4,
                tint,
            });
        }
        // The bank settles like a real pile: neighbours level into
        // each other while the whole slowly slumps away.
        for i in 0..bins {
            let l = st.bank[i.saturating_sub(1)];
            let r = st.bank[(i + 1).min(bins - 1)];
            st.bank[i] += ((l + r) * 0.5 - st.bank[i]) * dt * 0.12;
            st.bank[i] *= (-dt * 0.03).exp();
        }
        // The bank itself, smooth again: bright where it crests,
        // icy at the foot, with a few grains twinkling in the pile.
        for bi in 0..bins {
            let h = st.bank[bi];
            if h <= 0.4 {
                continue;
            }
            let bx = a.left() + bi as f32 * bin_w;
            let crest = Color::white(0.95).lerp(Color::hex(0xcfe4fa), 1. - (h / 26.).clamp(0., 1.));
            p.gradient(
                Rect { min: vec2(bx, floor - h), max: vec2(bx + bin_w + 0.5, floor) },
                0.,
                crest,
                Color::hex(0xbdd8f2).alpha(0.9),
                vec2(0., 1.),
            );
            if h > 2. {
                p.fill(Rect::from_center_size(vec2(bx + bin_w * 0.5, floor - h), vec2(bin_w * 1.15, 5.)), Corner::Capsule, Color::white(0.9));
            }
            if bi % 7 == 3 {
                let tw = (0.35 + 0.3 * (t * 2.6 + bi as f32 * 1.7).sin()).clamp(0.1, 0.7);
                p.fill(Rect::from_center_size(vec2(bx + bin_w * 0.5, floor - h * 0.6), vec2(2., 2.)), Corner::Capsule, Color::white(tw));
            }
        }
        let mut i = 0;
        while i < st.snow.len() {
            let (x, y, r, vy, kind, rot, alpha, tint) = {
                let f = &mut st.snow[i];
                f.vy += (f.speed - f.vy) * (dt * 1.6).min(1.);
                f.y += f.vy * dt;
                f.rot += f.spin * dt;
                (f.x + (t * 0.9 + f.phase).sin() * f.sway, f.y, f.r, f.vy, f.kind, f.rot, f.alpha, f.tint)
            };
            let prev_bottom = y + r - vy * dt;
            // Land on a button or the cover it crosses. Narrow tops
            // gain height faster than the wide cover, the way real
            // snow mounds on a rail sooner than on a roof.
            let mut hit: Option<(usize, f32)> = None;
            let mut top = f32::INFINITY;
            for (id, srect) in &st.surfaces {
                if x >= srect.left() && x <= srect.right()
                    && prev_bottom <= srect.top()
                    && y + r >= srect.top()
                    && srect.top() < top
                {
                    top = srect.top();
                    hit = Some((*id, srect.width()));
                }
            }
            if let Some((id, wdt)) = hit {
                if id >= st.piles.len() {
                    st.piles.resize(id + 1, 0.);
                }
                st.piles[id] += r * 0.5 * (44. / wdt.max(1.)).clamp(0.4, 2.2);
                st.snow.swap_remove(i);
                continue;
            }
            // Land on the snow bank along the bottom edge.
            let bin = (((x - a.left()) / bin_w) as usize).min(bins - 1);
            if y + r >= floor - st.bank[bin] {
                st.bank[bin] = (st.bank[bin] + r * 0.45).min(40.);
                st.snow.swap_remove(i);
                continue;
            }
            let c = tint.alpha(alpha);
            match kind {
                1 => {
                    // A drawn snowflake: six arms with branch ticks,
                    // turning slowly as it falls.
                    let ctr = vec2(x, y);
                    for k in 0..6 {
                        let ang = rot + k as f32 * std::f32::consts::PI / 3.;
                        let d = vec2(ang.cos(), ang.sin());
                        p.line(ctr, ctr + d * r, 1.1, c);
                        let mid = ctr + d * r * 0.62;
                        for s in [-1f32, 1.] {
                            let ba = ang + s * 0.9;
                            p.line(mid, mid + vec2(ba.cos(), ba.sin()) * r * 0.34, 0.9, c);
                        }
                        p.fill(Rect::from_center_size(ctr + d * r, vec2(2.2, 2.2)), Corner::Capsule, c);
                    }
                    p.fill(Rect::from_center_size(ctr, vec2(2.6, 2.6)), Corner::Capsule, c);
                }
                2 => {
                    // A four-point sparkle star.
                    let ctr = vec2(x, y);
                    let rot = rot * 0.6;
                    for k in 0..4 {
                        let ang = rot + k as f32 * std::f32::consts::PI / 2.;
                        let d = vec2(ang.cos(), ang.sin());
                        p.line(ctr - d * r * 0.45, ctr + d * r, 1.2, c);
                    }
                    p.fill(Rect::from_center_size(ctr, vec2(2.2, 2.2)), Corner::Capsule, c);
                }
                3 => {
                    // A little gift box: pastel paper, ribbon cross,
                    // lid and a two-loop bow, swaying as it falls.
                    let s = r;
                    let paper = match (f_phase_pick(tint) * 4.) as usize {
                        0 => Color::hex(0xff8fb2),
                        1 => Color::hex(0x7fe0c3),
                        2 => Color::hex(0xffd166),
                        _ => Color::hex(0x7fc8ff),
                    };
                    let bx0 = x - s * 0.8;
                    let bx1 = x + s * 0.8;
                    let by0 = y - s * 0.55;
                    let by1 = y + s * 1.0;
                    p.fill(Rect { min: vec2(bx0, by0), max: vec2(bx1, by1) }, 2., paper.alpha(alpha));
                    p.fill(Rect { min: vec2(x - s * 0.14, by0), max: vec2(x + s * 0.14, by1) }, 0., Color::white(0.85 * alpha));
                    p.fill(Rect { min: vec2(bx0, y + s * 0.18), max: vec2(bx1, y + s * 0.46) }, 0., Color::white(0.8 * alpha));
                    p.fill(Rect { min: vec2(bx0 - s * 0.14, y - s * 0.95), max: vec2(bx1 + s * 0.14, y - s * 0.5) }, 2., paper.lerp(Color::white(1.), 0.35).alpha(alpha));
                    let bow_y = y - s * 1.12;
                    p.fill(Rect::from_center_size(vec2(x - s * 0.42, bow_y), vec2(s * 0.62, s * 0.34)), Corner::Capsule, Color::white(0.9 * alpha));
                    p.fill(Rect::from_center_size(vec2(x + s * 0.42, bow_y), vec2(s * 0.62, s * 0.34)), Corner::Capsule, Color::white(0.9 * alpha));
                    p.fill(Rect::from_center_size(vec2(x, y - s * 0.82), vec2(s * 0.3, s * 0.3)), Corner::Capsule, Color::white(0.95 * alpha));
                }
                _ => {
                    p.fill(Rect::from_center_size(vec2(x, y), vec2(r * 2., r * 2.)), Corner::Capsule, c);
                }
            }
            i += 1;
        }
        // Caps settled on buttons and the cover. Height comes from
        // the settled volume and melts proportionally (gone in
        // about five seconds), so a wide cover wears a thin layer
        // while buttons mound sooner. The shape hugs its surface:
        // a scalloped strip just inside the cover's top edge,
        // lumps following the arc of round buttons, a soft strip
        // on plain bars, each grounded by a breath of shadow.
        for pile in &mut st.piles {
            *pile *= (-dt * 0.45).exp();
        }
        for (id, srect) in &st.surfaces {
            let pile = st.piles.get(*id).copied().unwrap_or(0.);
            let h = (pile * 0.3).min(10.);
            if h < 0.7 {
                continue;
            }
            let wdt = srect.width();
            let tw = (0.4 + 0.3 * (t * 2.2 + *id as f32 * 1.9).sin()).clamp(0.15, 0.7);
            match *id {
                0 => {
                    let inset = 16.;
                    let x0 = srect.left() + inset;
                    let x1 = srect.right() - inset;
                    p.fill(Rect { min: vec2(x0 + 2., srect.top() + 1.), max: vec2(x1 - 2., srect.top() + 3.5) }, Corner::Capsule, Color::black(0.12));
                    p.fill(
                        Rect { min: vec2(x0, srect.top() - h * 0.5), max: vec2(x1, srect.top() + 1.) },
                        Corner::Capsule,
                        Color::hex(0xe9f3fd).alpha(0.94),
                    );
                    let lump = (wdt / 9.).clamp(10., 24.);
                    let step = lump * 0.78;
                    let count = (((x1 - x0) + step * 0.5) / step).ceil() as usize;
                    for i in 0..count {
                        let cx = x0 + step * (i as f32 + 0.5) + (*id as f32 * 3.7 + i as f32 * 2.9).sin() * 2.2;
                        let grow = 0.55 + 0.55 * (0.5 + 0.5 * (*id as f32 * 1.3 + i as f32 * 2.1).sin());
                        let d = lump * grow;
                        p.fill(Rect::from_center_size(vec2(cx, srect.top() - h * 0.5), vec2(d, d)), Corner::Capsule, Color::white(0.95));
                    }
                    p.fill(Rect::from_center_size(vec2(srect.center().x, srect.top() - h - 1.), vec2(2., 2.)), Corner::Capsule, Color::white(tw));
                }
                30..=34 => {
                    // Round buttons: lumps ride the top arc itself,
                    // so the snow sits on the circle instead of
                    // floating over its chord.
                    let c = srect.center();
                    let rad = srect.width() * 0.5;
                    let grow_h = (0.45 + 0.55 * (h / 10.)).clamp(0.45, 1.);
                    for k in 0..7 {
                        let ang = -0.95 + k as f32 * (1.9 / 6.);
                        let d0 = (rad * 0.5).clamp(5., 12.);
                        let d = d0 * grow_h * (0.8 + 0.2 * (k as f32 * 2.3 + *id as f32 * 1.7).sin());
                        let px = c.x + ang.sin() * (rad + d * 0.16 - 1.);
                        let py = c.y - ang.cos() * (rad + d * 0.16 - 1.);
                        p.fill(Rect::from_center_size(vec2(px, py + 2.), vec2(d, d)), Corner::Capsule, Color::black(0.10));
                        p.fill(Rect::from_center_size(vec2(px, py), vec2(d, d)), Corner::Capsule, Color::white(0.96));
                    }
                }
                _ => {
                    let inset = wdt * 0.12;
                    let x0 = srect.left() + inset;
                    let x1 = srect.right() - inset;
                    p.fill(Rect { min: vec2(x0 + 1., srect.top() + 1.), max: vec2(x1 - 1., srect.top() + 3.) }, Corner::Capsule, Color::black(0.12));
                    p.fill(
                        Rect { min: vec2(x0, srect.top() - h * 0.55), max: vec2(x1, srect.top() + 1.) },
                        Corner::Capsule,
                        Color::hex(0xe9f3fd).alpha(0.95),
                    );
                    let lump = (wdt / 6.).clamp(5., 12.);
                    let step = lump * 0.8;
                    let count = (((x1 - x0) + step * 0.5) / step).ceil() as usize;
                    for i in 0..count {
                        let cx = x0 + step * (i as f32 + 0.5) + (*id as f32 * 3.7 + i as f32 * 2.9).sin() * 1.6;
                        let grow = 0.6 + 0.4 * (0.5 + 0.5 * (*id as f32 * 1.3 + i as f32 * 2.3).sin());
                        let d = lump * grow;
                        p.fill(Rect::from_center_size(vec2(cx, srect.top() - h * 0.55), vec2(d, d)), Corner::Capsule, Color::white(0.95));
                    }
                    p.fill(Rect::from_center_size(vec2(srect.center().x, srect.top() - h - 1.), vec2(2., 2.)), Corner::Capsule, Color::white(tw));
                }
            }
        }
        st.surfaces.clear();
    }

    /// Title, artists, seek line, transport and tools, `DECK` high.
    fn deck(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width();
        let song = self.audio.now_playing.clone();
        let name = song.as_ref().map_or(tr("Nothing playing"), |t| {
            if t.title.is_empty() {
                tr("Untitled")
            } else {
                item_title(&t.uri, &t.title)
            }
        });
        let l = clamp(ui, name, if w < 360. { 22. } else { 28. }, Weight::Bold, w - 48., 2);
        // The title grows upwards, so everything under it stays put.
        ui.painter().text(vec2(a.left(), (a.top() + 72. - l.size.y).round()), &l, WHITE);
        let low = sub(a, 0., 76., w, 24.);
        if let Some(t) = &song {
            let about = sub(a, 0., 0., w, 100.);
            self.v.right_targets.push((about, Menu::track(t.clone(), None)));
            let low = if t.explicit {
                explicit_badge(ui, sub(low, 0., 0., 17., low.height()));
                sub(low, 24., 0., (low.width() - 24.).max(0.), low.height())
            } else {
                low
            };
            let menu = self.artist_line(ui, ui.make_id("stage-by"), low, t, 16.);
            if !menu
                && ui.ctx.input.secondary_clicked
                && ui.ctx.input.pointer.is_some_and(|p| about.contains(p))
                && !self.updater.visible()
                && self.v.artist_modal.is_none()
                && self.v.credits.is_none()
                && !self.dj.open
                && self.v.menu.is_none()
            {
                self.song_menu(ui.ctx)
            }
            let hs = vec2((ui.ctx.time as f32 * 4.7).sin(), (ui.ctx.time as f32 * 4.1 + 2.).cos()) * self.bounce_amount(ui.ctx) * 4.;
            self.heart(ui, "stage-like", sub(a, w - 38. + hs.x, 36. + hs.y, 38., 38.), t, 1.);
            self.v.stage.surfaces.push((13, sub(a, w - 38. + hs.x, 36. + hs.y, 38., 38.)));
        } else {
            text(ui, low, tr("Press play for Liked Songs"), 16., Weight::Regular, MUTED)
        }
        if song.as_ref().is_some_and(|t| t.narration.is_some()) {
            self.v.seek = None;
        } else {
            self.progress(ui, sub(a, -4., 112., w + 8., 32.));
        }
        // The transport and tool row hop a few points with the music.
        let hop = self.bounce_amount(ui.ctx) * 4.2;
        self.transport(ui, vec2(a.center().x, a.top() + 176. - hop * 1.2), if w < 300. { 0.9 } else { 1.1 });
        let y = 220.;
        // Buttons swirl a little orbit with the beat, each on its own
        // phase, so the row dances instead of only bobbing up and down.
        let t_now = ui.ctx.time as f32;
        let sw = |i: f32| vec2((t_now * 5.1 + i * 2.4).sin(), (t_now * 4.3 + i * 1.9).cos()) * hop * 0.85;
        self.v.stage.surfaces.extend([
            (6usize, sub(a, w - 328., y + 3. - hop, 62., 30.)),
            (7, sub(a, w - 262., y + 3. - hop, 42., 30.)),
            (8, sub(a, w - 216. + sw(0.).x, y - hop + sw(0.).y, 36., 36.)),
            (14, sub(a, w - 180. + sw(1.).x, y - hop + sw(1.).y, 36., 36.)),
            (9, sub(a, w - 144. + sw(2.).x, y - hop + sw(2.).y, 36., 36.)),
            (10, sub(a, w - 108. + sw(3.).x, y - hop + sw(3.).y, 36., 36.)),
            (11, sub(a, w - 72. + sw(4.).x, y - hop + sw(4.).y, 36., 36.)),
            (12, sub(a, w - 36., y - hop, 36., 36.)),
        ]);
        self.volume(ui, sub(a, -6., y + 1., (w - 328.).clamp(48., 170.), 34.));
        let words = self.v.stage.mode == 1;
        let speed_pct = self.extra.speed_percent();
        if chip(ui, "stage-speed-mode", sub(a, w - 328., y + 3. - hop, 62., 30.), if self.extra.speed_auto { tr("Auto") } else { tr("Free") }, 12.5, self.extra.speed_auto) {
            self.extra.speed_auto = !self.extra.speed_auto;
            self.player.equalizer().set_speed_auto(self.extra.speed_auto);
            self.save();
            ui.ctx.toast(Some(Icon::Clock), format!("{}: {}", tr("Speed"), if self.extra.speed_auto { tr("Auto") } else { tr("Free") }));
        }
        if chip(ui, "stage-speed", sub(a, w - 262., y + 3. - hop, 42., 30.), speed_label(speed_pct), 13., speed_pct != 100) {
            let next = match speed_pct {
                50 => 75,
                75 => 100,
                100 => 125,
                125 => 150,
                150 => 200,
                _ => 50,
            };
            self.extra.speed = next;
            self.player.equalizer().set_speed(next as f32 / 100.);
            self.save();
            ui.ctx.toast(Some(Icon::Clock), format!("{}: {}", tr("Speed"), speed_label(next)));
        }
        if icon(ui, "stage-bounce", sub(a, w - 216. + sw(0.).x, y - hop + sw(0.).y, 36., 36.), Icon::Wave, tr(bounce_name(self.extra.bounce)), self.extra.bounce != 0) {
            self.extra.bounce = (self.extra.bounce + 1) % 5;
            self.save();
            ui.ctx.toast(Some(Icon::Wave), tr(bounce_name(self.extra.bounce)));
        }
        {
            let wrect = sub(a, w - 180. + sw(1.).x, y - hop + sw(1.).y, 36., 36.);
            let (wr, wh) = hit(ui, "stage-wave-color", wrect, tr("Wave color"));
            let on = self.extra.wave_color != 0 || self.extra.wave_dir != 0;
            {
                let mut p = ui.painter();
                p.fill(wrect, Corner::Capsule, Color::white(wh * 0.115 + if on { 0.065 } else { 0. }));
                p.icon(wrect.center(), 20., Icon::Palette, if on { accent_color() } else { MUTED });
            }
            // Click cycles the colour; holding the button cycles which
            // edge of the screen the wave grows from.
            if wr.pressed {
                if self.v.stage.wave_press_at == 0. {
                    self.v.stage.wave_press_at = ui.ctx.time;
                    self.v.stage.wave_press_fired = false;
                } else if !self.v.stage.wave_press_fired && ui.ctx.time - self.v.stage.wave_press_at > 0.45 {
                    self.v.stage.wave_press_fired = true;
                    self.extra.wave_dir = (self.extra.wave_dir + 1) % 4;
                    self.save();
                    ui.ctx.toast(Some(Icon::Wave), tr(wave_dir_name(self.extra.wave_dir)));
                }
            }
            if wr.clicked() && !self.v.stage.wave_press_fired {
                self.extra.wave_color = (self.extra.wave_color + 1) % 3;
                self.save();
                ui.ctx.toast(Some(Icon::Palette), tr(wave_mode_name(self.extra.wave_color)));
            }
            if wr.released {
                self.v.stage.wave_press_at = 0.;
                self.v.stage.wave_press_fired = false;
            }
        }
        if icon(ui, "stage-eq", sub(a, w - 144. + sw(2.).x, y - hop + sw(2.).y, 36., 36.), Icon::Sliders, tr("Equalizer"), self.v.pane == Pane::Equalizer) {
            self.flip(Pane::Equalizer)
        }
        if icon(ui, "stage-words", sub(a, w - 108. + sw(3.).x, y - hop + sw(3.).y, 36., 36.), Icon::Lyrics, tr("Lyrics"), words) {
            self.show_mode(if words { 0 } else { 1 })
        }
        if icon(ui, "stage-next", sub(a, w - 72. + sw(4.).x, y - hop + sw(4.).y, 36., 36.), Icon::MusicQueue, tr("Queue"), self.v.pane == Pane::Queue) {
            self.flip(Pane::Queue)
        }
        self.more_button(ui, sub(a, w - 36., y - hop, 36., 36.), true)
    }
    /// Everything about the current song: its cover, the people behind it, what comes next.
    pub fn details(&mut self, ui: &mut Ui) {
        let Some(song) = self.audio.now_playing.clone() else {
            state(ui, Icon::Music, tr("Nothing playing"), tr("Details appear when a song plays"), None);
            return;
        };
        let lead = song.artists.iter().find(|a| a.uri.starts_with("spotify:artist:")).map(|a| Route::item(&a.uri));
        if let Some(r) = &lead {
            self.ensure(r)
        }
        ScrollArea::new().id("about").fade(8., 22.).show(ui, |ui| {
            ui.spacing = 0.;
            let w = ui.available_width();
            let a = row(ui, w);
            self.now_art(ui, a);
            if hit(ui, "show", a, tr("Expand player")).0.clicked() {
                self.expand_player()
            }
            ui.space(16.);
            let l = clamp(ui, if song.title.is_empty() { tr("Untitled") } else { &song.title }, 20., Weight::Bold, w - 40., 2);
            let a = row(ui, l.size.y);
            ui.painter().text(a.min, &l, WHITE);
            self.heart(ui, "like", sub(a, w - 34., a.height() * 0.5 - 17., 34., 34.), &song, 1.);
            let a = row(ui, 24.);
            let a = if song.explicit {
                explicit_badge(ui, sub(a, 0., 0., 17., a.height()));
                sub(a, 24., 0., (a.width() - 24.).max(0.), a.height())
            } else {
                a
            };
            self.artist_line(ui, ui.make_id("by"), a, &song, 14.);
            if let Some(Page::Artist(p)) = lead.and_then(|r| self.pages.get(&r).cloned()).as_deref() {
                self.about(ui, p)
            }
            if song.artists.len() > 1 || song.uri.starts_with("spotify:track:") {
                ui.space(24.);
                self.people(ui, &song)
            }
            if let Some(item) = self.audio.upcoming.first().cloned() {
                ui.space(24.);
                section_title(ui, tr("Next"));
                ui.space(4.);
                let b = row(ui, 56.);
                let (r, h) = hit(ui, "next", b, &item.track.title);
                ui.painter().fill(b, 12., Color::white(0.08 * h));
                self.cover(ui, sub(b, 4., 4., 48., 48.), &item.track.art, false, Icon::Music);
                text(ui, sub(b, 64., 7., w - 72., 22.), &item.track.title, 14., Weight::Semibold, WHITE);
                let artist_x = if item.track.explicit {
                    64. + explicit_badge(ui, sub(b, 64., 29., 17., 18.))
                } else {
                    64.
                };
                text(ui, sub(b, artist_x, 29., (w - artist_x - 8.).max(10.), 18.), i18n::label(&item.track.artist_names), 13.5, Weight::Regular, MUTED);
                if r.clicked() {
                    self.play_next_up(ui.ctx, 0)
                }
            }
            ui.space(12.)
        })
    }
    fn about(&mut self, ui: &mut Ui, p: &ArtistPage) {
        ui.space(24.);
        section_title(ui, tr("About the artist"));
        ui.space(8.);
        let w = ui.available_width();
        let b = row(ui, 56.);
        let pic = sub(b, 0., 0., 56., 56.);
        self.cover(ui, pic, &p.art, true, Icon::User);
        let on = self.saved(&p.uri);
        let label = if on { tr("Following") } else { tr("Follow") };
        let follow = ui.ctx.measure(label, 13., Weight::Semibold).x + 26.;
        let name = sub(b, 68., 5., w - 76. - follow, 22.);
        let (open, menu) = link_text_ex(ui, "artist", name, &p.name, 16., Weight::Semibold, WHITE);
        if open {
            self.v.expanded = false;
            self.open(ui.ctx, &p.uri)
        } else if menu {
            self.popup(ui.ctx, Menu::artist(ArtistRef { uri: p.uri.clone(), name: p.name.clone() }))
        }
        let listeners = tf("{count} monthly listeners", &[("count", &format_count(p.monthly_listeners))]);
        text(ui, sub(b, 68., 33., w - 68., 18.), &listeners, 12.5, Weight::Regular, MUTED);
        if chip(ui, "follow", sub(b, w - follow, 1., follow, 30.), label, 13., false) {
            let item = LibraryItem { name: p.name.clone(), uri: p.uri.clone(), kind: LibraryKind::Artist, art: p.art.clone(), ..Default::default() };
            self.change(ui.ctx, Change::Save(item, !on))
        }
        let bio = strip_html(&p.bio);
        if !bio.is_empty() {
            ui.space(10.);
            let l = clamp(ui, &bio, 13.5, Weight::Regular, w, 4);
            let a = row(ui, l.size.y);
            ui.painter().text(a.min, &l, MUTED)
        }
        let a = row(ui, 26.);
        if link_text_ex(ui, "read", a, tr("Read more"), 13., Weight::Semibold, WHITE).0 {
            self.open_artist_modal(&p.uri, ui.ctx.time)
        }
    }
    pub fn people(&mut self, ui: &mut Ui, song: &Track) {
        let a = row(ui, 32.);
        text(ui, a, tr("Credits"), if css::spotify() { 16. } else { section_size() }, Weight::Bold, WHITE);
        for (n, a) in song.artists.iter().enumerate() {
            let b = row(ui, 44.);
            let name = sub(b, 0., 4., b.width(), 20.);
            if a.uri.is_empty() {
                text(ui, name, &a.name, 14., Weight::Semibold, WHITE)
            } else {
                let (open, menu) = link_text_ex(ui, ("credit", n), name, &a.name, 14., Weight::Semibold, WHITE);
                if open {
                    self.v.expanded = false;
                    self.open(ui.ctx, &a.uri)
                } else if menu {
                    self.popup(ui.ctx, Menu::artist(a.clone()))
                }
            }
            text(ui, sub(b, 0., 24., b.width(), 18.), if n == 0 { tr("Main artist") } else { tr("Featured artist") }, 12.5, Weight::Regular, MUTED)
        }
        if song.uri.starts_with("spotify:track:") {
            let a = row(ui, 26.);
            if link_text_ex(ui, "all-credits", a, tr("All credits"), 13., Weight::Semibold, WHITE).0 {
                self.open_credits(ui.ctx, song.clone())
            }
        }
    }
}
