//! The existing OTT catalog presented on Player's modal stack. Navigation owns
//! the surface; the native Player and Runtime keep their existing playback state.
use super::*;
use ott_screens::registry::PlayerCatalogRequest;
use ott_ui::containers::modal::{Phase, Style};

const CHANGED: &str = "Playback changed before continuation";
const UNRECORDED: &str = "source-bound player catalog navigation is not replayable";

#[derive(Clone, PartialEq, Eq)]
struct NativeSource {
    identity: ott_media::route::PlaybackIdentity,
    sid: ott_plex::plex::ServerId,
    rk: String,
}

/// Presentation receipt only: never a playback, continuation or checkpoint owner.
pub(super) struct NativeCatalog {
    source: NativeSource,
    player: ott_machine::machine::InstanceId,
    panel: Option<ott_machine::machine::InstanceId>,
    opening_epoch: u64,
}

fn native_source(runtime: &Runtime, app: &App) -> Option<NativeSource> {
    if app.pages.has_pending_surface_navigation() { return None; }
    native_playback_source(runtime, app)
}

// Source eligibility only; callers admitting an action also reject pending navigation.
fn native_playback_source(runtime: &Runtime, app: &App) -> Option<NativeSource> {
    if runtime.playing.is_some()
        || !ready(app) || !runtime.loaded || runtime.persistence_uncertain
        || public_preferences::write_refusal(runtime).is_some()
        || !app.bridge.session_ready_current()
        || runtime.play_target.is_some() || runtime.resolver_next.is_some() || runtime.pending_play.is_some()
        || runtime.setup.is_some() || runtime.edit_session.is_some()
        || runtime.transient.accepted.is_some() || managed::profile(runtime).is_some()
        || retained_request_replaces_installed(app)
        || ott_media::route::external_source(&app.player.session).is_some()
        || ott_appkit::player_hud::transport_hidden(&app.player.session)
    { return None; }
    let sid = ott_media::route::cur_sid(&app.player.session);
    let rk = ott_media::route::cur_rk(&app.player.session);
    if rk.is_empty() || ott_plex::plex::client_for(sid).is_none_or(|client| client.data_io_disabled()) { return None; }
    // The installed route owns playback identity. A show page may retain its
    // parent Detail while an episode plays, so display metadata is not a gate.
    Some(NativeSource { identity: ott_media::route::playback_identity(&app.player.session)?, sid, rk })
}

/// The fullscreen remote shares the same installed-source proof as More.
pub(super) fn native_identity(runtime: &Runtime, app: &App)
    -> Option<ott_media::route::PlaybackIdentity>
{
    native_source(runtime, app).map(|source| source.identity)
}

/// Only the real fullscreen Player or the checked More door may call this.
/// Catalogue loading is explicit and never lends ownership of native playback.
pub(super) fn open_native(runtime: &mut Runtime, app: &mut App,
    expected: &ott_media::route::PlaybackIdentity,
    dismiss: Option<ott_machine::machine::EntryId>, page: &'static str)
    -> Result<(), &'static str>
{
    let source = native_source(runtime, app).ok_or(CHANGED)?;
    if &source.identity != expected { return Err(CHANGED); }
    let player = app.pages.top_page().ok_or(CHANGED)?;
    if !classic_source::ensure_server_catalog(runtime, app, source.sid)? { return Err(CHANGED); }
    if native_source(runtime, app).as_ref() != Some(&source)
        || app.pages.top_page() != Some(player) { return Err(CHANGED); }
    present(runtime, app, dismiss, page);
    runtime.native_catalog = Some(NativeCatalog { source, player, panel: None,
        opening_epoch: runtime.navigation_epoch });
    Ok(())
}

/// Step the currently visible Classic list, anchored to installed media rather
/// than the browse highlight. Missing authority never falls back to a different
/// native queue. The target enters the ordinary source-bound Play admission.
/// Returns true only when that target was queued; a singleton wrap is a no-op.
pub(super) fn native_list_step(runtime: &mut Runtime, app: &mut App,
    expected: &ott_media::route::PlaybackIdentity, offset: i64)
    -> Result<bool, &'static str>
{
    const OPEN: &str = "Open the channel list for the playing source before changing items";
    if !matches!(offset, -1 | 1) { return Err(CHANGED); }
    let source = native_source(runtime, app).ok_or(CHANGED)?;
    if &source.identity != expected { return Err(CHANGED); }
    input_policy::replace_source(runtime)?;
    let profile = classic_source::profile(runtime).ok_or(OPEN)?;
    if runtime.effective_profile() != Some(profile) || profile.kind != ProviderKind::Plex
        || ott_plex::plex::id_of_machine(&profile.source) != Some(source.sid)
    { return Err(OPEN); }
    classic_source::guard_profile(runtime, app, profile)?;
    if classic_source::parental_authority(runtime)?.is_none() { return Err(OPEN); }
    let ids = commands::selected_ids(runtime);
    let visible: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    // The bound profile already proved the canonical machine ID above. Scan
    // each collection once; unrelated rows need no registry lookup or binding.
    let matches_source = |server: &str, rk: &str| {
        server == profile.source.as_str() && rk == source.rk.as_str()
    };
    let mut current = Vec::new();
    if runtime.view_selection().1 {
        for favorite in runtime.saved.favorites.entries() {
            if matches!(&favorite.locator,
                ott_data::ott::favorites::Locator::Plex { server_id, rating_key }
                if matches_source(server_id, rating_key))
            {
                let id = format!("favorite:{}", favorite.identity());
                if visible.contains(id.as_str()) { current.push(id); }
            }
        }
    } else {
        for entry in &runtime.catalog.entries {
            if visible.contains(entry.id.as_str()) && matches!(&entry.media,
                MediaLocator::Plex { server_id, rating_key } if matches_source(server_id, rating_key))
            { current.push(entry.id.clone()); }
        }
    }
    if current.len() != 1 { return Err(OPEN); }
    let current = current[0].as_str();
    let (request, bound, entry, favorite) = runtime.prepare_play_request(PlaybackRequest::ordinary(current, 0))?;
    if bound.kind != ProviderKind::Plex || bound.source != profile.source
        || request.local_selection.is_some() || request.transient_owner.is_some()
        || match (&entry, &favorite) {
            (Some(entry), None) => !matches!(&entry.media, MediaLocator::Plex { server_id, rating_key }
                if matches_source(server_id, rating_key)),
            (None, Some(favorite)) => !matches!(&favorite.locator,
                ott_data::ott::favorites::Locator::Plex { server_id, rating_key }
                if matches_source(server_id, rating_key)),
            _ => true,
        }
    { return Err(OPEN); }
    let target = commands::step_in_list(&ids, Some(current), offset).ok_or(OPEN)?;
    if target == current { return Ok(false); }
    input_policy::ui(runtime, &OttAction::Play(target.clone()))?;
    parental_runtime::ui_gate(runtime, app, &OttAction::Play(target.clone()))?;
    runtime.play_with_policy(app, &target, false)?;
    browse_focus::record(runtime, &target);
    parental_runtime::mark_ui_origin(runtime, app);
    runtime.cancel_setup();
    Ok(true)
}

/// The first addressed refresh identifies the actual mounted panel created by
/// open(). A later unrelated panel cannot inherit this presentation receipt.
pub(super) fn bind_native_panel(runtime: &mut Runtime, app: &App,
    reply: ott_machine::machine::InstanceId)
{
    let Some(source) = native_source(runtime, app) else { return; };
    if bridge::ott_catalog_surface(&app.pages).is_none()
        || bridge::ott_ui_target(&app.pages) != Some(reply) { return; }
    if let Some(receipt) = runtime.native_catalog.as_mut() {
        if receipt.panel.is_none() && receipt.opening_epoch == runtime.navigation_epoch
            && Some(receipt.player) == app.pages.top_page() && receipt.source == source
        { receipt.panel = Some(reply); }
    }
}

fn replaying(app: &App) -> bool {
    matches!(&app.rec, super::super::recorder::Recplay::Replaying(_))
        || app.bridge.is_controlled_replay()
}

pub(super) fn ready(app: &App) -> bool {
    matches!(app.route(), AppArg::Player)
        && bridge::player(&app.pages).is_some()
        && app.adapters.player.is_live()
        && !replaying(app)
        && playback_allowed(app)
        && !app.player.lifecycle.awaiting_load()
        && !app.decoder_parked && !app.pages.nav.suspended
        && !app.pages.has_pending_navigation()
        && !app.pages.nav.tabs.stack.is_pending()
        && !app.pages.nav.tabs.stack.transition.in_flight()
        && !ott_media::route::play_pending()
        && ott_media::route::has_url(&app.player.session)
}

/// Classic's current-row Enter returns to the retained Player. This is only a
/// presentation change after the same source binding and playback gates used
/// by ordinary Play; it cannot stand in for admission of a different source.
pub(super) fn play_current(runtime: &mut Runtime, app: &mut App, id: &str)
    -> Result<bool, &'static str>
{
    if runtime.interface_mode() != ott_machine::machine::UiMode::Classic
        || app.bridge.ui_mode() != ott_machine::machine::UiMode::Classic
        || !ready(app) || !runtime.loaded || runtime.persistence_uncertain
        || app.pages.has_pending_surface_navigation()
        || !runtime.play_work_allowed()
        || !matches!(runtime.page, "channels" | "favorites")
        || runtime.setup.is_some() || runtime.edit_session.is_some()
        || runtime.play_target.is_some() || runtime.resolver_next.is_some()
        || runtime.pending_play.is_some()
        || ott_appkit::player_hud::transport_hidden(&app.player.session)
    { return Ok(false); }
    let Some(surface) = bridge::ott_catalog_surface(&app.pages) else { return Ok(false); };
    if runtime.reply.is_none() || runtime.reply != bridge::ott_ui_target(&app.pages) {
        return Ok(false);
    }
    let native = if runtime.playing.is_none() {
        let Some(source) = native_source(runtime, app) else { return Ok(false); };
        let Some(receipt) = runtime.native_catalog.as_ref() else { return Ok(false); };
        if receipt.source != source || Some(receipt.player) != app.pages.top_page()
            || receipt.panel != runtime.reply { return Ok(false); }
        Some(source)
    } else { None };
    let (request, profile, entry, favorite) =
        runtime.prepare_play_request(PlaybackRequest::ordinary(id, 0))?;
    let playing_entry = if let Some(playing) = runtime.playing.as_ref() {
        if playing.archive.is_some() || playing.identity.is_none() || !playing_matches(playing, app)
            || runtime.playing_attachment.as_ref().is_some_and(|receipt| !runtime.m3u_attachments.is_current(receipt))
            || profile != playing.profile || request.local_selection != playing.local_selection
            || request.transient_owner != playing.transient_owner
            || match (&entry, &favorite) {
                (Some(entry), None) => entry.id != playing.entry.id || entry.media != playing.entry.media,
                (None, Some(favorite)) => !selection::matches_entry(favorite, &playing.entry),
                _ => true,
            }
        { return Ok(false); }
        Some(playing.entry.clone())
    } else {
        #[allow(clippy::expect_used)] // proven above
        let native = native.expect("checked native presentation");
        if profile.kind != ProviderKind::Plex
            || ott_plex::plex::id_of_machine(&profile.source) != Some(native.sid)
            || request.local_selection.is_some() || request.transient_owner.is_some()
            || match (&entry, &favorite) {
                (Some(entry), None) => !matches!(&entry.media, MediaLocator::Plex { server_id, rating_key }
                    if server_id == &profile.source && rating_key == &native.rk),
                (None, Some(favorite)) => !matches!(&favorite.locator, ott_data::ott::favorites::Locator::Plex { server_id, rating_key }
                    if server_id == &profile.source && rating_key == &native.rk),
                _ => true,
            }
        { return Ok(false); }
        entry.clone()
    };
    if !transient::lifecycle_target_ready(runtime, &profile, request.local_selection.as_ref()) {
        return Err("The local source is still being validated");
    }
    managed::guard_profile(runtime, app, &profile)?;
    classic_source::guard_profile(runtime, app, &profile)?;
    let policy_profile = runtime.attachment_policy_profile(&profile, favorite.as_ref())?;
    runtime.require_parental_entry(&policy_profile, playing_entry.as_ref())?;
    kiosk_source::admit_bound(runtime, app, kiosk_source::BoundCandidate {
        request: &request, profile: &profile, entry: playing_entry.as_ref(), favorite: favorite.as_ref(),
    }).map_err(kiosk_source::SourceError::message)?;
    runtime.reply = None;
    runtime.native_catalog = None;
    app.pages.request(MachineId::Nav, ott_machine::machine::NavOp::Dismiss(surface));
    Ok(true)
}

/// A frame publication for the More menu. At most that one menu may cover
/// Player; another modal never lends its input authority to this entry point.
pub(super) fn offer(runtime: &Runtime, app: &App) -> Option<ott_media::route::PlaybackIdentity> {
    if app.pages.has_pending_surface_navigation() { return None; }
    current_offer(runtime, app)
}

/// Display-only continuity while a queued surface reaches its mount. The More
/// screen captures its first publication and cannot acquire another source later.
/// Keep only the already-published, still-eligible identity; action admission
/// continues through offer()/native_source(), which reject pending navigation.
pub(super) fn display_offer(runtime: &Runtime, app: &App) -> Option<ott_media::route::PlaybackIdentity> {
    let source = current_offer(runtime, app)?;
    if app.pages.has_pending_surface_navigation()
        && app.bridge.ott_catalog_offer() != Some(&source) { return None; }
    Some(source)
}

fn current_offer(runtime: &Runtime, app: &App) -> Option<ott_media::route::PlaybackIdentity> {
    if !ready(app) || !runtime.loaded || runtime.persistence_uncertain
        || input_policy::navigation(runtime).is_err() { return None; }
    let mut surfaces = app.pages.nav.modals.surfaces.iter()
        .filter(|surface| surface.phase != Phase::Hidden);
    if let Some(surface) = surfaces.next() {
        if surfaces.next().is_some()
            || !matches!(surface.phase, Phase::Opening | Phase::Open)
            || !matches!(&surface.entry.arg, AppArg::PlayerOverlay(arg)
                if matches!(arg.kind, ott_screens::player::overlay::OverlayKind::More { .. }
                    | ott_screens::player::overlay::OverlayKind::ScreenMenu))
        { return None; }
    }
    let Some(playing) = runtime.playing.as_ref() else {
        if modern_retained_list(runtime, app) {
            return ott_media::route::playback_identity(&app.player.session);
        }
        return native_playback_source(runtime, app).map(|source| source.identity);
    };
    if !playing_matches(playing, app) { return None; }
    let source = playing.identity.as_ref()?;
    ott_media::route::playback_identity_matches(&app.player.session, source)
        .then(|| source.clone())
}

/// Modern's retained Player still owns its Ott list after playback stops.
/// Classic uses the same list as a panel over playback; native Plex keeps its
/// own list entry rather than this retained Ott destination.
pub(super) fn modern_retained_list(runtime: &Runtime, app: &App) -> bool {
    app.bridge.ui_mode() == ott_machine::machine::UiMode::Modern
        && (runtime.playing.is_some() || runtime.modern_stopped_list)
        && super::bridge::player(&app.pages).and_then(|player| player.origin)
            .and_then(|origin| app.pages.nav.entry(origin.entry))
            .is_some_and(|entry| matches!(entry.arg, AppArg::Ott))
}

pub(super) fn menu_owner(runtime: &Runtime, app: &mut App, request: &PlayerCatalogRequest)
    -> Result<ott_machine::machine::EntryId, &'static str>
{
    if replaying(app) {
        app.rec.refuse(UNRECORDED);
        return Err(CHANGED);
    }
    input_policy::navigation(runtime)?;
    let entry = app.pages.nav.entry_of_instance(request.owner).ok_or(CHANGED)?;
    if app.pages.nav.input_owner() != Some(ott_machine::machine::InputOwner::Entry(entry)) {
        return Err(CHANGED);
    }
    let surface = app.pages.nav.modals.surfaces.iter()
        .find(|surface| surface.entry.id == entry).ok_or(CHANGED)?;
    if !matches!(surface.phase, Phase::Opening | Phase::Open)
        || !matches!(&surface.entry.arg, AppArg::PlayerOverlay(arg)
            if matches!(arg.kind, ott_screens::player::overlay::OverlayKind::More { .. }
                | ott_screens::player::overlay::OverlayKind::ScreenMenu))
        || surface.entry.inst.as_ref().is_none_or(|body| body.staged || body.id != request.owner)
    { return Err(CHANGED); }
    // The screen menu has NO catalogue above the player: its Settings opens over playback
    // alone, where `ott_catalog_offer` is legitimately absent. Any other More panel keeps
    // requiring the catalogue offer to name the same source.
    let screen_menu = matches!(&surface.entry.arg, AppArg::PlayerOverlay(arg)
        if matches!(arg.kind, ott_screens::player::overlay::OverlayKind::ScreenMenu));
    if offer(runtime, app).as_ref() != Some(&request.source)
        || (!screen_menu && app.bridge.ott_catalog_offer() != Some(&request.source))
    { return Err(CHANGED); }

    Ok(entry)
}

pub(super) fn open(runtime: &mut Runtime, app: &mut App, request: &PlayerCatalogRequest)
    -> Result<(), &'static str>
{
    let entry = menu_owner(runtime, app, request)?;
    let page = if runtime.view_selection().1 { "favorites" } else { "channels" };
    if runtime.playing.is_none() && !modern_retained_list(runtime, app) {
        return open_native(runtime, app, &request.source, Some(entry), page);
    }
    present(runtime, app, Some(entry), page);
    Ok(())
}

/// Shared presentation after the caller has validated its distinct input owner.
/// `page` is already admitted; presenting never replaces the decoder.
pub(super) fn present(runtime: &mut Runtime, app: &mut App,
    dismiss: Option<ott_machine::machine::EntryId>, page: &'static str) {
    app.rec.refuse(UNRECORDED);
    runtime.cancel_setup();
    runtime.native_catalog = None;
    runtime.reply = None;
    runtime.page = page;
    runtime.accepted_navigation(false);
    runtime.direct_categories = app.pages.top_page()
        .filter(|_| page == "categories" && classic_navigation::active(runtime, app))
        .map(|player| (player, runtime.navigation_epoch));
    runtime.changed();
    app.bridge.publish_ott_catalog_offer(None);
    app.bridge.publish_ott_player_offer(None);
    if let Some(entry) = dismiss {
        app.pages.request(MachineId::Nav, ott_machine::machine::NavOp::Dismiss(entry));
    }
    // In Modern the list is a destination, not a panel over running video:
    // opening it from the player menu stops the channel/film/video and returns
    // to the list the player was launched from. Classic keeps FOSS's panel over
    // playback, and a list with no managed playback behind it keeps its panel.
    let modern_list = modern_retained_list(runtime, app) && runtime.playing.is_some();
    if modern_list {
        runtime.stop_for_modern_list(app);
        runtime.changed();
    }
    app.pages.nav.next_style = Style::PlayerPanel { survives_failure: true };
    app.pages.request(MachineId::Nav, ott_machine::machine::NavOp::Present(AppArg::Ott));
}

/// A committed strict policy retires inadmissible Player presentations even
/// when they were opened without the OTT catalog. Info and the HUD remain valid.
fn restricted_presentation(arg: &AppArg) -> bool {
    use ott_screens::player::overlay::OverlayKind;
    match arg {
        AppArg::Ott | AppArg::Settings(_) => true,
        AppArg::PlayerOverlay(panel) => match panel.kind {
            OverlayKind::Info => false,
            OverlayKind::Tracks { .. } | OverlayKind::Chapters
                | OverlayKind::More { .. } | OverlayKind::Timing | OverlayKind::ScreenMenu => true,
        },
        _ => false,
    }
}

pub(super) fn reconcile_strict_presentation(runtime: &mut Runtime, app: &mut App) {
    if !matches!(app.route(), AppArg::Player)
        || !matches!(runtime.track_selection_kiosk(),
            Ok(crate::app::ott_kiosk_policy::State::Locked { strict: true }))
    { return; }
    let ids: Vec<_> = app.pages.nav.modals.surfaces.iter()
        .filter(|surface| matches!(surface.phase, Phase::Opening | Phase::Open)
            && restricted_presentation(&surface.entry.arg))
        .map(|surface| surface.entry.id).collect();
    if ids.is_empty() { return; }
    runtime.cancel_setup();
    runtime.reply = None;
    app.bridge.publish_ott_catalog_offer(None);
    // Keep each permitted surface's own instance and state; only its forbidden
    // neighbours leave through the existing normal dismissal lifecycle.
    for id in ids {
        app.pages.request(MachineId::Nav, ott_machine::machine::NavOp::Dismiss(id));
    }
}

fn direct_categories_parent(runtime: &Runtime, app: &App) -> Option<InstanceId> {
    let (player, epoch) = runtime.direct_categories?;
    (runtime.page == "categories" && classic_navigation::active(runtime, app)
        && app.pages.top_page() == Some(player) && runtime.navigation_epoch == epoch).then_some(player)
}

/// Close only the outer catalog layer. The reader/editor/Browse picker handles
/// its own Back first; guide and setup retain their existing inner navigation.
pub(super) fn back(runtime: &mut Runtime, app: &mut App, action: &OttAction)
    -> Option<Result<(), &'static str>>
{
    if !matches!(action, OttAction::Back) { return None; }
    if runtime.page == "settings" && runtime.browse_settings.is_some() {
        if let Err(error) = input_policy::navigation(runtime) { return Some(Err(error)); }
        if !runtime.browse_settings.as_ref().is_some_and(|origin| settings_origin_current(origin, runtime, app, false)) {
            runtime.browse_settings = None;
            return Some(Err(CHANGED));
        }
        #[allow(clippy::unwrap_used)] // proven above
        let origin = runtime.browse_settings.as_mut().unwrap();
        runtime.page = origin.page;
        origin.returning = true;
        return Some(Ok(()));
    }
    let entry = bridge::ott_catalog_surface(&app.pages)?;
    if matches!(runtime.page, "guide" | "guide-programme" | "organization")
        || runtime.page.starts_with("torrent-") || runtime.page.starts_with("stremio-") {
        return None;
    }
    // Closing read-only browsing remains available to a normal pinned source.
    // Strict/transition policies retain the common navigation fence.
    if let Err(error) = input_policy::navigation(runtime) { return Some(Err(error)); }
    if runtime.setup.is_some() {
        runtime.cancel_setup();
        runtime.page = "profiles";
    } else if runtime.page == "actions" {
        return organization_runtime::list_order::action(runtime, app, action);
    } else if (runtime.page == "categories" && direct_categories_parent(runtime, app).is_none())
        || (classic_navigation::active(runtime, app) && matches!(runtime.page, "providers" | "settings"))
    {
        runtime.show_catalog();
    } else if matches!(runtime.page, "categories" | "channels" | "favorites" | "providers") {
        // Direct Categories and the Modern outer list close to their retained Player.
        // A settled primary Classic list already passed through exit confirmation.
        runtime.cancel_setup();
        runtime.native_catalog = None;
        runtime.cancel_editor();
        runtime.reply = None;
        app.pages.request(MachineId::Nav, ott_machine::machine::NavOp::Dismiss(entry));
    } else {
        // Settings/profiles return to the provider chooser without the ordinary
        // page Back path's catalog/play-request cancellation.
        runtime.page = "providers";
    }
    Some(Ok(()))
}

/// One presentation caller, never a source grant or persisted navigation state.
pub(super) struct SettingsOrigin {
    entry: ott_machine::machine::EntryId,
    owner: InstanceId,
    player: Option<(InstanceId, ott_media::route::PlaybackIdentity)>,
    session: u64,
    mode: ott_machine::machine::UiMode,
    source: String,
    page: &'static str,
    direct_categories_parent: Option<InstanceId>,
    memory: ott_screens::ott::Memory,
    returning: bool,
}

fn settings_source(runtime: &Runtime) -> String {
    // Flat Classic memory has no shelf source. Keep the actual catalogue descriptor separate.
    #[allow(clippy::expect_used)] // the source descriptor serializes
    let source = serde_json::to_string(&json!([runtime.provider, runtime.saved.profiles.active_profile,
        runtime.provider_profile(), runtime.effective_profile(), runtime.generation,
        runtime.saved.settings.get("selectedProvider")])).expect("source descriptor serializes");
    source
}

fn settings_origin_current(origin: &SettingsOrigin, runtime: &Runtime, app: &App, observe: bool) -> bool {
    let owner = current_ui_owner(app).or_else(|| observe.then(||
        settings_groups::retained_language_owner(runtime, app)).flatten());
    // Observation may keep memory until queued modal navigation settles; it grants no action.
    // Back/publication must not overtake any queued Present or Dismiss. A mounted foreign
    // cover then fails the exact owner check; only the owned Language child may retain it.
    owner == Some(origin.owner) && app.pages.nav.entry_of_instance(origin.owner) == Some(origin.entry)
        && !app.pages.has_pending_navigation()
        && (observe || !app.pages.has_pending_surface_navigation())
        && app.bridge.auth_read().0.flow_epoch == origin.session
        && app.bridge.ui_mode() == origin.mode && runtime.interface_mode() == origin.mode
        && settings_source(runtime) == origin.source
        && match &origin.player {
            Some((player, source)) => app.pages.top_page() == Some(*player)
                && matches!(app.route(), AppArg::Player)
                && ott_media::route::playback_identity_matches(&app.player.session, source)
                && runtime.play_target.is_none() && runtime.pending_play.is_none()
                && !app.player.lifecycle.awaiting_load() && !app.decoder_parked
                && (app.adapters.player.is_live()
                    || (runtime.modern_stopped_list && runtime.playing.is_none())),
            None => app.pages.top_page() == Some(origin.owner) && matches!(app.route(), AppArg::Ott),
        }
}

pub(super) fn capture_settings(runtime: &Runtime, app: &App, owner: InstanceId, revision: u64,
    memory: ott_screens::ott::Memory) -> Option<SettingsOrigin> {
    if current_ui_owner(app) != Some(owner) || runtime.revision != revision
        || !matches!(runtime.page, "channels" | "categories" | "favorites")
        || app.pages.has_pending_navigation() || app.pages.has_pending_surface_navigation()
        || runtime.browse_settings.is_some() || input_policy::navigation(runtime).is_err()
    { return None; }
    let entry = app.pages.nav.entry_of_instance(owner)?;
    let player = if matches!(app.route(), AppArg::Player) {
        Some((app.pages.top_page()?, ott_media::route::playback_identity(&app.player.session)?))
    } else if matches!(app.route(), AppArg::Ott) { None } else { return None; };
    let origin = SettingsOrigin { entry, owner, player, session: app.bridge.auth_read().0.flow_epoch,
        mode: app.bridge.ui_mode(), source: settings_source(runtime), page: runtime.page,
        direct_categories_parent: direct_categories_parent(runtime, app), memory, returning: false };
    settings_origin_current(&origin, runtime, app, false).then_some(origin)
}

pub(super) fn reconcile_settings(runtime: &mut Runtime, app: &App) {
    let Some(origin) = runtime.browse_settings.as_ref() else { return; };
    let settings = matches!(runtime.page, "settings" | "menu-items" | "interface-mode" | "sleep-timer"
        | "torrent-settings" | "stremio-settings"
        | "osd-opacity" | "permanent-clock" | "classic-page-size" | "classic-list-position"
        | "classic-list-arrows" | "numeric-seek-step" | "classic-show-number" | "classic-show-name"
        | "classic-show-program" | "classic-show-progress" | "classic-show-description");
    if (!settings && !(origin.returning && runtime.page == origin.page))
        || !settings_origin_current(origin, runtime, app, true)
    { runtime.browse_settings = None; }
}

pub(super) fn publish_settings_return(runtime: &mut Runtime, app: &mut App) -> bool {
    if !runtime.browse_settings.as_ref().is_some_and(|origin| origin.returning) { return false; }
    // Take even an undeliverable return: an old origin must never revive on a later visit.
    #[allow(clippy::unwrap_used)] // proven above
    let origin = runtime.browse_settings.take().unwrap();
    if runtime.page != origin.page || !settings_origin_current(&origin, runtime, app, false) { return false; }
    if let Some(player) = origin.direct_categories_parent {
        // Settings and its return advance navigation. Restore the Categories parent
        // only after the original panel, source, player and mode have been checked.
        runtime.direct_categories = Some((player, runtime.navigation_epoch));
    }
    app.pages.emit(MachineId::Nav, Fx::Deliver(MachineId::Instance(origin.owner),
        Delivery::Screen(ott_ui::screen::ScreenEvent::App(AppMsg::OttBrowseReturn {
            snapshot: Arc::new(runtime.view()), memory: origin.memory,
            classic: origin.mode == ott_machine::machine::UiMode::Classic,
        }))));
    runtime.catalog_diagnostics.view_published(runtime.generation);
    true
}
