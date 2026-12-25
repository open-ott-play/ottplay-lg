//! Pure manifest retry policy and loopback HTTP acquisition. No provider,
//! FFmpeg or device is needed; the pure cases use neither sockets nor sleeps.
use super::*;
use std::io::{Read, Write};
use std::sync::atomic::AtomicUsize;

// The production retry driver is tested without sockets, sleeps, global player
// state or a decoder. Every attempt observes the exact same immutable request.
type PlaylistFetchResult = Result<(String, String), FetchFailure>;
struct FakePlaylistFetch {
    now: Instant,
    steps: std::collections::VecDeque<(Duration, PlaylistFetchResult)>,
    deadlines: Vec<Instant>,
    waits: Vec<Instant>,
    retries: Vec<u8>,
    requests: Vec<(String, Instant, u8)>,
    cancelled: bool,
    cancel_on_wait: bool,
    cancel_after_attempt: bool,
}
impl FakePlaylistFetch {
    fn new(steps: Vec<(Duration, PlaylistFetchResult)>) -> Self {
        Self { now: Instant::now(), steps: steps.into(), deadlines: Vec::new(), waits: Vec::new(),
            retries: Vec::new(), requests: Vec::new(), cancelled: false, cancel_on_wait: false, cancel_after_attempt: false }
    }
}
impl PlaylistFetchIo for FakePlaylistFetch {
    fn now(&self) -> Instant { self.now }
    fn stopped(&self) -> bool { self.cancelled }
    fn attempt(&mut self, deadline: Instant) -> Result<(String, String), FetchFailure> {
        assert!(!self.cancelled, "a retired source cannot open another request");
        self.deadlines.push(deadline);
        let (elapsed, response) = self.steps.pop_front().expect("unexpected manifest attempt");
        self.now += elapsed;
        assert!(self.now <= deadline, "the transport must respect its assigned deadline");
        self.cancelled |= self.cancel_after_attempt;
        response
    }
    fn wait_until(&mut self, deadline: Instant) {
        assert!(deadline >= self.now);
        self.waits.push(deadline);
        self.now = deadline;
        self.cancelled |= self.cancel_on_wait;
    }
    fn retrying(&mut self, number: u8) { self.retries.push(number); }
}
impl InitialPlaylistIo for FakePlaylistFetch {
    fn now(&self) -> Instant { self.now }
    fn stopped(&self) -> bool { self.cancelled }
    fn fetch(&mut self, url: &str, deadline: Instant, depth: u8) -> Result<(String, String), HlsExit> {
        self.requests.push((url.into(), deadline, depth));
        self.attempt(deadline).map_err(FetchFailure::into_hls)
    }
}
fn transient_playlist_failure(outcome: TraceOutcome) -> FetchFailure {
    FetchFailure { reason: "HLS playlist network transport failed", outcome, cancelled: false }
}
fn playlist_response() -> (String, String) {
    ("https://fixture.invalid/selected".into(), "#EXTM3U\n".into())
}

#[test]
fn pure_manifest_retry_keeps_initial_selected_and_playback_requests_within_one_budget() {
    for stage in [PlaylistStage::Initial, PlaylistStage::Selected, PlaylistStage::Playback] {
        for outcome in [TraceOutcome::Deadline, TraceOutcome::Transport, TraceOutcome::ServerState] {
            let startup = matches!(stage, PlaylistStage::Initial | PlaylistStage::Selected);
            let mut io = FakePlaylistFetch::new(vec![
                (Duration::from_millis(1), Err(transient_playlist_failure(outcome))),
                (Duration::from_millis(1), Ok(playlist_response())),
            ]);
            let began = io.now;
            let response = fetch_with_retry(&mut io, began + Duration::from_secs(60), stage);
            if startup && outcome == TraceOutcome::Deadline {
                assert_eq!(response.unwrap_err().outcome, TraceOutcome::Deadline);
                assert_eq!(io.deadlines.len(), 1);
                assert!(io.retries.is_empty());
            } else {
                assert_eq!(response.unwrap(), playlist_response());
                let outer = if startup { STARTUP_PLAYLIST_ALLOWANCE.as_secs() } else { 15 };
                assert_eq!(io.deadlines, vec![began + Duration::from_secs(outer); 2]);
                assert_eq!(io.retries, vec![1]);
                if startup {
                    assert!(io.waits.is_empty());
                } else {
                    assert_eq!(io.waits, vec![began + Duration::from_millis(201)]);
                }
            }
        }
    }
}

#[test]
fn pure_live_bootstrap_accepts_a_cold_master_and_variant_past_the_old_three_second_cap() {
    let _serial = ott_base::testlock::serial();
    let master = "https://fixture.invalid/master.m3u8";
    let selected = "https://fixture.invalid/selected.m3u8";
    note_admitted_media(master, "", "");
    let mut io = FakePlaylistFetch::new(vec![
        (Duration::from_secs(5), Ok(master_manifest(master, "/selected.m3u8"))),
        (Duration::from_secs(5), Ok(live_manifest(selected))),
    ]);
    let began = io.now;
    let (_, media) = initial_playback_media(master, true, began + Duration::from_secs(60), &mut io)
        .expect("a ten-second cold master→variant walk fits the thirty-second startup allowance");
    assert_eq!(media.segments.len(), 1);
    assert_eq!(io.requests.len(), 2);
    assert!(io.requests.iter().all(|(_, at, _)| *at == began + STARTUP_PLAYLIST_ALLOWANCE));
}

#[test]
fn pure_manifest_retry_never_renews_the_original_absolute_deadline() {
    let failure = transient_playlist_failure(TraceOutcome::Deadline);
    let mut io = FakePlaylistFetch::new(vec![
        (Duration::from_secs(5), Err(failure)),
        (Duration::from_secs(5), Err(failure)),
        (Duration::from_millis(4_400), Err(failure)),
    ]);
    let began = io.now;
    let terminal = fetch_with_retry(&mut io, began + Duration::from_secs(90), PlaylistStage::Playback).unwrap_err();
    assert_eq!(terminal.outcome, TraceOutcome::Deadline);
    assert_eq!(io.deadlines, vec![began + Duration::from_secs(15); 3]);
    assert_eq!(io.now.duration_since(began), Duration::from_secs(15));
    assert_eq!(io.retries, vec![1, 2]);
    assert!(io.steps.is_empty());
}

#[test]
fn pure_manifest_retry_does_not_shorten_a_valid_cold_proxy_response() {
    for stage in [PlaylistStage::Initial, PlaylistStage::Selected, PlaylistStage::Playback] {
        let response_time = if matches!(stage, PlaylistStage::Initial | PlaylistStage::Selected) {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(12)
        };
        let mut io = FakePlaylistFetch::new(vec![(response_time, Ok(playlist_response()))]);
        let began = io.now;
        assert_eq!(fetch_with_retry(&mut io, began + Duration::from_secs(60), stage).unwrap(), playlist_response());
        let outer = if matches!(stage, PlaylistStage::Initial | PlaylistStage::Selected) { STARTUP_PLAYLIST_ALLOWANCE.as_secs() } else { 15 };
        assert_eq!(io.deadlines, vec![began + Duration::from_secs(outer)]);
        assert_eq!(io.now.duration_since(began), response_time);
        assert!(io.waits.is_empty());
        assert!(io.retries.is_empty());
    }
}

#[test]
fn pure_manifest_retry_stops_after_three_fast_failures_with_budget_remaining() {
    let failure = transient_playlist_failure(TraceOutcome::ServerState);
    let mut io = FakePlaylistFetch::new(vec![
        (Duration::from_millis(1), Err(failure)),
        (Duration::from_millis(1), Err(failure)),
        (Duration::from_millis(1), Err(failure)),
        (Duration::ZERO, Ok(playlist_response())),
    ]);
    let began = io.now;
    assert!(fetch_with_retry(&mut io, began + Duration::from_secs(15), PlaylistStage::Playback).is_err());
    assert_eq!(io.deadlines.len(), 3);
    assert_eq!(io.retries, vec![1, 2]);
    assert_eq!(io.now.duration_since(began), Duration::from_millis(603));
    assert_eq!(io.steps.len(), 1, "a bounded burst cannot reach a fourth request");
}

#[test]
fn pure_manifest_retry_keeps_short_outer_deadline_and_terminal_body_reason() {
    let failure = FetchFailure { reason: "HLS playlist body transfer timed out",
        outcome: TraceOutcome::Deadline, cancelled: false };
    let mut io = FakePlaylistFetch::new(vec![(Duration::from_millis(60), Err(failure))]);
    let began = io.now;
    let terminal = fetch_with_retry(&mut io, began + Duration::from_millis(60), PlaylistStage::Playback).unwrap_err();
    assert_eq!(terminal.reason, failure.reason);
    assert_eq!(io.deadlines, vec![began + Duration::from_millis(60)]);
    assert!(io.waits.is_empty());
    assert!(io.retries.is_empty());
}

#[test]
fn pure_manifest_retry_leaves_shared_readers_single_attempt() {
    let mut io = FakePlaylistFetch::new(vec![(Duration::from_millis(1),
        Err(transient_playlist_failure(TraceOutcome::ServerState)))]);
    let deadline = io.now + Duration::from_secs(15);
    assert!(fetch_with_retry(&mut io, deadline, PlaylistStage::Shared).is_err());
    assert_eq!(io.deadlines, vec![deadline]);
    assert!(io.waits.is_empty());
}

#[test]
fn pure_manifest_retry_refuses_unknown_parse_auth_and_trust_causes() {
    for (reason, outcome, cancelled) in [
        ("HLS playlist server returned HTTP 401", TraceOutcome::Refused, false),
        ("HLS playlist server returned HTTP 403", TraceOutcome::Refused, false),
        ("HLS playlist server returned HTTP 404", TraceOutcome::Refused, false),
        ("HLS playlist network transport failed", TraceOutcome::Refused, false),
        ("HLS playlist is not UTF-8", TraceOutcome::Refused, false),
        ("HLS playlist local transport failed", TraceOutcome::Inconclusive, false),
        ("HLS request cancelled", TraceOutcome::Refused, true),
    ] {
        let failure = FetchFailure { reason, outcome, cancelled };
        let mut io = FakePlaylistFetch::new(vec![(Duration::ZERO, Err(failure))]);
        let deadline = io.now + Duration::from_secs(15);
        let terminal = fetch_with_retry(&mut io, deadline, PlaylistStage::Selected).unwrap_err();
        assert_eq!(terminal.reason, reason);
        assert_eq!(io.deadlines.len(), 1);
        assert!(io.waits.is_empty());
        assert!(io.retries.is_empty());
    }
}

#[test]
fn pure_manifest_retry_cancellation_prevents_first_or_next_open_and_late_success() {
    let failure = transient_playlist_failure(TraceOutcome::Transport);
    let mut already_cancelled = FakePlaylistFetch::new(Vec::new());
    already_cancelled.cancelled = true;
    let deadline = already_cancelled.now + Duration::from_secs(15);
    assert!(fetch_with_retry(&mut already_cancelled, deadline, PlaylistStage::Initial).unwrap_err().cancelled);
    assert!(already_cancelled.deadlines.is_empty());

    let mut during_wait = FakePlaylistFetch::new(vec![(Duration::ZERO, Err(failure))]);
    during_wait.cancel_on_wait = true;
    let deadline = during_wait.now + Duration::from_secs(15);
    assert!(fetch_with_retry(&mut during_wait, deadline, PlaylistStage::Playback).unwrap_err().cancelled);
    assert_eq!(during_wait.deadlines.len(), 1);
    assert_eq!(during_wait.waits.len(), 1);

    let mut on_response = FakePlaylistFetch::new(vec![(Duration::ZERO, Ok(playlist_response()))]);
    on_response.cancel_after_attempt = true;
    let deadline = on_response.now + Duration::from_secs(15);
    assert!(fetch_with_retry(&mut on_response, deadline, PlaylistStage::Selected).unwrap_err().cancelled);
    assert_eq!(on_response.deadlines.len(), 1);
}

#[test]
fn pure_preparation_transport_reason_cannot_be_borrowed_by_trust_or_unknown_failures() {
    use crate::curlio::OpenErr;
    let transient = "HLS playlist transient transport failed";
    // The same old display reason covered both checked network and TLS errors.
    // Only the former carries the new closed retry evidence across inspection.
    for error in [OpenErr::Transport(6), OpenErr::Transport(18), OpenErr::Transport(56)] {
        let failure = FetchFailure { reason: "HLS playlist network transport failed",
            outcome: super::super::hls_curl_open_outcome(error), cancelled: false };
        assert_eq!(failure.preparation_reason(), transient);
    }
    for error in [OpenErr::Transport(60), OpenErr::Transport(35), OpenErr::Transport(999),
        OpenErr::Status(401), OpenErr::Status(403), OpenErr::RangeIgnored, OpenErr::Local] {
        let failure = FetchFailure { reason: "HLS playlist network transport failed",
            outcome: super::super::hls_curl_open_outcome(error), cancelled: false };
        assert_eq!(failure.preparation_reason(), failure.reason);
        assert_ne!(failure.preparation_reason(), transient);
    }
    let truncated = FetchFailure { reason: "Truncated HLS response", outcome: TraceOutcome::Transport, cancelled: false };
    assert_eq!(truncated.preparation_reason(), transient);
    assert_eq!(FetchFailure { outcome: TraceOutcome::Inconclusive, ..truncated }.preparation_reason(), "Truncated HLS response");
    assert_eq!(FetchFailure { cancelled: true, ..truncated }.preparation_reason(), "Truncated HLS response");
}

fn live_manifest(url: &str) -> (String, String) {
    (url.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:100\n#EXTINF:2,\npart.ts\n".into())
}
fn master_manifest(url: &str, child: &str) -> (String, String) {
    (url.into(), format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\n{child}\n"))
}

#[test]
fn pure_inspected_source_retains_master_only_for_plain_live_playback() {
    let master = "https://fixture.invalid/master.m3u8";
    let selected = "https://fixture.invalid/old-session/media.m3u8";
    for (ended, presentation, expected) in [(false, false, master), (true, false, selected),
        (false, true, selected), (true, true, selected)] {
        assert_eq!(inspected_hls_source(master, selected, ended, presentation), expected);
    }
}

#[test]
fn pure_redirect_landing_resolves_children_without_replacing_the_logical_input() {
    let input = "https://fixture.invalid/channels/entry";
    let landed = "https://fixture.invalid/ephemeral-client/master";
    let Playlist::Master(variants) = parse(landed,
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nselected\n").unwrap() else {
        panic!("master fixture");
    };
    let selected = &variants[0].url;
    assert_eq!(selected, "https://fixture.invalid:443/ephemeral-client/selected");
    assert_eq!(inspected_hls_source(input, selected, false, false), input,
        "plain live replay returns to the admitted entry, never an ephemeral redirect");
    assert_eq!(inspected_hls_source(input, selected, true, false), selected);
    assert_eq!(inspected_hls_source(input, selected, false, true), selected);
}

#[test]
fn pure_plain_live_bootstrap_uses_fresh_master_child_and_freezes_its_landed_media_url() {
    let master = "https://fixture.invalid/channel/master.m3u8";
    let stale = "https://fixture.invalid/old-session/media.m3u8";
    let selected = "https://fixture.invalid:443/new-session/media.m3u8";
    let landed = "https://cdn.fixture.invalid/new-session/index.m3u8";
    let mut io = FakePlaylistFetch::new(vec![
        (Duration::from_secs(1), Ok((master.into(), concat!(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=200\n/new-session/high.m3u8\n",
            "#EXT-X-STREAM-INF:BANDWIDTH=100\n/new-session/media.m3u8\n").into()))),
        (Duration::from_secs(1), Ok(live_manifest(landed))),
    ]);
    let began = io.now;
    let source = inspected_hls_source(master, stale, false, false);
    let (media_url, media) = initial_playback_media(source, true, began + Duration::from_secs(3), &mut io).unwrap();
    assert_eq!(media_url, landed);
    assert_eq!(io.requests, vec![("https://fixture.invalid:443/channel/master.m3u8".into(), began + Duration::from_secs(3), 0),
        (selected.into(), began + Duration::from_secs(3), 1)]);
    assert_eq!(media.segments.len(), 1);
    assert_eq!(media.segments[0].inner.resource.path, "/new-session/part.ts");
    assert!(!media.ended);
    assert!(io.requests.iter().all(|(url, _, _)| url != stale));
    assert!(matches!(playback_media_refresh(&media_url,
        &master_manifest(landed, "/another-session/media.m3u8").1),
        Err(HlsExit::Failed("HLS media address became a master playlist"))),
        "an established media refresh never creates another provider session");
}

#[test]
fn expired_live_provider_session_resolves_the_source_again_for_the_next_playlist() {
    let source = "https://fixture.invalid/channel/master.m3u8";
    let stale = "https://fixture.invalid/old-session/media.m3u8";
    let selected = "https://fixture.invalid:443/new-session/media.m3u8";
    let landed = "https://fixture.invalid/new-session/index.m3u8";
    let refusals = [
        Ok((stale.into(), "<h1>Forbidden (No client session found)</h1>".into())),
        Err(FetchFailure {
            reason: "HLS playlist server returned HTTP 403", outcome: TraceOutcome::Refused, cancelled: false,
        }),
    ];
    for refusal in refusals {
        let mut io = FakePlaylistFetch::new(vec![
            (Duration::from_secs(1), refusal),
            (Duration::from_secs(1), Ok(master_manifest(source, "/new-session/media.m3u8"))),
            (Duration::from_secs(1), Ok(live_manifest(landed))),
        ]);
        let mut media_url = stale.to_string();
        let deadline = io.now + Duration::from_secs(15);
        let (renewed, media) = refresh_playback_media(source, &mut media_url, true, deadline, &mut io).unwrap();
        assert_eq!(renewed, landed);
        assert_eq!(media_url, landed);
        assert_eq!(media.segments.len(), 1);
        assert!(!media.ended);
        assert_eq!(io.requests, vec![
            (stale.into(), deadline, 0),
            ("https://fixture.invalid:443/channel/master.m3u8".into(), deadline, 0),
            (selected.into(), deadline, 1),
        ]);
    }
}

#[test]
fn finite_and_presentation_refresh_keep_their_terminal_playlist_errors() {
    let selected = "https://fixture.invalid/selected/media.m3u8";
    for (refusal, expected) in [
        ((selected.into(), "<h1>Forbidden (No client session found)</h1>".into()), "Invalid HLS playlist header"),
        (master_manifest(selected, "/another-session/media.m3u8"), "HLS media address became a master playlist"),
    ] {
        let mut io = FakePlaylistFetch::new(vec![(Duration::ZERO, Ok(refusal))]);
        let mut media_url = selected.to_string();
        let deadline = io.now + Duration::from_secs(15);
        assert!(matches!(refresh_playback_media(selected, &mut media_url, false, deadline, &mut io),
            Err(HlsExit::Failed(reason)) if reason == expected));
        assert_eq!(media_url, selected);
        assert_eq!(io.requests.len(), 1, "finite and presentation inputs never follow a fresh master");
    }
}

#[test]
fn the_playback_start_reuses_the_admission_media_playlist_without_a_second_walk() {
    // The admission note is one process-global slot: a test that leaves it alone is a test
    // another thread's note can finish under (external_hls.rs's `ADMITTED_MEDIA`).
    let _serial = ott_base::testlock::serial();
    let source = "https://fixture.invalid/channel.m3u8";
    let (landed, text) = live_manifest("https://fixture.invalid/channel/edge.m3u8");
    note_admitted_media(source, &landed, &text);
    // No fetch is scripted: a start that walked would fail with an empty list of steps.
    let mut io = FakePlaylistFetch::new(Vec::new());
    let deadline = io.now + Duration::from_secs(15);
    let (media_url, media) = initial_playback_media(source, true, deadline, &mut io)
        .expect("the admitted media playlist starts playback");
    assert_eq!(media_url, landed);
    assert_eq!(media.segments.len(), 1);
    assert!(io.requests.is_empty(), "no second master->variant walk: {:?}", io.requests);
}

#[test]
fn a_second_start_of_the_same_source_reuses_the_note_it_still_holds() {
    let _serial = ott_base::testlock::serial();
    let source = "https://fixture.invalid/channel.m3u8";
    let (landed, text) = live_manifest("https://fixture.invalid/channel/edge.m3u8");
    for start in 1..=2 {
        // Re-noted per start: the note is the admission's, and the second walk is the one
        // this test rules out, not a note older than ADMITTED_MEDIA_MAX_AGE_S by wall clock.
        note_admitted_media(source, &landed, &text);
        let mut io = FakePlaylistFetch::new(Vec::new());
        let deadline = io.now + Duration::from_secs(15);
        let (_, media) = initial_playback_media(source, true, deadline, &mut io)
            .unwrap_or_else(|_| panic!("start {start} reuses the admission note"));
        assert_eq!(media.segments.len(), 1);
        assert!(io.requests.is_empty(), "start {start} walks: {:?}", io.requests);
    }
}

#[test]
fn admission_reuse_ignores_rotating_token_but_not_profile_changes() {
    let _serial = ott_base::testlock::serial();
    let (landed, text) = live_manifest("https://fixture.invalid/channel/edge.m3u8");
    note_admitted_media(
        "https://fixture.invalid/channel.m3u8?token=old&profile=hd",
        &landed,
        &text,
    );
    let mut rotated = FakePlaylistFetch::new(Vec::new());
    assert!(initial_playback_media(
        "https://fixture.invalid/channel.m3u8?token=new&profile=hd",
        true,
        rotated.now + Duration::from_secs(3),
        &mut rotated,
    ).is_ok());
    assert!(rotated.requests.is_empty(), "a rotated provider token must not defeat reuse");

    note_admitted_media(
        "https://fixture.invalid/channel.m3u8?token=old&profile=hd",
        &landed,
        &text,
    );
    let mut changed = FakePlaylistFetch::new(vec![
        (Duration::ZERO, Ok((landed.clone(), text.clone()))),
    ]);
    assert!(initial_playback_media(
        "https://fixture.invalid/channel.m3u8?token=new&profile=sd",
        true,
        changed.now + Duration::from_secs(3),
        &mut changed,
    ).is_ok());
    assert_eq!(changed.requests.len(), 1, "a profile change must invalidate reuse");
}

#[test]
fn an_admission_note_for_another_source_or_a_master_playlist_falls_back_to_the_walk() {
    let _serial = ott_base::testlock::serial();
    let source = "https://fixture.invalid/channel.m3u8";
    let (landed, live_text) = live_manifest("https://fixture.invalid/channel/edge.m3u8");
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\n/other.m3u8\n";
    for note in [("https://fixture.invalid/other.m3u8", landed.as_str(), live_text.as_str()),
        (source, landed.as_str(), master)]
    {
        note_admitted_media(note.0, note.1, note.2);
        let mut io = FakePlaylistFetch::new(vec![
            (Duration::from_secs(1), Ok((landed.clone(), live_text.clone()))),
        ]);
        let deadline = io.now + Duration::from_secs(15);
        let (_, media) = initial_playback_media(source, true, deadline, &mut io)
            .expect("a foreign or master note falls back to the walk");
        assert_eq!(media.segments.len(), 1);
        assert_eq!(io.requests.len(), 1, "the walk is the fallback: {:?}", io.requests);
    }
}

#[test]
fn pure_live_bootstrap_keeps_the_existing_four_document_nesting_limit() {
    for master_count in [3, 4] {
        let source = "https://fixture.invalid/level0.m3u8";
        let mut steps = Vec::new();
        for level in 0..master_count {
            steps.push((Duration::from_millis(1), Ok(master_manifest(
                &format!("https://fixture.invalid/level{level}.m3u8"),
                &format!("/level{}.m3u8", level + 1)))));
        }
        steps.push((Duration::from_millis(1), Ok(live_manifest(
            &format!("https://fixture.invalid/level{master_count}.m3u8")))));
        let mut io = FakePlaylistFetch::new(steps);
        let deadline = io.now + Duration::from_secs(3);
        let result = initial_playback_media(source, true, deadline, &mut io);
        if master_count == 3 {
            assert!(result.is_ok());
            assert!(io.steps.is_empty());
        } else {
            assert!(matches!(result, Err(HlsExit::Failed("HLS playlist nesting exceeds limit"))));
            assert_eq!(io.steps.len(), 1, "never issue a fifth request");
        }
        assert_eq!(io.requests.len(), 4);
        assert!(io.requests.iter().all(|(_, at, _)| *at == deadline));
    }
}

#[test]
fn pure_live_bootstrap_cannot_renew_the_budget_at_a_selected_child() {
    let master = "https://fixture.invalid/master.m3u8";
    let mut io = FakePlaylistFetch::new(vec![
        (Duration::from_secs(2), Ok(master_manifest(master, "/selected.m3u8"))),
        (Duration::from_secs(1), Err(transient_playlist_failure(TraceOutcome::Deadline))),
    ]);
    let began = io.now;
    assert!(matches!(initial_playback_media(master, true, began + Duration::from_secs(90), &mut io),
        Err(HlsExit::OpenFailed { outcome: TraceOutcome::Deadline, .. })));
    assert_eq!(io.now.duration_since(began), Duration::from_secs(3),
        "the scripted selected-child failure is terminal even inside the 30-second allowance");
    assert_eq!(io.requests.len(), 2);
    assert!(io.requests.iter().all(|(_, at, _)| *at == began + STARTUP_PLAYLIST_ALLOWANCE));
}

#[test]
fn pure_live_bootstrap_cancellation_and_deadline_prevent_another_child_request() {
    let master = "https://fixture.invalid/master.m3u8";
    let mut retired = FakePlaylistFetch::new(Vec::new());
    retired.cancelled = true;
    let deadline = retired.now + Duration::from_secs(15);
    assert!(matches!(initial_playback_media(master, true, deadline, &mut retired), Err(HlsExit::Aborted)));
    assert!(retired.requests.is_empty());
    let mut after_master = FakePlaylistFetch::new(vec![
        (Duration::ZERO, Ok(master_manifest(master, "/selected.m3u8"))),
    ]);
    after_master.cancel_after_attempt = true;
    let deadline = after_master.now + Duration::from_secs(15);
    assert!(matches!(initial_playback_media(master, true, deadline, &mut after_master), Err(HlsExit::Aborted)));
    assert_eq!(after_master.requests.len(), 1);
    let mut exhausted = FakePlaylistFetch::new(vec![
        (Duration::from_secs(3), Ok(master_manifest(master, "/selected.m3u8"))),
    ]);
    let deadline = exhausted.now + Duration::from_secs(3);
    assert!(matches!(initial_playback_media(master, true, deadline, &mut exhausted),
        Err(HlsExit::OpenFailed { outcome: TraceOutcome::Deadline, .. })));
    assert_eq!(exhausted.requests.len(), 1);
}

#[test]
fn pure_live_bootstrap_preserves_presentation_auth_and_parse_refusals() {
    let master = "https://fixture.invalid/master.m3u8";
    let mut presentation = FakePlaylistFetch::new(vec![
        (Duration::ZERO, Ok(master_manifest(master, "/selected.m3u8"))),
    ]);
    let deadline = presentation.now + Duration::from_secs(15);
    assert!(matches!(initial_playback_media(master, false, deadline, &mut presentation),
        Err(HlsExit::Failed("HLS media address became a master playlist"))));
    assert_eq!(presentation.requests.len(), 1);
    let mut auth = FakePlaylistFetch::new(vec![(Duration::ZERO, Err(FetchFailure {
        reason: "HLS playlist server returned HTTP 403", outcome: TraceOutcome::Refused, cancelled: false,
    }))]);
    let deadline = auth.now + Duration::from_secs(15);
    assert!(matches!(initial_playback_media(master, true, deadline, &mut auth),
        Err(HlsExit::OpenFailed { outcome: TraceOutcome::Refused, .. })));
    assert_eq!(auth.requests.len(), 1);
    let mut malformed = FakePlaylistFetch::new(vec![(Duration::ZERO, Ok((master.into(), "not a manifest".into())))]);
    let deadline = malformed.now + Duration::from_secs(15);
    assert!(matches!(initial_playback_media(master, true, deadline, &mut malformed),
        Err(HlsExit::Failed("Invalid HLS playlist header"))));
    assert_eq!(malformed.requests.len(), 1);
}

struct Server {
    url: String,
    count: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn start(
        status: u16,
        header_delay: Duration,
        body_delay: Duration,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Self {
        Self::script(
            vec![(
                status,
                b"#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\npart.ts\n#EXT-X-ENDLIST\n".to_vec(),
            )],
            header_delay,
            body_delay,
            cancel,
        )
    }

    fn script(
        responses: Vec<(u16, Vec<u8>)>,
        header_delay: Duration,
        body_delay: Duration,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Self {
        assert!(!responses.is_empty());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                let Ok((mut socket, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut header = Vec::new();
                let mut byte = [0];
                while header.len() < 8192 && !header.ends_with(b"\r\n\r\n") {
                    if socket.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    header.push(byte[0]);
                }
                let request = seen.fetch_add(1, Ordering::Release);
                let (status, body) = &responses[request.min(responses.len() - 1)];
                if let Some(cancel) = &cancel {
                    cancel.store(true, Ordering::Release);
                }
                std::thread::sleep(header_delay);
                if *status == 0 {
                    continue;
                } // Close before a response: real transport failure.
                let location = if *status == 302 { "Location: /landing/manifest\r\n" } else { "" };
                let response = format!(
                    "HTTP/1.1 {status} Fixture\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes());
                std::thread::sleep(body_delay);
                let _ = socket.write_all(body);
            }
        });
        Self {
            url: format!("http://{addr}/private-path-sentinel?q=private-query-sentinel"),
            count,
            stop,
            worker: Some(worker),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn curl() -> ott_base::testlock::Serial {
    let serial = ott_base::testlock::serial();
    assert!(ott_net::net::global_init());
    assert!(
        crate::curlio::available(),
        "loopback tests require host libcurl"
    );
    serial
}

fn captured(
    f: impl FnOnce() -> Result<(String, String), &'static str>,
) -> (Result<(String, String), &'static str>, Vec<String>) {
    ott_base::eventlog::with_private_log(|| {
        let result = f();
        let log = std::fs::read_to_string(ott_base::eventlog::events_log()).unwrap_or_default();
        let lines: Vec<_> = log
            .lines()
            .filter(|line| line.contains("hls: playlist stage="))
            .map(str::to_owned)
            .collect();
        for line in &lines {
            assert!(
                !line.contains("127.0.0.1")
                    && !line.contains("private-path-sentinel")
                    && !line.contains("private-query-sentinel")
                    && !line.contains("q="),
                "{line}"
            );
            assert!(line.contains("elapsed_ms="), "{line}");
        }
        (result, lines)
    })
}

#[test]
fn real_inspection_labels_master_then_selected_playlist_failure() {
    let _serial = curl();
    let server = Server::script(
        vec![
            (
                200,
                b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\n/selected?q=private-query-sentinel\n"
                    .to_vec(),
            ),
            (403, b"private-response-sentinel".to_vec()),
        ],
        Duration::ZERO,
        Duration::ZERO,
        None,
    );
    let (result, lines) = captured(|| {
        inspect(&server.url, Arc::new(AtomicBool::new(false)))
            .map(|_| (String::new(), String::new()))
    });
    assert_eq!(result.unwrap_err(), "HLS playlist server returned HTTP 403");
    assert_eq!(
        server.count.load(Ordering::Acquire),
        2,
        "one master and one selected request, no retry"
    );
    assert!(lines
        .iter()
        .any(|line| line.contains("stage=initial depth=0 phase=complete")));
    assert!(lines
        .iter()
        .any(|line| line.contains("stage=selected depth=1 phase=open")
            && line.contains("kind=http code=403")));
    assert!(!lines
        .iter()
        .any(|line| line.contains("private-response-sentinel")));
}

#[test]
fn playlist_http_rejections_keep_static_causes_and_only_transient_statuses_retry() {
    let _serial = curl();
    for (status, message) in [
        (401, "HLS playlist server returned HTTP 401"),
        (403, "HLS playlist server returned HTTP 403"),
        (404, "HLS playlist server returned HTTP 404"),
        (429, "HLS playlist server returned HTTP 429"),
        (503, "HLS playlist server returned a server error"),
    ] {
        let server = Server::start(status, Duration::ZERO, Duration::ZERO, None);
        let cancelled = AtomicBool::new(false);
        let (result, lines) = captured(|| {
            fetch_traced(
                &server.url,
                &mut Owner::Inspect(&cancelled),
                Instant::now() + Duration::from_secs(2),
                PlaylistStage::Selected,
                1,
            )
        });
        assert_eq!(result.unwrap_err(), message);
        assert_eq!(server.count.load(Ordering::Acquire), if matches!(status, 429 | 503) { 2 } else { 1 });
        assert!(lines
            .iter()
            .any(|line| line.contains("stage=selected depth=1 phase=open")
                && line.contains(&format!("kind=http code={status}"))));
    }
}

#[test]
fn playlist_header_and_body_deadlines_remain_distinct_and_bounded() {
    let _serial = curl();
    for (header, body, stage, message, phase) in [
        (
            180,
            0,
            PlaylistStage::Initial,
            "Initial HLS playlist request timed out",
            "open",
        ),
        (
            180,
            0,
            PlaylistStage::Selected,
            "Selected HLS playlist request timed out",
            "open",
        ),
        (
            0,
            180,
            PlaylistStage::Selected,
            "HLS playlist body transfer timed out",
            "body",
        ),
    ] {
        let server = Server::start(
            200,
            Duration::from_millis(header),
            Duration::from_millis(body),
            None,
        );
        let cancelled = AtomicBool::new(false);
        let began = Instant::now();
        let (result, lines) = captured(|| {
            fetch_traced(
                &server.url,
                &mut Owner::Inspect(&cancelled),
                began + Duration::from_millis(60),
                stage,
                1,
            )
        });
        assert_eq!(result.unwrap_err(), message);
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "deadline must not wait for the fixture body"
        );
        assert_eq!(server.count.load(Ordering::Acquire), 1);
        assert!(
            lines
                .iter()
                .any(|line| line.contains(&format!("phase={phase}"))
                    && line.contains("kind=deadline"))
        );
    }
}

#[test]
fn cancelled_inspection_keeps_cancellation_without_waiting_or_retrying() {
    let _serial = curl();
    let cancelled = Arc::new(AtomicBool::new(false));
    let server = Server::start(
        200,
        Duration::from_millis(180),
        Duration::ZERO,
        Some(cancelled.clone()),
    );
    let (result, lines) = captured(|| {
        fetch_traced(
            &server.url,
            &mut Owner::Inspect(&cancelled),
            Instant::now() + Duration::from_secs(2),
            PlaylistStage::Selected,
            1,
        )
    });
    assert_eq!(result.unwrap_err(), "HLS request cancelled");
    assert!(lines.iter().any(|line| line.contains("kind=cancelled")));
    assert_eq!(server.count.load(Ordering::Acquire), 1);
    let (again, _) = captured(|| fetch(&server.url, &mut Owner::Inspect(&cancelled)));
    assert_eq!(again.unwrap_err(), "HLS request cancelled");
    assert_eq!(
        server.count.load(Ordering::Acquire),
        1,
        "retired request cannot start another open"
    );
}

#[test]
fn playlist_transport_failure_is_not_http_or_timeout_and_success_is_unchanged() {
    let _serial = curl();
    for status in [0, 200] {
        let server = Server::start(status, Duration::ZERO, Duration::ZERO, None);
        let cancelled = AtomicBool::new(false);
        let (result, lines) = captured(|| fetch(&server.url, &mut Owner::Inspect(&cancelled)));
        if status == 0 {
            assert_eq!(result.unwrap_err(), "HLS playlist transient transport failed");
            assert!(lines
                .iter()
                .any(|line| line.contains("phase=open") && line.contains("kind=transport code=")));
        } else {
            let (landed, text) = result.unwrap();
            assert_eq!(landed, server.url);
            assert!(matches!(parse(&landed, &text), Ok(Playlist::Media(_))));
            assert!(
                lines.is_empty(),
                "shared refresh success must not produce ongoing telemetry"
            );
        }
        assert_eq!(server.count.load(Ordering::Acquire), 1);
        if status == 200 {
            let (result, lines) = captured(|| {
                fetch_traced(
                    &server.url,
                    &mut Owner::Inspect(&cancelled),
                    Instant::now() + Duration::from_secs(2),
                    PlaylistStage::Initial,
                    0,
                )
            });
            assert!(result.is_ok());
            assert_eq!(
                lines.len(),
                2,
                "initial acquisition keeps bounded open/complete timings"
            );
            assert!(lines
                .iter()
                .any(|line| line.contains("stage=initial depth=0 phase=complete")));
            assert_eq!(server.count.load(Ordering::Acquire), 2);
        }
    }
}

#[test]
fn open_error_mapping_is_closed_for_every_transport_variant() {
    use crate::curlio::OpenErr;
    let _serial = ott_base::testlock::serial();
    ott_base::eventlog::with_private_log(|| {
        let trace = FetchTrace {
            stage: PlaylistStage::Shared,
            depth: 0,
            started: Instant::now(),
        };
        for (error, message) in [
            (OpenErr::Deadline, "HLS playlist request timed out"),
            (OpenErr::Aborted, "HLS request cancelled"),
            (OpenErr::Stopped, "HLS request cancelled"),
            (
                OpenErr::Status(418),
                "HLS playlist server returned an HTTP error",
            ),
            (
                OpenErr::Transport(6),
                "HLS playlist network transport failed",
            ),
            (OpenErr::Multi(1), "HLS playlist local transport failed"),
            (OpenErr::Local, "HLS playlist local transport setup failed"),
            (OpenErr::Unavailable, "HLS transport unavailable"),
            (
                OpenErr::RangeIgnored,
                "HLS playlist server refused the requested byte range",
            ),
        ] {
            assert_eq!(trace.open_error(error).reason, message);
        }
    });
}

/// Model extensionless sniffing: the transport has already validated headers
/// and consumed a prefix before handing the exact response to HLS inspection.
fn opened_prefix(url: &str, cancel: &Arc<AtomicBool>, deadline: Instant)
    -> (Box<crate::curlio::CurlSource>, Vec<u8>)
{
    let mut owner = Owner::Inspect(cancel);
    let (mut source, _) = crate::curlio::CurlSource::open_private_checked(url, 0, Some(deadline), &mut owner).unwrap();
    let mut prefix = [0; 16];
    let n = source.read_until(&mut prefix, Some(deadline), &mut owner);
    assert!(n > 0);
    (source, prefix[..n as usize].to_vec())
}

#[test]
fn sniffed_master_reuses_its_response_and_fetches_selected_only_once() {
    let _serial = curl();
    let server = Server::script(vec![
        (200, b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\n/selected\n".to_vec()),
        (403, b"private-response-sentinel".to_vec()),
    ], Duration::ZERO, Duration::ZERO, None);
    let cancel = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(2);
    let (source, prefix) = opened_prefix(&server.url, &cancel, deadline);
    let (result, lines) = captured(|| inspect_opened(&server.url, source, prefix, deadline, cancel)
        .map(|_| (String::new(), String::new())));
    assert_eq!(result.unwrap_err(), "HLS playlist server returned HTTP 403");
    assert_eq!(server.count.load(Ordering::Acquire), 2,
        "one already-open master and one selected playlist; never a master refetch");
    assert!(lines.iter().any(|line| line.contains("stage=initial depth=0 phase=complete")));
    assert!(lines.iter().any(|line| line.contains("stage=selected depth=1 phase=open") && line.contains("code=403")));
}

#[test]
fn sniffed_manifest_still_validates_body_and_honours_cancel_without_refetch() {
    let _serial = curl();
    for cancelled in [false, true] {
        let server = Server::script(vec![(200, b"#EXTM3U\n#EXT-X-TARGETDURATION:not-a-number\n".to_vec())],
            Duration::ZERO, Duration::ZERO, None);
        let cancel = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + Duration::from_secs(2);
        let (source, prefix) = opened_prefix(&server.url, &cancel, deadline);
        cancel.store(cancelled, Ordering::Relaxed);
        let result = inspect_opened(&server.url, source, prefix, deadline, cancel);
        assert_eq!(result.unwrap_err(), if cancelled { "HLS request cancelled" } else { "Invalid HLS target duration" });
        assert_eq!(server.count.load(Ordering::Acquire), 1);
    }
}


#[test]
fn sniffed_redirect_response_keeps_landed_url_without_reopening_it() {
    let _serial = curl();
    let server = Server::script(vec![
        (302, Vec::new()),
        (200, b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nselected\n".to_vec()),
        (404, Vec::new()),
    ], Duration::ZERO, Duration::ZERO, None);
    let cancel = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(2);
    let (source, prefix) = opened_prefix(&server.url, &cancel, deadline);
    assert!(source.effective_url().ends_with("/landing/manifest"));
    let result = inspect_opened(&server.url, source, prefix, deadline, cancel);
    assert_eq!(result.unwrap_err(), "HLS playlist server returned HTTP 404");
    assert_eq!(server.count.load(Ordering::Acquire), 3,
        "redirect, its admitted master body, then the selected playlist exactly once");
}

struct ProducerStateReset;
impl Drop for ProducerStateReset {
    fn drop(&mut self) {
        SHARED.reset_session();
        PUSHED_ANY.store(false, Ordering::Relaxed);
    }
}

#[test]
fn live_refresh_http_failure_keeps_checked_cause_through_producer_settlement() {
    let _serial = curl();
    let _reset = ProducerStateReset;
    for (status, expected) in [(503, TraceOutcome::ServerState), (429, TraceOutcome::ServerState),
        (401, TraceOutcome::Refused), (403, TraceOutcome::Refused), (404, TraceOutcome::Refused),
        (501, TraceOutcome::Refused), (505, TraceOutcome::Refused), (511, TraceOutcome::Refused),
        (0, TraceOutcome::Transport)] {
        SHARED.reset_session();
        let epoch = SHARED.begin_native_session().unwrap();
        // The worker already fed earlier segments. Its next real checked HTTP
        // refresh fails before another segment/decoder is acquired.
        PUSHED_ANY.store(true, Ordering::Relaxed);
        let server = Server::start(status, Duration::ZERO, Duration::ZERO, None);
        let mut video = crate::aq::aq_new(1024);
        let mut audio = crate::aq::aq_new(1024);
        let mut stream = ott_net::stream::http_stream_boxed();
        let result = demux_video(&server.url, "h264", "aac", None,
            &mut *video, &mut *audio, &mut *stream, None);
        ott_net::stream::http_close(&mut *stream);
        crate::aq::aq_destroy(&mut *video);
        crate::aq::aq_destroy(&mut *audio);
        assert!(matches!(&result, Err(HlsExit::OpenFailed { outcome, .. }) if *outcome == expected));
        super::super::settle_hls_demux(epoch, Ok(result));
        assert_eq!(SHARED.io_failure(), Some(IoFailureDetails::Hls {
            exit: DemuxExitClass::HlsPlaylistFetchFailed, outcome: Some(expected),
        }));
        assert!(SHARED.demux_io_failed.load(Ordering::Acquire));
        assert!(!SHARED.demux_failed.load(Ordering::Acquire));
        assert_eq!(server.count.load(Ordering::Acquire),
            if matches!(expected, TraceOutcome::ServerState | TraceOutcome::Transport) { 2 } else { 1 },
            "bounded retries stay on this manifest; no segment request or alternate source");
    }
}

#[test]
fn live_refresh_header_and_body_deadlines_survive_and_retired_owner_cannot_attribute_replacement() {
    let _serial = curl();
    let _reset = ProducerStateReset;
    for body in [false, true] {
        SHARED.reset_session();
        let epoch = SHARED.begin_native_session().unwrap();
        PUSHED_ANY.store(true, Ordering::Relaxed);
        let delay = Duration::from_millis(160);
        let server = Server::start(200, if body { Duration::ZERO } else { delay },
            if body { delay } else { Duration::ZERO }, None);
        let mut queue = crate::aq::aq_new(1024);
        let failure = fetch_traced_failure(&server.url, &mut Owner::Playback(&mut *queue),
            Instant::now() + Duration::from_millis(60), PlaylistStage::Playback, 0).unwrap_err();
        crate::aq::aq_destroy(&mut *queue);
        assert_eq!(failure.outcome, TraceOutcome::Deadline);
        let reason = failure.reason;
        super::super::settle_hls_demux(epoch, Ok(Err(failure.into_hls())));
        assert_eq!(SHARED.io_failure(), Some(IoFailureDetails::Hls {
            exit: DemuxExitClass::HlsPlaylistFetchFailed, outcome: Some(TraceOutcome::Deadline),
        }));
        assert!(SHARED.demux_io_failed.load(Ordering::Acquire));
        SHARED.reset_session();
        let replacement = SHARED.begin_native_session().unwrap();
        assert_ne!(replacement, epoch);
        super::super::settle_hls_demux(epoch, Ok(Err(HlsExit::OpenFailed {
            reason, outcome: TraceOutcome::Deadline,
        })));
        assert_eq!(SHARED.io_failure(), None);
        assert!(!SHARED.demux_io_failed.load(Ordering::Acquire));
    }
}

#[test]
fn live_refresh_trust_range_and_cancel_refusals_never_gain_transient_cause() {
    let trace = FetchTrace { stage: PlaylistStage::Playback, depth: 0, started: Instant::now() };
    use crate::curlio::OpenErr;
    for error in [OpenErr::Transport(60), OpenErr::Transport(47), OpenErr::RangeIgnored,
        OpenErr::Aborted, OpenErr::Stopped, OpenErr::Local] {
        let failure = trace.open_error(error);
        assert!(!matches!(failure.outcome,
            TraceOutcome::Transport | TraceOutcome::Deadline | TraceOutcome::ServerState));
    }
}

#[test]
fn cancelled_playback_refresh_does_not_publish_a_transport_failure() {
    let _serial = curl();
    let _reset = ProducerStateReset;
    SHARED.reset_session();
    let epoch = SHARED.begin_native_session().unwrap();
    PUSHED_ANY.store(true, Ordering::Relaxed);
    let server = Server::start(200, Duration::ZERO, Duration::ZERO, None);
    let mut queue = crate::aq::aq_new(1024);
    crate::aq::aq_abort(&mut *queue);
    let failure = fetch_traced_failure(&server.url, &mut Owner::Playback(&mut *queue),
        Instant::now() + Duration::from_secs(1), PlaylistStage::Playback, 0).unwrap_err();
    crate::aq::aq_destroy(&mut *queue);
    let result = failure.into_hls();
    assert!(matches!(result, HlsExit::Aborted));
    super::super::settle_hls_demux(epoch, Ok(Err(result)));
    assert_eq!(SHARED.io_failure(), None);
    assert!(!SHARED.demux_io_failed.load(Ordering::Acquire));
    assert_eq!(server.count.load(Ordering::Acquire), 0);
}

#[test]
fn malformed_live_refresh_cannot_gain_a_retryable_network_cause() {
    let _serial = curl();
    let _reset = ProducerStateReset;
    for body in [b"not-a-playlist".to_vec(), vec![0xff, 0xfe]] {
        SHARED.reset_session();
        let epoch = SHARED.begin_native_session().unwrap();
        PUSHED_ANY.store(true, Ordering::Relaxed);
        let server = Server::script(vec![(200, body)], Duration::ZERO, Duration::ZERO, None);
        let mut video = crate::aq::aq_new(1024);
        let mut audio = crate::aq::aq_new(1024);
        let mut stream = ott_net::stream::http_stream_boxed();
        let result = demux_video(&server.url, "h264", "aac", None,
            &mut *video, &mut *audio, &mut *stream, None);
        ott_net::stream::http_close(&mut *stream);
        crate::aq::aq_destroy(&mut *video);
        crate::aq::aq_destroy(&mut *audio);
        assert!(result.is_err());
        super::super::settle_hls_demux(epoch, Ok(result));
        assert!(matches!(SHARED.io_failure(), Some(IoFailureDetails::Hls {
            exit: DemuxExitClass::HlsPlaylistInvalid,
            outcome: None | Some(TraceOutcome::Refused),
        })));
        assert_eq!(server.count.load(Ordering::Acquire), 1);
    }
}


#[test]
fn segment_missing_after_bounded_retries_preserves_server_state_but_auth_stays_refused() {
    let _serial = curl();
    let _reset = ProducerStateReset;
    for status in [404, 401, 403] {
        SHARED.reset_session();
        let server = Server::start(status, Duration::ZERO, Duration::ZERO, None);
        let segment = crate::hls::Segment { sequence: 1, duration: Duration::from_millis(100),
            resource: resource(&server.url).unwrap() };
        let mut queue = crate::aq::aq_new(1024);
        let mut stream = ott_net::stream::http_stream_boxed();
        let mut net = HlsNet { hs: &mut *stream, curl: None };
        let mut clock = crate::hls::SegmentTimeline::default().begin(segment.duration).unwrap();
        let mut state = H264SegmentState::default();
        let start = Instant::now();
        // SAFETY: the block's pointer, alignment and lifetime preconditions are established in this scope.
        let result = unsafe { hls_demux_segment_path(&segment,
            HlsSegmentRequest { path: &segment.resource.path, transport: HlsSegmentTransport::External,
                body_limit: None, audio: None, rendition: None,
                video: HlsVideoEntry::External(&mut state), mp2: None },
            &mut clock, &mut *queue, &mut net, "", SegmentAcquisition::for_cursor(None)) };
        drop(net);
        ott_net::stream::http_close(&mut *stream);
        crate::aq::aq_destroy(&mut *queue);
        if status == 404 {
            assert!(matches!(result, Err(HlsExit::OpenFailed {
                reason: "HLS segment was not produced in time", outcome: TraceOutcome::ServerState })),
                "spent actual 404 retry state must not be erased: {:?}", result.as_ref().err());
            assert!(start.elapsed() < Duration::from_secs(2), "startup retry stayed within its short budget");
            assert_eq!(server.count.load(Ordering::Acquire), 2);
        } else {
            assert!(matches!(result, Err(HlsExit::OpenFailed { outcome: TraceOutcome::Refused, .. })),
                "authentication refusal must stay terminal: {:?}", result.as_ref().err());
            assert_eq!(server.count.load(Ordering::Acquire), 1);
        }
    }
}

#[test]
fn pure_only_admitted_plain_live_duration_can_bootstrap_a_master() {
    for duration in [None, Some(-1), Some(1), Some(12_000_000_000), Some(i64::MAX), Some(0)] {
        for presentation in [false, true] {
            let allowed = may_bootstrap_live_entry(duration, presentation);
            assert_eq!(allowed, duration == Some(0) && !presentation);
            if !allowed {
                let master = "https://fixture.invalid/entry.m3u8";
                let mut io = FakePlaylistFetch::new(vec![
                    (Duration::ZERO, Ok(master_manifest(master, "/unexpected-child.m3u8"))),
                ]);
                let deadline = io.now + Duration::from_secs(15);
                assert!(matches!(initial_playback_media(master, allowed, deadline, &mut io),
                    Err(HlsExit::Failed("HLS media address became a master playlist"))));
                assert_eq!(io.requests.len(), 1, "finite, unknown and presentation inputs cannot follow a child");
            }
        }
    }
}
