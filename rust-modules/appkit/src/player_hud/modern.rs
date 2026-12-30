//! Modern presentation of the existing transport. All rectangles are shared by
//! paint, focus and pointer placement; this module owns no input or playback state.
use super::geometry::{HudGeometry, GROUP_ROW, HUD_TABS, RowAnchor};
use super::model::{now_playing_context, HudModel, NowPlayingKind, OsdOpacity};
use super::motion::HudMotion;
use super::state::*;
use super::HudBand;
use ott_data::metadata::NowPlaying;
use ott_machine::machine::{GroupId, Measure};
use ott_ui::consts::{SCR_H, SCR_W};
use ott_ui::hstack::{Align, HStack, Item};
use ott_ui::icons;
use ott_ui::label::{HAlign, Label};
use ott_ui::modern::{hud, type_scale};
use ott_ui::palette::color;
use ott_ui::text_view::TextView;
use ott_ui::vstack::{Anchor, VStack};
use ott_ui::widgets::{Button, ControlGround, TransportButton};
use ott_ui::{theme, Painter, Rect, View};
use std::ffi::CString;

/// The LG Plex presentation on the television; host tests keep the established
/// layout they pin while the device shows the Plex-like chrome.
pub(super) fn plex_ui() -> bool { theme::plex_ui() }

pub(super) struct Layout {
    pub geometry: HudGeometry,
    pub panel: Rect,
    pub context: Rect,
    pub title: Rect,
    title_lines: usize,
    pub detail: Rect,
    pub art: Option<Rect>,
}

pub fn shows_timeline(model: &HudModel, playing: Option<&NowPlaying>) -> bool {
    model.duration_ns > 0 || playing.and_then(|playing| super::ott_footer::live_timeline(playing, model.wall_now_s)).is_some()
}

pub(super) fn focused_label(slot: ControlSlot, focused: Option<i32>) -> &'static str {
    use ott_platform::i18n::msg;
    let (ControlSlot::Discs(controls), Some(index)) = (slot, focused) else { return ""; };
    if !controls.enabled(index) { return ""; }
    match index {
        BTN_PREVIOUS if controls.restart => msg::modern_player_restart(),
        BTN_PREVIOUS => msg::modern_player_previous(),
        BTN_NEXT => msg::modern_player_next(),
        BTN_SUBTITLES => msg::widgets_tracks_subtitles(),
        BTN_AUDIO => msg::widgets_tracks_audio(),
        BTN_MORE => msg::modern_player_more(),
        _ => "",
    }
}

/// A single nonwrapping rail. Keep off-rail identities for FocusEngine travel;
/// its pointer clip and the paint clip are both `rail`. Only the actual focused
/// item expands. Revealing it is derived, not a second scroll/focus owner.
fn control_rects(controls: Controls, motion: &HudMotion, focused: Option<i32>,
    label: &str, rail: Rect, measure: &dyn Measure) -> [Option<Rect>; BTN_N as usize] {
    let caption = CString::new(label).unwrap_or_default();
    let h = super::classic::CTRL_H.max(
        TextView::new("", theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY))
            .with_measure(measure).line_h() + theme::space::SM * 2.0);
    let scales: [f32; BTN_N as usize] = std::array::from_fn(|i|
        motion.scale(i as i32).max(ott_ui::widgets::CTRL_FOCUS_SCALE));
    let widths: [f32; BTN_N as usize] = std::array::from_fn(|i| {
        let natural = if focused == Some(i as i32) && !label.is_empty() {
            // Round strictly outward before recovering the text budget in draw_controls:
            // f32 icon/padding sums can otherwise shorten an exactly fitting caption.
            Button::pill_w_measured(&caption, theme::size::CAPTION, true, None, measure)
                .next_up().ceil().max(h)
        } else { super::classic::CTRL_H };
        natural.min((rail.w / scales[i]).max(0.0))
    });
    let items: [Item; BTN_N as usize] = std::array::from_fn(|i| {
        if i < BTN_SUBTITLES as usize && !controls.pair() { Item::absent() }
        else { Item::new(widths[i] * scales[i]) }
    });
    let stack = HStack::new(&items, theme::space::SM, Align::Trailing(rail.x + rail.w));
    let mut shift = 0.0;
    if let Some((x, w)) = focused.and_then(|i| usize::try_from(i).ok()).and_then(|i| stack.span(i)) {
        if x < rail.x { shift = rail.x - x; }
        else if x + w > rail.x + rail.w { shift = rail.x + rail.w - x - w; }
    }
    let mut result = [None; BTN_N as usize];
    for span in stack.placed() {
        let height = if focused == Some(span.i as i32) { h } else { super::classic::CTRL_H };
        result[span.i] = Some(Rect::new(span.x + shift + (span.w - widths[span.i]) * 0.5,
            rail.y + (rail.h - height) * 0.5, widths[span.i], height));
    }
    result
}

fn compose_plex(base: HudGeometry, slot: ControlSlot, _motion: &HudMotion,
    _focused: Option<i32>, _label: &str, _playing: Option<&NowPlaying>, _wall_now_s: Option<i64>,
    _measure: &dyn Measure) -> Layout {
    let x = hud::MARGIN_X;
    let w = SCR_W - 2.0 * x;
    let rail_y = SCR_H - hud::RAIL_BOTTOM;
    let rail_h = hud::RAIL_H;
    let row_y = SCR_H - hud::CONTROL_ROW_BOTTOM;
    let row_h = hud::CONTROL_ROW_H;
    let mut items = [None; BTN_N as usize];
    let mut row = base.row;
    if let ControlSlot::Discs(controls) = slot {
        let mut right = SCR_W - x;
        let mut left = SCR_W - x;
        for i in (0..BTN_N).rev() {
            if i < BTN_SUBTITLES && !controls.enabled(i) { continue; }
            let rect = Rect::new(right - row_h, row_y, row_h, row_h);
            items[i as usize] = Some(rect);
            left = left.min(rect.x);
            right -= row_h + hud::CONTROL_GAP;
        }
        row = Rect::new(left, row_y, (SCR_W - x) - left, row_h);
    } else {
        items = base.items;
    }
    // Plex has no Info/Chapters pills on the player HUD; the row keeps its geometry for
    // focus but the bottom tabs are not presented or focusable on the television.
    let tabs = [None; HUD_TABS];
    let title = Rect::new(x, hud::TITLE_TOP, hud::TITLE_W, hud::TITLE_H);
    let context = Rect::new(x, hud::CONTEXT_TOP, hud::CONTEXT_W, hud::CONTEXT_H);
    let detail = Rect::new(x, hud::DETAIL_TOP, hud::DETAIL_W, hud::DETAIL_H);
    let geometry = HudGeometry {
        grab: Rect::new(x, rail_y - hud::GRAB_TOP_OFFSET, w, hud::GRAB_H),
        playbar: Rect::new(x, rail_y, w, rail_h),
        row,
        row_anchor: RowAnchor { right: SCR_W - x, top: row_y, h: row_h },
        items,
        tab_row: Rect::new(x, 928.0, 0.0, 0.0),
        title,
        tabs,
        band: HudBand::from_controls_top(row_y),
    };
    Layout { geometry, panel: Rect::FULL, context, title, title_lines: hud::TITLE_MAX_LINES,
        detail, art: None }
}

pub(super) fn compose(mut geometry: HudGeometry, slot: ControlSlot, motion: &HudMotion,
    focused: Option<i32>, label: &str, playing: Option<&NowPlaying>, wall_now_s: Option<i64>,
    measure: &dyn Measure) -> Layout {
    if plex_ui() {
        return compose_plex(geometry, slot, motion, focused, label, playing, wall_now_s, measure);
    }
    let line_h = TextView::new("", theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY))
        .with_measure(measure).line_h();
    let mut content_bottom = geometry.row.y - theme::space::LG;
    if let ControlSlot::Discs(controls) = slot {
        let scale = (0..BTN_N).map(|i| motion.scale(i))
            .fold(ott_ui::widgets::CTRL_FOCUS_SCALE, f32::max);
        let h = super::classic::CTRL_H.max(line_h + theme::space::SM * 2.0) * scale;
        geometry.row = Rect::new(super::classic::SB_X,
            super::classic::SB_Y - theme::space::LG - h, super::classic::sb_w(), h);
        geometry.items = control_rects(controls, motion, focused, label, geometry.row, measure);
        geometry.row_anchor.top = geometry.row.y;
        geometry.row_anchor.h = h;
        content_bottom = geometry.row.y - theme::space::LG;
    } else if matches!(slot, ControlSlot::UpNext(_)) {
        let next = crate::up_next::layout_peek(motion, measure);
        content_bottom = content_bottom.min(next.still.y - theme::space::LG)
            .min(next.caption.y - theme::space::LG);
    }
    let content = playing.map(|p| now_playing_context(p, wall_now_s));
    let title = content.as_ref().map_or("", |c| c.title);
    let detail = content.as_ref().map_or("", |c| c.next.unwrap_or(c.description));
    let width = super::classic::sb_w();
    // Preserve the existing stand-in geometry. Metadata yields whole lines
    // when a wide localized Up Next card consumes the upper part of the panel.
    let available = (content_bottom - ott_ui::consts::MARGIN_Y - theme::space::LG).max(0.0);
    let title_view = TextView::new(title, theme::size::TITLE, ott_ui::palette::color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY))
        .bold().with_measure(measure);
    let title_lines = if title.is_empty() { 0 } else {
        ((available / title_view.line_h()).floor() as usize).min(2)
    };
    let title_h = if title_lines == 0 { 0.0 } else {
        title_view.max_lines(title_lines).measure_h(width)
    };
    let mut used = title_h;
    let mut admit_line = |present: bool| {
        let gap = if used > 0.0 { theme::space::SM } else { 0.0 };
        if present && used + gap + line_h <= available {
            used += gap + line_h;
            Item::new(line_h)
        } else { Item::absent() }
    };
    let context_row = admit_line(content.is_some());
    let detail_row = admit_line(!detail.is_empty());
    let heights = [context_row,
        if title_h > 0.0 { Item::new(title_h) } else { Item::absent() },
        detail_row];
    let stack = VStack::new(&heights, theme::space::SM, Anchor::Bottom(content_bottom));
    let empty = Rect::new(super::classic::SB_X, content_bottom, width, 0.0);
    let mut lines = [empty; 3];
    for span in stack.placed() { lines[span.i] = Rect::new(empty.x, span.y, width, span.h); }
    let top = (content_bottom - stack.height() - theme::space::LG)
        .min(geometry.row.y - theme::space::SM).max(ott_ui::consts::MARGIN_Y);
    let art = playing.and_then(|playing| playing.ott.as_ref()).and_then(|info| info.art.as_ref())
        .filter(|_| stack.height() > 0.0).map(|_| {
            let side = stack.height().min(120.0);
            let rect = Rect::new(empty.x, content_bottom - stack.height(), side, side);
            for line in &mut lines { line.x += side + theme::space::MD; line.w = (line.w - side - theme::space::MD).max(0.0); }
            rect
        });
    geometry.title = lines[1];
    geometry.band = HudBand::from_controls_top(top);
    Layout { geometry, art, context: lines[0], title: lines[1], title_lines, detail: lines[2],
        panel: Rect::new(super::classic::SB_X - theme::space::SM, top,
            width + 2.0 * theme::space::SM, ott_ui::consts::SCR_H - ott_ui::consts::MARGIN_Y - top) }
}

fn ends_at(playing: &NowPlaying, wall_now_s: Option<i64>) -> Option<String> {
    let live = playing.ott.as_ref()?.live.as_ref()?;
    let guide = live.guide.as_ref()?;
    let (current, _) = guide.at(wall_now_s.unwrap_or(guide.now_s));
    let end_s = current?.end_s;
    if end_s <= 0 { return None; }
    let locale = ott_platform::i18n::current();
    let parts = ott_platform::i18n::local_clock_parts(end_s)?;
    locale.time_minute(parts)
}

/// Plex labels the picture with the delivery quality, never with the channel or kind
/// that the meta line already names.
fn quality_badge(raster: (i32, i32)) -> Option<&'static str> {
    if raster.0 <= 0 || raster.1 <= 0 { return None; }
    Some(if raster.1 >= 2160 { "4K" } else if raster.1 >= 720 { "HD" } else { "SD" })
}

fn draw_plex_scrim(p: Painter, opacity: OsdOpacity) {
    let top = theme::scrim_black(opacity.background_alpha(hud::SCRIM_TOP_ALPHA));
    let clear = theme::scrim_black(0.0);
    p.rect(Rect::new(0.0, 0.0, SCR_W, hud::SCRIM_TOP_H), 0.0, top, clear, 0.0);
    p.rect(Rect::new(0.0, SCR_H - hud::SCRIM_BOTTOM_H, SCR_W, hud::SCRIM_BOTTOM_H), 0.0, clear,
        theme::scrim_black(opacity.background_alpha(hud::SCRIM_BOTTOM_ALPHA)), 0.0);
}

fn draw_badge(p: Painter, text: &str, x: f32, y: f32, measure: &dyn Measure) -> f32 {
    if text.is_empty() { return 0.0; }
    let w = measure.width_str(text, type_scale::BADGE, false).next_up().ceil() + hud::BADGE_TEXT_PAD;
    let r = Rect::new(x, y, w, hud::BADGE_H);
    let fill = theme::scrim_black(hud::BADGE_ALPHA);
    p.rect(r, hud::BADGE_RADIUS, fill, fill, 0.0);
    if let Ok(cs) = CString::new(text) {
        Label::new(cs.as_ptr(), type_scale::BADGE, color(ott_ui::palette::Role::Text, theme::TEXT_SECONDARY))
            .h(HAlign::Center).draw(p, r);
    }
    w
}

fn draw_information_plex(p: Painter, layout: &Layout, playing: Option<&NowPlaying>,
    model: &HudModel, clocks: &mut super::ott_footer::ClockLabels, measure: &dyn Measure,
    busy: Busy, mark: super::TransportMark) {
    let Some(playing) = playing else { return; };
    let mut content = now_playing_context(playing, model.wall_now_s);
    content.ordinal = super::ott_footer::visible_ordinal(content.ordinal, busy, mark);
    clocks.refresh_context(&content);
    if let Some(seconds) = model.wall_now_s {
        clocks.refresh_wall_minute(seconds);
    } else {
        clocks.refresh_wall(None);
    }
    clocks.refresh_ends(playing.ott.as_ref(), model.wall_now_s, None);
    let white = color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY);
    let dim = color(ott_ui::palette::Role::Text, theme::TEXT_SECONDARY);
    let x = layout.title.x;
    let width = layout.title.w;
    let title = TextView::new(content.title, hud::TITLE_SIZE, white).bold()
        .max_lines(hud::TITLE_MAX_LINES).with_measure(measure);
    let title_h = title.measure_h(width);
    title.draw(p, Rect::new(x, layout.title.y, width, title_h));
    let mut y = layout.title.y + title_h + hud::INFO_GAP;
    let kind = match content.kind {
        NowPlayingKind::Live => ott_platform::i18n::msg::modern_player_live(),
        NowPlayingKind::Replay => ott_platform::i18n::msg::modern_player_replay(),
        NowPlayingKind::Video => ott_platform::i18n::msg::modern_player_video(),
    };
    let mut meta = vec![kind.to_owned()];
    if !content.context.is_empty() { meta.push(content.context.to_owned()); }
    if let Some(ordinal) = content.ordinal { meta.push(format!("#{ordinal}")); }
    if playing.year > 0 { meta.push(playing.year.to_string()); }
    if playing.dur_ms > 0 { meta.push(super::classic::fmt_time(playing.dur_ms * 1_000_000, false)); }
    let meta = meta.join(" · ");
    let line_h = TextView::new("", hud::META_SIZE, dim).with_measure(measure).line_h();
    TextView::new(&meta, hud::META_SIZE, dim).max_lines(1).with_measure(measure)
        .draw(p, Rect::new(x, y, width, line_h));
    y += line_h + hud::INFO_GAP;
    let mut bx = x;
    let mut badges = 0;
    let mut badge = |text: String| {
        if badges >= hud::BADGE_MAX || bx > x + width - 120.0 { return; }
        let w = draw_badge(p, &text, bx, y, measure);
        if w > 0.0 { bx += w + hud::BADGE_GAP; badges += 1; }
    };
    if let Some(quality) = quality_badge(model.video_raster) { badge(quality.to_owned()); }
    if badges > 0 { y += hud::BADGE_H + 12.0; }
    let detail = if let Some(next) = content.next {
        format!("{} {next}", ott_platform::i18n::msg::modern_player_next())
    } else { content.description.to_owned() };
    if !detail.is_empty() && y + line_h < layout.detail.y + layout.detail.h {
        TextView::new(&detail, hud::CAPTION_SIZE, dim).max_lines(2)
            .with_measure(measure).draw(p, Rect::new(x, y, 760.0, layout.detail.h));
    }
    let right = SCR_W - x;
    let wall = clocks.wall().to_owned();
    if !wall.is_empty() {
        if let Ok(cs) = CString::new(wall) {
            Label::new(cs.as_ptr(), hud::CAPTION_SIZE, dim).h(HAlign::Right)
                .draw(p, Rect::new(right - 360.0, 48.0, 360.0, 30.0));
        }
    }
    if let Some(end) = ends_at(playing, model.wall_now_s) {
        if let Ok(cs) = CString::new(format!("Ends at {end}")) {
            Label::new(cs.as_ptr(), hud::CAPTION_SIZE, dim).h(HAlign::Right)
                .draw(p, Rect::new(right - 360.0, 82.0, 360.0, 30.0));
        }
    }
}

fn draw_controls_plex(p: Painter, layout: &Layout, controls: Controls, motion: &HudMotion,
    focused: Option<i32>, label: &str, measure: &dyn Measure) {
    let _clip = ott_ui::screen::ClipScope::open_in(p, layout.geometry.row);
    let white = color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY);
    let fill = theme::scrim_black(hud::CONTROL_FILL_ALPHA);
    for i in 0..BTN_N {
        let Some(rect) = layout.geometry.items[i as usize] else { continue; };
        let enabled = controls.enabled(i);
        if !enabled { continue; }
        let live = focused == Some(i);
        let r = if live { rect.scaled(motion.scale(i).max(1.0)) } else { rect };
        if live {
            p.rect(r, r.h * 0.5, fill, fill, 0.0);
            p.rring(r, r.h * 0.5, ott_ui::modern::card::FOCUS_RING_PX, white);
        }
        let ink = if live { white } else { theme::with_a(white, 0.78) };
        let icon = controls.icon(i);
        let isz = hud::CONTROL_ICON;
        icons::draw(p, icon, Rect::new(r.cx() - isz * 0.5, r.cy() - isz * 0.5, isz, isz), ink);
    }
    if let Some(i) = focused.filter(|_| !label.is_empty()) {
        if let Some(rect) = layout.geometry.items[i as usize] {
            if let Ok(cs) = CString::new(label) {
                let lw = measure.width_str(label, hud::CAPTION_SIZE, false) + 24.0;
                let lx = (rect.x + rect.w - lw).max(hud::MARGIN_X);
                let r = Rect::new(lx, rect.y - 40.0, lw, 34.0);
                p.rect(r, 17.0, fill, fill, 0.0);
                Label::new(cs.as_ptr(), hud::CAPTION_SIZE, white)
                    .h(HAlign::Center).draw(p, r);
            }
        }
    }
}

fn draw_playbar_plex(p: Painter, bar: &super::classic::Playbar, rail: Rect,
    measure: &dyn Measure) {
    let white = color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY);
    let dim = color(ott_ui::palette::Role::Text, theme::TEXT_SECONDARY);
    let track = theme::with_a(white, 0.24);
    let fill = color(ott_ui::palette::Role::Accent, theme::RESUME_FILL);
    let frac = if bar.dur_ns > 0 {
        (bar.pos_ns as f64 / bar.dur_ns as f64).clamp(0.0, 1.0) as f32
    } else { 0.0 };
    let cy = rail.y + rail.h * 0.5;
    p.rect(rail, rail.h * 0.5, track, track, 0.0);
    let fw = rail.w * frac;
    if fw > 0.0 {
        p.rrect(Rect::new(rail.x, rail.y, fw, rail.h), rail.h * 0.5, 0.0, fill);
    }
    let hx = rail.x + fw;
    let knob = if bar.knob == super::classic::Knob::Focused { 28.0 } else { 24.0 };
    p.rect(Rect::new(hx - knob * 0.5, cy - knob * 0.5, knob, knob), knob * 0.5,
        white, white, 0.0);
    let ty = rail.y + 40.0;
    let elapsed = super::classic::fmt_time(bar.pos_ns, false);
    if let Ok(cs) = CString::new(elapsed) {
        Label::new(cs.as_ptr(), theme::size::CAPTION, white).h(HAlign::Start)
            .draw(p, Rect::new(rail.x, ty, 240.0, 30.0));
    }
    let remaining = super::classic::fmt_time(bar.dur_ns - bar.pos_ns, true);
    if let Ok(cs) = CString::new(remaining) {
        Label::new(cs.as_ptr(), theme::size::CAPTION, dim).h(HAlign::Right)
            .draw(p, Rect::new(rail.x + rail.w - 240.0, ty, 240.0, 30.0));
    }
    let _ = measure;
}

fn draw_tabs_plex(p: Painter, has_chapters: bool, chrome: bool,
    state: impl Fn(i32) -> (bool, bool), layout: &Layout, measure: &dyn Measure) {
    if !chrome { return; }
    let env = super::classic::hud_env();
    let labels = [
        Some(ott_platform::i18n::msg::widgets_player_info()),
        has_chapters.then(ott_platform::i18n::msg::widgets_player_chapters),
    ];
    for (i, label) in labels.iter().enumerate() {
        let (Some(label), Some(rect)) = (label, layout.geometry.tabs.get(i).copied().flatten()) else { continue; };
        let (focused, selected) = state(i as i32);
        if let Ok(cs) = CString::new(*label) {
            ott_ui::widgets::TabPill::new(cs.as_ptr(), theme::size::CAPTION, rect)
                .focused(focused).selected(selected)
                .ground(ControlGround::Unkeyed).draw(&env, p);
        }
    }
    let _ = measure;
}

pub(super) fn draw_plex_hud(
    ps: &ott_media::route::PlaybackSession, model: &HudModel, row: &mut HudMotion,
    up: &crate::up_next::Countdown, slot: ControlSlot, busy: Busy, focus: GroupId,
    btn: i32, tab: i32, now: u32, transport: bool, measure: &dyn Measure,
    meta: ott_data::metadata::MetadataView<'_>, playing: Option<&NowPlaying>,
) {
    let p = Painter::root();
    row.ott_clock_labels.refresh_raster(model.video_raster);
    row.ott_clock_labels.refresh_media_rate(model.measured_media_bps);
    let focused = (focus == GROUP_ROW).then_some(btn);
    let label = focused_label(slot, focused);
    let tabs = if crate::chapters_panel::has_chapters(meta) { 2 } else { 1 };
    let base = super::classic::geometry(slot, row, tabs, measure);
    let layout = compose(base, slot, row, focused, label, playing, model.wall_now_s, measure);
    draw_plex_scrim(p, model.osd_opacity);
    let chrome = row.chrome_visible(now);
    let pc = p.alpha(row.preview.motion.chrome_alpha(now));
    row.reset_title();
    if transport {
        let mut bar = super::classic::Playbar::live(model, busy, focus, row.since_play_ms(now), now);
        if chrome {
            draw_information_plex(pc, &layout, playing, model, &mut row.ott_clock_labels,
                measure, busy, bar.mark);
            match slot {
                _ if failure_row_drawn(busy) => {},
                ControlSlot::Discs(controls) => draw_controls_plex(pc, &layout, controls,
                    row, focused, label, measure),
                ControlSlot::Skip(prompt) => crate::skip_pill::draw(row, pc, prompt,
                    focus == GROUP_ROW, measure),
                ControlSlot::UpNext(_) => crate::up_next::draw(ps, row, up, pc,
                    focus == GROUP_ROW, btn, now, measure),
            }
        }
        if !failure_row_drawn(busy) && shows_timeline(model, playing) {
            bar.clock_grow = row.preview.motion.clock_grow(now);
            bar.pos_ns = row.spring.apply(bar.pos_ns, now);
            let domain = super::classic::rail_domain(ott_machine::machine::UiMode::Modern, model, playing);
            domain.apply(&mut bar);
            draw_playbar_plex(p, &bar, layout.geometry.playbar, measure);
            super::classic::draw_scrub_preview_at(p, ps, model, row, bar, layout.geometry.playbar);
        }
    }
    draw_tabs_plex(pc, tabs > 1, chrome && !failure_row_drawn(busy),
        |i| super::classic::hud_tab_state(transport, focus, tab, i), &layout, measure);
}

pub(super) fn draw_panel(p: Painter, layout: &Layout, opacity: OsdOpacity) {
    super::osd::draw_background(p, layout.panel, opacity);
}

/// Split an existing information row; unknown clocks consume neither room nor gap.
fn clocked_frames(frame: Rect, clock: &str, measure: &dyn Measure) -> [Rect; 2] {
    if clock.is_empty() {
        return [Rect::new(frame.x, frame.y, 0.0, frame.h), frame];
    }
    let clock_w = measure.width_str(clock, theme::size::CAPTION, false)
        .next_up().ceil().min(frame.w);
    let body_w = (frame.w - clock_w - theme::space::SM).max(0.0);
    let items = [Item::new(clock_w), if body_w > 0.0 { Item::new(body_w) } else { Item::absent() }];
    let mut frames = [Rect::new(frame.x, frame.y, 0.0, frame.h); 2];
    for span in HStack::new(&items, theme::space::SM, Align::Leading(frame.x)).placed() {
        frames[span.i] = Rect::new(span.x, frame.y, span.w, frame.h);
    }
    frames
}

fn draw_clocked_text(p: Painter, frame: Rect, clock: &str, text: TextView<'_>,
    max_lines: usize, measure: &dyn Measure) {
    let [clock_frame, text_frame] = clocked_frames(frame, clock, measure);
    if clock_frame.w > 0.0 {
        TextView::new(clock, theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
            .max_lines(1).with_measure(measure).draw(p, clock_frame);
    }
    // compose measured the full-width title. Adding the clock may change its wrap,
    // but cannot grant another line beyond that existing measured allocation.
    let lines = ((frame.h / text.line_h()).round() as usize).min(max_lines);
    if lines > 0 && text_frame.w > 0.0 {
        text.max_lines(lines).draw(p, text_frame);
    }
}

/// Keep the real remaining/duration column separate from the programme title.
fn draw_programme_text(p: Painter, mut frame: Rect, clock: &str, end: &str,
    text: TextView<'_>, max_lines: usize, measure: &dyn Measure) {
    let width = measure.width_str(end, theme::size::CAPTION, false).min(frame.w * 0.2);
    if width > 0.0 {
        TextView::new(end, theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
            .max_lines(1).with_measure(measure).draw(p, Rect::new(frame.x + frame.w - width, frame.y, width, frame.h));
        frame.w = (frame.w - width - theme::space::SM).max(0.0);
    }
    draw_clocked_text(p, frame, clock, text, max_lines, measure);
}

pub(super) fn draw_information(p: Painter, layout: &Layout, playing: Option<&NowPlaying>,
    wall_now_s: Option<i64>, clocks: &mut super::ott_footer::ClockLabels, measure: &dyn Measure, busy: Busy,
    mark: super::TransportMark) {
    let Some(playing) = playing else { return; };
    let mut content = now_playing_context(playing, wall_now_s);
    content.ordinal = super::ott_footer::visible_ordinal(content.ordinal, busy, mark);
    clocks.refresh_context(&content);
    clocks.refresh_wall(wall_now_s);
    clocks.refresh_ends(playing.ott.as_ref(), wall_now_s, None);
    if let (Some(frame), Some(art)) = (layout.art, playing.ott.as_ref().and_then(|info| info.art.as_ref())) {
        let art = match art {
            ott_data::metadata::MediaArt::Plex { server, key } => ott_ui::widgets::Art::Thumb { sid: *server, key, res: (240, 240) },
            ott_data::metadata::MediaArt::Http { url } => ott_ui::widgets::Art::Http { url, res: (240, 240) },
            ott_data::metadata::MediaArt::Local { key } => ott_ui::widgets::Art::Local { key },
        };
        ott_ui::widgets::card_contained(p, frame, art, theme::space::XS);
    }
    let state = match content.kind {
        NowPlayingKind::Live => ott_platform::i18n::msg::modern_player_live(),
        NowPlayingKind::Replay => ott_platform::i18n::msg::modern_player_replay(),
        NowPlayingKind::Video => ott_platform::i18n::msg::modern_player_video(),
    };
    if layout.context.h > 0.0 {
        let mut context = layout.context;
        let technical = clocks.technical();
        let width = measure.width_str(technical, theme::size::CAPTION, false).min(context.w * 0.45);
        if width > 0.0 {
            TextView::new(technical, theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
                .max_lines(1).with_measure(measure).draw(p, Rect::new(context.x + context.w - width, context.y, width, context.h));
            context.w = (context.w - width - theme::space::MD).max(0.0);
        }
        let ordinal = content.ordinal.map(|value| value.to_string()).unwrap_or_default();
        let state_w = measure.width_str(state, theme::size::CAPTION, true).min(context.w);
        let ordinal_room = (context.w - state_w - theme::space::SM).max(0.0);
        let ordinal_item = if ordinal.is_empty() || ordinal_room == 0.0 { Item::absent() } else {
            Item::new(measure.width_str(&ordinal, theme::size::CAPTION, false)
                .next_up().ceil().min(ordinal_room))
        };
        let mut items = [Item::new(state_w), ordinal_item, Item::absent()];
        let used = HStack::new(&items, theme::space::SM, Align::Leading(context.x)).width();
        let context_room = (context.w - used - theme::space::SM).max(0.0);
        if !content.context.is_empty() && context_room > 0.0 { items[2] = Item::new(context_room); }
        for span in HStack::new(&items, theme::space::SM, Align::Leading(context.x)).placed() {
            let text = match span.i { 0 => state, 1 => &ordinal, _ => content.context };
            let view = TextView::new(text, theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
                .max_lines(1).with_measure(measure);
            let view = if span.i == 0 { view.bold() } else { view };
            view.draw(p, Rect::new(span.x, context.y, span.w, context.h));
        }
    }
    if layout.title.h > 0.0 {
        let title = TextView::new(content.title, theme::size::TITLE, ott_ui::palette::color(ott_ui::palette::Role::Text, theme::TEXT_PRIMARY))
            .bold().with_measure(measure);
        draw_programme_text(p, layout.title, clocks.current(), clocks.remaining(), title, layout.title_lines, measure);
    }
    if layout.detail.h > 0.0 {
        let detail = TextView::new(content.next.unwrap_or(content.description), theme::size::CAPTION, ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
            .max_lines(1).with_measure(measure);
        let detail = if content.next.is_some() {
            detail.lead(ott_platform::i18n::msg::modern_player_next(), ott_ui::palette::color(ott_ui::palette::Role::Muted, theme::TEXT_SECONDARY))
        } else { detail };
        draw_programme_text(p, layout.detail,
            if content.next.is_some() { clocks.next() } else { "" },
            if content.next.is_some() { clocks.next_duration() } else { "" }, detail, 1, measure);
    }
}

pub(super) fn draw_controls(p: Painter, layout: &Layout, controls: Controls, motion: &HudMotion,
    focused: Option<i32>, label: &str, measure: &dyn Measure) {
    let _clip = ott_ui::screen::ClipScope::open_in(p, layout.geometry.row);
    let env = super::classic::hud_env();
    for i in 0..BTN_N {
        let Some(rect) = layout.geometry.items[i as usize] else { continue; };
        if focused == Some(i) && controls.enabled(i) && !label.is_empty() {
            let empty = CString::default();
            let air = Button::pill_w_measured(&empty, theme::size::CAPTION, true, None, measure);
            let text = measure.fit_line(label, (rect.w - air).max(0.0), theme::size::CAPTION, true);
            Button::new(text.as_ptr(), theme::size::CAPTION, rect).icon(controls.icon(i))
                .focused(true).scale(motion.scale(i)).ground(ControlGround::Unkeyed).draw(&env, p);
        } else {
            TransportButton::new(i, rect).icon(controls.icon(i)).enabled(controls.enabled(i))
                .scale(motion.scale(i)).ground(ControlGround::Unkeyed).draw(&env, p);
        }
    }
}

#[cfg(test)]
#[path = "modern_tests.rs"]
mod tests;
