//! The Modern design system, with Plex as the reference.
//!
//! One typography scale, one card anatomy, one shelf rhythm and one set of player-HUD
//! tokens for every Modern source: Plex media, live OTT channels and provider folders.
//! The roles are semantic, not per-source overrides; callers name a role here rather
//! than a raw size or a second set of literals. Every rung resolves to the shared
//! `theme::size` ladder so Classic and Modern cannot drift into two typefaces/scales.
#![allow(dead_code)]

use std::os::raw::c_int;

/// One type scale for Modern hero, shelf headings, cards, badges and the player HUD.
pub mod type_scale {
    use super::c_int;
    use crate::theme;

    /// Full-bleed hero / player-HUD title.
    pub const HERO: c_int = theme::size::HERO;
    /// Screen and panel title.
    pub const TITLE: c_int = theme::size::TITLE;
    /// Shelf and category heading.
    pub const HEADING: c_int = theme::size::HEADLINE;
    /// Card title line (bold), media or live channel alike.
    pub const CARD_TITLE: c_int = theme::size::LABEL;
    /// Card meta / programme line.
    pub const CARD_META: c_int = theme::size::CAPTION;
    /// Badge, kinkicker and compact status text.
    pub const BADGE: c_int = theme::size::MICRO;
    /// HUD metadata / description copy.
    pub const HUD_META: c_int = theme::size::BODY;
    /// HUD secondary caption.
    pub const HUD_CAPTION: c_int = theme::size::CAPTION;
}

/// Shared card anatomy for landscape media, live channels and folder containers.
pub mod card {
    use crate::cards::{self, RowStyle};
    use crate::theme;

    /// Semantic origin of a Modern card. The anatomy below is identical for every
    /// variant; a source may only change how artwork fits its slot and whether a
    /// programme/progress line is meaningful.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        /// Plex film/episode/local media.
        Media,
        /// OTT live channel (landscape card with contained logo).
        Live,
        /// Provider/profile/folder container card.
        Folder,
    }

    /// How artwork occupies the card's art slot.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ArtFit {
        /// Cover-cropped poster/backdrop.
        Cover,
        /// Contained logo or placeholder that must not be cropped.
        Contain,
    }

    /// The complete, source-independent card role map used by tests and screens.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Anatomy {
        pub landscape: bool,
        pub width: f32,
        pub height: f32,
        pub gap: f32,
        pub radius: f32,
        pub focus_scale: f32,
        pub focus_ring_px: f32,
        pub artwork_inset: f32,
        pub title_size: i32,
        pub meta_size: i32,
        pub badge_size: i32,
        pub title_lines: usize,
        pub meta_lines: usize,
        pub progress_height: f32,
        pub has_programme_line: bool,
        pub has_progress: bool,
        pub art_fit: ArtFit,
    }

    /// The focus keyline every Modern card uses (live, Plex and folder alike).
    pub const FOCUS_RING_PX: f32 = 2.0;
    /// Logo/placeholder inset inside the card's art slot.
    pub const ARTWORK_INSET: f32 = 16.0;
    /// Titles clamp to at most two lines (TV-safe overflow rule).
    pub const TITLE_LINES: usize = 2;
    /// One meta/programme line under the title.
    pub const META_LINES: usize = 1;
    /// Progress bar thickness drawn over a card/row.
    pub const PROGRESS_HEIGHT: f32 = 6.0;

    /// One card anatomy for every Modern source. Media and live rows share every
    /// typographic, focus and layout role; only artwork fit and the presence of a
    /// programme/progress line reflect what the source actually supplies.
    pub const fn anatomy(kind: Kind) -> Anatomy {
        let (_landscape, art_fit, programme, progress) = match kind {
            Kind::Media => (true, ArtFit::Cover, false, true),
            Kind::Live => (true, ArtFit::Contain, true, true),
            Kind::Folder => (false, ArtFit::Contain, false, false),
        };
        Anatomy {
            landscape: _landscape,
            width: if _landscape { RowStyle::EPISODE.w } else { cards::GRID_STYLE.w },
            height: if _landscape { RowStyle::EPISODE.h } else { cards::GRID_STYLE.h },
            gap: if _landscape { RowStyle::EPISODE.gap } else { cards::GRID_STYLE.gap },
            radius: theme::CARD_RING_RAD,
            focus_scale: if _landscape { RowStyle::EPISODE.focus_scale } else { cards::GRID_STYLE.focus_scale },
            focus_ring_px: FOCUS_RING_PX,
            artwork_inset: ARTWORK_INSET,
            title_size: super::type_scale::CARD_TITLE,
            meta_size: super::type_scale::CARD_META,
            badge_size: super::type_scale::BADGE,
            title_lines: TITLE_LINES,
            meta_lines: META_LINES,
            progress_height: PROGRESS_HEIGHT,
            has_programme_line: programme,
            has_progress: progress,
            art_fit,
        }
    }

    /// The shared row style for a portrait (grid/folder) or landscape (still/live) shelf.
    pub fn row_style(landscape: bool) -> RowStyle {
        if landscape { RowStyle::EPISODE } else { cards::GRID_STYLE }
    }
}

/// Shelf/category rhythm shared by media and live shelves.
pub mod shelf {
    use crate::theme;

    /// Heading rung.
    pub const HEADING_SIZE: f32 = super::type_scale::HEADING as f32;
    /// Air above and below a shelf heading.
    pub const HEADING_AIR: f32 = theme::space::MD;
    /// One heading height for every shelf, whatever its cards contain.
    pub const HEADING_HEIGHT: f32 = HEADING_SIZE + 2.0 * HEADING_AIR;
    /// Vertical gap between categories/shelves.
    pub const ROW_GAP: f32 = theme::space::LG;
}

/// Player-HUD/OSD tokens shared by the Modern transport overlay.
pub mod hud {
    use super::c_int;

    pub const MARGIN_X: f32 = 72.0;
    /// Top scrim height and ink weight.
    pub const SCRIM_TOP_H: f32 = 320.0;
    pub const SCRIM_TOP_ALPHA: f32 = 0.52;
    /// Bottom scrim height and ink weight.
    pub const SCRIM_BOTTOM_H: f32 = 360.0;
    pub const SCRIM_BOTTOM_ALPHA: f32 = 0.88;

    /// Title block top and width.
    pub const TITLE_TOP: f32 = 40.0;
    pub const TITLE_W: f32 = 1100.0;
    pub const TITLE_H: f32 = 96.0;
    pub const TITLE_MAX_LINES: usize = 2;
    /// Context/meta block.
    pub const CONTEXT_TOP: f32 = 140.0;
    pub const CONTEXT_W: f32 = 900.0;
    pub const CONTEXT_H: f32 = 34.0;
    /// Description block.
    pub const DETAIL_TOP: f32 = 230.0;
    pub const DETAIL_W: f32 = 800.0;
    pub const DETAIL_H: f32 = 64.0;
    /// Vertical rhythm inside the information block.
    pub const INFO_GAP: f32 = 10.0;

    /// Transport control row and scrub rail.
    pub const RAIL_BOTTOM: f32 = 88.0;
    pub const RAIL_H: f32 = 6.0;
    pub const CONTROL_ROW_BOTTOM: f32 = 192.0;
    pub const CONTROL_ROW_H: f32 = 48.0;
    pub const CONTROL_GAP: f32 = 16.0;
    pub const CONTROL_ICON: f32 = 24.0;
    pub const CONTROL_FILL_ALPHA: f32 = 0.52;
    /// Grab area around the playbar.
    pub const GRAB_TOP_OFFSET: f32 = 44.0;
    pub const GRAB_H: f32 = 104.0;

    /// Quality/status badge.
    pub const BADGE_H: f32 = 32.0;
    pub const BADGE_RADIUS: f32 = 4.0;
    pub const BADGE_TEXT_PAD: f32 = 24.0;
    pub const BADGE_GAP: f32 = 8.0;
    pub const BADGE_MAX: usize = 4;
    pub const BADGE_ALPHA: f32 = 0.55;

    pub const TITLE_SIZE: c_int = super::type_scale::HERO;
    pub const META_SIZE: c_int = super::type_scale::HUD_META;
    pub const CAPTION_SIZE: c_int = super::type_scale::HUD_CAPTION;
    pub const BADGE_SIZE: c_int = super::type_scale::BADGE;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{self, RowStyle};

    #[test]
    fn media_live_and_folder_share_one_type_scale() {
        assert_eq!(type_scale::CARD_TITLE, crate::theme::size::LABEL);
        assert_eq!(type_scale::CARD_META, crate::theme::size::CAPTION);
        assert_eq!(type_scale::HEADING, crate::theme::size::HEADLINE);
        assert_eq!(type_scale::HUD_META, crate::theme::size::BODY);
        assert_eq!(hud::TITLE_SIZE, type_scale::HERO);
        assert_eq!(hud::BADGE_SIZE, type_scale::BADGE);
    }

    #[test]
    fn media_and_live_cards_have_identical_anatomy_and_focus_ring() {
        let media = card::anatomy(card::Kind::Media);
        let live = card::anatomy(card::Kind::Live);
        assert_eq!(media.art_fit, card::ArtFit::Cover);
        assert_eq!(live.art_fit, card::ArtFit::Contain);
        // Everything that gives the two sources one visual language is shared.
        assert_eq!(media.landscape, live.landscape);
        assert_eq!((media.width, media.height, media.gap), (live.width, live.height, live.gap));
        assert_eq!(media.focus_scale, live.focus_scale);
        assert_eq!(media.artwork_inset, live.artwork_inset);
        assert_eq!(media.badge_size, live.badge_size);
        assert_eq!(media.progress_height, live.progress_height);
        assert_eq!(media.title_size, live.title_size);
        assert_eq!(media.meta_size, live.meta_size);
        assert_eq!(media.focus_scale, live.focus_scale);
        assert_eq!(media.focus_ring_px, card::FOCUS_RING_PX);
        assert_eq!(media.radius, live.radius);
        assert_eq!(media.title_lines, 2);
        assert_eq!(media.meta_lines, 1);
        assert!(live.has_programme_line);
        assert!(media.has_progress);
    }

    #[test]
    fn folder_cards_borrow_the_same_radius_badge_and_focus_keyline() {
        let folder = card::anatomy(card::Kind::Folder);
        let media = card::anatomy(card::Kind::Media);
        assert_eq!(folder.radius, media.radius);
        assert_eq!(folder.focus_ring_px, media.focus_ring_px);
        assert_eq!(folder.title_size, media.title_size);
        assert_eq!(folder.meta_size, media.meta_size);
        assert_eq!(folder.art_fit, card::ArtFit::Contain);
        assert!(!folder.landscape);
    }

    #[test]
    fn shelf_heading_rhythm_is_one_constant() {
        assert_eq!(shelf::HEADING_HEIGHT, type_scale::HEADING as f32 + 2.0 * crate::theme::space::MD);
        let portrait = card::row_style(false);
        let landscape = card::row_style(true);
        assert_eq!((portrait.w, portrait.gap), (cards::GRID_STYLE.w, cards::GRID_STYLE.gap));
        assert_eq!((landscape.w, landscape.h, landscape.gap), (420.0, 236.0, 28.0));
        assert_eq!(portrait.w, RowStyle::HOME.w);
        assert_eq!(portrait.focus_scale, landscape.focus_scale);
    }
}
