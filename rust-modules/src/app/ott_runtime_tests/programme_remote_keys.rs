//! Actual SDL-byte ingress, shared Player dispatch, and the ordinary content runner.
//! The inherited engine is inert; these tests qualify commands and ownership, not a TV.
use super::*;
use ott_machine::machine::Edge;
use ott_ui::consts;

fn remote_app() -> App {
    let mut app = catalog_app();
    // Hold the existing writer and resolver. A step can be admitted without any
    // protected-store write, source fetch, or decoder worker in this fixture.
    app.ott.as_mut().unwrap().saving = true;
    bridge::player_mut(&mut app.pages).unwrap().hud.hide(false);
    app.inputs.clear();
    app
}

fn dispatch_bytes(app: &mut App, bytes: [u8; 128]) -> run::Frame {
    dispatch_batch(app, &[bytes])
}

fn dispatch_batch(app: &mut App, batch: &[[u8; 128]]) -> run::Frame {
    dispatch_batch_observed(app, batch, |_, _| {})
}

fn dispatch_batch_observed(
    app: &mut App, batch: &[[u8; 128]], mut before: impl FnMut(&App, &[u8; 128]),
) -> run::Frame {
    let tick = next_tick(app);
    let ctrl = player_hud::slot(&app.player.session, app.bridge.metadata_view());
    let mut fr = run::Frame { ctrl, now: tick.ms, dt: 0.016, underlay_moving: false,
        player: matches!(app.route(), AppArg::Player), present: false, deferred: false, rn: "player" };
    if let Some(screen) = bridge::player_mut(&mut app.pages) { screen.slot = ctrl; }
    for bytes in batch {
        before(app, bytes);
        app.ev = *bytes;
        // SAFETY: the block's pointer, alignment and lifetime preconditions are established in this scope.
        unsafe {
            run::ingest_sdl_event_with_window(app, &mut fr, |_| panic!("keyboard must not restore a window"));
        }
    }
    // This is the actual pre-dispatch production hook in RED and GREEN alike.
    // The only baseline carrier is pub(super) visibility, not a fake publication.
    run::publish_playback_frame(app, fr.player);
    let input = std::mem::take(&mut app.inputs);
    bridge::frame(&mut app.pages, &mut app.bridge, tick, input);
    fr
}

fn finish_input(app: &mut App, fr: &run::Frame) {
    content::content_requests(app, fr);
    runtime_tick(app);
    app.ev = [0; 128];
}

fn native_edge(app: &mut App, sym: u32, code: u32, edge: Edge) {
    let bytes = if edge == Edge::Repeat {
        crate::app::events::encode_key_repeat(sym, code)
    } else {
        crate::app::events::encode_key(sym, code, edge == Edge::Down)
    };
    let fr = dispatch_bytes(app, bytes);
    finish_input(app, &fr);
}

fn queued(app: &App) -> Option<&str> {
    app.ott.as_ref().unwrap().play_target.as_ref().map(|request| request.id.as_str())
}

#[test]
fn native_channel_rocker_steps_from_playing_item_not_browse_focus() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for (raw, wanted) in [(300, "a"), (301, "b"), (480, "a"), (481, "b")] {
        let mut app = remote_app();
        app.ott.as_mut().unwrap().selected = Some("b".into());
        let identity = route::playback_identity(&app.player.session);
        let owner = app.pages.top_page();
        native_edge(&mut app, 0, raw, Edge::Down);
        assert_eq!(queued(&app), Some(wanted), "rocker direction is playback order, not pager sign");
        assert!(!app.ott.as_ref().unwrap().play_target.as_ref().unwrap().advance_on_failure);
        assert_eq!(route::playback_identity(&app.player.session), identity,
            "admission alone must not pretend the next decoder is already running");
        assert_eq!(app.pages.top_page(), owner);
        assert!(app.adapters.player.is_live());
        assert!(app.player.pending_exit.is_none());
        let generation = app.ott.as_ref().unwrap().play_generation;
        native_edge(&mut app, 0, raw, Edge::Repeat);
        let repeated = if wanted == "a" { "b" } else { "a" };
        assert_eq!(queued(&app), Some(repeated), "one accepted repeat advances from the pending target");
        assert_eq!(app.ott.as_ref().unwrap().play_generation, generation.wrapping_add(1));
        native_edge(&mut app, 0, raw, Edge::Up);
        assert_eq!(queued(&app), Some(repeated), "release never advances the list");
        assert_eq!(app.ott.as_ref().unwrap().play_generation, generation.wrapping_add(1));
    }
}

fn live_m3u_remote_app(mode: ott_machine::machine::UiMode, visible_hud: bool) -> App {
    let mut app = continuity_catalog_app(mode);
    let runtime = app.ott.as_mut().unwrap();
    let profile = &mut runtime.saved.profiles.profiles[0];
    profile.kind = ProviderKind::M3u;
    profile.source = "https://media.invalid/live.m3u".into();
    let profile = profile.clone();
    runtime.provider = ProviderKind::M3u;
    for row in &mut runtime.catalog.entries {
        row.media = MediaLocator::Http { url: format!("https://media.invalid/{}.m3u8", row.id) };
        row.duration_ms = None;
    }
    let playing = runtime.playing.as_mut().unwrap();
    playing.profile = profile;
    playing.entry = runtime.catalog.entries[0].clone();
    runtime.selected = Some("b".into()); // Browse focus is not the playing channel.
    runtime.saving = true;
    runtime.resolver_busy = true;
    player::SHARED.duration_ns.store(0, Ordering::Release);
    player::TX.commit_paused(false);
    player::swap_state_for_test(player::PlaybackState::Playing);
    publish(&mut app);
    assert!(ott_appkit::info_panel::live_channel(app.bridge.metadata_view()));
    let now = app.loop_t;
    let hud = &mut bridge::player_mut(&mut app.pages).unwrap().hud;
    if visible_hud {
        hud.note_fresh_press(&app.player.session, now, false);
        hud.extend(now, 60_000);
    } else {
        hud.hide(false);
    }
    assert_eq!(hud.visible(&app.player.session, now, false), visible_hud);
    assert!(!app.pages.surface_up());
    app.inputs.clear();
    app
}

fn live_m3u_rocker_case(visible_hud: bool) {
    use ott_machine::machine::UiMode;
    for mode in [UiMode::Classic, UiMode::Modern] {
        for (raw, wanted) in [(300, "a"), (301, "b"), (480, "a"), (481, "b")] {
            let mut app = live_m3u_remote_app(mode, visible_hud);
            let identity = route::playback_identity(&app.player.session);
            let owner = app.pages.top_page();
            let seek = player::seek_pending();
            let fr = dispatch_bytes(&mut app, crate::app::events::encode_key(0, raw, true));
            let offer = app.bridge.ott_player_offer().expect("live M3U has a fullscreen action offer");
            assert!(!offer.seek_arrows && offer.guide, "live channel arrows must not borrow VOD seek authority");
            finish_input(&mut app, &fr);
            let runtime = app.ott.as_ref().unwrap();
            assert_eq!(queued(&app), Some(wanted), "{mode:?}, visible HUD={visible_hud}, CH code={raw}");
            assert_eq!(runtime.resolver_next.as_ref().unwrap().entry.as_ref().unwrap().id, wanted);
            assert!(!runtime.play_target.as_ref().unwrap().advance_on_failure);
            assert_eq!(player::seek_pending(), seek, "channel selection must not enqueue a seek");
            assert_eq!(player::duration_ns(), 0, "a finite timeline is not required");
            assert_eq!(route::playback_identity(&app.player.session), identity);
            assert_eq!(app.pages.top_page(), owner);
            assert!(app.adapters.player.is_live() && app.player.pending_exit.is_none());
            let generation = runtime.play_generation;
            native_edge(&mut app, 0, raw, Edge::Repeat);
            let repeated = if wanted == "a" { "b" } else { "a" };
            assert_eq!(queued(&app), Some(repeated), "accepted repeat coalesces to the next pending channel");
            assert_eq!(app.ott.as_ref().unwrap().play_generation, generation.wrapping_add(1));
            native_edge(&mut app, 0, raw, Edge::Up);
            assert_eq!(queued(&app), Some(repeated));
            assert_eq!(app.ott.as_ref().unwrap().play_generation, generation.wrapping_add(1),
                "release must not open a third channel");
        }
    }
}

#[test]
fn native_m3u_live_channel_rocker_with_hidden_hud_needs_no_duration() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    live_m3u_rocker_case(false);
}

#[test]
fn native_m3u_live_channel_rocker_with_visible_hud_needs_no_duration() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    live_m3u_rocker_case(true);
}

fn fail_live_m3u(app: &mut App) {
    let mut runtime = app.ott.take().unwrap();
    let identity = runtime.playing.as_ref().unwrap().identity.clone();
    runtime.playback_failure.admitted(runtime.play_generation, identity);
    runtime.playing.as_mut().unwrap().advance_on_failure = false;
    player::swap_state_for_test(player::PlaybackState::Error);
    runtime.reconcile_failure(app);
    assert!(runtime.playing.is_none() && !app.adapters.player.is_live());
    assert!(!bridge::player(&app.pages).unwrap().scrub.is_live(), "terminal cleanup retires stale gesture ownership");
    runtime.reconcile_owner(app);
    assert!(failed_playback::admissible(&runtime, app).is_some());
    assert!(runtime.playback_failure.snapshot().is_some());
    assert_eq!(state(app, &runtime)["playback"]["state"], "error");
    app.ott = Some(runtime);
}

#[test]
fn native_m3u_failed_channel_rocker_keeps_exact_list_authority_after_cleanup() {
    use ott_machine::machine::UiMode;
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for mode in [UiMode::Classic, UiMode::Modern] {
        for (raw, wanted) in [(300, "a"), (301, "b"), (480, "a"), (481, "b")] {
            let mut app = live_m3u_remote_app(mode, true);
            bridge::player_mut(&mut app.pages).unwrap().scrub.reveal = true;
            fail_live_m3u(&mut app);
            let observation = json!(app.ott.as_ref().unwrap().playback_failure.snapshot());
            // EPG/art/title publication does not change the occurrence's media binding.
            app.ott.as_mut().unwrap().catalog.entries[0].description = "Updated programme".into();
            app.ott.as_mut().unwrap().catalog_revision += 1;
            let fr = dispatch_bytes(&mut app, crate::app::events::encode_key(0, raw, true));
            assert!(app.bridge.ott_player_offer().unwrap().recovery_only);
            assert_eq!(json!(app.ott.as_ref().unwrap().playback_failure.snapshot()), observation);
            finish_input(&mut app, &fr);
            assert_eq!(queued(&app), Some(wanted), "{mode:?}: failed channel CH {raw}");
            let runtime = app.ott.as_ref().unwrap();
            assert!(runtime.failed_playback.is_none() && runtime.playback_failure.snapshot().is_none());
            assert!(!runtime.play_target.as_ref().unwrap().advance_on_failure);
            assert_eq!(player::seek_pending(), -1);
        }
    }
}

#[test]
fn failed_channel_recovery_rechecks_source_view_and_exact_media_before_dispatch() {
    use ott_screens::registry::{OttPlayerAction as Action, OttPlayerRequest};
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for change in 0..7 {
        let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Modern, false);
        fail_live_m3u(&mut app);
        crate::app::ott_runtime::publish_remote_player_offer(&mut app);
        let request = OttPlayerRequest { owner: app.pages.top_page().unwrap(),
            source: app.bridge.ott_player_offer().unwrap().source.clone(), action: Action::Next };
        if change == 0 {
            for action in [Action::SeekForward, Action::TogglePause, Action::OpenMenu] {
                assert!(crate::app::ott_runtime::remote_player_action(&mut app,
                    OttPlayerRequest { action, ..request.clone() }).is_err(),
                    "a retained failure grants no transport or menu authority");
            }
        }
        let runtime = app.ott.as_mut().unwrap();
        match change {
            0 => runtime.saved.profiles.profiles[0].source = "https://other.invalid/list.m3u".into(),
            1 => runtime.generation += 1,
            2 => runtime.saved.category = "Another list".into(),
            3 => runtime.playback_epoch += 1,
            4 => runtime.catalog.entries[0].media = MediaLocator::Http { url: "https://other.invalid/replaced.ts".into() },
            5 => runtime.failed_playback = None,
            _ => app.adapters.player.install(player::engine::engine_after_reload_for_test()),
        }
        for action in [Action::Next, Action::OpenCatalog] {
            assert!(crate::app::ott_runtime::remote_player_action(&mut app,
                OttPlayerRequest { action, ..request.clone() }).is_err(), "change {change}, action {action:?}");
        }
        let runtime = app.ott.as_ref().unwrap();
        assert!(runtime.play_target.is_none() && runtime.resolver_next.is_none());
        assert_eq!(player::seek_pending(), -1);
    }
}

#[test]
fn native_m3u_number_one_uses_live_channel_owner_across_hud_and_failure() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for mode in [ott_machine::machine::UiMode::Classic, ott_machine::machine::UiMode::Modern] {
        for visible_hud in [false, true] {
            for failed in [false, true] {
                let mut app = live_m3u_remote_app(mode, visible_hud);
                if failed { fail_live_m3u(&mut app); }
                let now = app.loop_t;
                let hud = &mut bridge::player_mut(&mut app.pages).unwrap().hud;
                if visible_hud {
                    hud.note_fresh_press(&app.player.session, now, false);
                    hud.extend(now, 60_000);
                } else {
                    hud.hide(false);
                }
                assert_eq!(hud.visible(&app.player.session, now, false), visible_hud);
                app.ott.as_mut().unwrap().saving = false;
                native_edge(&mut app, u32::from(b'1'), 0, Edge::Down);
                native_edge(&mut app, u32::from(b'1'), 0, Edge::Up);
                assert!(queued(&app).is_none(), "number entry waits for the multi-digit deadline");
                let mut runtime = app.ott.take().unwrap();
                let deadline = runtime.now_ms() + 2_001;
                crate::app::ott_runtime::numeric_input::tick(&mut runtime, &mut app, deadline);
                app.ott = Some(runtime);
                assert_eq!(queued(&app), Some("c"), "{mode:?}, HUD={visible_hud}, failed={failed}: 1 selects first channel, not VOD seek");
                assert_eq!(player::seek_pending(), -1);
            }
        }
    }
}

#[test]
fn native_blue_opens_categories_and_back_keeps_the_same_paused_decoder() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    use ott_machine::machine::UiMode;
    for mode in [UiMode::Classic, UiMode::Modern] {
        let mut app = continuity_catalog_app(mode);
        bridge::player_mut(&mut app.pages).unwrap().hud.hide(false);
        let identity = route::playback_identity(&app.player.session);
        let owner = app.pages.top_page();
        let paused = lifecycle::viewer_paused();
        native_edge(&mut app, 0, 489, Edge::Down);
        native_edge(&mut app, 0, 489, Edge::Up);
        idle(&mut app);
        let panel = ott_surface(&app).unwrap();
        assert_eq!(app.ott.as_ref().unwrap().page, "categories");
        key(&mut app, Key::Back);
        if mode == UiMode::Modern {
            assert_eq!(app.ott.as_ref().unwrap().page, "channels");
            assert_eq!(ott_surface(&app), Some(panel));
            key(&mut app, Key::Back);
        }
        assert!(!app.pages.surface_up());
        assert_eq!(app.pages.top_page(), owner);
        if mode == UiMode::Modern {
            assert!(app.ott.as_ref().unwrap().playing.is_none(), "Modern list stops playback");
            assert!(!app.adapters.player.is_live());
        } else {
            assert_eq!(route::playback_identity(&app.player.session), identity);
            assert_eq!(lifecycle::viewer_paused(), paused);
            assert!(app.adapters.player.is_live());
        }
    }
}

#[test]
fn native_paused_portal_ok_resumes_finite_transport_before_catalog() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    assert_eq!(app.ott.as_ref().unwrap().playing.as_ref().unwrap().profile.kind, ProviderKind::VPortal);
    assert!(lifecycle::viewer_paused());
    let identity = route::playback_identity(&app.player.session);
    native_edge(&mut app, consts::SDLK_RETURN, 40, Edge::Down);
    idle(&mut app);
    assert!(!app.pages.surface_up(), "VPortal has no Classic catalogBrowser override");
    assert!(!lifecycle::viewer_paused(), "paused finite playback resumes before ordinary catalog navigation");
    assert_eq!(route::playback_identity(&app.player.session), identity);
    assert!(queued(&app).is_none());
}

#[test]
fn native_portal_seek_does_not_depend_on_browsed_category_membership() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    {
        let runtime = app.ott.as_mut().unwrap();
        runtime.catalog.entries[1].category = "Other folder".into();
        runtime.saved = runtime.category_choice_candidate(Some("Other folder")).unwrap();
        assert_eq!(runtime.effective_category(), "Other folder");
        assert!(!commands::selected_ids(runtime).iter().any(|id| id == "c"));
    }
    let identity = route::playback_identity(&app.player.session);
    native_edge(&mut app, consts::SDLK_RIGHT, 79, Edge::Down);
    assert_eq!(player::seek_pending(), 17_000_000_000, "same owned finite item still seeks +10 seconds");
    assert!(queued(&app).is_none());
    assert!(!app.pages.surface_up());
    assert_eq!(route::playback_identity(&app.player.session), identity);
}

#[test]
fn native_visible_timeline_and_more_keep_their_current_input_owner() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = catalog_app();
    native_edge(&mut app, consts::SDLK_UP, 82, Edge::Down);
    assert_eq!(bridge::player(&app.pages).unwrap().hud.nav.focus, player_hud::geometry::GROUP_ROW);
    assert!(queued(&app).is_none());
    // Start the independent menu route from its documented scrubber seat.
    drop(app);
    let mut app = catalog_app();
    open_more(&mut app);
    let owner = input_owner(&app);
    native_edge(&mut app, 0, 300, Edge::Down);
    assert_eq!(input_owner(&app), owner);
    assert_eq!(bridge::player_overlay_kind(&app.pages), Some(OverlayKind::More { page: None }));
    assert!(queued(&app).is_none());
}

#[test]
fn native_queued_action_cannot_borrow_a_retired_playing_owner() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    let identity = route::playback_identity(&app.player.session);
    let fr = dispatch_bytes(&mut app, crate::app::events::encode_key(0, 489, true));
    // The same decoder now has no OTT source owner; an already emitted action
    // must revalidate at the ordinary content runner before showing any UI.
    app.ott.as_mut().unwrap().playing = None;
    finish_input(&mut app, &fr);
    idle(&mut app);
    assert!(!app.pages.surface_up());
    assert!(queued(&app).is_none());
    assert_eq!(route::playback_identity(&app.player.session), identity);
    assert!(app.adapters.player.is_live());
}

#[test]
fn native_strict_kiosk_refuses_catalog_and_channel_changes() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    let mut runtime = app.ott.take().unwrap();
    runtime.saving = false;
    runtime.entropy = Some([7; 16]);
    let prepared = kiosk_source::prepare(&runtime, &app, Some("1"), true).unwrap();
    runtime.saved = kiosk_source::save_candidate(&runtime, &prepared).unwrap();
    runtime.sync_saved_context();
    runtime.saving = true;
    assert!(crate::app::ott_runtime::input_policy::navigation(&runtime).is_err());
    app.ott = Some(runtime);
    let identity = route::playback_identity(&app.player.session);
    for raw in [300, 301, 488, 489] { native_edge(&mut app, 0, raw, Edge::Down); }
    idle(&mut app);
    assert!(!app.pages.surface_up());
    assert!(queued(&app).is_none());
    assert_eq!(route::playback_identity(&app.player.session), identity);
    assert!(lifecycle::viewer_paused());
}

#[test]
fn controlled_replay_has_no_native_catalog_or_step_authority() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    let initial = crate::app::bootstrap::Initial::synthetic_home(17, 32517, None).unwrap();
    app.bridge = bridge::Bridge::controlled_home(|| 0, &initial, app.adapters.player.mt(), true);
    assert!(app.bridge.is_controlled_replay());
    let identity = route::playback_identity(&app.player.session);
    native_edge(&mut app, 0, 489, Edge::Down);
    native_edge(&mut app, 0, 300, Edge::Down);
    assert!(!app.pages.surface_up());
    assert!(queued(&app).is_none());
    assert_eq!(route::playback_identity(&app.player.session), identity);
}

#[cfg(target_os = "macos")]
#[test]
fn physical_mac_arrow_keeps_desktop_volume_instead_of_native_portal_seek() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    player::volume::set_volume(&mut app.adapters.player, &mut app.player.volume,
        player::volume::DesiredVolume::new(50, false).unwrap());
    let mut bytes = crate::app::events::encode_key(consts::SDLK_RIGHT, 79, true);
    // Actual host SDL window and modifier layout, not the remote injection marker.
    bytes[8..12].copy_from_slice(&1_u32.to_ne_bytes());
    bytes[24..26].copy_from_slice(&0_u16.to_ne_bytes());
    let before_seek = player::seek_pending();
    let fr = dispatch_bytes(&mut app, bytes);
    finish_input(&mut app, &fr);
    assert_eq!(app.player.volume.desired().level(), 55);
    assert_eq!(player::seek_pending(), before_seek);
    assert!(queued(&app).is_none());
    assert!(!app.pages.surface_up());
}

#[cfg(target_os = "macos")]
#[test]
fn queued_native_and_physical_keys_keep_each_events_provenance() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for native_first in [true, false] {
        let mut app = remote_app();
        player::volume::set_volume(&mut app.adapters.player, &mut app.player.volume,
            player::volume::DesiredVolume::new(50, false).unwrap());
        let native = crate::app::events::encode_key(0, 489, true);
        let mut physical = crate::app::events::encode_key(consts::SDLK_RIGHT, 79, true);
        physical[8..12].copy_from_slice(&1_u32.to_ne_bytes());
        physical[24..26].copy_from_slice(&0_u16.to_ne_bytes());
        let batch = if native_first { [native, physical] } else { [physical, native] };
        let before_seek = player::seek_pending();
        let mut physical_saw_hud = None;
        let fr = dispatch_batch_observed(&mut app, &batch, |app, bytes| {
            if bytes == &physical {
                let page = bridge::player(&app.pages).unwrap();
                physical_saw_hud = Some(page.hud.visible(
                    &app.player.session, clock::now(), lifecycle::viewer_paused()));
                assert!(!app.pages.surface_up() && !page.scrub.is_live());
            }
        });
        finish_input(&mut app, &fr);
        idle(&mut app);
        // Desktop ingress owns plain Right only while the actual HUD is hidden.
        // A prior native key may change that context; it must never grant this
        // physical key the television's immediate-seek/step authority.
        let expected_volume = if physical_saw_hud.unwrap() { 50 } else { 55 };
        assert_eq!(app.player.volume.desired().level(), expected_volume);
        assert_eq!(player::seek_pending(), before_seek);
        assert!(ott_surface(&app).is_some(), "native Blue cannot borrow the final event's namespace");
        assert_eq!(app.ott.as_ref().unwrap().page, "categories");
        assert!(queued(&app).is_none());
    }
}

#[test]
fn queued_native_presses_keep_the_first_events_bare_hud_state() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    let first = crate::app::events::encode_key(consts::SDLK_UP, 82, true);
    let second = crate::app::events::encode_key(consts::SDLK_RIGHT, 79, true);
    let fr = dispatch_batch(&mut app, &[first, second]);
    finish_input(&mut app, &fr);
    assert_eq!(queued(&app), Some("a"),
        "the first bare Up must not borrow the later press's visible-HUD sample");
    assert!(app.adapters.player.is_live());
    assert!(app.player.pending_exit.is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn queued_physical_back_cannot_replace_a_prior_native_press_hud_sample() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    let identity = route::playback_identity(&app.player.session);
    let first = crate::app::events::encode_key(consts::SDLK_UP, 82, true);
    let mut second = crate::app::events::encode_key(consts::SDLK_ESCAPE, 41, true);
    second[8..12].copy_from_slice(&1_u32.to_ne_bytes());
    second[24..26].copy_from_slice(&0_u16.to_ne_bytes());
    let fr = dispatch_batch(&mut app, &[first, second]);
    finish_input(&mut app, &fr);
    assert_eq!(queued(&app), Some("a"),
        "a later physical Back cannot turn the earlier native Up into visible-HUD navigation");
    assert!(app.player.pending_exit.is_none(), "Back sees the HUD raised by the preceding press");
    assert!(app.adapters.player.is_live());
    assert_eq!(route::playback_identity(&app.player.session), identity);
}

#[cfg(target_os = "macos")]
#[test]
fn queued_physical_command_arrow_never_borrows_native_seek_authority() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for native_first in [true, false] {
        let mut app = remote_app();
        player::volume::set_volume(&mut app.adapters.player, &mut app.player.volume,
            player::volume::DesiredVolume::new(50, false).unwrap());
        let native = crate::app::events::encode_key(0, 489, true);
        let mut physical = crate::app::events::encode_key(consts::SDLK_RIGHT, 79, true);
        physical[8..12].copy_from_slice(&1_u32.to_ne_bytes());
        // Command alone is an admitted desktop seek on bare video. Add Shift so
        // this physical chord is genuinely queued, while keeping the HUD hidden:
        // a mistaken native-remote attribution must still expose an illegal seek.
        physical[24..26].copy_from_slice(&0x0401_u16.to_ne_bytes());
        let batch = if native_first { [native, physical] } else { [physical, native] };
        let before_seek = player::seek_pending();
        let fr = dispatch_batch_observed(&mut app, &batch, |app, bytes| {
            if !native_first && bytes == &native {
                assert!(app.inputs.iter().any(|event|
                    event.source == ott_machine::machine::Source::Sdl
                        && matches!(event.kind, ott_machine::machine::InputKind::Key {
                            sym: consts::SDLK_RIGHT, .. })),
                    "physical Command+Shift+Right must really be queued for the shared Player");
            }
        });
        finish_input(&mut app, &fr);
        idle(&mut app);
        assert_eq!(app.player.volume.desired().level(), 50,
            "Command+Right is not the desktop volume shortcut");
        assert_eq!(player::seek_pending(), before_seek,
            "the physical arrow stays a generic HUD input, never an OTT seek");
        assert!(ott_surface(&app).is_some(), "native Blue still owns its category action");
        assert_eq!(app.ott.as_ref().unwrap().page, "categories");
        assert!(queued(&app).is_none());
    }
}

#[test]
fn native_first_repeat_marked_key_uses_fresh_press_sampling() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = catalog_app();
    app.ott.as_mut().unwrap().saving = true;
    // Leave a real visible-HUD sample, then end that key. The following raw
    // driver-repeat is a new gesture according to ingress's existing rule.
    native_edge(&mut app, consts::SDLK_UP, 82, Edge::Down);
    native_edge(&mut app, consts::SDLK_UP, 82, Edge::Up);
    assert!(bridge::player(&app.pages).unwrap().hud.visible_at_press);
    assert_ne!(app.down_sym, consts::SDLK_UP);
    bridge::player_mut(&mut app.pages).unwrap().hud.hide(false);
    native_edge(&mut app, consts::SDLK_UP, 82, Edge::Repeat);
    assert_eq!(queued(&app), Some("a"),
        "a driver repeat without a held matching key must sample the new hidden HUD as a fresh press");
    // A subsequent matching repeat is genuinely held; it cannot create a
    // second pending step or retire the admitted source.
    native_edge(&mut app, consts::SDLK_UP, 82, Edge::Repeat);
    assert_eq!(queued(&app), Some("a"));
    assert!(app.adapters.player.is_live());
    assert!(app.player.pending_exit.is_none());
}

#[path = "programme_menu_input.rs"]
mod menu_input;

#[path = "programme_menu_pointer.rs"]
mod menu_pointer;

#[test]
fn notifications_overlay_preserves_physical_channel_dispatch_and_normal_selection() {
    let _serial=ott_base::testlock::serial();
    let _globals=Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for visible in [false,true] {
        let mut app=remote_app();
        let runtime=app.ott.as_mut().unwrap(); runtime.selected=Some("b".into());
        if visible {let now=runtime.now_ms();runtime.remote.show_notification_for_test(now);
            assert!(runtime.remote.notifications_need_frame(now));}
        let owner=app.pages.top_page();
        let identity=route::playback_identity(&app.player.session);
        native_edge(&mut app,0,300,Edge::Down);
        assert_eq!(queued(&app),Some("a"));
        assert_eq!(app.ott.as_ref().unwrap().selected.as_deref(),Some("a"),
            "banner must preserve the ordinary channel-step selection");
        assert_eq!(app.pages.top_page(),owner);
        assert_eq!(route::playback_identity(&app.player.session),identity);
    }
}

#[test]
fn native_hud_step_commands_use_the_owned_ott_list_instead_of_plex_queue() {
    use ott_appkit::player_hud::command::HudCommand;
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for (command, wanted) in [(HudCommand::Next, "a"), (HudCommand::Previous, "b")] {
        let mut app = remote_app();
        crate::app::ott_runtime::publish_remote_player_offer(&mut app);
        let source = app.bridge.ott_player_offer().unwrap().source.clone();
        let result = crate::app::playback::perform_hud_command(command, &mut app.player,
            &mut app.adapters.player, &mut app.repause_at, 1_000, &mut app.refresh_hubs,
            &mut app.pages, &mut app.bridge);
        assert_eq!(result, crate::app::playback::ViewerTransport::None, "no generic queue transport");
        assert!(queued(&app).is_none(), "step waits for ordinary source-bound command admission");
        let tick = next_tick(&mut app);
        let fr = run::Frame { ctrl: player_hud::slot(&app.player.session, app.bridge.metadata_view()),
            now: tick.ms, dt: 0.016, underlay_moving: false, player: true, present: false,
            deferred: false, rn: "player" };
        content::content_requests(&mut app, &fr);
        assert_eq!(queued(&app), Some(wanted));
        assert!(route::playback_identity_matches(&app.player.session, source.playback().unwrap()));
        assert!(!app.ott.as_ref().unwrap().play_target.as_ref().unwrap().advance_on_failure);
    }
}

#[test]
fn native_hud_step_rechecks_source_before_deferred_dispatch() {
    use ott_appkit::player_hud::command::HudCommand;
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = remote_app();
    crate::app::ott_runtime::publish_remote_player_offer(&mut app);
    crate::app::playback::perform_hud_command(HudCommand::Next, &mut app.player,
        &mut app.adapters.player, &mut app.repause_at, 1_000, &mut app.refresh_hubs,
        &mut app.pages, &mut app.bridge);
    // Withdraw the captured source's authority before the normal request drain.
    app.ott.as_mut().unwrap().catalog_revision += 1;
    app.ott.as_mut().unwrap().saved.profiles.profiles.clear();
    let tick = next_tick(&mut app);
    let fr = run::Frame { ctrl: player_hud::slot(&app.player.session, app.bridge.metadata_view()),
        now: tick.ms, dt: 0.016, underlay_moving: false, player: true, present: false,
        deferred: false, rn: "player" };
    content::content_requests(&mut app, &fr);
    assert!(queued(&app).is_none(), "retired source must not step a replacement or PMS queue");
}

#[test]
fn failed_live_channel_keeps_bound_header_without_leaving_fullscreen_or_advancing() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Classic, true);
    let title = app.ott.as_ref().unwrap().playing.as_ref().unwrap().entry.title.clone();
    let owner = app.pages.top_page();
    let started = app.ott.as_ref().unwrap().playing.as_ref().unwrap().identity.as_ref()
        .and_then(|identity| app.player.programme.started_at(identity));
    fail_live_m3u(&mut app);
    let mut runtime = app.ott.take().unwrap();
    assert!(crate::app::ott_runtime::live_hud::publish(&mut runtime, &mut app, true));
    assert!(runtime.play_target.is_none() && runtime.resolver_next.is_none());
    assert!(matches!(app.route(), AppArg::Player));
    assert_eq!(app.pages.top_page(), owner);
    let projection = app.bridge.metadata_view().now_playing().unwrap().ott.as_ref().unwrap();
    assert_eq!(projection.live.as_ref().unwrap().channel_title, title);
    assert_eq!(projection.confirmed_start_unix_ms, started, "failure cannot manufacture or replace a confirmed playback start");
    runtime.saved.profiles.active_profile = None;
    assert!(!crate::app::ott_runtime::live_hud::publish(&mut runtime, &mut app, true), "retired source cannot retain header authority");
    app.ott = Some(runtime);
}

#[test]
fn explicit_step_inspection_failure_restores_playing_channel_and_retries_destination() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Classic, false);
    let original = route::playback_identity(&app.player.session);
    native_edge(&mut app, 0, 480, Edge::Down);
    assert_eq!(queued(&app), Some("a"));
    let runtime = app.ott.as_mut().unwrap();
    let resolver = runtime.resolver_next.take().expect("held real resolver request");
    runtime.tx.send(Job::Play(resolver.generation, resolver.profile, Err("fixture inspection rejection"))).unwrap();
    runtime_tick(&mut app);
    let runtime = app.ott.as_ref().unwrap();
    assert!(runtime.play_target.is_none());
    assert_eq!(runtime.playing.as_ref().unwrap().selection_id, "c");
    assert_eq!(route::playback_identity(&app.player.session), original,
        "refusal does not replace the still-valid outgoing native source");
    assert_eq!(runtime.selected.as_deref(), Some("c"),
        "the marker returns to the channel that kept playing");
    assert_eq!(playback_step::target(runtime, &app, 1).unwrap(), "a",
        "next explicit CH steps from the playing channel and retries the refused destination");
    assert_eq!(playback_step::target(runtime, &app, -1).unwrap(), "b",
        "previous explicit CH steps back from the playing channel in the list");
}

#[test]
fn refused_live_step_while_old_channel_plays_leaves_no_background_retry_or_target_footer() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Classic, false);
    native_edge(&mut app, 0, 480, Edge::Down);
    assert_eq!(queued(&app), Some("a"));
    let runtime = app.ott.as_mut().unwrap();
    let resolver = runtime.resolver_next.take().unwrap();
    runtime.tx.send(Job::Play(resolver.generation, resolver.profile,
        Err("Selected HLS playlist request timed out"))).unwrap();
    runtime_tick(&mut app);
    let runtime = app.ott.as_ref().unwrap();
    assert!(runtime.continuity.pending_retry().is_none(),
        "a refused switch is not a disconnected playing channel");
    assert_eq!(runtime.selected.as_deref(), Some("c"));
    assert!(!player_startup_pending(&app),
        "the failed target must not cover the playing channel's footer");
    assert!(player_startup::display(&app).is_none());
}

#[test]
fn restored_playing_selection_does_not_retain_the_failed_destination_anchor() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for change in ["profile", "media", "catalog", "navigation", "playback", "choice", "stop"] {
        let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Classic, false);
        native_edge(&mut app, 0, 480, Edge::Down);
        let runtime = app.ott.as_mut().unwrap();
        let resolver = runtime.resolver_next.take().unwrap();
        runtime.tx.send(Job::Play(resolver.generation, resolver.profile, Err("inspection refused"))).unwrap();
        runtime_tick(&mut app);
        assert_eq!(app.ott.as_ref().unwrap().selected.as_deref(), Some("c"));
        let mut runtime = app.ott.take().unwrap();
        match change {
            "profile" => runtime.saved.profiles.profiles[0].source.push_str("?replacement"),
            "media" => runtime.catalog.entries.iter_mut().find(|row|row.id=="a").unwrap().media =
                MediaLocator::Http { url:"https://replacement.invalid/other.m3u8".into() },
            "catalog" => {
                assert_eq!(runtime.catalog.entries.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(),
                    ["c", "a", "b"]);
                runtime.catalog.entries.rotate_left(1);
                runtime.catalog_revision += 1;
            },
            "navigation" => runtime.navigation_epoch += 1,
            "playback" => runtime.playback_epoch += 1,
            "choice" => { runtime.play_with_policy(&mut app, "b", false).unwrap(); },
            "stop" => runtime.stop_catalog(&mut app),
            _ => unreachable!(),
        }
        let next = playback_step::target(&runtime, &app, 1);
        assert_ne!(next.as_ref().ok().map(String::as_str), Some("b"),
            "no retained failed destination may steer the next step after {change}");
        if matches!(change, "media" | "catalog" | "navigation" | "playback") {
            assert_eq!(next.ok().as_deref(), Some("a"), "{change}");
        }
        app.ott = Some(runtime);
    }
}

#[test]
fn failed_live_center_opens_bound_catalogue_without_restart_or_implicit_navigation() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for mode in [ott_machine::machine::UiMode::Classic, ott_machine::machine::UiMode::Modern] {
        let mut app = live_m3u_remote_app(mode, true);
        fail_live_m3u(&mut app);
        crate::app::ott_runtime::publish_remote_player_offer(&mut app);
        assert!(app.bridge.ott_player_offer().unwrap().recovery_only);
        assert!(matches!(app.route(), AppArg::Player));
        assert!(app.ott.as_ref().unwrap().play_target.is_none());
        native_edge(&mut app, consts::SDLK_RETURN, 40, Edge::Down);
        idle(&mut app);
        assert!(ott_surface(&app).is_some(), "explicit center must open the source-owned Channel list");
        assert_eq!(app.ott.as_ref().unwrap().page, "channels");
        assert!(app.ott.as_ref().unwrap().play_target.is_none());
        assert!(app.ott.as_ref().unwrap().resolver_next.is_none());
        assert!(!app.adapters.player.is_live(), "browsing is not playback retry or resume");
    }
}

#[test]
fn paced_live_eof_recovery_preserves_header_and_explicit_catalogue_after_cancellation() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for mode in [ott_machine::machine::UiMode::Classic, ott_machine::machine::UiMode::Modern] {
        for revoke_source in [false, true] {
            let mut app = live_m3u_remote_app(mode, true);
            // A long outage keeps paced same-channel retries without starting
            // a worker in this fixture. The real EOF below is disconnect 25.
            let runtime = app.ott.as_mut().unwrap();
            let generation = runtime.generation;
            let mut now = runtime.now_ms();
            for attempt in 0..24 {
                assert_eq!(runtime.continuity.live_disconnected(generation, "c", now), continuity::Decision::Wait);
                let pending = runtime.continuity.pending_retry().unwrap();
                let due = pending.not_before_ms;
                assert_eq!(pending.after, "c");
                assert_eq!(pending.failures, attempt + 1);
                assert_eq!(due - now, [1_000, 2_000, 4_000, 8_000, 15_000, 30_000][attempt.min(5)]);
                assert!(matches!(runtime.continuity.tick(generation, due, &["c", "a", "b"], true),
                    continuity::Decision::Start { entry_id, reason: continuity::Reason::LiveRetry, .. } if entry_id == "c"));
                now = due + 1;
            }
            let title = runtime.playing.as_ref().unwrap().entry.title.clone();
            let art = projection(&app).art;
            assert!(art.is_some(), "fixture exercises actual retained artwork");
            assert!(crate::app::ott_runtime::finish_catalog_playback(&mut app));
            let mut runtime = app.ott.take().unwrap();
            assert!(runtime.playing.is_none() && !app.adapters.player.is_live());
            let pending = runtime.continuity.pending_retry().expect("long live outages retain a paced retry");
            assert_eq!(pending.after, "c");
            assert_eq!(pending.failures, 25);
            assert_eq!(pending.not_before_ms - runtime.now_ms(), 30_000);
            assert!(runtime.play_target.is_none() && runtime.resolver_next.is_none());
            assert!(failed_playback::current(&runtime, &app).is_some());
            assert!(crate::app::ott_runtime::live_hud::publish(&mut runtime, &mut app, true));
            app.ott = Some(runtime);
            assert_eq!(projection(&app).live.unwrap().channel_title, title);
            assert_eq!(projection(&app).art, art);
            assert!(crate::app::ott_runtime::player_startup_pending(&app),
                "the exact retained source remains working throughout paced recovery");
            app.ott.as_mut().unwrap().continuity.stop(generation);
            assert!(app.ott.as_ref().unwrap().continuity.pending_retry().is_none());
            assert!(!crate::app::ott_runtime::player_startup_pending(&app),
                "explicit cancellation releases retry feedback, not source-bound list authority");
            assert_eq!(projection(&app).live.unwrap().channel_title, title);
            assert_eq!(projection(&app).art, art);
            crate::app::ott_runtime::publish_remote_player_offer(&mut app);
            let offer = app.bridge.ott_player_offer().unwrap();
            assert!(offer.recovery_only);
            if revoke_source {
                let request = ott_screens::registry::OttPlayerRequest {
                    owner: app.pages.top_page().unwrap(), source: offer.source.clone(),
                    action: ott_screens::registry::OttPlayerAction::OpenCatalog };
                app.ott.as_mut().unwrap().saved.profiles.profiles[0].source = "https://other.invalid/list.m3u".into();
                assert!(crate::app::ott_runtime::remote_player_action(&mut app, request).is_err());
                assert!(!app.pages.has_pending_navigation());
            } else {
                native_edge(&mut app, consts::SDLK_RETURN, 40, Edge::Down);
                idle(&mut app);
                assert!(ott_surface(&app).is_some(), "cancelled live recovery must keep the explicit OK catalogue door");
                assert_eq!(app.ott.as_ref().unwrap().page, "channels");
            }
            assert!(app.ott.as_ref().unwrap().play_target.is_none());
            assert!(!app.adapters.player.is_live(), "a recovery panel cannot restart a decoder");
        }
    }
}

#[test]
fn pending_channel_footer_paints_new_target_before_admission_and_retires_stale_snapshot() {
    use ott_data::ott::{epg::Programme, guide::{Context, Coverage, Request, ResultSet}};
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for mode in [ott_machine::machine::UiMode::Classic, ott_machine::machine::UiMode::Modern] {
        for absent_actual_metadata in [false, true] {
            let mut app = live_m3u_remote_app(mode, true);
            let identity = route::playback_identity(&app.player.session);
            let actual_title = app.bridge.metadata_view().now_playing().unwrap().title.clone();
            let runtime = app.ott.as_mut().unwrap();
            runtime.catalog.entries[1].poster = "https://media.invalid/target-logo.png".into();
            let target = runtime.catalog.entries[1].clone();
            let profile = runtime.saved.profiles.profiles[0].clone();
            runtime.play_request(PlaybackRequest::ordinary(&target.id, 0)).unwrap();
            runtime.request_metadata(profile.clone(), target.clone());
            let now = runtime.wall_now_s().unwrap();
            let context = Context { generation: runtime.metadata_generation,
                profile_id: profile.id.clone(), entry_id: target.id.clone() };
            let query = runtime.metadata_query.unwrap();
            let guide = crate::app::ott_metadata::Guide {
                row_guide: None, source_profile: profile, generation: runtime.metadata_generation,
                profile_id: context.profile_id.clone(), entry_id: target.id.clone(), entry: target.clone(),
                request: Request { context: context.clone(), query },
                result: Ok(ResultSet { context, query, coverage: Coverage::RequestedWindow,
                    programmes: vec![Programme { channel: "fixture".into(), start: now - 60, end: now + 60,
                        title: "Target broadcast".into(), description: "Target synopsis".into() }] }),
            };
            let candidate = selected_guide::Candidate::from_reply(&guide, now);
            assert!(runtime.retain_selected_guide(Some(candidate), None));
            if absent_actual_metadata {
                app.bridge.metadata_run(ott_data::stores::metadata::MetadataCmd::SetNowPlaying(None));
            }
            run::publish_pending_channel_display(&mut app);
            let page = bridge::player(&app.pages).unwrap();
            let display = page.pending_channel_display.as_ref().unwrap();
            assert_eq!(display.title, target.title);
            let ott = display.ott.as_ref().unwrap();
            assert!(ott.confirmed_start_unix_ms.is_none());
            assert_eq!(ott.live.as_ref().unwrap().guide.as_ref().unwrap().current.as_ref().unwrap().title, "Target broadcast");
            assert!(matches!(&ott.art, Some(ott_data::metadata::MediaArt::Http { url })
                if Some(url) == ott_data::ott::http_url("https://media.invalid/target-logo.png").as_ref()),
                "the selected target's canonical logo must be preserved");
            let mut motion = ott_appkit::player_hud::motion::HudMotion::new();
            let model = ott_appkit::player_hud::model::HudModel { wall_now_s: Some(now), ..Default::default() };
            let painted = ott_ui::draw_census::capture_text(|| ott_ui::record_walk(||
                ott_appkit::player_hud::classic::draw_hud_for_display(&app.player.session, &model, &mut motion,
                    &Default::default(), ott_appkit::player_hud::ControlSlot::Discs(ott_appkit::player_hud::Controls::NONE),
                    ott_appkit::player_hud::Busy::Readout(ott_ui::widgets::StatusKind::Working, c"Opening video…"),
                    ott_appkit::player_hud::geometry::GROUP_ROW, 0, 0, app.loop_t, true, &ott_ui::fixture::FixtureMeasure,
                    app.bridge.metadata_view(), mode, Some(display))))
                .into_iter().map(|(text, _)| text).collect::<Vec<_>>().join(" ");
            assert!(painted.contains(&target.title) && painted.contains("Target broadcast"), "{mode:?}: {painted}");
            assert!(!painted.contains(&actual_title));
            assert_eq!(route::playback_identity(&app.player.session), identity);
            assert_eq!(app.ott.as_ref().unwrap().playing.as_ref().unwrap().entry.id, "c");
            assert_eq!(app.bridge.metadata_view().now_playing().map(|now| now.title.as_str()),
                (!absent_actual_metadata).then_some(actual_title.as_str()));
            // The title and logo do not depend on a calendar sample; only EPG does.
            let clock = app.ott.as_mut().unwrap().clock_sample.take();
            run::publish_pending_channel_display(&mut app);
            let without_clock = bridge::player(&app.pages).unwrap().pending_channel_display.as_ref().unwrap();
            assert_eq!(without_clock.title, target.title);
            assert!(without_clock.ott.as_ref().unwrap().art.is_some());
            assert!(without_clock.ott.as_ref().unwrap().live.as_ref().unwrap().guide.is_none());
            app.ott.as_mut().unwrap().clock_sample = clock;
            run::publish_pending_channel_display(&mut app);
            assert!(bridge::player(&app.pages).unwrap().pending_channel_display.as_ref().unwrap()
                .ott.as_ref().unwrap().live.as_ref().unwrap().guide.is_some());
            // Both cancellation and a source replacement withdraw the paint-only preview.
            app.ott.as_mut().unwrap().play_cancel.store(true, Ordering::Release);
            run::publish_pending_channel_display(&mut app);
            assert!(bridge::player(&app.pages).unwrap().pending_channel_display.is_none());
            app.ott.as_mut().unwrap().play_cancel.store(false, Ordering::Release);
            run::publish_pending_channel_display(&mut app);
            assert!(bridge::player(&app.pages).unwrap().pending_channel_display.is_some());
            app.ott.as_mut().unwrap().saved.profiles.profiles[0].source = "https://other.invalid/list.m3u".into();
            run::publish_pending_channel_display(&mut app);
            assert!(bridge::player(&app.pages).unwrap().pending_channel_display.is_none());
        }
    }
}


#[path = "programme_pending_steps.rs"]
mod pending_steps;


#[test]
fn numeric_channels_accept_only_the_owned_checkpoint_writer_and_not_a_stale_settings_writer_marker() {
    let _lock = ott_base::testlock::serial();
    let _globals = Globals(player::swap_state_for_test(player::PlaybackState::Idle));
    for checkpoint in [true, false] {
        let mut app = live_m3u_remote_app(ott_machine::machine::UiMode::Classic, false);
        let mut runtime = app.ott.take().unwrap();
        runtime.saving = false;
        runtime.write_permit.revoke(); // an admitted writer cannot touch protected host state
        if checkpoint {
            runtime.checkpoint(&app, true);
            assert!(runtime.saving && runtime.numeric_write_ready());
            assert_eq!(runtime.checkpoint_save_epoch, Some(runtime.save_playback_epoch));
        } else {
            // A previous checkpoint receipt cannot lend its capability to a
            // newly admitted ordinary settings/Favorites writer.
            runtime.checkpoint_save_epoch = Some(runtime.save_playback_epoch);
            runtime.save(runtime.saved.clone(), None, false).unwrap();
            assert!(runtime.saving && !runtime.numeric_write_ready());
            assert!(runtime.checkpoint_save_epoch.is_none());
        }
        app.ott = Some(runtime);
        native_edge(&mut app, u32::from(b'1'), 0, Edge::Down);
        native_edge(&mut app, u32::from(b'1'), 0, Edge::Up);
        let mut runtime = app.ott.take().unwrap();
        let deadline = runtime.now_ms() + 2_001;
        crate::app::ott_runtime::numeric_input::tick(&mut runtime, &mut app, deadline);
        app.ott = Some(runtime);
        if checkpoint {
            assert_eq!(queued(&app), Some("c"), "ordinary checkpoint persistence cannot drop a channel number");
        } else {
            assert!(queued(&app).is_none(), "ordinary settings writer retains the numeric mutation fence");
        }
    }
}

#[path = "player_remote.rs"]
mod player_remote;

#[path = "player_loading_remote.rs"]
mod player_loading_remote;
