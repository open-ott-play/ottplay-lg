//! The player transport's **overflow menu**: a Classic full-page list or Modern anchored
//! popover, presenting the same [`TableView`] and keyed form. It only REPORTS the
//! chosen [`Action`]; `app.rs` performs it, exactly as the profile menu did before it became
//! an owned surface (`crate::screens::account_menu`, restructure phase 10).
//!
//! # Why an overflow menu exists at all
//!
//! **Stats for nerds**, the diagnostics overlay (`crate::app::diagnostics`), needs a home a stranger can
//! find, because it is how this app gets bug reports off televisions nobody here owns — every other
//! diagnostic surface in the codebase (the `/tmp/plxnative-*` triggers, the remote FIFO, the
//! capture stream) is compiled out of RELEASE builds by the `devtriggers` feature, which is what a
//! user installs. "Press `…`, turn Stats for nerds on, photograph the screen" is a sentence that
//! fits in a GitHub reply and needs no ssh, no root and no rebuild.
//!
//! It held that one row for a while, and a menu with one row is not a mistake either: the
//! alternative — hanging the toggle off a hidden key chord — is undiscoverable by exactly the
//! people who would report the bug, and the alternative to THAT is a fourth disc for a control most
//! users touch once. Overflow is what a `…` means.
//!
//! # A root with a Quality row, a Quality page, and the two row idioms they are drawn in
//!
//! **Quality leads.** It is the primary playback control this popover exists to reach — a rung
//! picked here re-routes the picture that is on screen right now (see below). On the ROOT it is one
//! headerless drill-in row ([`MoreRow::OpenQuality`]) whose value is the choice then what is playing ("Original · Converted", [`quality_readout`]);
//! RIGHT or OK pushes the **Quality page** (a title band, then the rungs). **Options** trails it on
//! the root: the diagnostics switch is an overflow affordance, something a viewer reaches for once,
//! to photograph a bug, not a control anyone returns to.
//!
//! **Playback speed** follows Quality, in the same idiom: a drill-in row reading out the current
//! speed, onto a page of Plex Web's speeds (0.5× to 2×) with the current one checked — those this
//! playback can play ([`ott_media::player::speed_offer`]), and no row at all where that is only 1x.
//! It is offered under Force Direct Play too, where it is the root's first row, because a speed changes
//! how fast the picture plays and not what the server sends. A pick reloads the stream at the
//! viewer's position, with the picture retimed and the sound time-stretched by the app
//! ([`ott_media::player::set_play_rate`]).
//!
//! **Quality** (the page) is the [`ott_media::route::Quality`] ladder — Original, fixed rungs, and Auto once its
//! playback readiness gate opens — and its rows carry
//! [`Row::checked`]'s LEADING checkmark, which means "the active one of several". That is the same
//! design-system rule from the other side: **a mark says where you are and a word says what is set,
//! and no row says both**, which is why a rung's rate rides inside its own label rather than in a
//! trailing value beside the mark. (The Options row drew as a PAIR OF MARKS for one day, a ring
//! ticked when on; those assets were deleted the same evening — see [`ott_ui::icons`].)
//!
//! **Options** holds switches. Its row carries [`Row::toggle`], so it states itself as the WORD
//! `On`/`Off` at the row's trailing edge. It is a STATE, not a destination: a chevron would promise
//! a page behind the row and there is none.
//!
//! Modern keeps the anchored popover. Classic uses the shared full-page list/caption/description
//! geometry. Both retain the same [`ott_ui::page_stack::PageStack`] and keyed actions: BACK or
//! LEFT means "up one page", and BACK at the root dismisses. Classic's pointer footer follows
//! that same contract; Modern retains its title-band target. The [`TableView`] scrolls when needed.
//!
//! A rung closes the menu on commit (opening the page does not), so the read-out is never what confirms the press: the
//! overlay appearing behind the dismissed panel — or, for a rung, the next play routing differently
//! — is.
//!
//! # What a picked rung does, and what it deliberately does not
//!
//! It is a ROUTING policy, not a number handed to the transcoder: over-ceiling content loses direct
//! play *and* the container remux, which is the only way a cap can bind at all. Original preserves
//! the source unchanged. Auto is exposed only through `route::auto_quality_ready()`, the named
//! fail-closed gate owned by the integrated HLS prime/swap path. The whole argument is
//! [`ott_media::route::Quality`]'s doc.
//!
//! It binds every future play, **and it re-decides the one on screen** — because this menu is the
//! ladder's only entry point, so a rung that waited for the next play would be a control that
//! visibly does nothing everywhere it can be reached. `route::set_quality` re-asks the routing
//! question with the new rung and reloads only when the answer changed; picking a HIGHER rung than
//! the picture already satisfies does nothing at all. That is a user-initiated switch and not an
//! adaptive one — nothing measures a link or moves a rung on its own.
#![allow(non_upper_case_globals)]
use ott_ui::frame::Budget;
use ott_media::player::video_geometry::{PictureMode, Transform, Zoom};
use ott_ui::geom::IndexElem;
use ott_machine::machine::{Cx, EntryId, FocusKey, GroupId, Host, Measure};
use ott_ui::screen::{At, Dir, DrawFrame, Focusable, GroupSpec, Part, Placed, Step};
use ott_ui::form::{Activation, Form, FormId, FormSection, FormTable, RowKey, RowKind};
use ott_ui::page_stack::{
    self, popover_group_of, popover_groups, popover_neighbour, popover_place,
    popover_register_stops, popover_seat, PageStack, PopoverPanel,
};
use ott_ui::panel_motion::PanelMotion;
use ott_ui::table::Row;
use ott_ui::{theme, Rect};
use ott_machine::machine::UiMode;
#[path = "more_menu_classic.rs"]
mod classic;


/// What the highlighted row does on OK.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    None,
    /// Open the current OTT catalogue without replacing the admitted playback.
    OpenCatalog,
    OpenSettings,
    Playback(PlaybackMenuAction),
    /// Open the existing track panel without changing playback or track selection.
    OpenTracks(crate::player_hud::command::TrackTab),
    /// flip `crate::app::diagnostics`'s overlay on/off
    ToggleStats,
    /// The original's "Return to the previous channel": the same channel step CH− makes.
    PreviousChannel,
    /// The original's "Exit player": ends this playback and returns to where it came from.
    ExitPlayback,
    /// The original's "Full screen": closes this panel and returns to the video behind it.
    FullScreen,
    /// select a rung of the playback-quality ladder ([`ott_media::route::set_quality`])
    SetQuality(ott_media::route::Quality),
    /// select a playback speed, in thousandths (one of [`ott_media::player::PLAY_RATES`];
    /// [`ott_media::player::set_play_rate`])
    SetSpeed(i32),
    /// **Lab builds only** — snapshot and upload the diagnostic ring (`crate::lab`). Here as well
    /// as in `account_menu` because the account menu is unreachable during playback, and playback
    /// is what a Cloud Test Lab session is usually reproducing.
    SendDiagnostics,
}

/// **A drill-in page of the More menu** — the form's `Dest`. The root is the empty page stack, not
/// a value of this type (`docs/player-submenus.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorePage {
    /// The playback-quality ladder: one checked-rung row per rung ([`MoreRow::Act`] of a
    /// [`Action::SetQuality`]).
    Quality,
    /// The playback speeds, slowest first, Normal checked by default ([`MoreRow::Act`] of a
    /// [`Action::SetSpeed`]).
    Speed,
    Picture,
    Zoom,
}

impl MorePage {
    /// The title band's text.
    fn title(self) -> String {
        match self {
            Self::Quality => ott_platform::i18n::msg::widgets_menu_quality().to_string(),
            Self::Speed => ott_platform::i18n::msg::widgets_menu_speed().to_string(),
            Self::Picture => ott_platform::i18n::msg::widgets_menu_picture().to_string(),
            Self::Zoom => ott_platform::i18n::msg::widgets_menu_zoom().to_string(),
        }
    }

    /// A stable small number for the replay canon. Never reordered: recordings hash it.
    fn code(self) -> u32 {
        match self {
            Self::Quality => 1,
            Self::Speed => 2,
            Self::Picture => 3,
            Self::Zoom => 4,
        }
    }
}

/// A row's identity on either page: the Quality drill-in on the root, or a row that commits an
/// [`Action`] (a rung on the Quality page, an Options switch on the root).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreRow {
    /// The root's Quality row ([`MorePage::Quality`]): reads out the choice and what is playing.
    OpenQuality,
    /// The root's Playback speed row ([`MorePage::Speed`]): reads out the current speed.
    OpenSpeed,
    OpenPicture,
    OpenZoom,
    Picture(PictureMode),
    Zoom(Zoom),
    Act(Action),
}

/// What OK on the highlighted row did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreOk {
    /// Perform this action; the container dismisses the panel (a rung pick and the Options rows
    /// close it, exactly as before the Quality page existed).
    Action(Action),
    /// A Nav row opened a page: the panel stays, with its rows replaced.
    Navigated,
    /// Addressed native geometry edit; keep the panel and its accepted checks until the reply.
    Geometry(Transform),
    Inert,
}

type MoreForm = Form<MoreRow, Action, MorePage>;
type MoreSection = ott_ui::form::FormSection<MoreRow, Action, MorePage>;
type MoreTable = FormTable<MoreRow, Action, MorePage>;

/// Source-dependent actions offered by the application to the current More panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackMenuAction { Categories, Guide, Records, TogglePause, ReloadStream, ReturnLive,
    Chapters, FromBeginning, GoToDetail, Description, Favorites }
impl PlaybackMenuAction {
    pub const ALL: [Self; 11] = [Self::Categories, Self::Guide, Self::Records,
        Self::TogglePause, Self::ReloadStream, Self::ReturnLive,
        Self::Chapters, Self::FromBeginning, Self::GoToDetail, Self::Description, Self::Favorites];
    pub fn key(self) -> u32 { match self {
        Self::Categories => 40, Self::Guide => 41, Self::Records => 42,
        Self::TogglePause => 43, Self::ReloadStream => 44, Self::ReturnLive => 45,
        Self::Chapters => 46, Self::FromBeginning => 47, Self::GoToDetail => 48,
        Self::Description => 49, Self::Favorites => 50,
    }}
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaybackMenuCapabilities {
    pub categories: bool,
    pub guide: bool,
    pub records: bool,
    pub toggle_pause: bool,
    pub reload_stream: bool,
    pub return_live: bool,
    /// Classic alternatives to existing player controls; supplied by the app's current-source gate.
    pub chapters: bool,
    pub from_beginning: bool,
    pub go_to_detail: bool,
    pub description: bool,
    pub favorites: bool,
}
impl PlaybackMenuCapabilities {
    pub fn contains(self, action: PlaybackMenuAction) -> bool { match action {
        PlaybackMenuAction::Categories => self.categories,
        PlaybackMenuAction::Guide => self.guide,
        PlaybackMenuAction::Records => self.records,
        PlaybackMenuAction::TogglePause => self.toggle_pause,
        PlaybackMenuAction::ReloadStream => self.reload_stream,
        PlaybackMenuAction::ReturnLive => self.return_live,
        PlaybackMenuAction::Chapters => self.chapters,
        PlaybackMenuAction::FromBeginning => self.from_beginning,
        PlaybackMenuAction::GoToDetail => self.go_to_detail,
        PlaybackMenuAction::Description => self.description,
        PlaybackMenuAction::Favorites => self.favorites,
    }}
    fn canon(self, c: &mut ott_machine::machine::Canon) {
        for action in PlaybackMenuAction::ALL { c.bool(self.contains(action)); }
    }
}

/// Track menu offers derived from the current playback owner, never a browsed item.
/// Empty or not-yet-known inventory offers neither menu; a later publication can add it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrackMenuAvailability {
    audio: bool,
    subtitles: bool,
}
impl TrackMenuAvailability {
    fn from_counts(audio: usize, subtitles: usize) -> Self {
        Self { audio: audio > 1, subtitles: subtitles > 0 }
    }

    pub fn for_playback(ps: &ott_media::route::PlaybackSession, meta: ott_data::metadata::MetadataView<'_>) -> Self {
        use ott_media::{ff::inspect::TrackKind, route::{self, TrackAvailability}};
        let embedded_counts = |external: &route::ExternalTracks| {
            let inventory = external.inventory();
            let audio = inventory.audio.iter().filter(|track|
                external.availability(TrackKind::Audio, track.ordinal) == TrackAvailability::Supported).count();
            let subtitles = inventory.subtitles.iter().filter(|track|
                external.availability(TrackKind::Subtitle, track.ordinal) == TrackAvailability::Supported).count();
            (audio, subtitles)
        };
        // Match the track panel's owner precedence and available HLS candidates;
        // ordinary external playback must not borrow retained Plex metadata.
        if let Some(hls) = route::hls_track_catalog(ps) {
            // Discovered HLS tracks remain inspectable when this transport or
            // decoder cannot select them. The picker displays those rows as
            // unavailable; its addressed admission still enforces capability.
            let (audio, subtitles) = hls.embedded_tracks().map_or((0, 0), |external|
                (external.inventory().audio.len(), external.inventory().subtitles.len()));
            return Self::from_counts(hls.rows().len() + audio, hls.subtitle_rows().len() + subtitles);
        }
        if let Some(external) = route::external_tracks(ps) {
            let (audio, subtitles) = embedded_counts(external);
            return Self::from_counts(audio, subtitles + external.local_subtitles().len());
        }
        let Some(item) = meta.playing().filter(|item|
            route::playback_request_identity(ps) == Some((item.sid, item.rk.as_str()))) else {
            return Self::default();
        };
        let subtitles = item.subs.iter().filter(|stream|
            !stream.external || stream.sidecar_renderable() || route::is_transcoding(ps)).count();
        Self::from_counts(item.audio.len(), subtitles)
    }

    fn offers(self, action: Action) -> bool {
        match action {
            Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => self.audio,
            Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles) => self.subtitles,
            _ => true,
        }
    }
}

/// Presentation facts captured at the same ordinary open/rebuild boundary as the rows.
/// Relabelling must not poll the player, preference globals, or the diagnostics callback.
#[derive(Clone, Copy)]
struct MorePresentationFacts {
    playing_quality: ott_media::route::PlayingQuality,
    source_decodable: bool,
    stats_on: bool,
}
impl MorePresentationFacts {
    fn capture(ps: &ott_media::route::PlaybackSession) -> Self {
        Self {
            playing_quality: ott_media::route::playing_quality(ps),
            source_decodable: ott_media::route::source_decodable(ps),
            stats_on: is_on(Action::ToggleStats),
        }
    }
}

/// The menu's whole state, owned by the container that mounts this panel — the modal PHASE and the
/// appear spring belong to `ui::containers::modal::ModalStack` now, not to this struct; `draw`
/// takes the appear fraction as a parameter instead of stepping its own `Popover`.
/// The panel's width is the shared menu rule (`TableView::menu_panel_width`): it hugs the widest
/// row, capped at `MENU_MAX_W`, and every row must fit the cap in every language
/// (`every_row_fits_the_panel_in_every_language`).

pub struct MoreMenuState {
    /// The rows AND the action each one commits, declared together ([`root_form`],
    /// [`quality_form`]) — the row SET varies (the Quality ladder is built from
    /// `route::available_quality_ladder`, and Force Direct Play drops it), so a row is found by its
    /// identity ([`MoreRow`]'s [`FormId`] key), never by a position. One table serves the page that
    /// is showing. The table is main-thread-only, like every other panel's.
    form: MoreTable,
    presentation: MorePresentationFacts,
    classic_chrome: classic::Chrome,
    /// The row set the form was last built from (what [`rows_for`] answered), so a live change to
    /// it — Auto's readiness gate opening, Force Direct Play flipping — is noticed and the panel
    /// rebuilt and RESIZED ([`Self::refresh`]) rather than left showing a ladder that has moved.
    rows: Vec<Action>,
    /// Whether these rows are the ORIGINAL player's screen menu (the LEFT overlay) rather than
    /// this application's player menu. They are one panel with two row sets, not two panels: the
    /// classic presentation, the placement and the keys are shared, only which rows are built differs.
    screen_menu: bool,
    visibility: crate::menu_visibility::Visibility,
    catalog_available: bool,
    playback_capabilities: PlaybackMenuCapabilities,
    playback_failure: Option<(PlaybackMenuAction, String)>,
    // Generic menu probes have no metadata view. Real player overlays always supply
    // Some on construction and refresh it before handling an action.
    track_availability: Option<TrackMenuAvailability>,
    geometry: Option<Transform>,
    geometry_pending: bool,
    geometry_failed: bool,
    forced: bool,
    /// The rung the root's Quality row reads out and the Quality page checks, as of the last build.
    current: ott_media::route::Quality,
    /// The speed the root's Playback speed row reads out and the Speed page checks, as of the last
    /// build ([`ott_media::player::play_rate_permille`]).
    speed: i32,
    /// The speeds this playback offers ([`ott_media::player::speed_offer`]); empty hides the row.
    speeds: Vec<i32>,
    /// The pages pushed above the root, outermost first (empty = the root): each remembers the row
    /// that opened it and the scroll it was left at ([`page_stack`]).
    pages: PageStack<MorePage, MoreRow>,
    /// The card's resize and the page slide ([`ott_ui::panel_motion`]), the same one the track
    /// menu uses: a row set that changes height animates the top edge, bottom and right stay on the
    /// anchor, and a push or pop slides the two pages.
    motion: PanelMotion,
    /// The opener's rect, handed in when the menu opened ([`Self::with_anchor`]) and never read from
    /// anywhere again: a stand-in taking the HUD row cannot move an open panel.
    anchor: Rect,
    /// The side of [`Self::anchor`] the panel took, as of the last placement: where its rise comes from.
    side: std::cell::Cell<ott_ui::popover::Side>,
}

/// **The tallest page this menu shows with app-owned rows** — the Quality page, its title band,
/// seven rungs (Auto first) and the table's padding: 536 px in English. It decides the SIDE of the
/// opener the panel opens on (`ott_ui::popover::anchor_panel`'s `need_h`), so it is the same on
/// every page. 600 leaves room for a longer label that wraps. Classic's room above its row is 710,
/// which this stays under, so classic opens upward. `pub(crate)` because the HUD lint places this
/// menu with it (`hud_format::lint_menus`, M2), through [`place_panel`].
pub(crate) const NEED_H: f32 = 600.0;

/// **The one call of the shared placer for this menu**: a panel of `size` beside `anchor`, on the side
/// [`NEED_H`] decides, `PLAYER_MENU_GAP` away, inside `SAFE`. The live panel
/// ([`MoreMenuState::panel_rect`]), the overscan audit ([`overscan_rects`]) and the HUD lint
/// (`hud_format::lint_menus`) all place through it, so none can drift from another.
pub(crate) fn place_panel(anchor: Rect, size: (f32, f32)) -> ott_ui::popover::Anchored {
    ott_ui::popover::anchor_panel(
        anchor,
        size,
        NEED_H,
        theme::layout::PLAYER_MENU_GAP,
        ott_ui::popover::Placement::PLAYER_MENU,
    )
}

/// The hand-assigned focus key of each row. `SetQuality` rungs are an exhaustive match, so a new
/// rung cannot compile without claiming a key; none of these is a discriminant, a position or a
/// hash, so reordering the menu moves no key.
impl FormId for Action {
    fn key(&self) -> RowKey {
        use ott_media::route::Quality;
        RowKey(match self {
            Action::None => 0,
            Action::ToggleStats => 1,
            Action::SendDiagnostics => 2,
            Action::OpenCatalog => 5,
            Action::OpenSettings => 36,
            Action::Playback(action) => action.key(),
            Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => 8,
            Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles) => 9,
            Action::SetQuality(Quality::Auto) => 10,
            Action::SetQuality(Quality::Original) => 11,
            Action::SetQuality(Quality::P1080High) => 12,
            Action::SetQuality(Quality::P1080) => 13,
            Action::SetQuality(Quality::P720) => 14,
            Action::SetQuality(Quality::P720Low) => 15,
            Action::SetQuality(Quality::P480) => 16,
            // 20..=26 by the speed's place in the ladder; a value off the ladder is never offered
            Action::PreviousChannel => 51,
            Action::ExitPlayback => 52,
            Action::FullScreen => 53,
            Action::SetSpeed(r) => {
                20 + ott_media::player::PLAY_RATES.iter().position(|x| *x == *r).map_or(9, |i| i as u32)
            }
        })
    }
}

impl FormId for MoreRow {
    fn key(&self) -> RowKey {
        match self {
            // free in `Action`'s key space (0..=2, 5, 8..=16, 20..=29, 36 and 40..=48)
            MoreRow::OpenQuality => RowKey(3),
            MoreRow::OpenSpeed => RowKey(4),
            MoreRow::OpenPicture => RowKey(6),
            MoreRow::OpenZoom => RowKey(7),
            MoreRow::Picture(PictureMode::Fit) => RowKey(30),
            MoreRow::Picture(PictureMode::Fill) => RowKey(31),
            MoreRow::Zoom(Zoom::X100) => RowKey(32),
            MoreRow::Zoom(Zoom::X125) => RowKey(33),
            MoreRow::Zoom(Zoom::X150) => RowKey(34),
            MoreRow::Zoom(Zoom::X175) => RowKey(35),
            MoreRow::Act(a) => a.key(),
        }
    }
}

/// Is the Quality row offered? Force Direct Play never offers one (no rung can change what plays),
/// and an empty ladder has nothing to open onto — a row leading to an empty page would read as a
/// menu that failed to load.
fn quality_offered(rows: &[Action], forced: bool) -> bool {
    !forced && rows.iter().any(|a| matches!(a, Action::SetQuality(_)))
}

/// The ROOT as a pure form: the Quality and Playback speed drill-ins (headerless, like the
/// Subtitles root's Style — each reads out its current choice as its value, Quality also what is
/// playing), then Options.
#[cfg(test)]
fn root_form_for(
    ps: &ott_media::route::PlaybackSession,
    rows: &[Action],
    forced: bool,
    current: ott_media::route::Quality,
    speed: i32,
    speeds: &[i32],
    visibility: crate::menu_visibility::Visibility,
    geometry: Option<Transform>,
) -> MoreForm {
    root_form_with_feedback(&MorePresentationFacts::capture(ps), rows, forced, current, speed, speeds, visibility, geometry, None)
}

fn root_form_with_feedback(
    presentation: &MorePresentationFacts,
    rows: &[Action],
    forced: bool,
    current: ott_media::route::Quality,
    speed: i32,
    speeds: &[i32],
    visibility: crate::menu_visibility::Visibility,
    geometry: Option<Transform>,
    failure: Option<(PlaybackMenuAction, &str)>,
) -> MoreForm {
    let quality = FormSection::new("").item_if(
        quality_offered(rows, forced) && visibility.visible(crate::menu_visibility::Item::Quality),
        MoreRow::OpenQuality,
        RowKind::Nav(MorePage::Quality),
        Action::None,
        Row::new(ott_platform::i18n::msg::widgets_menu_quality()).value(quality_readout(presentation, current)),
    )
    // Offered under Force Direct Play too: a speed changes how fast the picture plays, not what
    // the server sends. Not offered where this playback cannot play any speed but 1x
    // (`player::speed_offer`): a row that cannot change the outcome is not shown.
    .item_if(
        speeds.len() > 1 && visibility.visible(crate::menu_visibility::Item::Speed),
        MoreRow::OpenSpeed,
        RowKind::Nav(MorePage::Speed),
        Action::None,
        Row::new(ott_platform::i18n::msg::widgets_menu_speed()).value(speed_label(speed)),
    );
    let mut form = Form::new().section(quality);
    if let Some(value) = geometry {
        form = form.section(FormSection::new("")
            .item(MoreRow::OpenPicture, RowKind::Nav(MorePage::Picture), Action::None,
                Row::new(ott_platform::i18n::msg::widgets_menu_picture()).value(picture_label(value.mode)))
            .item(MoreRow::OpenZoom, RowKind::Nav(MorePage::Zoom), Action::None,
                Row::new(ott_platform::i18n::msg::widgets_menu_zoom()).value(zoom_label(value.zoom))));
    }
    form.section(options_form(presentation, rows, visibility, failure))
}

/// The menu's own rows — the section the `…` popover and the original's screen menu share, so the
/// two differ by their ROW SET only, never by a row's kind or its read-out.
fn options_form(
    presentation: &MorePresentationFacts,
    rows: &[Action],
    visibility: crate::menu_visibility::Visibility,
    failure: Option<(PlaybackMenuAction, &str)>,
) -> MoreSection {
    options_form_with(presentation, rows, visibility, failure, false)
}

/// The row's own line in the left panel of the ORIGINAL's screen menu — its title and
/// description, as its own `#listDetail` shows them. Rows this application adds (the Plex
/// player's) have no such copy and are named by their label alone.
fn screen_menu_detail(a: Action) -> Option<&'static str> {
    match a {
        Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => Some(ott_platform::i18n::msg::ott_menu_row_audio()),
        Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles) => Some(ott_platform::i18n::msg::ott_menu_row_subtitles()),
        Action::Playback(PlaybackMenuAction::TogglePause) => Some(ott_platform::i18n::msg::ott_menu_row_pause()),
        Action::Playback(PlaybackMenuAction::ReloadStream) => Some(ott_platform::i18n::msg::ott_menu_row_live()),
        Action::Playback(PlaybackMenuAction::Categories) => Some(ott_platform::i18n::msg::ott_menu_row_categories()),
        Action::Playback(PlaybackMenuAction::Guide) => Some(ott_platform::i18n::msg::ott_menu_row_guide()),
        Action::Playback(PlaybackMenuAction::Records) => Some(ott_platform::i18n::msg::ott_menu_row_records()),
        Action::Playback(PlaybackMenuAction::Description) => Some(ott_platform::i18n::msg::ott_menu_row_description()),
        Action::Playback(PlaybackMenuAction::Favorites) => Some(ott_platform::i18n::msg::ott_menu_row_favorites()),
        Action::OpenCatalog => Some(ott_platform::i18n::msg::ott_menu_row_catalog()),
        Action::OpenSettings => Some(ott_platform::i18n::msg::ott_menu_row_settings()),
        _ => None,
    }
}

/// The remote key the ORIGINAL binds to this row and its menu shows beside it: its number
/// badge (0-9) or its colour (`BLUE`, `RED`, `GREEN`; `YELLOW` is the media library, which has
/// no row here). This application draws no colour swatch, so the badge is its WORD at the row's
/// leading edge, and `screen_menu_binding` below is the same word's key.
fn screen_menu_hint(a: Action) -> Option<&'static str> {
    match a {
        Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => Some("1"),
        Action::PreviousChannel => Some("3"),
        Action::Playback(PlaybackMenuAction::ReloadStream) => Some("7"),
        Action::Playback(PlaybackMenuAction::Categories) => Some("BLUE"),
        Action::Playback(PlaybackMenuAction::Guide) => Some("RED"),
        Action::Playback(PlaybackMenuAction::Records) => Some("GREEN"),
        Action::OpenSettings => Some("9"),
        Action::ExitPlayback => Some("0"),
        _ => None,
    }
}

/// The ORIGINAL's key bindings (`contracts/classic-screen-menu-v1.json`'s `bindings`) for the
/// rows this application's screen menu has: the remote's number buttons (`sym` is the ASCII
/// digit — `consts::classify` does not spell digits, the PIN keypad reads them the same way) and
/// the measured colour buttons (`wcode` 486 RED, 487 GREEN, 488 YELLOW, 489 BLUE). The
/// original's `2` (information), `8` (restart player, no action here), `5`/`6` (PiP) and `YELLOW`
/// (the media library, no row here) stay unbound rather than being reassigned.
fn screen_menu_binding(sym: u32, wcode: u32) -> Option<Action> {
    if let Ok(digit) = u8::try_from(sym) {
        if !digit.is_ascii_digit() { return colour_binding(sym, wcode); }
        return match digit {
            b'1' => Some(Action::OpenTracks(crate::player_hud::command::TrackTab::Audio)),
            b'3' => Some(Action::PreviousChannel),
            b'7' => Some(Action::Playback(PlaybackMenuAction::ReloadStream)),
            b'9' => Some(Action::OpenSettings),
            b'0' => Some(Action::ExitPlayback),
            _ => None,
        };
    }
    colour_binding(sym, wcode)
}

fn colour_binding(sym: u32, wcode: u32) -> Option<Action> {
    match ott_ui::consts::remote_button(sym, wcode)? {
        ott_ui::consts::RemoteButton::Blue => Some(Action::Playback(PlaybackMenuAction::Categories)),
        ott_ui::consts::RemoteButton::Red => Some(Action::Playback(PlaybackMenuAction::Guide)),
        ott_ui::consts::RemoteButton::Green => Some(Action::Playback(PlaybackMenuAction::Records)),
        _ => None,
    }
}

fn options_form_with(
    presentation: &MorePresentationFacts,
    rows: &[Action],
    visibility: crate::menu_visibility::Visibility,
    failure: Option<(PlaybackMenuAction, &str)>,
    screen_menu: bool,
) -> MoreSection {
    let mut options = FormSection::new(ott_platform::i18n::msg::widgets_menu_options());
    let visible_failure_row = failure.is_some_and(|(action, _)| rows.contains(&Action::Playback(action))
        && (action != PlaybackMenuAction::Categories || visibility.visible(crate::menu_visibility::Item::Categories)));
    if !visible_failure_row {
        if let Some((_, note)) = failure { options = options.note(note); }
    }
    for a in rows.iter().copied().filter(|a| !matches!(a, Action::SetQuality(_))) {
        let item = match a {
            Action::Playback(PlaybackMenuAction::Categories) => Some(crate::menu_visibility::Item::Categories),
            Action::Playback(PlaybackMenuAction::Description) => Some(crate::menu_visibility::Item::Description),
            Action::Playback(PlaybackMenuAction::Favorites) => Some(crate::menu_visibility::Item::Favorites),
            Action::ToggleStats => Some(crate::menu_visibility::Item::Stats),
            Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => Some(crate::menu_visibility::Item::Audio),
            Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles) => Some(crate::menu_visibility::Item::Subtitles),
            _ => None,
        };
        if item.is_some_and(|item| !visibility.visible(item)) { continue; }
        let mut row = row_for(presentation, a);
        if screen_menu {
            if let Some(detail) = screen_menu_detail(a) { row = row.detail(detail); }
            if let Some(hint) = screen_menu_hint(a) { row.label = format!("{hint}  {}", row.label); }
        }
        options = options.item(MoreRow::Act(a), RowKind::Button, a, row);
        if let Some((action, note)) = failure.filter(|(action, _)| a == Action::Playback(*action)) {
            let _ = action;
            options = options.note(note);
        }
    }
    options
}

/// The Speed PAGE: one checked row per offered speed (Plex Web's seven, in its order, less any this
/// source cannot play — `player::speed_offer`), the current one checked.
fn speed_form(presentation: &MorePresentationFacts, speed: i32, speeds: &[i32]) -> MoreForm {
    let sec = speeds.iter().map(|r| Action::SetSpeed(*r)).fold(
        FormSection::new(""),
        |sec, a| sec.choice(MoreRow::Act(a), a, row_for(presentation, a), |id| *id == MoreRow::Act(Action::SetSpeed(speed))),
    );
    Form::new().section(sec)
}

fn picture_label(value: PictureMode) -> &'static str {
    match value {
        PictureMode::Fit => ott_platform::i18n::msg::widgets_picture_fit(),
        PictureMode::Fill => ott_platform::i18n::msg::widgets_picture_fill(),
    }
}
fn zoom_label(value: Zoom) -> &'static str {
    match value { Zoom::X100 => "100%", Zoom::X125 => "125%", Zoom::X150 => "150%", Zoom::X175 => "175%" }
}
fn geometry_form(page: MorePage, value: Option<Transform>, pending: bool, failed: bool) -> MoreForm {
    let Some(value) = value else { return Form::new() };
    let note = if pending { ott_platform::i18n::msg::widgets_picture_applying() }
        else if failed { ott_platform::i18n::msg::widgets_picture_failed() } else { "" };
    let mut rows = FormSection::new(note);
    match page {
        MorePage::Picture => for mode in [PictureMode::Fit, PictureMode::Fill] {
            let id = MoreRow::Picture(mode);
            rows = rows.choice(id, Action::None, Row::new(picture_label(mode)), |row| *row == MoreRow::Picture(value.mode));
        },
        MorePage::Zoom => for zoom in [Zoom::X100, Zoom::X125, Zoom::X150, Zoom::X175] {
            let id = MoreRow::Zoom(zoom);
            rows = rows.choice(id, Action::None, Row::new(zoom_label(zoom)), |row| *row == MoreRow::Zoom(value.zoom));
        },
        _ => {},
    }
    Form::new().section(rows)
}

/// A speed's name: `Normal` at 1x, else the multiplier (`ott_media::player::rate_name`).
fn speed_label(permille: i32) -> String {
    if permille == ott_media::player::RATE_NORMAL {
        return ott_platform::i18n::msg::widgets_speed_normal().to_string();
    }
    ott_media::player::rate_name(permille)
}

/// **The Quality row's value: "{choice} · {playing}".** The first word is what was picked; the
/// second says what is actually playing and is left out only when it would repeat the first. Auto
/// always shows its result. A fixed rung reads by its SHORT name ("720p"; the page keeps the full
/// "720p · 4 Mbps"). While the stream is unsettled the choice stands alone. Read when the popover
/// opens or rebuilds, never while it is on screen.
fn quality_readout(presentation: &MorePresentationFacts, current: ott_media::route::Quality) -> String {
    use ott_media::route::{PlayingQuality, Quality};
    let joined = |second: String| format!("{} \u{b7} {second}", current.short_label());
    match (current, presentation.playing_quality) {
        (Quality::Original | Quality::Auto, PlayingQuality::Converted) => {
            joined(ott_platform::i18n::msg::widgets_menu_quality_converted().to_owned())
        }
        (Quality::Auto, PlayingQuality::Original) => joined(Quality::Original.label()),
        (Quality::Auto, PlayingQuality::Rung(lines)) => joined(format!("{lines}p")),
        _ => current.short_label(),
    }
}

/// Does the checked Quality entry carry the "your server is converting this video" sub-line? Only
/// when the row reports a conversion the viewer did not pick by name: "Original · Converted" and
/// "Auto · 720p".
fn quality_conversion_note(presentation: &MorePresentationFacts, current: ott_media::route::Quality) -> bool {
    use ott_media::route::{PlayingQuality, Quality};
    matches!(
        (current, presentation.playing_quality),
        (Quality::Original | Quality::Auto, PlayingQuality::Converted) | (Quality::Auto, PlayingQuality::Rung(_))
    )
}

/// The Quality PAGE: one checked-rung row per rung of `rows`, the current one checked.
fn quality_form(
    presentation: &MorePresentationFacts,
    rows: &[Action],
    current: ott_media::route::Quality,
) -> MoreForm {
    let sec = rows.iter().copied().filter(|a| matches!(a, Action::SetQuality(_))).fold(
        FormSection::new(""),
        |sec, a| {
            let mut row = row_for(presentation, a);
            if a == Action::SetQuality(current) && quality_conversion_note(presentation, current) {
                row = row.detail(ott_platform::i18n::msg::widgets_menu_quality_converted_note());
            }
            sec.choice(MoreRow::Act(a), a, row, |id| {
                *id == MoreRow::Act(Action::SetQuality(current))
            })
        },
    );
    Form::new().section(sec)
}

impl MoreMenuState {
    fn open_focused(ps: &ott_media::route::PlaybackSession, page: Option<MorePage>) -> Self {
        let forced = ott_media::route::forced_direct_play(ps);
        let rows = rows_for(forced);
        let current = ott_media::route::quality();
        let speed = ott_media::player::play_rate_permille();
        let speeds = ott_media::player::speed_offer(ps);
        let mut form = FormTable::new(ott_ui::table_screen::BAND_BASE);
        form.table.compact = true; // a short action list — BODY labels, like the profile menu
        form.table.min_panel_w = theme::layout::PLAYER_MENU_MIN_W;
        let visibility = crate::menu_visibility::projected();
        let presentation = MorePresentationFacts::capture(ps);
        form.set_or_open(root_form_with_feedback(&presentation, &rows, forced, current, speed, &speeds, visibility, None, None), None);
        let mut st = MoreMenuState {
            form,
            presentation,
            classic_chrome: classic::Chrome::default(),
            rows,
            screen_menu: false,
            visibility,
            catalog_available: false, playback_capabilities: PlaybackMenuCapabilities::default(), playback_failure: None, track_availability: None,
            geometry: None, geometry_pending: false, geometry_failed: false,
            forced,
            current,
            speed,
            speeds,
            pages: PageStack::new(),
            motion: PanelMotion::new(),
            anchor: crate::player_hud::classic::frame_geometry().row,
            side: std::cell::Cell::new(ott_ui::popover::Side::Above),
        };
        // A page entry opens straight on that page, no slide. Quality (the failure screen's OK)
        // lands on the active rung: the viewer is fixing a bad decision, not browsing. A page that
        // is not offered (no ladder under Force Direct Play, no choice of speed) is the ordinary
        // root, as the page-vanished refresh below does.
        let offered = match page {
            None => false,
            Some(MorePage::Quality) => quality_offered(&st.rows, st.forced),
            Some(MorePage::Speed) => st.speeds.len() > 1,
            Some(MorePage::Picture | MorePage::Zoom) => false,
        };
        if let Some(page) = page.filter(|_| offered) {
            // the page is pushed from its opener's row, so BACK lands where a viewer would have
            // pressed to get here
            // Explicit page addresses (including terminal-failure recovery)
            // remain usable even when the ordinary opener was hidden.
            let return_id = match page { MorePage::Quality => MoreRow::OpenQuality,
                MorePage::Speed => MoreRow::OpenSpeed,
                MorePage::Picture => MoreRow::OpenPicture, MorePage::Zoom => MoreRow::OpenZoom };
            st.pages.push(page, return_id, st.form.table.scroll_pos());
            let form = st.page_form(page);
            let initial = st.page_initial(page);
            st.form.open(form, initial.as_ref());
            st.form.table.set_title(Some(page.title()));
            st.motion.cancel_slide();
        }
        st
    }

    /// The page showing, `None` at the root.
    #[cfg(any(test, feature = "test-support"))]
    pub fn page(&self) -> Option<MorePage> {
        self.pages.top()
    }

    /// The highlighted row's identity, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn sel_id(&self) -> Option<MoreRow> {
        self.form.selected_id().copied()
    }

    /// The form of a pushed page, from the panel's own read-outs.
    fn page_form(&self, page: MorePage) -> MoreForm {
        match page {
            MorePage::Quality => quality_form(&self.presentation, &self.rows, self.current),
            MorePage::Speed => speed_form(&self.presentation, self.speed, &self.speeds),
            MorePage::Picture | MorePage::Zoom => geometry_form(page, self.geometry, self.geometry_pending, self.geometry_failed),
        }
    }

    /// The explicit initial focus of a pushed page: the Quality page opens on its checked rung
    /// (else the first row, [`FormTable::open`]'s fallback).
    fn page_initial(&self, page: MorePage) -> Option<MoreRow> {
        match page {
            MorePage::Quality => Some(MoreRow::Act(Action::SetQuality(self.current))),
            MorePage::Speed => Some(MoreRow::Act(Action::SetSpeed(self.speed))),
            MorePage::Picture => self.geometry.map(|value| MoreRow::Picture(value.mode)),
            MorePage::Zoom => self.geometry.map(|value| MoreRow::Zoom(value.zoom)),
        }
    }

    /// Open `page` above the current one: remember the opener and its scroll, install the page's
    /// rows (the pill snaps, the scroll returns to the top, focus lands on [`Self::page_initial`])
    /// and its title band, and start the slide.
    fn push(&mut self, ps: &ott_media::route::PlaybackSession, page: MorePage) {
        let Some(return_id) = self.form.selected_id().copied() else { return };
        self.pages.push(page, return_id, self.form.table.scroll_pos());
        let leaving = page_stack::leave_page(&mut self.form);
        self.presentation = MorePresentationFacts::capture(ps);
        let form = self.page_form(page);
        self.form.open(form, self.page_initial(page).as_ref());
        // after the sections: the band moves every row, so the pill is re-jumped onto the focused one
        self.form.table.set_title(Some(page.title()));
        self.motion.begin_slide(leaving, 1.0);
    }

    /// Pop the top page: the root comes back exactly as it was left — the opener focused by id, the
    /// scroll reinstated ([`FormTable::restore`]). `false` at the root (nothing popped).
    pub fn pop(&mut self, ps: &ott_media::route::PlaybackSession) -> bool {
        let Some(saved) = self.pages.pop() else { return false };
        let leaving = page_stack::leave_page(&mut self.form);
        self.motion.begin_slide(leaving, -1.0);
        self.presentation = MorePresentationFacts::capture(ps);
        let form = self.root_form();
        self.form.restore(form, Some(&saved.return_id), saved.scroll);
        self.form.table.set_title(None);
        true
    }

    /// **RIGHT**: on a Nav row it enters — the same as OK; anywhere else nothing happens (this
    /// popover has no tabs to switch).
    pub fn on_right(&mut self, ps: &ott_media::route::PlaybackSession) {
        let sel = self.form.table.sel.max(0) as usize;
        if matches!(self.form.binding_at(sel).map(|b| &b.kind), Some(RowKind::Nav(_))) {
            if let Some(Activation::Push(dest)) = self.form.activate(sel) {
                self.push(ps, dest);
            }
        }
    }

    /// **The replay canon**: the page path (each pushed page and the row that opened it) and the
    /// selected row's [`RowKey`] — not its index, which two pages share.
    pub fn canon(&self, c: &mut ott_machine::machine::Canon) {
        self.playback_capabilities.canon(c);
        c.bool(self.playback_failure.is_some());
        if let Some((action, note)) = &self.playback_failure { c.u32(action.key()).str(note); }
        self.pages.canon(c, MorePage::code, |r| r.key().0);
        c.u32(self.form.key_at(self.form.table.sel.max(0) as usize).map_or(u32::MAX, |k| k.0));
    }

    /// What the `moreosc` trigger needs to choose its next key: how many pages are pushed.
    pub fn osc_depth(&self) -> usize {
        self.pages.len()
    }

    pub fn set_playback_capabilities(&mut self, ps: &ott_media::route::PlaybackSession, capabilities: PlaybackMenuCapabilities) -> bool {
        // The screen menu's rows are the original's, published by this application; the Plex
        // player's capabilities describe a different menu and cannot take its rows away.
        if self.screen_menu { return false; }
        if self.playback_capabilities == capabilities { return false; }
        self.playback_capabilities = capabilities;
        self.refresh(ps)
    }
    pub fn set_playback_failure(&mut self, ps: &ott_media::route::PlaybackSession, failure: Option<(PlaybackMenuAction, &'static str)>) -> bool {
        // Static application reasons only; truncate by Unicode scalar, never by byte index.
        let next = failure.map(|(action, text)| (action, text.chars().take(256).collect::<String>()));
        if self.playback_failure == next { return false; }
        self.playback_failure = next;
        self.rebuild(ps);
        true
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn playback_failure_note(&self) -> Option<&str> { self.playback_failure.as_ref().map(|(_, note)| note.as_str()) }
    fn root_form(&self) -> MoreForm {
        if self.screen_menu {
            // The screen menu's rows are the application's own, not the Plex player's capabilities: a
            // live M3U playback admits few of those, which emptied this menu when it filtered by them.
            return Form::new().section(options_form_with(&self.presentation, &self.rows, self.visibility,
                self.playback_failure.as_ref().map(|(action, note)| (*action, note.as_str())), true));
        }
        root_form_with_feedback(&self.presentation, &self.rows, self.forced, self.current, self.speed, &self.speeds,
            self.visibility, self.geometry, self.playback_failure.as_ref().map(|(action, note)| (*action, note.as_str())))
    }

    pub fn with_track_availability(mut self, ps: &ott_media::route::PlaybackSession, value: TrackMenuAvailability) -> Self {
        self.set_track_availability(ps, value);
        self
    }

    pub fn set_track_availability(&mut self, ps: &ott_media::route::PlaybackSession, value: TrackMenuAvailability) -> bool {
        if self.track_availability == Some(value) { return false; }
        self.track_availability = Some(value);
        self.refresh(ps)
    }

    /// The owning player overlay supplies this offer; the menu performs no source lookup.
    pub fn set_catalog_available(&mut self, ps: &ott_media::route::PlaybackSession, available: bool) -> bool {
        if self.catalog_available == available { return false; }
        self.catalog_available = available;
        self.refresh(ps)
    }

    /// **Follow a live change of the row set or the current rung**: rebuild the page that is
    /// showing when [`rows_for`], Force Direct Play or the current rung no longer answer what it
    /// was built from. On the root the form is rebuilt keeping the focused row by identity; on the
    /// Quality page it is refreshed IN PLACE (focus kept by id, the checked rung following the
    /// pick), and the page pops to the root when Quality stops being offered. The panel's height
    /// follows, and the card animates to it ([`Self::update`]). Returns whether it rebuilt.
    pub fn refresh(&mut self, ps: &ott_media::route::PlaybackSession) -> bool {
        let forced = ott_media::route::forced_direct_play(ps);
        // The screen menu's rows are the application's own; the Plex player's capabilities and
        // track inventory describe a different menu and cannot take its rows away. Rebuilding it from
        // `rows_for` collapsed it to the two rows that playback happened to offer.
        let mut rows = if self.screen_menu {
            screen_menu_rows(self.catalog_available, &|_| true)
        } else {
            rows_for(forced)
        };
        if !self.screen_menu {
            if let Some(availability) = self.track_availability {
                rows.retain(|action| availability.offers(*action));
            }
            if self.catalog_available { rows.extend([Action::OpenCatalog, Action::OpenSettings]); }
            rows.extend(PlaybackMenuAction::ALL.into_iter().filter(|action| self.playback_capabilities.contains(*action)).map(Action::Playback));
        }
        self.refresh_to(
            ps,
            forced,
            rows,
            ott_media::route::quality(),
            ott_media::player::play_rate_permille(),
            ott_media::player::speed_offer(ps),
        )
    }

    /// [`Self::refresh`] against explicit answers (what a test or a probe supplies in place of the
    /// live route).
    fn refresh_to(
        &mut self,
        ps: &ott_media::route::PlaybackSession,
        forced: bool,
        rows: Vec<Action>,
        current: ott_media::route::Quality,
        speed: i32,
        speeds: Vec<i32>,
    ) -> bool {
        let visibility = crate::menu_visibility::projected();
        if visibility == self.visibility
            && forced == self.forced
            && rows == self.rows
            && current == self.current
            && speed == self.speed
            && speeds == self.speeds
        {
            return false;
        }
        self.visibility = visibility;
        self.speeds = speeds;
        self.rows = rows;
        self.forced = forced;
        self.current = current;
        self.speed = speed;
        self.rebuild(ps);
        true
    }

    fn rebuild(&mut self, ps: &ott_media::route::PlaybackSession) {
        self.presentation = MorePresentationFacts::capture(ps);
        if let Some(first) = self.pages.first().copied() {
            // either page can vanish under the viewer: Quality with its ladder, Speed with its offer
            let still_offered = match first.page {
                MorePage::Speed => self.speeds.len() > 1,
                MorePage::Quality => quality_offered(&self.rows, self.forced),
                MorePage::Picture | MorePage::Zoom => self.geometry.is_some(),
            };
            if still_offered {
                let page = self.pages.top().unwrap_or(first.page);
                let fallback = self.page_initial(page);
                let form = self.page_form(page);
                self.form.refresh_with(form, None, fallback.as_ref());
            } else {
                // the ladder is gone under the viewer: back to the root, restoring the opener and
                // scroll the stack saved at its first push
                self.pages.clear();
                let form = self.root_form();
                self.form.restore(form, Some(&first.return_id), first.scroll);
                self.form.table.set_title(None);
                self.motion.cancel_slide();
            }
        } else {
            let keep = self.form.selected_id().copied();
            self.form.set_or_open(self.root_form(), keep.as_ref());
        }
    }

    /// Rebuild only app-owned text from the already admitted rows and presentation facts.
    /// The page stack, focused identity, scroll, receipt state and action bindings stay intact.
    pub fn relabel(&mut self) {
        let page = self.pages.top();
        let form = match page {
            Some(page) => self.page_form(page),
            None => self.root_form(),
        };
        self.form.refresh(form);
        self.form.table.set_title(page.map(MorePage::title));
        // Outgoing tables contain materialized text in the old language. Retire only
        // that transient slide; the card's resize springs and logical page stay.
        self.motion.cancel_slide();
    }

    /// Presentation supplied by the addressed owner, never read from the native engine here.
    pub fn set_geometry(&mut self, ps: &ott_media::route::PlaybackSession, value: Option<Transform>, pending: bool, failed: bool) -> bool {
        if self.geometry == value && self.geometry_pending == pending && self.geometry_failed == failed { return false; }
        self.geometry = value; self.geometry_pending = pending; self.geometry_failed = failed;
        self.rebuild(ps);
        true
    }

    pub fn new(ps: &ott_media::route::PlaybackSession) -> Self {
        Self::new_on(ps, None)
    }

    /// Open beside `anchor`, the rect of the control (widened to the end of its segment) that
    /// opened the menu, as the player screen hands it over. Without it the menu opens where classic
    /// does: the control row's rect, whose right edge is `CTRL_RIGHT`. Called once, on the freshly
    /// built menu and before its first frame: the placement is cached against the table's layout,
    /// and the anchor is latched for the menu's whole life.
    pub fn with_anchor(mut self, anchor: Rect) -> Self {
        self.anchor = anchor;
        self
    }

    /// The anchor the menu was opened with ([`Self::with_anchor`]).
    pub fn anchor(&self) -> Rect {
        self.anchor
    }

    /// The existing overflow menu, opened on the Quality page with the ACTIVE rung focused.
    ///
    /// The terminal playback screen has no transport discs, so OK must enter the ladder on the rung
    /// that is actually playing — a viewer arriving here is fixing a bad decision, not browsing the
    /// list. It is still the SAME menu, form and action map as the ordinary `…` menu; only the page
    /// it opens on differs (BACK pops to the root, as from any pushed page).
    ///
    /// Under Force Direct Play the menu has no Quality section (see [`rows_for`]), and this is the
    /// same menu as [`Self::new`]; `screens::player::overlay` does not route here then.
    pub fn new_quality(ps: &ott_media::route::PlaybackSession) -> Self {
        Self::new_on(ps, Some(MorePage::Quality))
    }

    /// The menu opened on `page`: the root for `None`, else the drill-in, focused on its checked
    /// row. A page that is not offered for this playback (Quality under Force Direct Play, Speed
    /// when the playback takes only one) opens the root instead.
    pub fn new_on(ps: &ott_media::route::PlaybackSession, page: Option<MorePage>) -> Self {
        Self::open_focused(ps, page)
    }

    /// The ORIGINAL player's screen menu — what its LEFT key opens over playback. Same panel and
    /// same classic presentation as the `…` menu; the rows are the original's screen menu
    /// (`menu-registry`'s `screenMenuDefinitions`), restricted to the actions this application
    /// has, in its order. Its aspect/zoom/rewind/PiP/previous-channel/restart/exit rows do not
    /// exist here and are absent rather than reordered.
    pub fn new_screen_menu(ps: &ott_media::route::PlaybackSession, anchor: Rect) -> Self {
        // The capabilities arrive with the overlay's own publication (`set_playback_capabilities`);
        // until then every row this application supports is offered, as `x` above does.
        let caps = PlaybackMenuCapabilities::default();
        let rows = screen_menu_rows(true, &|_| true);
        let mut form = FormTable::new(ott_ui::table_screen::BAND_BASE);
        // Drawn as the classic channel list draws its rows — full-width highlight and the row
        // height the list uses — not as the player's compact card.
        form.table.compact = false;
        form.table.min_panel_w = theme::layout::PLAYER_MENU_MIN_W;
        let visibility = crate::menu_visibility::projected();
        let presentation = MorePresentationFacts::capture(ps);
        let current = ott_media::route::quality();
        let speed = ott_media::player::play_rate_permille();
        let speeds = ott_media::player::speed_offer(ps);
        // No drill-in rows: the original's screen menu has no quality or speed page. Two sections,
        // as its own list shows: the playback rows, a gap, then the player's own.
        let (head, tail) = rows.split_at(screen_menu_split(&rows));
        form.set_or_open(Form::new()
            .section(options_form_with(&presentation, head, visibility, None, true))
            .section(options_form_with(&presentation, tail, visibility, None, true)), None);
        Self {
            form,
            presentation,
            classic_chrome: classic::Chrome::default(),
            rows,
            screen_menu: true,
            visibility,
            catalog_available: true,
            playback_capabilities: caps,
            playback_failure: None,
            track_availability: None,
            geometry: None,
            geometry_pending: false,
            geometry_failed: false,
            forced: false,
            current,
            speed,
            speeds,
            pages: PageStack::new(),
            motion: PanelMotion::new(),
            anchor,
            side: std::cell::Cell::new(ott_ui::popover::Side::Above),
        }
    }

    /// Every row's focus key, in drawn order (for a test that walks the rows).
    #[cfg(any(test, feature = "test-support"))]
    pub fn keys(&self) -> Vec<u32> {
        (0..self.form.table.n_rows() as usize).filter_map(|i| self.form.key_at(i).map(|k| k.0)).collect()
    }

    /// The highlighted row, for the focus probe (`crate::focusprobe`) — a READ of the cursor the
    /// key ladder moves, and the reason it exists: `app.rs`'s UP/DOWN arm for this panel changes
    /// nothing else, so without this the fingerprint records the panel opening and closing and
    /// nothing between.
    pub fn sel(&self) -> i32 {
        self.form.table.sel
    }

    /// **Write back the engine's own focus cursor** (restructure phase 12): the Column group
    /// [`MoreMenuPart`] answers is the source of geometry, but the ENGINE owns the current element
    /// (§7.3 step 5) — the owner's `step` is the only place that mutates in response to a
    /// `FocusMoved`, and this is `screens::player::overlay::PlayerOverlayScreen::step`'s write.
    /// Both a D-pad move AND a pointer hover reach here now — hover parks focus THROUGH the engine
    /// (§7.5), replacing this menu's own `pointer_focus`.
    /// Returns whether a row with that key is on the page showing.
    pub fn focus_key(&mut self, elem: u32) -> bool {
        let Some(i) = self.form.index_of_key(RowKey(elem)) else { return false };
        self.form.table.sel = i as i32;
        true
    }

    /// The screen menu's own key binding: a fresh press of a key the original binds selects
    /// that row and reports its action, for the caller to perform exactly as OK does. `None` for
    /// every other key, and outside the screen menu.
    pub fn screen_menu_hotkey(&mut self, sym: u32, wcode: u32) -> Option<Action> {
        if !self.screen_menu { return None; }
        let action = screen_menu_binding(sym, wcode)?;
        let index = self.form.index_of(&MoreRow::Act(action))?;
        self.form.table.sel = i32::try_from(index).ok()?;
        Some(action)
    }

    /// OK on the highlighted row: an action to perform (the container dismisses the panel
    /// afterward), or a Nav row that opened its page.
    pub fn on_ok(&mut self, ps: &ott_media::route::PlaybackSession) -> MoreOk {
        if let Some(row @ (MoreRow::Picture(_) | MoreRow::Zoom(_))) = self.form.selected_id().copied() {
            let Some(value) = self.geometry.filter(|_| !self.geometry_pending) else { return MoreOk::Inert };
            return MoreOk::Geometry(match row {
                MoreRow::Picture(mode) => Transform { mode, ..value },
                MoreRow::Zoom(zoom) => Transform { zoom, ..value },
                _ => return MoreOk::Inert,
            });
        }
        match self.form.selected_id().and_then(|id| self.form.index_of(id)).and_then(|i| self.form.activate(i)) {
            Some(Activation::Action(act)) => MoreOk::Action(act),
            Some(Activation::Push(page)) => {
                self.push(ps, page);
                MoreOk::Navigated
            }
            None => MoreOk::Action(Action::None),
        }
    }

    /// Beside the control that opened it, the way the track menu is: both are placed by the one
    /// shared placer from the same kind of anchor, so the openers of one segment share the panel's
    /// edge and opening one menu after the other does not make the panel hop. This is the NATURAL
    /// (layout) rect, cached against the table's `layout_rev`; [`Self::shown_rect`] is what is on
    /// screen while the card resizes.
    ///
    /// The height is the table's own, and the placer cuts it to the room on the side the panel took.
    /// The Quality page is 536 tall with Auto's rung (its title band plus seven rungs AND the
    /// table's own top/bottom padding): a 320 cap put four of nine rows on screen and silently
    /// scrolled the rest, which is a picker whose options you cannot see, and a `bottom - <margin>`
    /// literal put a later version 4px UNDER the content for the same reason. A cap that is the
    /// room itself has no margin to forget. Past it the table scrolls, which is what `TableView` is for.
    fn panel_rect(&self, measure: &dyn ott_machine::machine::Measure) -> Rect {
        self.motion.natural(self.form.table.layout_rev(), || {
            let pw = self.form.table.menu_panel_width(measure);
            let ph = self.form.table.measured_height().max(120.0);
            let placed = place_panel(self.anchor, (pw, ph));
            self.side.set(placed.side);
            placed.rect
        })
    }

    fn panel_rect_for_mode(&self, mode: UiMode, measure: &dyn Measure) -> Rect {
        let classic = mode == UiMode::Classic;
        self.form.table.set_classic(classic);
        self.form.table.set_classic_menu(classic);
        self.form.table.fit_layout(measure);
        if classic { ott_ui::classic::Layout::new(Rect::FULL, measure, false).list }
        else { self.panel_rect(measure) }
    }

    /// The card as drawn this frame: top and left on their springs toward [`Self::panel_rect`].
    fn shown_rect(&self, measure: &dyn ott_machine::machine::Measure) -> Rect {
        self.motion.shown(self.panel_rect(measure))
    }

    /// Is the card still resizing? The player overlay holds the pointer while it is
    /// (`Screen::pointer_held`).
    pub fn transitioning(&self) -> bool {
        !self.form.table.is_classic_menu() && self.motion.transitioning()
    }

    /// The opening page's strings (the root, or the Quality page for a quality entry), queued on
    /// the frame the panel mounts — see `TrackMenuState::warm_open`, which this mirrors.
    pub fn warm_open(&self, measure: &dyn ott_machine::machine::Measure) {
        self.warm_open_for_mode(UiMode::Modern, measure);
    }
    pub fn warm_open_for_mode(&self, mode: UiMode, measure: &dyn Measure) {
        let frame = self.panel_rect_for_mode(mode, measure);
        self.motion.warm_open(&self.form.table, || frame, measure);
    }

    pub fn update(&mut self, dt: f32, measure: &dyn ott_machine::machine::Measure, ps: &ott_media::route::PlaybackSession) {
        self.update_for_mode(dt, UiMode::Modern, measure, ps);
    }
    pub fn update_for_mode(&mut self, dt: f32, mode: UiMode, measure: &dyn Measure, ps: &ott_media::route::PlaybackSession) {
        self.refresh(ps);
        // `update` subtracts its own top/bottom padding now — pass the panel's raw height.
        let natural = self.panel_rect_for_mode(mode, measure);
        if mode == UiMode::Classic { self.motion.cancel_slide(); }
        self.form.table.update(dt, natural.h);
        self.motion.step(dt, natural);
        self.motion.prewarm_text(natural, &self.form.table, measure);
    }

    pub fn draw(&mut self, appear: f32, measure: &dyn ott_machine::machine::Measure) {
        self.draw_for_mode(appear, UiMode::Modern, measure);
    }
    pub fn draw_for_mode(&mut self, appear: f32, mode: UiMode, measure: &dyn Measure) {
        self.panel_rect_for_mode(mode, measure);
        if mode == UiMode::Classic {
            self.paint_classic(ott_ui::Painter::root().alpha(appear), measure);
            return;
        }
        // rises INTO place from the side of the disc that opened it, the shared entry distance. The
        // dim under it is the container's (`PlayerOverlayScreen::scrim`, `theme::underlay::DIM_SHEET`),
        // painted at the end of the player's page pass — not here.
        let natural = self.panel_rect(measure);
        let (dx, dy) = ott_ui::popover::Popover::rise_offset(self.side.get(), ott_ui::popover::Popover::RISE, appear);
        let p = ott_ui::Painter::root().alpha(appear).translate(dx, dy);
        self.motion.draw(p, natural, 24.0, &self.form.table, measure);
    }
}

/// **The Engine-shaped view of this popover** (restructure phase 12): one `Column` focus group
/// over the rows of the page showing (the root's Quality drill-in plus Options, or the Quality
/// page's rungs), built fresh by
/// `screens::player::overlay::PlayerOverlayScreen` each frame from a `&MoreMenuState` — the same
/// borrowed-view shape `ui::table_screen::TablePart`/`ui::geom::Table` use for the other panels
/// that are already a bare `TableView` in a frame, so this popover answers the same
/// [`Focusable`]/[`Part`] query protocol they do. UP and DOWN `Stop` at the ends; LEFT and RIGHT
/// are `EdgeRule::Screen`, re-delivered to `PlayerOverlayScreen::edge_key`, which pops a pushed
/// page on LEFT and enters a Nav row (Quality) on RIGHT, and otherwise swallows the key so focus
/// never leaves the modal surface.
///
/// **`state` is a SHARED reference** — every [`Focusable`] method here is a pure read (`&self`),
/// and the owning screen's own `Focusable` impl only ever has `&self` too (§7.1: "the engine never
/// mutates a screen"), so a mutable field would make this type unconstructable from there. The
/// actual paint (`MoreMenuState::draw`) stays a direct call on the owned `Panel` from
/// `PlayerOverlayScreen::draw`'s `&mut self`; [`Part::draw`] below only registers stops.
pub struct MoreMenuPart<'a> {
    pub state: &'a MoreMenuState,
    pub entry: EntryId,
    pub group: GroupId,
    pub mode: UiMode,
}

struct Presentation<'a> { state: &'a MoreMenuState, mode: UiMode }
impl PopoverPanel for Presentation<'_> {
    type Id = MoreRow;
    type Act = Action;
    type Dest = MorePage;
    fn form(&self) -> &FormTable<Self::Id, Self::Act, Self::Dest> {
        &self.state.form
    }
    fn motion(&self) -> &PanelMotion {
        &self.state.motion
    }
    fn page_offset(&self) -> f32 {
        if self.mode == UiMode::Classic { 0.0 } else { self.state.motion.live_dx() }
    }
    fn panel_rect(&self, measure: &dyn Measure) -> Rect {
        self.state.panel_rect_for_mode(self.mode, measure)
    }
    fn shown_rect(&self, measure: &dyn Measure) -> Rect {
        if self.mode == UiMode::Classic { self.panel_rect(measure) }
        else { self.state.shown_rect(measure) }
    }
}

impl<H: Host> Focusable<H> for MoreMenuPart<'_>
where
    H::Elem: IndexElem,
{
    fn groups(&self, cx: &Cx<'_, H>, out: &mut Vec<GroupSpec>) {
        popover_groups(&Presentation { state: self.state, mode: self.mode }, self.group, cx.measure, out);
    }
    fn group_of(&self, key: &H::Elem, _cx: &Cx<'_, H>) -> Option<GroupId> {
        popover_group_of(&Presentation { state: self.state, mode: self.mode }, key, self.group)
    }
    fn neighbour(&self, key: FocusKey<H::Elem>, dir: Dir, _cx: &Cx<'_, H>) -> Step<H::Elem> {
        popover_neighbour(&Presentation { state: self.state, mode: self.mode }, self.entry, key, dir)
    }
    fn place(&self, key: &H::Elem, cx: &Cx<'_, H>, _at: At) -> Option<Placed> {
        if self.mode == UiMode::Classic && key.index() == Some(page_stack::TITLE_KEY) {
            let rect = self.state.classic_footer_rect(cx.measure)?;
            return Some(Placed { rect, rest_rect: rect, clip: Rect::FULL, index: None });
        }
        popover_place(&Presentation { state: self.state, mode: self.mode }, key, cx.measure)
    }
    fn reconcile(&self, want: FocusKey<H::Elem>, _cx: &Cx<'_, H>) -> FocusKey<H::Elem> {
        // A live key stays where it is. One that names no row of the page now showing — the opener
        // after a push, the rung after a pop, a row of a shorter set — settles on the panel's OWN
        // cursor (where the push/pop/refresh already decided focus belongs), else the opening row.
        let kept = want
            .elem
            .index()
            .filter(|k| self.state.form.index_of_key(RowKey(*k)).is_some());
        let key = kept
            .or_else(|| self.state.form.selected_key().map(|k| k.0))
            .or_else(|| self.state.form.opening_key().map(|k| k.0));
        FocusKey { entry: self.entry, elem: H::Elem::of_index(key.unwrap_or(0)) }
    }
    fn seat(&self, _g: GroupId, _from: Placed, _cx: &Cx<'_, H>) -> FocusKey<H::Elem> {
        popover_seat(&Presentation { state: self.state, mode: self.mode }, self.entry)
    }
}

impl<H: Host> Part<H> for MoreMenuPart<'_>
where
    H::Elem: IndexElem,
{
    fn prepare(&mut self, _b: &mut Budget, _cx: &Cx<'_, H>) {}
    /// Registers every selectable row's stop and the title band's ([`popover_register_stops`]); the
    /// popover's own paint happens directly on the owned state from `PlayerOverlayScreen::draw`
    /// (struct doc above).
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, H>, _rect: Rect) {
        popover_register_stops(&Presentation { state: self.state, mode: self.mode }, self.entry, f);
        if self.mode == UiMode::Classic {
            if let Some(rect) = self.state.classic_footer_rect(f.measure) {
                f.stop(ott_ui::Painter::root(), ott_ui::screen::Stop {
                    key: FocusKey { entry: self.entry, elem: H::Elem::of_index(page_stack::TITLE_KEY) },
                    rect, rest_rect: rect, clip: Rect::FULL,
                    hover: ott_ui::screen::Hover::Ignore, activate: ott_ui::screen::Activate::Direct,
                });
            }
        }
    }
}

/// Every row the menu can offer, in order and ACROSS SECTIONS. A free function (rather than a
/// literal inside [`MoreMenuState::open_focused`]) so the index mapping [`MoreMenuState::on_ok`]
/// relies on is one testable value.
///
/// **The order here is the whole contract**, because [`TableView`]'s `sel` is a single flat index
/// over every row of every section: this list must be built in exactly the order
/// [`MoreMenuState::open_focused`] pushes rows, or a press commits its neighbour. A separator would
/// be a row here too — there is none, and the debug assert in [`MoreMenuState::open_focused`] is
/// what would catch one being added on one side only.
///
/// **`forced` (Force Direct Play) drops the Quality section entirely.** Every rung is a request for
/// the server to convert, and Force forbids conversion, so under it no rung can change what plays:
/// a row that cannot change the outcome is not offered (the same rule as the failure read-out's
/// `player::failure_actions`). Pure over the flag so both shapes are testable without a session.
/// The ORIGINAL player's screen-menu rows, in its own order (`menu-registry`'s
/// `screenMenuDefinitions`), restricted to what this application offers. Its numbering is kept:
/// audio, subtitles, pause/play, restart stream, category selection, EPG, channel records, media
/// library, settings, information, favorite lists. Aspect, zoom, rewind, PiP, previous channel,
/// restart player and exit player are its rows that this application has no action for, so they are
/// absent rather than misplaced.
fn screen_menu_rows(catalog: bool, available: &dyn Fn(PlaybackMenuAction) -> bool) -> Vec<Action> {
    // The original's rows in its own order and its own two groups: the playback rows, then a gap,
    // then the player's own — settings, exit, favorites. Its aspect, zoom, seek, PiP and
    // restart-player rows have no action here and the playlist row is the provider chooser, so those
    // are absent. DESCRIPTION and FULL SCREEN are gone: the original's `2` information is the HUD's
    // own card on this application and its full screen is a desktop window control a television has no
    // window for — both were rows a viewer pressed and nothing happened. Settings is this
    // application's and is always offered: it does not need a catalogue to open.
    let mut v = vec![
        Action::OpenTracks(crate::player_hud::command::TrackTab::Audio),
        Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles),
        Action::PreviousChannel,
    ];
    for action in [PlaybackMenuAction::TogglePause, PlaybackMenuAction::ReloadStream,
        PlaybackMenuAction::Categories, PlaybackMenuAction::Guide, PlaybackMenuAction::Records]
    {
        if available(action) { v.push(Action::Playback(action)); }
    }
    v.push(Action::OpenSettings);
    v.push(Action::ExitPlayback);
    if available(PlaybackMenuAction::Favorites) { v.push(Action::Playback(PlaybackMenuAction::Favorites)); }
    if catalog { v.push(Action::OpenCatalog); }
    v
}

/// Where the ORIGINAL's gap falls: after the playback rows and before the player's own. The screen
/// menu is drawn in two sections (`Form::section`), so the gap is the table's section spacing and
/// not a spacer row nobody can focus.
fn screen_menu_split(rows: &[Action]) -> usize {
    let tail = [Action::OpenSettings, Action::ExitPlayback, Action::OpenCatalog];
    rows.iter().position(|action| tail.contains(action)).unwrap_or(rows.len())
}

fn rows_for(forced: bool) -> Vec<Action> {
    let mut v: Vec<Action> = if forced {
        Vec::new()
    } else {
        ott_media::route::available_quality_ladder()
            .iter()
            .map(|q| Action::SetQuality(*q))
            .collect()
    };
    v.push(Action::ToggleStats);
    // Keep the existing first row/keys while making both HUD track tabs reachable from Menu.
    v.push(Action::OpenTracks(crate::player_hud::command::TrackTab::Audio));
    v.push(Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles));
    if ott_platform::labcfg::menu_row_enabled() {
        v.push(Action::SendDiagnostics);
    }
    v
}

fn label(a: Action) -> std::borrow::Cow<'static, str> {
    match a {
        Action::ToggleStats => ott_platform::i18n::msg::widgets_menu_stats().into(),
        Action::OpenCatalog => ott_platform::i18n::msg::ott_channel_list().into(),
        Action::OpenSettings => ott_platform::i18n::msg::settings_title().into(),
        Action::Playback(action) => match action {
            PlaybackMenuAction::Categories => ott_platform::i18n::msg::ott_categories(),
            PlaybackMenuAction::Guide => ott_platform::i18n::msg::ott_guide(),
            PlaybackMenuAction::Records => ott_platform::i18n::msg::ott_records(),
            PlaybackMenuAction::TogglePause => ott_platform::i18n::msg::widgets_menu_pause_play(),
            PlaybackMenuAction::ReloadStream => ott_platform::i18n::msg::widgets_menu_reload_stream(),
            PlaybackMenuAction::ReturnLive => ott_platform::i18n::msg::ott_guide_watch_live(),
            PlaybackMenuAction::Chapters => ott_platform::i18n::msg::widgets_player_chapters(),
            PlaybackMenuAction::FromBeginning => ott_platform::i18n::msg::widgets_info_from_beginning(),
            PlaybackMenuAction::GoToDetail => ott_platform::i18n::msg::settings_playback_deck_press_details(),
            PlaybackMenuAction::Description => ott_platform::i18n::msg::ott_description(),
            PlaybackMenuAction::Favorites => ott_platform::i18n::msg::ott_favorites(),
        }.into(),
        Action::OpenTracks(crate::player_hud::command::TrackTab::Audio) => ott_platform::i18n::msg::widgets_tracks_audio().into(),
        Action::OpenTracks(crate::player_hud::command::TrackTab::Subtitles) => ott_platform::i18n::msg::widgets_tracks_subtitles().into(),
        // the rung names itself — rate and frame in one string, because the row already carries
        // the picker's leading mark (see this module's doc)
        Action::SetQuality(q) => q.label().into(),
        Action::SetSpeed(r) => speed_label(r).into(),
        Action::SendDiagnostics => ott_platform::i18n::msg::widgets_menu_diagnostics().into(),
        Action::PreviousChannel => ott_platform::i18n::msg::ott_menu_row_previous_channel().into(),
        Action::ExitPlayback => ott_platform::i18n::msg::ott_menu_row_exit_player().into(),
        Action::FullScreen => ott_platform::i18n::msg::ott_menu_row_full_screen().into(),
        Action::None => "".into(),
    }
}

/// Where the Stats for nerds switch reads its state. The read-out's flag is owned by
/// `app::diagnostics`, whose caller names this menu's [`Action`]s, so the application registers a
/// reader at boot ([`install_stats_reader`], from `app::enter_application`) instead of this
/// module naming `app`. Unset it reads OFF, which is what the flag itself reads before anything has
/// toggled it.
static STATS_READER: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// Register the reader for the Stats for nerds switch. The first registration wins; the loop makes
/// exactly one, before any screen exists.
pub fn install_stats_reader(read: fn() -> bool) {
    let _ = STATS_READER.set(read);
}

fn stats_on() -> bool {
    STATS_READER.get().is_some_and(|read| read())
}

/// Whether the SWITCH a row names is currently on. It reaches the row as [`Row::toggle`] and so
/// draws as the WORD `On`/`Off` at the trailing edge — never as a picker's leading checkmark, which
/// means "the active one of several" and is what the Quality rung rows use instead. Two idioms, one
/// rule: a mark says where you are and a word says what is set, and no row says both. (Named
/// `checked` until 2026-08-21, from the row builder it does not call — a name that read as a
/// promise of the leading mark an Options row deliberately does not draw.)
fn is_on(a: Action) -> bool {
    match a {
        Action::ToggleStats => stats_on(),
        // a rung is not a switch — see `row_for`, which gives it the leading mark instead
        Action::SetQuality(_) | Action::SetSpeed(_) | Action::SendDiagnostics | Action::OpenCatalog | Action::OpenSettings
            | Action::Playback(_) | Action::OpenTracks(_) | Action::PreviousChannel | Action::ExitPlayback
            | Action::FullScreen | Action::None => false,
    }
}

/// **"Original" is a claim about the SOURCE, and for some sources it is false.**
///
/// Every other rung names a bound the viewer can reason about — "1080p · 20 Mbps". This one names a
/// provenance, and when the television cannot decode the source video at all (MPEG-2, and AV1 / VP9
/// on a set whose codec table lists no such decoder — `route::source_decodable`) the server must
/// re-encode the pixels whatever is picked. The row
/// still does something: it is the only rung that sends no bitrate or resolution cap. But it cannot
/// deliver the original, and until this it said so nowhere, while the DETAIL page for the same item
/// already said "Converts on server" from the same predicate.
///
/// **The same words as the detail page, deliberately.** One vocabulary for one fact; a second
/// phrasing here would read as a second fact.
///
/// **A sub-line rather than a trailing value**, because `Row`'s rule is that a leading mark and a
/// trailing word may not both appear and every rung row carries the picker's mark. And no `dim`:
/// dimming is the ink of "unavailable", the row is fully selectable and still useful, and this is
/// the one rung that can ask for more than 1080p — an annotation that reads as "do not pick this"
/// would steer people off the only >1080p ask the app has.
/// **Pure, and it takes the fact rather than reading it.** The predicate lives on the session and
/// the row is drawn from it (`row_for`); passing it in is what lets the copy be tested without a
/// resolved playback, and what keeps this function a statement about the LADDER rather than about
/// global state.
fn quality_detail(q: ott_media::route::Quality, source_decodable: bool) -> &'static str {
    if q == ott_media::route::Quality::Original && !source_decodable {
        ott_ui::fmt::converts_on_server()
    } else {
        ""
    }
}

/// One row, drawn in the idiom its ACTION calls for. Free-standing (rather than inline in the form
/// builders) so the two idioms are decided in one place: a switch gets the trailing word, a picker
/// rung gets the leading mark ([`FormSection::choice`] derives it from the current rung), and nothing gets
/// both.
fn row_for(presentation: &MorePresentationFacts, a: Action) -> Row {
    match a {
        Action::SetQuality(q) => Row::new(label(a)).detail(quality_detail(q, presentation.source_decodable)),
        // a picker row like a rung: the leading mark comes from the page's `choice`
        Action::SetSpeed(_) | Action::OpenCatalog | Action::OpenSettings | Action::Playback(_) | Action::OpenTracks(_)
            | Action::PreviousChannel | Action::ExitPlayback | Action::FullScreen => Row::new(label(a)),
        _ => Row::new(label(a)).toggle(a == Action::ToggleStats && presentation.stats_on),
    }
}

/// The panel at its WIDEST ([`ott_ui::table::MENU_MAX_W`]) and TALLEST, for the overscan audit
/// ([`ott_ui::consts::SAFE`]), placed by the same placer as the live panel beside classic's anchor:
/// asked for the whole screen's height it gets the whole room, which is what a list longer than
/// the room fills (the track menu's audit asks the same).
#[cfg(any(test, feature = "test-support"))]
pub fn overscan_rects(out: &mut Vec<(&'static str, Rect)>) {
    let placed = place_panel(
        crate::player_hud::classic::frame_geometry().row,
        (ott_ui::table::MENU_MAX_W, ott_ui::consts::SCR_H),
    );
    out.push(("… overflow menu panel", placed.rect));
}

/// The index→action mapping, which is the only part of a popover that is testable off the main
/// thread: a real `MoreMenuState` owns `TableView`/its row list, and both are main-thread-only,
/// like every other panel's state.
#[cfg(test)]
mod tests {
    use super::*;

    /// **The Original row says so when it cannot be Original.**
    ///
    /// For a source this television cannot decode — MPEG-2, and AV1 / VP9 on a set whose codec table
    /// lists no such decoder — the server must re-encode
    /// the pixels whatever rung is picked, so the word "Original" is a promise the pipeline cannot
    /// keep. The DETAIL page for the same item already said "Converts on server" from the same
    /// predicate; the quality picker, which is where a viewer goes to do something about it, said
    /// nothing at all.
    ///
    /// Differential: unmodified code draws no sub-line on any quality row, in any state.
    ///
    /// The negative half is the important one. A fixed rung ALSO converts, and Auto on such an
    /// item runs an encoded ladder too — but neither of them is named after the source, so neither
    /// is making the claim this line corrects. Annotating them would turn one honest correction
    /// into four lines of noise.
    #[test]
    fn only_the_original_row_says_the_source_cannot_be_preserved() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        use ott_media::route::Quality;
        assert_eq!(
            quality_detail(Quality::Original, false),
            "Converts on server"
        );
        assert_eq!(
            quality_detail(Quality::Original, true),
            "",
            "a source the panel decodes needs no correction — Original means Original",
        );
        for q in ott_media::route::QUALITY_LADDER {
            if q == Quality::Original {
                continue;
            }
            assert_eq!(
                quality_detail(q, false),
                "",
                "{q:?} is not named after the source, so it makes no claim to correct",
            );
        }
    }

    /// The copy is the DETAIL page's, verbatim. One vocabulary for one fact: a second phrasing
    /// would read as a second fact, and the two surfaces answer from the same predicate.
    #[test]
    fn the_conversion_notice_is_the_words_the_detail_page_already_uses() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        assert_eq!(
            quality_detail(ott_media::route::Quality::Original, false),
            ott_ui::fmt::converts_on_server(),
        );
    }

    #[test]
    fn every_row_has_a_label() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        for a in rows_for(false) {
            assert!(!label(a).is_empty(), "{a:?} would draw a blank row");
        }
        // The full persisted ladder must keep finished UI copy even if the readiness gate is
        // deliberately closed again for a future protocol regression.
        for q in ott_media::route::QUALITY_LADDER {
            assert!(
                !label(Action::SetQuality(q)).is_empty(),
                "{q:?} would draw a blank row when enabled"
            );
        }
    }

    /// The actions of the rows showing, in table order, read back off a built menu by identity (the
    /// root's Quality drill-in commits nothing and is not one).
    fn order(st: &MoreMenuState) -> Vec<Action> {
        (0..st.form.table.n_rows() as usize)
            .filter_map(|i| match st.form.id_at(i) {
                Some(MoreRow::Act(a)) => Some(*a),
                _ => None,
            })
            .collect()
    }

    /// A menu ROOT built from the row list, without a `PlaybackSession` beyond the default one.
    fn menu(forced: bool, current: ott_media::route::Quality) -> MoreMenuState {
        let ps = ott_media::route::PlaybackSession::default();
        let rows = rows_for(forced);
        let mut form = FormTable::new(ott_ui::table_screen::BAND_BASE);
        form.table.compact = true;
        form.set_or_open(root_form(&ps, &rows, forced, current, ott_media::player::RATE_NORMAL, &ott_media::player::PLAY_RATES), None);
        MoreMenuState { form, presentation: MorePresentationFacts::capture(&ps), classic_chrome: classic::Chrome::default(), rows, screen_menu: false, visibility: Default::default(), catalog_available: false, playback_capabilities: PlaybackMenuCapabilities::default(), playback_failure: None, track_availability: None, geometry: None, geometry_pending: false, geometry_failed: false, forced, current, speed: ott_media::player::RATE_NORMAL, speeds: ott_media::player::PLAY_RATES.to_vec(), pages: PageStack::new(), motion: PanelMotion::new(), anchor: crate::player_hud::classic::frame_geometry().row, side: std::cell::Cell::new(ott_ui::popover::Side::Above) }
    }

    /// The same menu with the Quality page pushed (and its slide skipped).
    fn quality_page(current: ott_media::route::Quality) -> MoreMenuState {
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = menu(false, current);
        st.focus_key(MoreRow::OpenQuality.key().0);
        assert_eq!(st.on_ok(&ps), MoreOk::Navigated);
        st.motion.cancel_slide();
        st
    }

    /// The text a row reads out as its value (a Nav row's current setting).
    pub(super) fn value_of(st: &mut MoreMenuState, id: MoreRow) -> Option<String> {
        let i = st.form.index_of(&id)?;
        st.form.table.row_mut(i as i32).and_then(|r| r.value.clone())
    }

    /// Is the row `id` drawn with the picker's leading check?
    fn checked(st: &mut MoreMenuState, id: MoreRow) -> bool {
        let i = st.form.index_of(&id).expect("a row");
        st.form.table.row_mut(i as i32).is_some_and(|r| r.checked)
    }

    use ott_media::route::Quality;

    /// Pressing each row commits ITS action, addressed by identity — never by a position: an
    /// Options row on the root and a rung on the Quality page.
    #[test]
    fn a_focused_row_commits_its_own_action() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = menu(false, Quality::P1080);
        for a in rows_for(false).into_iter().filter(|a| !matches!(a, Action::SetQuality(_))) {
            st.focus_key(a.key().0);
            assert_eq!(st.on_ok(&ps), MoreOk::Action(a));
        }
        let mut st = quality_page(Quality::P1080);
        for a in rows_for(false).into_iter().filter(|a| matches!(a, Action::SetQuality(_))) {
            st.focus_key(a.key().0);
            // exactly the action the flat ladder reported: `app::playback::apply_more_action` is
            // the one place a `SetQuality` is performed (`route::set_quality`)
            assert_eq!(st.on_ok(&ps), MoreOk::Action(a), "{a:?}");
        }
    }

    /// **The root is the Quality drill-in then Options; the rungs live on the page.** The root no
    /// longer lists a rung, the page lists the ladder in order and nothing else.
    #[test]
    fn the_root_leads_with_the_quality_row_and_the_page_holds_the_ladder() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let st = menu(false, Quality::Original);
        let ids: Vec<Option<MoreRow>> =
            (0..st.form.table.n_rows() as usize).map(|i| st.form.id_at(i).copied()).collect();
        assert_eq!(ids[0], Some(MoreRow::OpenQuality), "Quality leads");
        assert!(ids.contains(&Some(MoreRow::Act(Action::ToggleStats))));
        assert!(
            !ids.iter().any(|i| matches!(i, Some(MoreRow::Act(Action::SetQuality(_))))),
            "no rung on the root: {ids:?}"
        );
        let ladder: Vec<Action> =
            ott_media::route::available_quality_ladder().iter().map(|q| Action::SetQuality(*q)).collect();
        assert_eq!(order(&quality_page(Quality::Original)), ladder);
    }

    /// **The root's Quality row reads out the CURRENT choice** — "Auto · Original" (an untouched
    /// file under Auto), "Original", "1080p" (the short name; the page keeps "1080p · 8 Mbps") —
    /// as its value, and the page checks that rung and no other.
    #[test]
    fn the_quality_row_reads_the_current_rung_and_the_page_checks_it() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        for q in ott_media::route::QUALITY_LADDER {
            let mut st = menu(false, q);
            let want = if q == ott_media::route::Quality::Auto {
                format!("{} \u{b7} {}", q.label(), ott_media::route::Quality::Original.label())
            } else {
                q.short_label()
            };
            assert_eq!(value_of(&mut st, MoreRow::OpenQuality), Some(want), "{q:?}");
            assert!(
                !checked(&mut st, MoreRow::OpenQuality),
                "a drill-in row carries no check — a mark says where you are, a word says what is set"
            );
            let mut st = quality_page(q);
            for rung in ott_media::route::QUALITY_LADDER {
                let id = MoreRow::Act(Action::SetQuality(rung));
                if st.form.index_of(&id).is_some() {
                    assert_eq!(checked(&mut st, id), rung == q, "{rung:?} while {q:?} is current");
                }
            }
        }
    }

    /// **Push focuses the checked rung; pop restores focus on the Quality row** (by identity), the
    /// title band comes and goes with the page, and BACK at the root pops nothing.
    #[test]
    fn push_lands_on_the_checked_rung_and_pop_restores_the_quality_row() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        for q in ott_media::route::available_quality_ladder() {
            let mut st = menu(false, *q);
            assert!(!st.pop(&ps), "the root has nothing to pop");
            st.focus_key(MoreRow::OpenQuality.key().0);
            assert_eq!(st.on_ok(&ps), MoreOk::Navigated);
            assert_eq!(st.page(), Some(MorePage::Quality));
            assert_eq!(st.form.selected_id(), Some(&MoreRow::Act(Action::SetQuality(*q))), "initial focus = the checked rung");
            assert_eq!(st.form.table.title(), Some("Quality"));
            assert!(st.transitioning(), "a push slides");
            assert!(st.pop(&ps));
            assert_eq!(st.page(), None);
            assert_eq!(st.form.selected_id(), Some(&MoreRow::OpenQuality), "pop restores focus on the Quality row");
            assert_eq!(st.form.table.title(), None);
        }
    }

    /// RIGHT on the Quality row enters it, on an Options row does nothing; the page's own RIGHT
    /// does nothing either (there is no deeper page and no tab to switch to).
    #[test]
    fn right_enters_the_quality_row_and_nothing_else() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = menu(false, Quality::P720);
        st.focus_key(Action::ToggleStats.key().0);
        st.on_right(&ps);
        assert_eq!(st.page(), None, "RIGHT on an Options row stays put");
        st.focus_key(MoreRow::OpenQuality.key().0);
        st.on_right(&ps);
        assert_eq!(st.page(), Some(MorePage::Quality));
        st.on_right(&ps);
        assert_eq!(st.page(), Some(MorePage::Quality), "RIGHT on a rung does nothing");
    }

    /// **`warm_open` queues the OPENING page's strings with no `update`, once** — the root for the
    /// ordinary entry, the Quality page for a quality entry.
    #[test]
    fn warm_open_queues_the_opening_page_once_without_an_update() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        use ott_ui::fixture::FixtureMeasure as M;
        let _serial = ott_base::testlock::serial();
        let ps = ott_media::route::PlaybackSession::default();
        for st in [MoreMenuState::new(&ps), MoreMenuState::new_quality(&ps)] {
            ott_gfx::text::reset_prewarm_for_test();
            st.warm_open(&M);
            assert!(ott_gfx::text::prewarm_pending(), "warm_open queued the opening page");
            ott_gfx::text::clear_prewarm();
            st.warm_open(&M);
            assert!(!ott_gfx::text::prewarm_pending(), "an unchanged layout was walked again");
        }
    }

    /// The failure screen's entry opens ON the Quality page, the active rung focused, no slide; a
    /// Force Direct Play entry (no ladder) and the ordinary entry open the root.
    #[test]
    fn the_quality_entry_opens_on_the_page_and_the_ordinary_entry_on_the_root() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _serial = ott_base::testlock::serial();
        let ps = ott_media::route::PlaybackSession::default();
        let st = MoreMenuState::new(&ps);
        assert_eq!(st.page(), None);
        let st = MoreMenuState::new_quality(&ps);
        assert_eq!(st.page(), Some(MorePage::Quality));
        assert!(!st.transitioning(), "the entry is not a slide");
        assert_eq!(st.form.table.title(), Some("Quality"));
        let active = MoreRow::Act(Action::SetQuality(ott_media::route::quality()));
        if st.form.index_of(&active).is_some() {
            assert_eq!(st.form.selected_id(), Some(&active), "the active rung is focused");
        }
    }

    /// **The Speed page is Plex Web's seven speeds, slowest first, with the current one marked.**
    /// It is offered on the root under Force Direct Play too — a speed changes how fast the
    /// picture plays, not what the server sends — and a row commits its own speed.
    #[test]
    fn the_speed_page_offers_the_seven_speeds_with_the_current_one_checked() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        for forced in [false, true] {
            let mut root = MoreMenuState::new(&ps);
            let form = root_form(&ps, &rows_for(forced), forced, ott_media::route::Quality::Auto, 1000, &ott_media::player::PLAY_RATES);
            root.form.set(form, None);
            assert!(
                root.form.index_of(&MoreRow::OpenSpeed).is_some(),
                "the root offers Playback speed (forced={forced})"
            );
        }
        let mut st = MoreMenuState::new(&ps);
        st.speed = 1500;
        st.focus_key(MoreRow::OpenSpeed.key().0);
        st.push(&ps, MorePage::Speed);
        assert_eq!(st.page(), Some(MorePage::Speed));
        assert_eq!(st.form.table.title(), Some("Playback speed"));
        let ids: Vec<MoreRow> = (0..st.form.table.n_rows() as usize).filter_map(|i| st.form.id_at(i).copied()).collect();
        let want: Vec<MoreRow> =
            ott_media::player::PLAY_RATES.iter().map(|r| MoreRow::Act(Action::SetSpeed(*r))).collect();
        assert_eq!(ids, want, "the seven speeds, slowest first");
        assert_eq!(
            st.form.selected_id(),
            Some(&MoreRow::Act(Action::SetSpeed(1500))),
            "the page opens on the current speed"
        );
        let i = st.form.index_of(&MoreRow::Act(Action::SetSpeed(750))).unwrap();
        match st.form.activate(i) {
            Some(Activation::Action(got)) => assert_eq!(got, Action::SetSpeed(750)),
            _ => panic!("a speed row must commit its own speed"),
        }
        assert!(st.pop(&ps), "BACK returns to the root");
        assert_eq!(st.form.selected_id(), Some(&MoreRow::OpenSpeed), "on the row that opened it");
    }

    /// **`open_more {page: speed}` opens the Speed page itself** — no drill-in press, no slide —
    /// on the current speed, and BACK returns to the root on the row that would have opened it. A
    /// playback that takes one speed only has no Speed page to open, so it is the ordinary root
    /// (`speed_offer`'s own tests grade when that is).
    #[test]
    fn the_menu_opens_straight_on_the_speed_page_when_it_is_offered() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = MoreMenuState::new_on(&ps, Some(MorePage::Speed));
        assert_eq!(st.speeds.len(), ott_media::player::PLAY_RATES.len(), "the fixture offers every speed");
        assert_eq!(st.page(), Some(MorePage::Speed));
        assert_eq!(st.form.table.title(), Some("Playback speed"));
        assert_eq!(
            st.form.selected_id(),
            Some(&MoreRow::Act(Action::SetSpeed(st.speed))),
            "on the current speed"
        );
        assert!(st.pop(&ps), "BACK returns to the root");
        assert_eq!(st.form.selected_id(), Some(&MoreRow::OpenSpeed), "on the row that opens Speed");

        assert_eq!(MoreMenuState::new_on(&ps, None).page(), None, "the root is the root");
    }

    /// **No offer, no row**: where a playback can play only 1x (segmented HLS, an undecodable audio
    /// codec, a television that failed PCM — `player::speed_offer`), the root has no Playback speed
    /// row, and an open Speed page goes back to the root when the offer goes away under it.
    #[test]
    fn the_speed_row_follows_the_offer() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let rows = rows_for(false);
        for offer in [vec![], vec![1000]] {
            let mut root = MoreMenuState::new(&ps);
            root.form.set(root_form(&ps, &rows, false, Quality::Auto, 1000, &offer), None);
            assert!(root.form.index_of(&MoreRow::OpenSpeed).is_none(), "offer {offer:?}");
        }
        let mut st = MoreMenuState::new(&ps);
        st.focus_key(MoreRow::OpenSpeed.key().0);
        st.push(&ps, MorePage::Speed);
        assert_eq!(st.page(), Some(MorePage::Speed));
        let (forced, rows, q) = (st.forced, st.rows.clone(), st.current);
        assert!(st.refresh_to(&ps, forced, rows, q, 1000, Vec::new()));
        assert_eq!(st.page(), None, "the page went with its offer");
        assert!(st.form.index_of(&MoreRow::OpenSpeed).is_none());
    }

    /// The names: Normal at 1x, the multiplier with no trailing zeros otherwise, the way Plex Web
    /// spells them (it writes `.5x`; we keep the leading zero and the real multiplication sign).
    #[test]
    fn speeds_are_named_like_plex_webs() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let names: Vec<String> = ott_media::player::PLAY_RATES.iter().map(|r| speed_label(*r)).collect();
        assert_eq!(names, ["0.5×", "0.75×", "Normal", "1.25×", "1.5×", "1.75×", "2×"]);
    }

    /// Every speed row has its own focus key, clear of every other row's.
    #[test]
    fn every_speed_row_has_a_distinct_key() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let mut keys: Vec<u32> = ott_media::player::PLAY_RATES.iter().map(|r| Action::SetSpeed(*r).key().0).collect();
        keys.extend([MoreRow::OpenQuality.key().0, MoreRow::OpenSpeed.key().0]);
        keys.extend([Action::None, Action::ToggleStats, Action::SendDiagnostics, Action::OpenCatalog].iter().map(|a| a.key().0));
        keys.extend(ott_media::route::QUALITY_LADDER.iter().map(|q| Action::SetQuality(*q).key().0));
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "a key is shared: {keys:?}");
    }

    /// Reordering the rows moves no key: every row keeps the key (and so the action) it had, and
    /// the press still commits the row's own action.
    #[test]
    fn a_reordered_menu_resolves_every_key_to_the_same_action() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut rows = rows_for(false);
        rows.reverse();
        let mut form = FormTable::new(ott_ui::table_screen::BAND_BASE);
        form.set(quality_form(&MorePresentationFacts::capture(&ps), &rows, Quality::Auto), None);
        let st = MoreMenuState {
            screen_menu: false,
            form,
            presentation: MorePresentationFacts::capture(&ps),
            classic_chrome: classic::Chrome::default(),
            rows: rows.clone(),
            visibility: Default::default(),
            catalog_available: false, playback_capabilities: PlaybackMenuCapabilities::default(), playback_failure: None, track_availability: None,
            geometry: None, geometry_pending: false, geometry_failed: false,
            forced: false,
            current: Quality::Auto,
            speed: ott_media::player::RATE_NORMAL,
            speeds: ott_media::player::PLAY_RATES.to_vec(),
            pages: PageStack::new(),
            motion: PanelMotion::new(),
            anchor: crate::player_hud::classic::frame_geometry().row,
            side: std::cell::Cell::new(ott_ui::popover::Side::Above),
        };
        for a in rows_for(false).into_iter().filter(|a| matches!(a, Action::SetQuality(_))) {
            let i = st.form.index_of_key(a.key()).expect("every row keeps its key");
            assert_eq!(st.form.id_at(i), Some(&MoreRow::Act(a)));
            match st.form.activate(i) {
                Some(Activation::Action(got)) => assert_eq!(got, a),
                _ => panic!("{a:?} must commit its own action"),
            }
        }
    }

    /// **Quality must stay entirely ahead of Options in the row list** ([`rows_for`]): the root
    /// builds the Quality drill-in before the Options section, and the list is what both forms are
    /// built from, so a rung added on the wrong side of the split would reach the Options section.
    #[test]
    fn every_quality_rung_sits_ahead_of_the_stats_toggle() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let rows = rows_for(false);
        let stats_i = rows
            .iter()
            .position(|a| *a == Action::ToggleStats)
            .expect("the toggle is always in the menu");
        for (i, a) in rows.iter().enumerate() {
            if matches!(a, Action::SetQuality(_)) {
                assert!(
                    i < stats_i,
                    "{a:?} at row {i} must come before Stats for nerds at row {stats_i}"
                );
            }
        }
    }

    /// **Force Direct Play leaves no Quality row and no page**: no rung can change what plays under
    /// it, so none is offered and a quality entry lands on the root's first row, Playback speed.
    #[test]
    fn a_refresh_keeps_the_screen_menus_rows_and_never_falls_back_to_the_players() {
        let ps = ott_media::route::PlaybackSession::default();
        let mut menu = MoreMenuState::new_screen_menu(&ps, crate::player_hud::classic::frame_geometry().row);
        let before = menu.keys();
        // The overlay publishes the player's capabilities and track inventory on install; neither may
        // take the screen menu's rows away. This is the regression that collapsed it to two rows.
        menu.set_playback_capabilities(&ps, PlaybackMenuCapabilities::default());
        // The three audio tracks this report is about: the player's inventory offers audio and no
        // subtitles, which is exactly the filter that used to rebuild the menu.
        menu.set_track_availability(&ps, TrackMenuAvailability::for_playback(&ps,
            ott_data::stores::metadata::MetadataStore::default().view()));
        // A refresh is free to be a no-op: what matters is that the rows did not change.
        menu.refresh(&ps);
        assert_eq!(menu.keys(), before, "the screen menu keeps its own rows");
        assert!(menu.keys().len() > 2, "and never collapses to the player's two: {:?}", menu.keys());
    }

    #[test]
    fn screen_menu_names_the_originals_rows_in_its_order() {
        let ps = ott_media::route::PlaybackSession::default();
        let menu = MoreMenuState::new_screen_menu(&ps, crate::player_hud::classic::frame_geometry().row);
        let keys = menu.keys();
        // The original's screen menu, restricted to the rows this application has, in its own
        // order: sound track, subtitles, previous channel, play, restart stream, categories, EPG,
        // channel recordings, settings, exit player, favorite lists and the channel list it returns
        // to. Its description (49) and full screen (53) are not rows here.
        let expected = [8, 9, 51, 43, 44, 40, 41, 42, 36, 52, 50, 5];
        assert_eq!(keys, expected, "screen menu rows follow the original's order: {keys:?}");
        // Settings is this application's and is always reachable, whatever the catalogue offers.
        let bare = MoreMenuState::new_screen_menu(&ps, crate::player_hud::classic::frame_geometry().row);
        assert!(bare.keys().contains(&36), "settings is offered without a catalogue: {:?}", bare.keys());
        // The player's own rows are not screen-menu rows: stats, the quality ladder, the speed
        // ladder and the Plex additions stay out of the LEFT menu.
        for key in [1, 10, 11, 12, 13, 14, 15, 16, 2, 45, 46, 47, 48] {
            assert!(!keys.contains(&key), "player row {key} in the screen menu: {keys:?}");
        }
    }

    /// The screen menu's rows show the original's remote keys, and a fresh press of one picks
    /// its row — the digits on the number buttons (`sym`), the colours on their measured
    /// `wcode`s. `2` and `8` have no action here, and YELLOW is the media library (no row).
    #[test]
    fn the_screen_menu_shows_the_originals_keys_and_they_pick_their_rows() {
        use crate::player_hud::command::TrackTab;
        let ps = ott_media::route::PlaybackSession::default();
        let mut menu = MoreMenuState::new_screen_menu(&ps, crate::player_hud::classic::frame_geometry().row);
        let label = |menu: &mut MoreMenuState, action: Action| {
            let i = menu.form.index_of(&MoreRow::Act(action)).expect("row") as i32;
            menu.form.table.row_mut(i).expect("row").label.clone()
        };
        for (action, hint) in [
            (Action::OpenTracks(TrackTab::Audio), "1"),
            (Action::PreviousChannel, "3"),
            (Action::Playback(PlaybackMenuAction::ReloadStream), "7"),
            (Action::Playback(PlaybackMenuAction::Categories), "BLUE"),
            (Action::Playback(PlaybackMenuAction::Guide), "RED"),
            (Action::Playback(PlaybackMenuAction::Records), "GREEN"),
            (Action::OpenSettings, "9"),
            (Action::ExitPlayback, "0"),
        ] {
            let text = label(&mut menu, action);
            assert!(text.starts_with(&format!("{hint}  ")), "{hint}: {text}");
        }
        assert_eq!(menu.screen_menu_hotkey(u32::from(b'3'), 0), Some(Action::PreviousChannel));
        assert_eq!(menu.form.selected_id(), Some(&MoreRow::Act(Action::PreviousChannel)));
        assert_eq!(menu.screen_menu_hotkey(u32::from(b'9'), 0), Some(Action::OpenSettings));
        assert_eq!(menu.screen_menu_hotkey(u32::from(b'2'), 0), None, "no information row");
        assert_eq!(menu.screen_menu_hotkey(u32::from(b'8'), 0), None, "no restart-player row");
        assert_eq!(menu.screen_menu_hotkey(0, 489), Some(Action::Playback(PlaybackMenuAction::Categories)));
        assert_eq!(menu.screen_menu_hotkey(0, 486), Some(Action::Playback(PlaybackMenuAction::Guide)));
        assert_eq!(menu.screen_menu_hotkey(0, 487), Some(Action::Playback(PlaybackMenuAction::Records)));
        assert_eq!(menu.screen_menu_hotkey(0, 488), None, "YELLOW is the media library, no row here");
    }

    #[test]
    fn forced_direct_play_offers_no_quality_row_and_lands_on_the_first_option() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let forced = rows_for(true);
        assert!(
            !forced.iter().any(|a| matches!(a, Action::SetQuality(_))),
            "forced direct play must not offer a quality rung: {forced:?}"
        );
        assert_eq!(forced.first(), Some(&Action::ToggleStats));
        assert!(!quality_offered(&forced, true));
        assert!(!quality_offered(&[Action::ToggleStats], false), "an empty ladder offers no page to open");
        assert!(quality_offered(&rows_for(false), false));
        for q in ott_media::route::QUALITY_LADDER {
            let mut st = menu(true, q);
            assert!(st.form.index_of(&MoreRow::OpenQuality).is_none());
            assert_eq!(st.sel(), 0);
            // the root's first row is Playback speed, which Force Direct Play still offers
            assert_eq!(st.form.selected_id(), Some(&MoreRow::OpenSpeed), "a vanished rung opens on the root's first row");
            assert_eq!(st.on_ok(&ps), MoreOk::Navigated);
            assert_eq!(st.page(), Some(MorePage::Speed));
        }
        // not forced: the ladder is unchanged, in order, ahead of Options
        let open = rows_for(false);
        let ladder: Vec<Action> = open
            .iter()
            .copied()
            .filter(|a| matches!(a, Action::SetQuality(_)))
            .collect();
        let expected: Vec<Action> = ott_media::route::available_quality_ladder()
            .iter()
            .map(|q| Action::SetQuality(*q))
            .collect();
        assert_eq!(ladder, expected);
        assert_eq!(&open[ladder.len()..], &forced[..]);
    }

    /// **A live change refreshes the open Quality page IN PLACE**: a rung leaving (Auto's gate
    /// closing) or the current rung moving rebuilds the page, keeps the page open, the title band
    /// and the focused row by id (the checked rung when the focused one left).
    #[test]
    fn a_live_rung_change_refreshes_the_open_page_in_place() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = quality_page(Quality::P1080);
        st.focus_key(Action::SetQuality(Quality::P720).key().0);
        let before = st.form.table.sel;
        // the current rung moves: the check follows, focus stays on the row the viewer was on
        let rows = st.rows.clone();
        assert!(st.refresh_to(&ps, false, rows.clone(), Quality::P480, ott_media::player::RATE_NORMAL, ott_media::player::PLAY_RATES.to_vec()));
        assert!(!st.refresh_to(&ps, false, rows.clone(), Quality::P480, ott_media::player::RATE_NORMAL, ott_media::player::PLAY_RATES.to_vec()), "and only once");
        assert_eq!(st.page(), Some(MorePage::Quality), "still on the page");
        assert_eq!(st.form.table.title(), Some("Quality"), "the title band stays");
        assert_eq!(st.form.selected_id(), Some(&MoreRow::Act(Action::SetQuality(Quality::P720))));
        assert_eq!(st.form.table.sel, before);
        assert!(checked(&mut st, MoreRow::Act(Action::SetQuality(Quality::P480))));
        assert!(!checked(&mut st, MoreRow::Act(Action::SetQuality(Quality::P1080))));
        // the focused rung leaves the ladder: focus falls back to the checked rung, page stays
        let without: Vec<Action> = rows.iter().copied().filter(|a| *a != Action::SetQuality(Quality::P720)).collect();
        assert!(st.refresh_to(&ps, false, without, Quality::P480, ott_media::player::RATE_NORMAL, ott_media::player::PLAY_RATES.to_vec()));
        assert!(st.form.index_of(&MoreRow::Act(Action::SetQuality(Quality::P720))).is_none());
        assert_eq!(st.page(), Some(MorePage::Quality));
        assert_eq!(st.form.selected_id(), Some(&MoreRow::Act(Action::SetQuality(Quality::P480))));
    }

    /// **Quality becoming unavailable pops to the root**: Force Direct Play arriving under the open
    /// page drops the ladder, so the page goes, the band goes, the slide is cancelled and the root
    /// comes back without the Quality row.
    #[test]
    fn quality_becoming_unavailable_pops_the_page_to_the_root() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let ps = ott_media::route::PlaybackSession::default();
        let mut st = quality_page(Quality::P1080);
        assert!(st.refresh_to(&ps, true, rows_for(true), Quality::P1080, ott_media::player::RATE_NORMAL, ott_media::player::PLAY_RATES.to_vec()));
        assert_eq!(st.page(), None);
        assert_eq!(st.form.table.title(), None);
        assert!(!st.transitioning(), "a page that vanished does not slide away");
        assert!(st.form.index_of(&MoreRow::OpenQuality).is_none());
        // the root's first row, Playback speed (Force Direct Play keeps it)
        assert_eq!(st.form.selected_id(), Some(&MoreRow::OpenSpeed));
    }

    /// A key that names no row commits nothing, never a neighbour's action.
    #[test]
    fn an_unknown_key_is_none_not_a_neighbour() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let mut st = menu(false, Quality::Auto);
        let before = st.sel();
        assert!(!st.focus_key(0xdead), "an unknown key reports it seated nothing");
        assert_eq!(st.sel(), before, "an unknown key moves nothing");
        assert!(st.focus_key(MoreRow::OpenQuality.key().0), "the Quality row is seatable on the root");
    }

    /// Every row's key is distinct and below the band, and the title band's pointer key is none of
    /// them.
    #[test]
    fn every_key_is_distinct_and_below_the_band() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let mut all: Vec<MoreRow> = ott_media::route::QUALITY_LADDER.iter().map(|q| MoreRow::Act(Action::SetQuality(*q))).collect();
        all.extend([MoreRow::OpenQuality, MoreRow::Act(Action::ToggleStats), MoreRow::Act(Action::SendDiagnostics), MoreRow::Act(Action::OpenCatalog)]);
        let mut keys: Vec<u32> = all.iter().map(|a| a.key().0).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all.len());
        assert!(keys.iter().all(|k| *k < ott_ui::table_screen::BAND_BASE));
        assert!(page_stack::is_title_key(page_stack::TITLE_KEY));
        assert!(keys.iter().all(|k| !page_stack::is_title_key(*k)));
    }

    /// **The replay canon tells the root from the Quality page**, and one selected row from
    /// another: the same index on the two pages must not hash alike.
    #[test]
    fn the_canon_tells_the_root_and_the_page_apart() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        use ott_machine::machine::Canon;
        let fp = |st: &MoreMenuState| {
            let mut c = Canon::new();
            st.canon(&mut c);
            c.finish()
        };
        let root = menu(false, Quality::P1080);
        let page = quality_page(Quality::P1080);
        assert_ne!(fp(&root), fp(&page), "depth and opener are in the canon");
        assert_eq!(fp(&page), fp(&quality_page(Quality::P1080)), "the same state hashes the same");
        let mut moved = quality_page(Quality::P1080);
        moved.focus_key(Action::SetQuality(Quality::P480).key().0);
        assert_ne!(fp(&page), fp(&moved), "the selected KEY is in the canon");
    }

    /// **A push slides the page and a pop slides it back; both rest.** The panel reports motion each
    /// frame it animates and asks for none once settled — the same bar as the track menu.
    #[test]
    fn a_push_and_a_pop_slide_and_then_rest() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _serial = ott_base::testlock::serial();
        const DT: f32 = 1.0 / 60.0;
        let ps = ott_media::route::PlaybackSession::default();
        let m = ott_base::fontcov::advances::ShippedMeasure;
        let step = |st: &mut MoreMenuState| {
            ott_machine::idle::frame_begin(DT);
            st.update(DT, &m, &ps);
            ott_machine::idle::present_moving()
        };
        let mut st = menu(false, ott_media::route::quality());
        st.motion.step(DT, st.panel_rect(&m));
        assert!(!step(&mut st), "an opened menu is at rest");
        st.focus_key(MoreRow::OpenQuality.key().0);
        assert_eq!(st.on_ok(&ps), MoreOk::Navigated);
        assert!(st.motion.sliding());
        assert!(step(&mut st), "the slide is motion");
        assert!(st.motion.live_dx() > 0.0, "the arriving page comes in from the right");
        let mut n = 0;
        while step(&mut st) {
            n += 1;
            assert!(n < 240, "the push never settles");
        }
        assert!(!st.motion.sliding() && !st.transitioning());
        assert_eq!(st.motion.live_dx(), 0.0);
        assert!(!step(&mut st), "at rest: no frames requested");
        assert!(st.pop(&ps));
        assert!(st.motion.sliding());
        assert!(step(&mut st), "the pop is motion too");
        n = 0;
        while step(&mut st) {
            n += 1;
            assert!(n < 240, "the pop never settles");
        }
        assert!(!st.motion.sliding() && !st.transitioning());
        assert!(!step(&mut st));
    }

    /// **A row set that changes height animates the card** (`ui::panel_motion`): the panel opens
    /// at rest, a live change to the set (Force Direct Play dropping the Quality row, Auto's
    /// gate opening) rebuilds it and the top edge springs to the new layout while the bottom and
    /// right stay anchored, then it asks for no more frames.
    #[test]
    fn a_changed_row_set_resizes_the_card_with_a_spring_and_then_rests() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _serial = ott_base::testlock::serial();
        const DT: f32 = 1.0 / 60.0;
        let ps = ott_media::route::PlaybackSession::default();
        let m = ott_base::fontcov::advances::ShippedMeasure;
        let step = |st: &mut MoreMenuState| {
            ott_machine::idle::frame_begin(DT);
            st.update(DT, &m, &ps);
            ott_machine::idle::present_moving()
        };
        // opened under Force Direct Play: no Quality row, a short panel
        let mut st = menu(true, ott_media::route::quality());
        let short = st.panel_rect(&m);
        st.motion.step(DT, short); // the open: the first step places the card AT its layout
        assert!(!st.transitioning(), "a freshly opened panel is at rest");
        assert_eq!(st.shown_rect(&m), short);

        // Force Direct Play is switched off under the open panel: the Quality row appears, the panel grows
        assert!(st.refresh(&ps), "the row set moved");
        assert!(!st.refresh(&ps), "and only once");
        let tall = st.panel_rect(&m);
        assert!(tall.h > short.h, "the Quality row makes the panel taller: {} > {}", tall.h, short.h);
        assert_eq!((tall.x + tall.w, tall.y + tall.h), (short.x + short.w, short.y + short.h), "bottom and right are the anchor");
        assert!(st.transitioning());
        assert!(step(&mut st), "the resize is motion");
        let mid = st.shown_rect(&m);
        assert!(mid.h > short.h && mid.h < tall.h, "mid-resize the card is between the heights: {mid:?}");
        let mut n = 0;
        while step(&mut st) {
            n += 1;
            assert!(n < 240, "the resize never settles");
        }
        assert_eq!(st.shown_rect(&m), tall, "lands exactly on the new layout");
        assert!(!st.transitioning());
        assert!(!step(&mut st), "at rest: no frames requested");
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    use ott_machine::machine::{FocusRead, InputOwner, PressRead, Tick};

    struct HostFixture;
    impl Host for HostFixture {
        type Arg = ott_ui::fixture::FixtureArg;
        type Fx = ott_ui::fixture::FixtureFx;
        type Msg = ott_ui::fixture::FixtureMsg;
        type Elem = u32;
        type Views<'a> = ();
        type Init = ott_ui::fixture::FixtureInit;
        type Memory = ();
    }

    fn with_cx<R>(entry: EntryId, test: impl FnOnce(&Cx<'_, HostFixture>) -> R) -> R {
        let measure = ott_ui::fixture::FixtureMeasure;
        test(&Cx {
            views: (),
            tick: Tick::default(),
            measure: &measure,
            focus: FocusRead::default(),
            press: PressRead::default(),
            owner: InputOwner::Entry(entry),
        })
    }

    /// A three-row menu (two synthetic quality rungs, then `Stats for nerds`) — mirrors the real
    /// menu's order (Quality leads, Options trails; this module's doc) rather than contradicting
    /// it, built the same way [`MoreMenuState::open_focused`] does but without a `PlaybackSession`
    /// — no row here reads one.
    fn three_row_menu() -> MoreMenuState {
        let mut sec = FormSection::new("Quality");
        for (a, label) in [
            (Action::SetQuality(ott_media::route::Quality::Original), "Rung A"),
            (Action::SetQuality(ott_media::route::Quality::Auto), "Rung B"),
            (Action::ToggleStats, "Stats for nerds"),
        ] {
            sec = sec.item(MoreRow::Act(a), RowKind::Button, a, Row::new(label));
        }
        let mut form = FormTable::new(ott_ui::table_screen::BAND_BASE);
        form.table.compact = true;
        form.set(Form::new().section(sec), None);
        MoreMenuState {
            screen_menu: false,
            form,
            presentation: MorePresentationFacts::capture(&ott_media::route::PlaybackSession::IDLE),
            classic_chrome: classic::Chrome::default(),
            rows: Vec::new(),
            visibility: Default::default(),
            catalog_available: false, playback_capabilities: PlaybackMenuCapabilities::default(), playback_failure: None, track_availability: None,
            geometry: None, geometry_pending: false, geometry_failed: false,
            forced: false,
            current: ott_media::route::Quality::Auto,
            speed: ott_media::player::RATE_NORMAL,
            speeds: ott_media::player::PLAY_RATES.to_vec(),
            pages: PageStack::new(),
            motion: PanelMotion::new(),
            anchor: crate::player_hud::classic::frame_geometry().row,
            side: std::cell::Cell::new(ott_ui::popover::Side::Above),
        }
    }

    /// The focus element of the row at `index` — the keys are identities, not positions.
    fn elem(st: &MoreMenuState, index: usize) -> u32 {
        st.form.key_at(index).expect("a bound row").0
    }

    /// **UP/DOWN step by one row and clamp at both ends**, over `TableView::next_selectable`,
    /// exercised here through the real `Focusable` dispatch over `HostFixture`.
    #[test]
    fn up_down_step_by_one_and_clamp_at_both_ends() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let e = EntryId(4);
        let st = three_row_menu();
        let part = MoreMenuPart { state: &st, entry: e, group: GroupId(0), mode: UiMode::Modern };
        with_cx(e, |cx| {
            let step = |i: u32, dir: Dir| {
                match <MoreMenuPart as Focusable<HostFixture>>::neighbour(
                    &part,
                    FocusKey { entry: e, elem: i },
                    dir,
                    cx,
                ) {
                    Step::Move(k) => Some(k.elem),
                    Step::Edge => None,
                }
            };
            let (r0, r1, r2) = (elem(&st, 0), elem(&st, 1), elem(&st, 2));
            assert_eq!(step(r0, Dir::Down), Some(r1));
            assert_eq!(step(r1, Dir::Down), Some(r2));
            assert_eq!(step(r2, Dir::Down), None, "the last row does not wrap");
            assert_eq!(step(r0, Dir::Up), None, "the first row does not wrap");
            assert_eq!(step(r1, Dir::Up), Some(r0));
            // LEFT/RIGHT are swallowed — this popover is ONE column, matching the old ladder's
            // `Key::Up | Key::Down => …` arm with no Left/Right case at all.
            assert!(matches!(step(elem(&st, 1), Dir::Left), None));
        });
    }

    /// `place` reports exactly the row rect `TableView::row_frame` (and so the old `draw`) would
    /// paint at.
    #[test]
    fn place_matches_the_tables_own_row_frame() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let e = EntryId(4);
        let st = three_row_menu();
        let r = st.panel_rect(&ott_ui::fixture::FixtureMeasure);
        let want = st.form.table.row_frame(r, 1);
        let part = MoreMenuPart { state: &st, entry: e, group: GroupId(0), mode: UiMode::Modern };
        with_cx(e, |cx| {
            let placed = <MoreMenuPart as Focusable<HostFixture>>::place(&part, &elem(&st, 1), cx, At::Drawn);
            assert_eq!(placed.map(|p| (p.rect.x, p.rect.y, p.rect.w, p.rect.h)), want.map(|r| (r.x, r.y, r.w, r.h)));
        });
    }

    /// A cursor whose key names no row (a shorter previous row set) settles onto the menu's
    /// OPENING row — a key has no neighbour to slide to — reached through `Focusable::reconcile`.
    #[test]
    fn a_stale_cursor_settles_onto_the_opening_row() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let e = EntryId(4);
        let st = three_row_menu();
        let part = MoreMenuPart { state: &st, entry: e, group: GroupId(0), mode: UiMode::Modern };
        with_cx(e, |cx| {
            let got = <MoreMenuPart as Focusable<HostFixture>>::reconcile(
                &part,
                FocusKey { entry: e, elem: 99 },
                cx,
            );
            assert_eq!(got.elem, elem(&st, 0));
            let kept = <MoreMenuPart as Focusable<HostFixture>>::reconcile(
                &part,
                FocusKey { entry: e, elem: elem(&st, 2) },
                cx,
            );
            assert_eq!(kept.elem, elem(&st, 2), "a live key is left where it is");
        });
    }


    #[test]
    fn classic_menu_uses_shared_list_frame_and_keeps_stable_actions() {
        let _serial = ott_base::testlock::serial();
        let e = EntryId(4);
        let st = three_row_menu();
        let keys = st.keys();
        with_cx(e, |cx| {
            let mode = ott_machine::machine::UiMode::Classic;
            let frame = ott_ui::classic::Layout::new(Rect::FULL, cx.measure, false).list;
            let part = MoreMenuPart { state: &st, entry: e, group: GroupId(0), mode };
            let mut groups = Vec::new();
            <MoreMenuPart as Focusable<HostFixture>>::groups(&part, cx, &mut groups);
            assert_eq!(groups[0].extent, frame);
            for (i, key) in keys.iter().enumerate() {
                let placed = <MoreMenuPart as Focusable<HostFixture>>::place(&part, key, cx, At::Drawn).unwrap();
                let expected = st.form.table.row_frame(frame, i as i32).unwrap();
                assert_eq!(placed.rect, expected);
                assert_eq!(placed.clip, frame);
                assert_eq!(st.form.table.hit_row(frame, expected.x + expected.w / 2.0, expected.y + expected.h / 2.0), Some(i as i32));
                assert!(matches!(st.form.activate(i), Some(Activation::Action(_))));
            }
            assert_eq!(st.keys(), keys);
            let close = <MoreMenuPart as Focusable<HostFixture>>::place(&part, &page_stack::TITLE_KEY, cx, At::Drawn).unwrap();
            assert!(close.rect.y >= ott_ui::classic::Layout::new(Rect::FULL, cx.measure, false).hints.y);
            assert!(<MoreMenuPart as Focusable<HostFixture>>::group_of(&part, &page_stack::TITLE_KEY, cx).is_none());
        });
    }

    #[test]
    fn classic_menu_ignores_popover_slide_and_restores_modern_geometry() {
        let _serial = ott_base::testlock::serial();
        let e = EntryId(4);
        let mut st = three_row_menu();
        with_cx(e, |cx| {
            let modern = st.panel_rect_for_mode(ott_machine::machine::UiMode::Modern, cx.measure);
            let keys = st.keys();
            let leaving = page_stack::leave_page(&mut st.form);
            st.form.open(Form::new().section(FormSection::new("Choice").item(MoreRow::Act(Action::ToggleStats), RowKind::Button,
                Action::ToggleStats, Row::new("Chosen").detail("Selected description"))), None);
            st.motion.begin_slide(leaving, 1.0);
            assert_ne!(st.motion.live_dx(), 0.0);
            let mode = ott_machine::machine::UiMode::Classic;
            let frame = st.panel_rect_for_mode(mode, cx.measure);
            let part = MoreMenuPart { state: &st, entry: e, group: GroupId(0), mode };
            let key = st.form.key_at(0).unwrap().0;
            let placed = <MoreMenuPart as Focusable<HostFixture>>::place(&part, &key, cx, At::Drawn).unwrap();
            assert_eq!(placed.rect, st.form.table.row_frame(frame, 0).unwrap());
            let runs = ott_ui::draw_census::capture_runs(|| st.paint_classic(ott_ui::Painter::recording(), cx.measure));
            assert!(runs.iter().any(|r| r.text == "Selected description"));
            assert!(runs.iter().filter(|r| r.text == "Chosen").count() >= 1);
            let restored = three_row_menu();
            restored.panel_rect_for_mode(mode, cx.measure);
            assert_eq!(restored.panel_rect_for_mode(ott_machine::machine::UiMode::Modern, cx.measure), modern);
            assert_eq!(restored.keys(), keys);
            assert!(!restored.form.table.is_classic_menu());
        });
    }

    #[test]
    fn classic_menu_caption_footer_and_real_rows_fit_every_shipped_language() {
        let _serial = ott_base::testlock::serial();
        ott_media::ff::force_speed_decoder_for_test(true);
        let ps = ott_media::route::PlaybackSession::default();
        let measure = ott_base::fontcov::advances::ShippedMeasure;
        for language in ott_platform::i18n::SHIPPED {
            let _language = ott_platform::i18n::language_on_this_thread_for_test(language);
            let mut st = MoreMenuState::new(&ps);
            let frame = st.panel_rect_for_mode(UiMode::Classic, &measure);
            assert!(st.form.table.app_fit_failures(frame.w, language.tag()).is_empty());
            let footer = st.classic_footer_rect(&measure).unwrap();
            assert!(footer.x >= 0.0 && footer.x + footer.w <= Rect::FULL.w);
            let runs = ott_ui::draw_census::capture_runs(|| st.paint_classic(ott_ui::Painter::recording(), &measure));
            assert!(runs.iter().any(|run| run.text == ott_platform::i18n::msg::classic_player_menu()));
            assert!(runs.iter().any(|run| run.text == ott_platform::i18n::msg::settings_login_close()));
            st.focus_key(MoreRow::OpenQuality.key().0);
            if st.on_ok(&ps) == MoreOk::Navigated {
                let frame = st.panel_rect_for_mode(UiMode::Classic, &measure);
                assert!(st.form.table.app_fit_failures(frame.w, language.tag()).is_empty());
                let runs = ott_ui::draw_census::capture_runs(|| st.paint_classic(ott_ui::Painter::recording(), &measure));
                assert!(runs.iter().any(|run| run.text == ott_platform::i18n::msg::settings_back()));
            }
        }
    }

    /// **Every row fits the panel, in every shipped language** — the root with each possible
    /// current rung read out beside its Quality row, and the Quality page (title band included).
    /// The panel hugs its widest row up to [`MENU_MAX_W`](ott_ui::table::MENU_MAX_W), and a row
    /// elides its label to what the value beside it leaves — Spanish *Estadísticas avanzadas* and
    /// Belarusian *Падрабязная статыстыка* both ended in `…` beside their *Off*, and a rung's value
    /// ("1080p · 20 Mbps", "Original", "Автаматычна") shares its row with the label *Quality*.
    /// Measured with the device's whole-pixel advances.
    #[test]
    fn every_row_fits_the_panel_in_every_language() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        use ott_platform::i18n::{language_on_this_thread_for_test, SHIPPED};
        let ps = ott_media::route::PlaybackSession::default();
        let mut out = Vec::new();
        let mut rows = rows_for(false);
        rows.push(Action::OpenCatalog);
        let mut check = |tag: &str, form: &MoreTable| {
            out.extend(form.table.menu_cap_failure(&ott_base::fontcov::advances::ShippedMeasure, tag));
            out.extend(form.table.app_fit_failures(ott_ui::table::MENU_MAX_W, tag));
            out.extend(form.table.app_fit_failures_hugged(tag));
        };
        for language in SHIPPED {
            let _guard = language_on_this_thread_for_test(language);
            for q in ott_media::route::QUALITY_LADDER {
                let mut root = MoreMenuState::new(&ps);
                root.form.set(root_form(&ps, &rows, false, q, ott_media::player::RATE_NORMAL, &ott_media::player::PLAY_RATES), None);
                check(language.tag(), &root.form);
                let mut page = MoreMenuState::new(&ps);
                page.current = q;
                page.rows = rows.clone();
                page.focus_key(MoreRow::OpenQuality.key().0);
                page.push(&ps, MorePage::Quality);
                check(language.tag(), &page.form);
            }
            // the forced root (Options only)
            let forced = MoreMenuState::new(&ps);
            check(language.tag(), &forced.form);
            // the Speed page, and the root reading out the longest speed name
            for r in ott_media::player::PLAY_RATES {
                let mut root = MoreMenuState::new(&ps);
                root.form.set(root_form(&ps, &rows, false, ott_media::route::Quality::Auto, r, &ott_media::player::PLAY_RATES), None);
                check(language.tag(), &root.form);
            }
            let mut page = MoreMenuState::new(&ps);
            page.focus_key(MoreRow::OpenSpeed.key().0);
            page.push(&ps, MorePage::Speed);
            check(language.tag(), &page.form);
        }
        ott_ui::table::assert_no_fit_failures(&out);
    }

    fn detail_at(st: &mut MoreMenuState, id: MoreRow) -> String {
        let i = st.form.index_of(&id).expect("a row");
        st.form.table.row_mut(i as i32).map(|r| r.detail.clone()).unwrap()
    }

    /// The Quality row's value, and the sub-line under the checked entry on the page, for a fixture.
    fn quality_row(fixture: ott_media::route::EnhTestFixture, rung: Option<ott_media::abr::Rung>) -> (String, String) {
        let (ps, _) = ott_media::route::enhancement_test_session(ott_media::route::EnhTestFixture { rung, ..fixture });
        let current = ott_media::route::quality();
        let mut root = MoreMenuState::new(&ps);
        let value = super::tests::value_of(&mut root, MoreRow::OpenQuality).expect("a value");
        let mut page = MoreMenuState::new(&ps);
        page.rows = rows_for(false);
        page.focus_key(MoreRow::OpenQuality.key().0);
        page.push(&ps, MorePage::Quality);
        let checked_row = MoreRow::Act(Action::SetQuality(current));
        let note = detail_at(&mut page, checked_row);
        ott_media::route::reset_player_control_for_test(&ps);
        ott_plex::plex::reset_servers_for_test();
        ott_media::route::restore_quality(ott_media::route::Quality::Original);
        (value, note)
    }

    /// **The five situations of the UX board's verdict**, one assertion each: the row reads
    /// "{choice} · {playing}", the second part left out only when it would repeat the first, and
    /// the checked entry's sub-line appears only for a conversion the viewer did not pick by name.
    #[test]
    fn the_quality_row_reads_choice_then_what_is_playing() {
        use ott_media::route::{EnhTestFixture, Quality};
        let _g = ott_base::testlock::serial();
        let note = ott_platform::i18n::msg::widgets_menu_quality_converted_note();
        let converted = ott_platform::i18n::msg::widgets_menu_quality_converted();
        let original = Quality::Original.label();
        let auto = Quality::Auto.label();
        let fixture = |remux, quality| EnhTestFixture { remux, quality, ..Default::default() };
        // 1. Original, the file untouched (a direct play, and a remux that keeps the picture)
        for remux in [None, Some(true)] {
            let (v, n) = quality_row(fixture(remux, Quality::Original), None);
            assert_eq!((v.as_str(), n.contains(note)), (original.as_str(), false), "1 {remux:?}");
        }
        // 2. Original, the picture converted
        let (v, n) = quality_row(fixture(Some(false), Quality::Original), None);
        assert_eq!(v, format!("{original} \u{b7} {converted}"), "2");
        assert_eq!(n, note, "2: the sub-line sits under the checked Original");
        // 3. Auto, the file untouched
        let (v, n) = quality_row(fixture(None, Quality::Auto), None);
        assert_eq!(v, format!("{auto} \u{b7} {original}"), "3");
        assert!(!n.contains(note), "3");
        // 4. Auto on a converted rung
        let (v, n) = quality_row(fixture(Some(false), Quality::Auto), Some(ott_media::abr::Rung::P720));
        assert_eq!(v, format!("{auto} \u{b7} 720p"), "4");
        assert_eq!(n, note, "4");
        // 4b. Auto on a converted route with no rung to name (a burn under Auto, or a picture this
        // television cannot decode): "Auto · Converted", never "Auto" alone
        let (v, n) = quality_row(fixture(Some(false), Quality::Auto), None);
        assert_eq!(v, format!("{auto} \u{b7} {converted}"), "4b");
        assert_eq!(n, note, "4b");
        // burns re-encode the picture, so the row keeps "Original · Converted": Boost on with an
        // embedded subtitle (the enhancement's own burn), and a plain Original burn
        let burn_own = EnhTestFixture {
            subtitle_effect: ott_media::route::SubtitleEffect::Embedded,
            applied: ott_plex::plex::AudioEnhancements { boost_dialog: true, normalize_loudness: false },
            applied_burn: true,
            ..fixture(Some(true), Quality::Original)
        };
        let (v, n) = quality_row(burn_own, None);
        assert_eq!((v, n.as_str()), (format!("{original} \u{b7} {converted}"), note), "own burn");
        let burn_plain = EnhTestFixture {
            subtitle_effect: ott_media::route::SubtitleEffect::Embedded,
            ..fixture(Some(false), Quality::Original)
        };
        let (v, n) = quality_row(burn_plain, None);
        assert_eq!((v, n.as_str()), (format!("{original} \u{b7} {converted}"), note), "plain burn");
        // 5. a fixed 720p: the short name, no sub-line (the page keeps the full label)
        let (v, n) = quality_row(EnhTestFixture { base_present: false, ..fixture(Some(false), Quality::P720) }, None);
        assert_eq!((v.as_str(), n.contains(note)), ("720p", false), "5");
        // a switch in flight: the choice alone
        let (v, _) = quality_row(EnhTestFixture { in_flight: true, ..fixture(Some(false), Quality::Auto) }, None);
        assert_eq!(v, auto, "unsettled");
    }

    /// The converted read-out and note fit the panel in every shipped language.
    #[test]
    fn the_converted_marks_fit_in_every_language() {
        use ott_platform::i18n::{language_on_this_thread_for_test, SHIPPED};
        let _g = ott_base::testlock::serial();
        let (ps, _) = ott_media::route::enhancement_test_session(ott_media::route::EnhTestFixture {
            remux: Some(false),
            ..Default::default()
        });
        let rows = rows_for(false);
        let mut out = Vec::new();
        for language in SHIPPED {
            let _guard = language_on_this_thread_for_test(language);
            let root = MoreMenuState::new(&ps);
            let mut page = MoreMenuState::new(&ps);
            page.rows = rows.clone();
            page.focus_key(MoreRow::OpenQuality.key().0);
            page.push(&ps, MorePage::Quality);
            for form in [&root.form, &page.form] {
                out.extend(form.table.menu_cap_failure(&ott_base::fontcov::advances::ShippedMeasure, language.tag()));
                out.extend(form.table.app_fit_failures(ott_ui::table::MENU_MAX_W, language.tag()));
                out.extend(form.table.app_fit_failures_hugged(language.tag()));
            }
        }
        ott_media::route::reset_player_control_for_test(&ps);
        ott_plex::plex::reset_servers_for_test();
        ott_media::route::restore_quality(ott_media::route::Quality::Original);
        ott_ui::table::assert_no_fit_failures(&out);
    }
}

/// **Classic's settled More panel does not move** when its placement comes from an anchor: right
/// edge `CTRL_RIGHT`, bottom edge 764, from the root and from the Quality page, however it was
/// opened (the `…` disc or the failure read-out's quality entry).
#[cfg(test)]
mod classic_placement_tests {
    use super::*;
    use ott_base::fontcov::advances::ShippedMeasure;

    fn settled() -> Vec<(&'static str, [f32; 4])> {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _g = ott_base::testlock::serial();
        let ps = ott_media::route::PlaybackSession::IDLE;
        let rect = |st: &MoreMenuState| {
            let r = st.panel_rect(&ShippedMeasure);
            [r.x + r.w, r.y + r.h, r.w, r.h]
        };
        let mut root = MoreMenuState::new(&ps);
        // The generic root gained exactly the Audio and Subtitles rows. Grade the
        // old height through the real unavailable-inventory path, not a new cap.
        let without_tracks = MoreMenuState::new(&ps)
            .with_track_availability(&ps, TrackMenuAvailability::default());
        for tab in [crate::player_hud::command::TrackTab::Audio,
            crate::player_hud::command::TrackTab::Subtitles] {
            let id = MoreRow::Act(Action::OpenTracks(tab));
            assert!(root.form.index_of(&id).is_some());
            assert!(without_tracks.form.index_of(&id).is_none());
        }
        assert_eq!(rect(&without_tracks), [1824.0, 764.0, 470.0, 284.0]);
        assert_eq!(rect(&root)[3] - rect(&without_tracks)[3], 2.0 * ott_ui::table::ROW_H);
        let mut out = vec![("root", rect(&root))];
        root.focus_key(MoreRow::OpenQuality.key().0);
        assert_eq!(root.on_ok(&ps), MoreOk::Navigated);
        out.push(("quality page", rect(&root)));
        out.push(("quality entry", rect(&MoreMenuState::new_quality(&ps))));
        out
    }

    #[test]
    fn classic_more_panels_settle_where_they_always_did() {
        // Keep the captured right/bottom anchors and widths. The root is two track
        // rows taller; both Quality routes keep their exact old dimensions.
        assert_eq!(
            settled(),
            [
                ("root", [1824.0, 764.0, 470.0, 404.0]),
                ("quality page", [1824.0, 764.0, 440.0, 536.0]),
                ("quality entry", [1824.0, 764.0, 440.0, 536.0]),
            ],
        );
    }

    fn menu_at(anchor: Rect) -> MoreMenuState {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        MoreMenuState::new(&ott_media::route::PlaybackSession::IDLE).with_anchor(anchor)
    }

    /// The panel opens beside the anchor it was handed, whichever side that is: the same placer and
    /// the same rules as the track menu's.
    #[test]
    fn the_panel_opens_beside_the_anchor_it_was_handed() {
        use ott_ui::popover::Side;
        let _g = ott_base::testlock::serial();
        let gap = theme::layout::PLAYER_MENU_GAP;
        let high = Rect::new(1500.0, 120.0, 324.0, 64.0);
        let st = menu_at(high);
        let r = st.panel_rect(&ShippedMeasure);
        assert_eq!(st.side.get(), Side::Below);
        assert_eq!((r.y, r.x + r.w), (high.y + high.h + gap, high.x + high.w));

        let mid = Rect::new(1700.0, 560.0, 64.0, 64.0);
        let st = menu_at(mid);
        let r = st.panel_rect(&ShippedMeasure);
        assert_eq!(st.side.get(), Side::Start, "neither 478 above nor 374 below holds NEED_H");
        assert_eq!(r.x + r.w, mid.x - gap);
    }

    /// **The anchor is latched**: a push changes the panel's size, not its side or its edge by the opener.
    #[test]
    fn the_panel_does_not_move_off_its_anchor_while_it_is_open() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _g = ott_base::testlock::serial();
        let ps = ott_media::route::PlaybackSession::IDLE;
        let mut st = menu_at(Rect::new(1500.0, 300.0, 324.0, 64.0));
        let first = st.panel_rect(&ShippedMeasure);
        let side = st.side.get();
        assert_eq!(side, ott_ui::popover::Side::Below, "the opener is high: the panel hangs under it");
        st.focus_key(MoreRow::OpenQuality.key().0);
        assert_eq!(st.on_ok(&ps), MoreOk::Navigated);
        let pushed = st.panel_rect(&ShippedMeasure);
        assert_ne!((pushed.w, pushed.h), (first.w, first.h), "the page changed the panel's size");
        assert_eq!(st.side.get(), side);
        assert_eq!((pushed.x + pushed.w, pushed.y), (first.x + first.w, first.y));
    }

    /// `NEED_H` covers the tallest page, the Quality page with its whole ladder, Auto included
    /// (`route::auto_quality_ready` is a const `true`, so the shipping ladder has Auto and the page
    /// is the seven-rung 536 px one), and fits classic's room above the row, so classic opens
    /// upward. A page that outgrew `NEED_H` (a longer label that wraps, an eighth rung) would scroll
    /// an app-owned row on a side with less room.
    #[test]
    fn need_h_covers_the_quality_page_with_auto_and_fits_classics_room() {
        ott_media::ff::force_speed_decoder_for_test(true); // a host test loads no FFmpeg
        let _g = ott_base::testlock::serial();
        let st = MoreMenuState::new_quality(&ott_media::route::PlaybackSession::IDLE);
        assert_eq!(st.page(), Some(MorePage::Quality));
        let auto = Action::SetQuality(ott_media::route::Quality::Auto);
        assert!(st.form.index_of_key(auto.key()).is_some(), "the page measured has the Auto row");
        let tallest = st.form.table.measured_height();
        assert!(tallest > 400.0, "the Quality page was measured: {tallest}");
        assert!(tallest <= NEED_H, "the Quality page is {tallest} px, taller than NEED_H {NEED_H}");
        assert!(NEED_H <= 764.0 - ott_ui::consts::SAFE.y);
    }

    /// The overscan audit's rect is the placer's whole room, the same extent the track menu's audit
    /// takes, and sits inside SAFE.
    #[test]
    fn the_overscan_rect_comes_from_the_placer() {
        let mut out = Vec::new();
        overscan_rects(&mut out);
        let r = out[0].1;
        assert_eq!((r.x + r.w, r.y + r.h, r.w), (1824.0, 764.0, ott_ui::table::MENU_MAX_W));
        assert_eq!(r.y, ott_ui::consts::SAFE.y, "the whole room above the row");
    }
}

#[cfg(test)]
fn root_form(ps: &ott_media::route::PlaybackSession, rows: &[Action], forced: bool,
    current: ott_media::route::Quality, speed: i32, speeds: &[i32]) -> MoreForm {
    root_form_for(ps, rows, forced, current, speed, speeds, Default::default(), None)
}

#[cfg(test)]
mod visibility_tests {
    use super::*;
    use crate::menu_visibility::{self, Item, Visibility};
    struct Reset(Visibility);
    impl Drop for Reset { fn drop(&mut self) { menu_visibility::project(self.0); } }
    #[test]
    fn actual_overflow_filters_each_row_and_restores_on_reset() {
        let _serial = ott_base::testlock::serial();
        let _reset = Reset(menu_visibility::projected());
        menu_visibility::project(Default::default());
        let ps = ott_media::route::PlaybackSession::default();
        let mut state = MoreMenuState::new(&ps);
        let original = state.keys();
        assert!(original.contains(&MoreRow::Act(Action::ToggleStats).key().0));
        let mut hidden = Visibility::default();
        for item in [Item::Quality, Item::Speed, Item::Stats] { hidden.hide(item); }
        menu_visibility::project(hidden);
        assert!(state.refresh(&ps));
        for row in [MoreRow::OpenQuality, MoreRow::OpenSpeed, MoreRow::Act(Action::ToggleStats)] {
            assert!(!state.keys().contains(&row.key().0));
        }
        menu_visibility::project(Default::default());
        assert!(state.refresh(&ps));
        assert_eq!(state.keys(), original);
    }
    #[test]
    fn hidden_quality_opener_does_not_break_explicit_failure_recovery() {
        let _serial = ott_base::testlock::serial();
        let _reset = Reset(menu_visibility::projected());
        let mut hidden = Visibility::default();
        for item in Item::ALL { hidden.hide(item); }
        menu_visibility::project(hidden);
        let ps = ott_media::route::PlaybackSession::default();
        let offered = quality_offered(&rows_for(ott_media::route::forced_direct_play(&ps)),
            ott_media::route::forced_direct_play(&ps));
        let mut state = MoreMenuState::new_quality(&ps);
        assert_eq!(state.page(), offered.then_some(MorePage::Quality));
        if offered { assert!(state.pop(&ps)); assert_eq!(state.page(), None); }
    }
}

#[cfg(test)]
#[path = "more_menu_catalog_tests.rs"]
mod catalog_tests;

#[cfg(test)]
#[path = "more_menu_geometry_tests.rs"]
mod geometry_tests;

#[cfg(test)]
#[path = "more_menu_track_tests.rs"]
mod track_entry_tests;

#[cfg(test)]
#[path = "more_menu_inventory_tests.rs"]
mod track_inventory_tests;

#[cfg(test)]
#[path = "more_menu_settings_tests.rs"]
mod settings_entry_tests;

#[cfg(test)]
#[path = "more_menu_accessibility_tests.rs"]
mod accessibility_tests;

#[cfg(test)]
#[path = "more_menu_locale_tests.rs"]
mod locale_tests;
