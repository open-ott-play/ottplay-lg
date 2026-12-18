//! Native remote actions over the existing, source-owned OTT player.
//! The publication is a one-frame affordance; every request is checked again.
use super::*;
use ott_screens::registry::{OttPlayerAction as Action, OttPlayerOffer, OttPlayerRequest, PlayerReq};
use ott_machine::machine::InputOwner;

const CHANGED: &str = "Playback changed before continuation";

fn playing<'a>(runtime: &'a Runtime, app: &App) -> Option<&'a Playing> {
    if !player_browse::ready(app) || app.pages.surface_up()
        || !runtime.loaded || runtime.persistence_uncertain
        || runtime.setup.is_some() || runtime.edit_session.is_some()
        || input_policy::navigation(runtime).is_err()
    { return None; }
    runtime.playing.as_ref().filter(|playing| playing_matches(playing, app))
}

/// A typed local/portal list really owns this occurrence. A finite HTTP URL
/// alone does not turn television arrows into VOD seek controls.
fn sequence(runtime: &Runtime, playing: &Playing) -> bool {
    if playing.archive.is_some() { return false; }
    if matches!(playing.entry.media, MediaLocator::Plex { .. }) {
        return playing.profile.kind == ProviderKind::Plex;
    }
    if let Some(receipt) = runtime.playing_attachment.as_ref() {
        return runtime.m3u_attachments.is_current(receipt)
            && receipt.effective_profile().ok().as_ref() == Some(&playing.profile);
    }
    if let Some(local) = playing.local_selection.as_ref() {
        return runtime.current_local_root(local).is_some();
    }
    matches!(playing.profile.kind, ProviderKind::Local | ProviderKind::VPortal)
        && runtime.effective_profile() == Some(&playing.profile)
}

/// The loading catalogue keeps its own modal input owner until Player admission.
/// Only its exact live handoff may spend the pending step-only capability.
fn pending_catalog_owner(runtime: &Runtime, app: &App) -> Option<InstanceId> {
    bridge::ott_catalog_surface(&app.pages)?;
    let owner = bridge::ott_ui_target(&app.pages)?;
    if runtime.reply != Some(owner) || classic_play_handoff::selected(runtime).is_none() {
        return None;
    }
    Some(owner)
}

/// An installed target can still be waiting for its native Load or resolve.
/// Its current ticket grants only replacement by another admitted list step;
/// it does not make the decoder ready for transport, menus or catalogue input.
fn loading_source(runtime: &Runtime, app: &App) -> Option<ott_screens::registry::OttPlayerSource> {
    if !app.running || !playback_allowed(app) || app.player.pending_exit.is_some()
        || !matches!(app.route(), AppArg::Player) || app.pages.surface_up()
        || app.pages.has_pending_navigation() || app.pages.nav.suspended || app.decoder_parked
        || app.pages.nav.tabs.stack.is_pending() || app.pages.nav.tabs.stack.transition.in_flight()
        || replaying_startup(app) || !runtime.loaded || runtime.persistence_uncertain
        || runtime.setup.is_some() || runtime.edit_session.is_some()
        || runtime.play_target.is_some() || runtime.pending_play.is_some()
        || input_policy::navigation(runtime).is_err() || !runtime.play_work_allowed()
        || retained_request_replaces_installed(app)
        || (!app.player.lifecycle.awaiting_load() && !ott_media::route::play_pending())
    { return None; }
    let playing = runtime.playing.as_ref()?;
    if playing.identity.is_none() || !playing_matches(playing, app)
        || runtime.playing_attachment.as_ref().is_some_and(|receipt| !runtime.m3u_attachments.is_current(receipt))
        || (!runtime.view_selection().1 && runtime.effective_profile() != Some(&playing.profile))
        || !commands::selected_ids(runtime).iter().any(|id| id == &playing.selection_id)
    { return None; }
    Some(ott_screens::registry::OttPlayerSource::Pending {
        generation: runtime.generation, play_generation: runtime.play_generation,
        ticket: ott_media::route::play_request_ticket(),
    })
}

fn replaying_startup(app: &App) -> bool {
    matches!(&app.rec, super::super::recorder::Recplay::Replaying(_))
        || app.bridge.is_controlled_replay()
}

pub(super) fn offer(runtime: &Runtime, app: &App) -> Option<OttPlayerOffer> {
    if app.running && playback_allowed(app) && app.player.pending_exit.is_none()
        && matches!(app.route(), AppArg::Player | AppArg::Ott)
        && (!app.pages.surface_up() || pending_catalog_owner(runtime, app).is_some())
        && !app.pages.has_pending_navigation()
        && !app.pages.nav.suspended && !app.decoder_parked
        && !app.pages.nav.tabs.stack.is_pending() && !app.pages.nav.tabs.stack.transition.in_flight()
        && !matches!(&app.rec, super::super::recorder::Recplay::Replaying(_))
        && !app.bridge.is_controlled_replay() && input_policy::navigation(runtime).is_ok()
        && runtime.setup.is_none() && runtime.edit_session.is_none()
        && playback_step::pending_id(runtime, app).is_some()
    {
        return Some(OttPlayerOffer { source: playback_step::pending_source(runtime)?,
            recovery_only: true, seek_arrows: false, accept: Action::OpenCatalog, guide: false, records: false });
    }
    if let Some(source) = loading_source(runtime, app) {
        return Some(OttPlayerOffer { source, recovery_only: true, seek_arrows: false,
            accept: Action::OpenCatalog, guide: false, records: false });
    }
    if failed_playback::ready(runtime, app) {
        let source = failed_playback::current(runtime, app)?.identity.clone()?;
        return Some(OttPlayerOffer { source: source.into(), recovery_only: true, seek_arrows: false,
            accept: Action::OpenCatalog, guide: false, records: false });
    }
    if runtime.playing.is_none() {
        if app.pages.surface_up() || app.pages.nav.suspended
            || input_policy::navigation(runtime).is_err() { return None; }
        if runtime.failed_playback.is_none() && player_browse::modern_retained_list(runtime, app) {
            let source = ott_media::route::playback_identity(&app.player.session)?;
            return Some(OttPlayerOffer { source: source.into(), recovery_only: false,
                seek_arrows: false, accept: Action::OpenCatalog, guide: false, records: false });
        }
        let source = player_browse::native_identity(runtime, app)?;
        let accept = if runtime.view_selection().1 || !lifecycle::viewer_paused() {
            Action::OpenCatalog
        } else { Action::TogglePause };
        return Some(OttPlayerOffer { source: source.into(), recovery_only: false, seek_arrows: true, accept, guide: false, records: false });
    }
    let playing = playing(runtime, app)?;
    let source = playing.identity.clone()?;
    let live = guide_ui::is_live(&playing.profile, &playing.entry);
    // Preserve the original channel binding for an admitted archive occurrence.
    let guide = live || playing.archive.is_some();
    let seek_arrows = sequence(runtime, playing);
    let accept = if runtime.view_selection().1 {
        Action::OpenCatalog
    } else if (!live || playing.archive.is_some()) && lifecycle::viewer_paused() {
        Action::TogglePause
    } else if playing.archive.is_some() {
        Action::OpenGuide
    } else { Action::OpenCatalog };
    let records = guide && guide_ui::records_available(runtime, &playing.profile, &playing.entry);
    Some(OttPlayerOffer { source: source.into(), recovery_only: false, seek_arrows, accept, guide, records })
}

fn action_allowed(offer: &OttPlayerOffer, action: Action) -> bool {
    if offer.source.pending() { return matches!(action, Action::Previous | Action::Next); }
    if offer.recovery_only { return matches!(action, Action::Previous | Action::Next | Action::OpenCatalog); }
    match action {
        Action::SeekBackward | Action::SeekForward => offer.seek_arrows,
        Action::OpenGuide => offer.guide,
        Action::OpenRecords => offer.records,
        Action::TogglePause => offer.accept == Action::TogglePause,
        Action::ShowDescription => true,
        Action::Previous | Action::Next | Action::OpenCatalog | Action::OpenCategories
            | Action::OpenMenu | Action::OpenScreenMenu | Action::ShowInfo => true,
    }
}

pub(super) fn perform(runtime: &mut Runtime, app: &mut App, request: &OttPlayerRequest)
    -> Result<Option<PlayerReq>, &'static str> {
    let current = offer(runtime, app).ok_or(CHANGED)?;
    let published = app.bridge.ott_player_offer().ok_or(CHANGED)?;
    let step = matches!(request.action, Action::Previous | Action::Next);
    let exact = current.source == request.source && published == &current;
    let chained = step && published.source == request.source
        && playback_step::chained(runtime, app, request);
    if (!exact && !chained) || !action_allowed(&current, request.action) { return Err(CHANGED); }
    let entry = app.pages.nav.entry_of_instance(request.owner).ok_or(CHANGED)?;
    let pending_catalog = current.source.pending()
        && pending_catalog_owner(runtime, app) == Some(request.owner);
    if app.pages.nav.input_owner() != Some(InputOwner::Entry(entry))
        || (!pending_catalog && app.pages.nav.top_page().is_none_or(|page| page.id != entry
            || !(matches!(page.arg, AppArg::Player)
                || (current.source.pending() && matches!(page.arg, AppArg::Ott)))
            || page.inst.as_ref().is_none_or(|body| body.staged || body.id != request.owner)))
    { return Err(CHANGED); }
    // From here, reuse the same semantic doors as the native controls. Never
    // pass an unchecked source-changing effect to generic player dispatch.
    app.rec.refuse("source-bound OTT remote input is not replayable");
    let forward = match request.action {
        Action::Previous | Action::Next => {
            let offset = if request.action == Action::Next { 1 } else { -1 };
            playback_step::perform(runtime, app, offset)?;
            playback_step::note_chain(runtime, app, request);
            None
        }
        Action::SeekBackward | Action::SeekForward => {
            if !commands::playback_ready(app) { return Err("No active foreground playback"); }
            let delta = if request.action == Action::SeekForward { 10_000_000_000 } else { -10_000_000_000 };
            let page = bridge::player_mut(&mut app.pages).ok_or(CHANGED)?;
            let target = page.jump_by(&app.player.session, delta, false, clock::now())
                .ok_or("Seeking requires a finite video timeline")?;
            Some(PlayerReq::CommitSeek(target))
        }
        Action::OpenScreenMenu => Some(PlayerReq::OpenOverlay(
            ott_screens::player::overlay::OverlayKind::ScreenMenu)),
        Action::OpenMenu => Some(PlayerReq::OpenOverlay(
            ott_screens::player::overlay::OverlayKind::More { page: None })),
        Action::ShowInfo => Some(PlayerReq::ExtendDefaultHud),
        Action::ShowDescription => Some(if playback_menu::description_available(runtime, app) {
            PlayerReq::OpenOverlay(ott_screens::player::overlay::OverlayKind::Info)
        } else { PlayerReq::ExtendDefaultHud }),
        Action::TogglePause => Some(PlayerReq::Transport(None)),
        Action::OpenCatalog | Action::OpenCategories => {
            let page = if request.action == Action::OpenCategories { "categories" }
                else if runtime.view_selection().1 { "favorites" } else { "channels" };
            if current.recovery_only {
                // A failed live occurrence retains catalogue authority only.
                // Recheck its exact source/media row at this explicit boundary;
                // browsing cannot reopen or resume the failed decoder.
                failed_playback::admissible(runtime, app).ok_or(CHANGED)?;
                player_browse::present(runtime, app, None, page);
            } else if runtime.playing.is_none() && !player_browse::modern_retained_list(runtime, app) {
                player_browse::open_native(runtime, app, request.source.playback().ok_or(CHANGED)?, None, page)?;
            } else {
                player_browse::present(runtime, app, None, page);
            }
            None
        }
        Action::OpenGuide | Action::OpenRecords => {
            let id = runtime.playing.as_ref().ok_or(CHANGED)?.selection_id.clone();
            let action = if request.action == Action::OpenRecords { OttAction::OpenRecords(id) }
                else { OttAction::OpenGuide(id) };
            handle_action(runtime, app, action)?;
            player_browse::present(runtime, app, None, "guide");
            None
        }
    };
    runtime.changed();
    if step && current.source.pending()
        && runtime.reply == Some(request.owner) && current_ui_owner(app) == Some(request.owner)
    {
        // Content requests run before Runtime::tick captures its revision, so
        // that tick cannot infer this input's presentation change. Deliver the
        // replacement token to its exact interactive catalogue now; the next
        // physical press must not reuse the previous frame's pending source.
        runtime.publish(app);
    }
    Ok(forward)
}
