//! Presentation while an accepted OTT target is not yet a native route.
//! Never clear media errors or grant playback authority from a display signal.
use super::*;

fn profile_current(
    runtime: &Runtime,
    profile: &ProviderProfile,
    request: Option<&PlaybackRequest>,
) -> bool {
    if !profile.enabled {
        return false;
    }
    if runtime.effective_profile() == Some(profile)
        || runtime
            .saved
            .profiles
            .profiles
            .iter()
            .any(|saved| saved.enabled && saved == profile)
    {
        return true;
    }
    if runtime.play_attachment.as_ref().is_some_and(|receipt| {
        runtime.m3u_attachments.is_current(receipt)
            && receipt.effective_profile().ok().as_ref() == Some(profile)
    }) {
        return true;
    }
    request
        .and_then(|request| request.local_selection.as_ref())
        .and_then(|binding| runtime.current_local_root(binding))
        .is_some_and(|root| transient::source_profile(root).ok().as_ref() == Some(profile))
}

pub(super) fn pending(app: &App) -> bool {
    if !app.running
        || !playback_allowed(app)
        || app.player.pending_exit.is_some()
        || !matches!(app.route(), AppArg::Player)
    {
        return false;
    }
    let Some(runtime) = app.ott.as_ref().filter(|runtime| {
        runtime.loaded && !runtime.persistence_uncertain && runtime.play_work_allowed()
    }) else {
        return false;
    };
    if let Some(request) = runtime.play_target.as_ref() {
        let Some(profile) = runtime.pending_play_profile() else {
            return false;
        };
        if runtime.play_cancel.load(Ordering::Acquire)
            || !runtime
                .play_ticket
                .is_some_and(ott_media::route::play_request_is_current)
            || !runtime.pending_attachment_current()
            || !transient::target_current(runtime)
            || !profile_current(runtime, profile, Some(request))
            || request.continuation.as_ref().is_some_and(|identity| {
                !ott_media::route::playback_identity_matches(&app.player.session, identity)
            })
        {
            return false;
        }
        // Remote requests can expire before the worker returns. The normal
        // completion path still owns cancellation and the real failure result.
        return runtime.pending_play.as_ref().is_none_or(|invocation| {
            invocation.deadline_ms > runtime.now_ms()
                && runtime.remote.invocation_is_current(invocation)
                && commands::pending_catalog_current(runtime)
        });
    }
    // Only the exact live-source recovery receipt can cover a transient error
    // during a bounded cooldown. An exhausted budget, Pause or source change
    // immediately restores the ordinary terminal-failure presentation.
    if lifecycle::viewer_paused() {
        return false;
    }
    // A refused channel change restored the selection to the picture that kept
    // playing; its cooldown must not present the failed target over it.
    if runtime.playing.as_ref().is_some_and(|playing| playing_matches(playing, app)) {
        return false;
    }
    if playback_step::pending_live_retry_display(runtime, app).is_some() { return true; }
    let Some(retry) = runtime.continuity.pending_retry() else {
        return false;
    };
    let Some(failed) = failed_playback::current(runtime, app) else {
        return false;
    };
    retry.generation == runtime.generation
        && retry.after == failed.selection_id
        && failed.archive.is_none()
        && guide_ui::is_live(&failed.profile, &failed.entry)
        && profile_current(runtime, &failed.profile, None)
}

/// A keyed, display-only target snapshot. This never changes installed playback,
/// native identity or the metadata store used by transport and remote commands.
pub(super) fn display_stamp(app: &App) -> Option<(u64, u64, u64, bool)> {
    if !pending(app) { return None; }
    let runtime = app.ott.as_ref()?;
    runtime.play_target.as_ref().or_else(||
        playback_step::pending_live_retry_display(runtime, app).map(|(request, _, _)| request))?;
    Some((runtime.generation, runtime.play_generation, runtime.revision, runtime.wall_now_s().is_some()))
}

/// Proven underlying catalogue number for a pending live target, never a row rank.
pub(super) fn pending_ordinal(runtime: &Runtime) -> Option<u32> {
    if !runtime.loaded || runtime.persistence_uncertain || !runtime.play_work_allowed()
        || runtime.cancel.load(Ordering::Acquire) || runtime.play_cancel.load(Ordering::Acquire)
        || !runtime.play_ticket.is_some_and(ott_media::route::play_request_is_current)
        || !runtime.pending_attachment_current() || !transient::target_current(runtime) {
        return None;
    }
    let request = runtime.play_target.as_ref()?;
    if request.archive.is_some() { return None; }
    let (_, profile, entry, _) = runtime.prepare_play_request(request.clone()).ok()?;
    if runtime.pending_play_profile() != Some(&profile)
        || !profile_current(runtime, &profile, Some(request)) { return None; }
    if runtime.pending_play.as_ref().is_some_and(|invocation|
        invocation.deadline_ms <= runtime.now_ms()
            || !runtime.remote.invocation_is_current(invocation)
            || !commands::pending_catalog_current(runtime)) { return None; }
    let entry = entry?;
    if !guide_ui::is_live(&profile, &entry) { return None; }
    live_label::captured_ordinal(&entry, &profile, request.transient_owner,
        live_label::CatalogSource {
            profile: runtime.effective_profile()?, entries: &runtime.catalog.entries,
            transient_owner: runtime.transient.accepted.as_ref().map(transient::TransientMedia::owner),
            source_current: true,
        })
}

pub(super) fn display(app: &App) -> Option<ott_data::metadata::NowPlaying> {
    display_stamp(app)?;
    let runtime = app.ott.as_ref()?;
    let retry = playback_step::pending_live_retry_display(runtime, app);
    let request = runtime.play_target.as_ref().or_else(|| retry.map(|(request, _, _)| request))?;
    if request.archive.is_some() { return None; }
    let (_, profile, entry, _) = runtime.prepare_play_request(request.clone()).ok()?;
    if runtime.pending_play_profile().or_else(|| retry.map(|(_, profile, _)| profile)) != Some(&profile) { return None; }
    let entry = entry?;
    if !guide_ui::is_live(&profile, &entry) { return None; }
    let ordinal = pending_ordinal(runtime).or_else(|| {
        let (request, profile, entry) = retry?;
        live_label::captured_ordinal(entry, profile, request.transient_owner,
            live_label::CatalogSource { profile: runtime.effective_profile()?, entries: &runtime.catalog.entries,
                transient_owner: runtime.transient.accepted.as_ref().map(transient::TransientMedia::owner),
                source_current: true })
    });
    let guide = runtime.wall_now_s().and_then(|now_s|
        runtime.selected_row_guide(&request.id, Some(&entry)).or_else(|| {
            if runtime.effective_profile() != Some(&profile) { return None; }
            let programme = runtime.current_row_programme(&entry)?;
            Some(ott_data::metadata::OttNowNext { now_s,
                current: Some(ott_data::metadata::OttGuideProgramme { title: programme.title,
                    description: String::new(), start_s: programme.start_s, end_s: programme.end_s }),
                next: None })
        }));
    let summary = guide.as_ref().and_then(|guide| guide.at(guide.now_s).0)
        .map_or_else(String::new, |programme| programme.description.clone());
    let title = entry.title.clone();
    Some(ott_data::metadata::NowPlaying {
        ott: Some(ott_data::metadata::OttNowPlaying {
            live: Some(ott_data::metadata::OttLivePlaying { channel_title: title.clone(), ordinal, guide }),
            archive: None, collection_label: title.clone(), confirmed_start_unix_ms: None,
            next: None, art: entry_poster(&entry),
        }), title, summary, is_episode: false, is_real_episode: false,
        ep_title: String::new(), season: 0, index: 0, year: 0, dur_ms: 0,
        rating: String::new(), thumb: String::new(), detail_rk: String::new(),
    })
}
