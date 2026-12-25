//! Independent HLS input. It never inherits or invents Plex authentication.
//! MPEG-TS renditions share the existing segment decoder. External AUDIO groups
//! use the separate bounded VOD/PDT joiner. Encryption, byte ranges, fMP4 maps
//! and unsupported group shapes are refused before a native Load is prepared.
use super::*;
use ott_base::checkpoint::{Checkpoint, Flow};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PLAYLIST_BYTES: usize = 1024 * 1024;
const PLAYLIST_SEGMENTS: usize = 20_000;

#[derive(Clone)]
struct Variant {
    url: String,
    bandwidth: u64,
    subtitles: Option<String>,
}
#[derive(Clone)]
struct MediaSegment {
    inner: crate::hls::Segment,
    discontinuity_sequence: u64,
}
#[derive(Clone)]
struct Media {
    segments: Vec<MediaSegment>,
    target: Duration,
    ended: bool,
    independent: bool,
}

#[derive(Clone)]
enum VideoState {
    H264(H264SegmentState),
    Hevc(super::hevc_ts::State),
}
impl VideoState {
    fn codec(&self) -> &'static str {
        match self { Self::H264(_) => "h264", Self::Hevc(_) => "hevc" }
    }
    fn fresh(codec: &str) -> Result<Self, &'static str> {
        match codec {
            "h264" => Ok(Self::H264(H264SegmentState::default())),
            "hevc" => Ok(Self::Hevc(super::hevc_ts::State::default())),
            _ => Err("Unsupported external HLS video codec"),
        }
    }
}
/// Only a completely fed segment can authorize dependent frames in its successor.
struct VideoContinuation {
    source: String,
    sequence: u64,
    discontinuity_sequence: u64,
    state: VideoState,
    clock: crate::hls::TransportClock,
}
impl VideoContinuation {
    fn contiguous(&self, source: &str, segment: &MediaSegment, video_codec: &str) -> bool {
        self.state.codec() == video_codec && self.source == source
            && self.sequence.checked_add(1) == Some(segment.inner.sequence)
            && self.discontinuity_sequence == segment.discontinuity_sequence
    }
    fn candidate(previous: Option<&Self>, source: &str, segment: &MediaSegment,
        independent: bool, video_codec: &str) -> Result<VideoState, &'static str>
    {
        if let Some(previous) = previous.filter(|previous| !independent
            && previous.contiguous(source, segment, video_codec))
        { return Ok(previous.state.clone()); }
        VideoState::fresh(video_codec)
    }
}
/// Cold entry may skip complete dependent segments, never an arbitrary decode error.
/// The first request retains its ordinary transport budget. Follow-ups share
/// one 15 s deadline, at most three total requests and the existing 64 MiB cap.
struct ColdEntrySearch {
    requests: u8,
    remaining_bytes: u64,
    binding: Option<(String, u64)>,
    deadline: Option<Instant>,
}
/// The bounded budget for in-place live-edge resyncs on one playback worker.
/// Past it, a window that keeps sliding away from the cursor is a source failure
/// and the same-source recovery ladder re-opens the channel from scratch.
const MAX_LIVE_RESYNCS: u32 = 16;

/// The bounded in-place live-edge resync decision, pure over the cursor facts.
///
/// A mid-stream live playlist whose window has slid past the committed cursor
/// resyncs to the window start in place while the budget holds. Every other
/// shape keeps the existing failure: a finite playlist's gap is real data loss,
/// a cold start has no cursor to fall behind, a pending seek supersedes this
/// producer, and a window at or before the cursor is not a resync at all.
fn live_edge_resync_allowed(
    window_start: u64,
    expected: u64,
    ended: bool,
    committed: bool,
    resyncs: u32,
    seek_pending: bool,
) -> bool {
    window_start > expected
        && !ended
        && committed
        && !seek_pending
        && resyncs < MAX_LIVE_RESYNCS
}
impl ColdEntrySearch {
    fn new() -> Self {
        Self { requests: 0, remaining_bytes: 64 * 1024 * 1024, binding: None, deadline: None }
    }
    fn begin(&mut self, source: &str, discontinuity: u64) -> Result<u64, HlsExit> {
        if self.requests >= 3 || self.remaining_bytes == 0
            || self.deadline.is_some_and(|at| Instant::now() >= at)
            || self.binding.as_ref().is_some_and(|(old, epoch)| old != source || *epoch != discontinuity)
        {
            return Err(HlsExit::Failed("HLS segment does not begin with an IDR"));
        }
        self.binding.get_or_insert_with(|| (source.to_owned(), discontinuity));
        self.requests += 1;
        Ok(self.remaining_bytes)
    }
    fn skipped(&mut self, bytes: u64) -> Result<(), HlsExit> {
        // The first complete acquisition keeps its normal HTTP budget. Only
        // follow-up entry search shares this absolute open/retry/probe/body cap.
        self.deadline.get_or_insert_with(|| Instant::now() + Duration::from_secs(15));
        self.remaining_bytes = self.remaining_bytes.checked_sub(bytes)
            .ok_or(HlsExit::Failed("HLS segment exceeds size limit"))?;
        Ok(())
    }
}
enum Playlist {
    Master(Vec<Variant>),
    Media(Media),
}

pub(super) fn uri(base: &str, value: &str) -> Result<String, &'static str> {
    let url = ott_data::ott::resolve_http_url(base, value).ok_or("Invalid HLS resource address")?;
    if base.starts_with("https:") && !url.starts_with("https:") {
        return Err("HLS resource would leave HTTPS");
    }
    Ok(url)
}
fn resource(url: &str) -> Result<crate::hls::Resource, &'static str> {
    let split = ott_plex::plex::StreamUrl::parse(url);
    crate::hls::Resource::new(split.origin, split.path).map_err(|_| "Invalid HLS resource")
}
pub(super) fn attrs(value: &str) -> Result<std::collections::BTreeMap<&str, &str>, &'static str> {
    let mut out = std::collections::BTreeMap::new();
    let mut rest = value;
    while !rest.is_empty() {
        let (key, tail) = rest.split_once('=').ok_or("Malformed HLS attribute")?;
        let (val, next) = if let Some(tail) = tail.strip_prefix('"') {
            let end = tail.find('"').ok_or("Malformed HLS quoted attribute")?;
            let next = &tail[end + 1..];
            if !next.is_empty() && !next.starts_with(',') {
                return Err("Malformed HLS attribute separator");
            }
            (&tail[..end], next.strip_prefix(',').unwrap_or(next))
        } else {
            tail.split_once(',').unwrap_or((tail, ""))
        };
        if key.is_empty() || out.insert(key, val).is_some() {
            return Err("Duplicate HLS attribute");
        }
        rest = next;
    }
    Ok(out)
}

fn parse(base: &str, text: &str) -> Result<Playlist, &'static str> {
    parse_with_limits(base, text, PLAYLIST_SEGMENTS, None)
}

// The subtitle caller bounds work before expansion, not after a full playlist
// has already allocated thousands of copies of a long base URI.
fn parse_with_limits(base: &str, text: &str, segment_limit: usize, uri_bytes_limit: Option<usize>)
    -> Result<Playlist, &'static str>
{
    if uri_bytes_limit.is_some() && base.len() > 64 * 1024 {
        return Err("HLS resource base exceeds size limit");
    }
    let mut uri_bytes = 0usize;
    if text.len() > PLAYLIST_BYTES {
        return Err("HLS playlist exceeds size limit");
    }
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    if lines.next() != Some("#EXTM3U") {
        return Err("Invalid HLS playlist header");
    }
    let mut variants = Vec::new();
    let mut segments = Vec::new();
    let mut pending_variant = None;
    let mut pending_subtitles = None;
    let mut duration = None;
    let mut sequence = 0u64;
    let mut sequence_set = false;
    let mut discontinuity_sequence = 0u64;
    let mut discontinuity_sequence_set = false;
    let mut saw_discontinuity = false;
    let mut pending_discontinuity = false;
    let mut independent = false;
    let mut target = None;
    let mut ended = false;
    for line in lines {
        if line.len() > 64 * 1024 {
            return Err("HLS playlist line exceeds limit");
        }
        if line.is_empty() {
            continue;
        }
        if let Some(raw) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            if pending_variant.is_some() || duration.is_some() || !segments.is_empty() {
                return Err("Mixed HLS playlist types");
            }
            let a = attrs(raw)?;
            if a.contains_key("AUDIO") || a.contains_key("VIDEO") {
                return Err("Separate HLS rendition groups are not supported");
            }
            let bandwidth = a
                .get("BANDWIDTH")
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
                .ok_or("Missing HLS variant bandwidth")?;
            pending_variant = Some(bandwidth);
            pending_subtitles = a.get("SUBTITLES").map(|v| (*v).to_owned());
        } else if let Some(raw) = line.strip_prefix("#EXTINF:") {
            if duration.is_some() || pending_variant.is_some() || !variants.is_empty() {
                return Err("Mixed HLS playlist types");
            }
            let seconds = raw
                .split(',')
                .next()
                .unwrap_or("")
                .parse::<f64>()
                .map_err(|_| "Invalid HLS segment duration")?;
            if !seconds.is_finite() || seconds <= 0.0 || seconds > 3600.0 {
                return Err("Invalid HLS segment duration");
            }
            duration = Some(Duration::from_secs_f64(seconds));
        } else if let Some(raw) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            if target.is_some() {
                return Err("Duplicate HLS target duration");
            }
            target = Some(Duration::from_secs(
                raw.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0 && *v <= 3600)
                    .ok_or("Invalid HLS target duration")?,
            ));
        } else if let Some(raw) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if sequence_set || !segments.is_empty() {
                return Err("Invalid HLS media sequence");
            }
            sequence = raw.parse().map_err(|_| "Invalid HLS media sequence")?;
            sequence_set = true;
        } else if let Some(raw) = line.strip_prefix("#EXT-X-DISCONTINUITY-SEQUENCE:") {
            if discontinuity_sequence_set || saw_discontinuity || !segments.is_empty()
                || raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit())
            {
                return Err("Invalid HLS discontinuity sequence");
            }
            discontinuity_sequence = raw.parse().map_err(|_| "Invalid HLS discontinuity sequence")?;
            discontinuity_sequence_set = true;
        } else if line == "#EXT-X-DISCONTINUITY" {
            if pending_discontinuity { return Err("Duplicate HLS discontinuity"); }
            discontinuity_sequence = discontinuity_sequence.checked_add(1)
                .ok_or("HLS discontinuity sequence overflow")?;
            saw_discontinuity = true;
            pending_discontinuity = true;
        } else if line == "#EXT-X-INDEPENDENT-SEGMENTS" {
            if std::mem::replace(&mut independent, true) {
                return Err("Duplicate HLS independent-segments tag");
            }
        } else if line == "#EXT-X-ENDLIST" {
            ended = true;
        } else if line.starts_with("#EXT-X-KEY:") {
            let a = attrs(line.trim_start_matches("#EXT-X-KEY:"))?;
            if a.get("METHOD") != Some(&"NONE") {
                return Err("Encrypted HLS is not supported");
            }
        } else if line.starts_with("#EXT-X-MAP:")
            || line.starts_with("#EXT-X-BYTERANGE:")
            || line.starts_with("#EXT-X-SESSION-KEY:")
            || line.starts_with("#EXT-X-PART:")
            || line.starts_with("#EXT-X-PRELOAD-HINT:")
            || line == "#EXT-X-I-FRAMES-ONLY"
        {
            return Err("This HLS container or encryption feature is not supported");
        } else if line.starts_with("#EXT-X-MEDIA:") {
            let a = attrs(line.trim_start_matches("#EXT-X-MEDIA:"))?;
            if a.get("TYPE") == Some(&"AUDIO") && a.contains_key("URI") {
                return Err("Separate HLS audio is not supported");
            }
        } else if line.starts_with('#') {
            // Other metadata does not grant decoder-reference continuity. The exact
            // discontinuity and independence tags above are never accepted by prefix.
            if line == "#EXTM3U" {
                return Err("Duplicate HLS header");
            }
            if line.starts_with("#EXT-X-")
                && ![
                    "#EXT-X-VERSION:",
                    "#EXT-X-PROGRAM-DATE-TIME:",
                    "#EXT-X-PLAYLIST-TYPE:",
                    "#EXT-X-ALLOW-CACHE:",
                    "#EXT-X-I-FRAME-STREAM-INF:",
                    "#EXT-X-SESSION-DATA:",
                ]
                .iter()
                .any(|p| line.starts_with(p))
            {
                return Err("Unsupported HLS feature");
            }
        } else {
            if pending_variant.is_none() && duration.is_some() && segments.len() >= segment_limit {
                return Err("Too many HLS segments");
            }
            let url = uri(base, line)?;
            if let Some(limit) = uri_bytes_limit {
                if url.len() > 64 * 1024 { return Err("HLS resource exceeds size limit"); }
                uri_bytes = uri_bytes.checked_add(url.len()).filter(|bytes| *bytes <= limit)
                    .ok_or("HLS resource table exceeds size limit")?;
            }
            if let Some(bandwidth) = pending_variant.take() {
                if variants.len() >= 64 {
                    return Err("Too many HLS variants");
                }
                variants.push(Variant { url, bandwidth, subtitles: pending_subtitles.take() });
            } else if let Some(duration) = duration.take() {
                segments.push(MediaSegment {
                    inner: crate::hls::Segment { sequence, duration, resource: resource(&url)? },
                    discontinuity_sequence,
                });
                pending_discontinuity = false;
                sequence = sequence.checked_add(1).ok_or("HLS sequence overflow")?;
            } else {
                return Err("HLS URI has no media declaration");
            }
        }
    }
    if pending_variant.is_some() || duration.is_some() || pending_discontinuity {
        return Err("Truncated HLS playlist");
    }
    if !variants.is_empty() {
        Ok(Playlist::Master(variants))
    } else if !segments.is_empty() {
        Ok(Playlist::Media(Media {
            segments,
            target: target.ok_or("Missing HLS target duration")?,
            ended,
            independent,
        }))
    } else {
        Err("HLS playlist has no media")
    }
}

pub(super) enum Owner<'a> {
    Inspect(&'a AtomicBool),
    Playback(*mut AuQueue),
}
impl Owner<'_> {
    fn stopped(&self) -> bool {
        match self {
            Self::Inspect(a) => a.load(Ordering::Relaxed),
            // SAFETY: the FFI helper's pointer and lifetime preconditions are established above.
            Self::Playback(a) => unsafe { crate::aq::aq_is_aborted(*a) },
        }
    }
}
impl Checkpoint for Owner<'_> {
    fn check(&mut self) -> Flow {
        if self.stopped() {
            Flow::Stop
        } else {
            Flow::Continue {
                next_check: Some(Instant::now() + Duration::from_millis(100)),
            }
        }
    }
}

pub(super) fn fetch(url: &str, owner: &mut Owner<'_>) -> Result<(String, String), &'static str> {
    fetch_until(url, owner, Instant::now() + Duration::from_secs(15))
}

/// Shared bounded text transport. A multi-segment preparation keeps one outer deadline.
pub(super) fn fetch_until(url: &str, owner: &mut Owner<'_>, deadline: Instant)
    -> Result<(String, String), &'static str>
{
    fetch_traced(url, owner, deadline, PlaylistStage::Shared, 0)
}

#[derive(Clone, Copy)]
enum PlaylistStage { Initial, Selected, Playback, Shared }
impl PlaylistStage {
    fn label(self) -> &'static str {
        match self { Self::Initial => "initial", Self::Selected => "selected",
            Self::Playback => "playback", Self::Shared => "playlist" }
    }
    fn timeout(self) -> &'static str {
        match self {
            Self::Initial => "Initial HLS playlist request timed out",
            Self::Selected => "Selected HLS playlist request timed out",
            Self::Playback | Self::Shared => "HLS playlist request timed out",
        }
    }
}

/// Closed facts only. This object cannot hold a URL, header or server body.
#[derive(Clone, Copy, Debug)]
struct FetchFailure { reason: &'static str, outcome: TraceOutcome, cancelled: bool }
impl FetchFailure {
    fn into_hls(self) -> HlsExit {
        if self.cancelled { HlsExit::Aborted }
        else { HlsExit::OpenFailed { reason: self.reason, outcome: self.outcome } }
    }
    fn retryable(self) -> bool {
        !self.cancelled && matches!(self.outcome,
            TraceOutcome::Transport | TraceOutcome::Deadline | TraceOutcome::ServerState)
    }
    fn preparation_reason(self) -> &'static str {
        if !self.cancelled && self.outcome == TraceOutcome::Transport {
            "HLS playlist transient transport failed"
        } else { self.reason }
    }
}

struct FetchTrace { stage: PlaylistStage, depth: u8, started: Instant }
impl FetchTrace {
    fn record(&self, phase: &'static str, kind: &'static str, code: i32) {
        if kind == "ok" && !matches!(self.stage, PlaylistStage::Initial | PlaylistStage::Selected) {
            return;
        }
        crate::player::log(&format!(
            "hls: playlist stage={} depth={} phase={phase} elapsed_ms={} kind={kind} code={code}",
            self.stage.label(), self.depth.min(4), self.started.elapsed().as_millis()));
    }
    fn fail(&self, phase: &'static str, kind: &'static str, code: i32, message: &'static str) -> FetchFailure {
        self.record(phase, kind, code);
        FetchFailure { reason: message, outcome: TraceOutcome::Refused, cancelled: false }
    }
    fn open_error(&self, error: crate::curlio::OpenErr) -> FetchFailure {
        use crate::curlio::OpenErr;
        let (kind, code, message) = match error {
            OpenErr::Deadline => ("deadline", 0, self.stage.timeout()),
            OpenErr::Aborted | OpenErr::Stopped => ("cancelled", 0, "HLS request cancelled"),
            OpenErr::Status(code) => ("http", code, match code {
                401 => "HLS playlist server returned HTTP 401",
                403 => "HLS playlist server returned HTTP 403",
                404 => "HLS playlist server returned HTTP 404",
                429 => "HLS playlist server returned HTTP 429",
                500 | 502 | 503 | 504 => "HLS playlist server returned a server error",
                _ => "HLS playlist server returned an HTTP error",
            }),
            OpenErr::Transport(code) => ("transport", code, "HLS playlist network transport failed"),
            OpenErr::Multi(code) => ("multi", code, "HLS playlist local transport failed"),
            OpenErr::Local => ("local", 0, "HLS playlist local transport setup failed"),
            OpenErr::Unavailable => ("unavailable", 0, "HLS transport unavailable"),
            OpenErr::RangeIgnored => ("range", 0, "HLS playlist server refused the requested byte range"),
        };
        let mut failure = self.fail("open", kind, code, message);
        failure.outcome = hls_curl_open_outcome(error);
        failure.cancelled = matches!(error, OpenErr::Aborted | OpenErr::Stopped);
        failure
    }
}

fn fetch_traced(url: &str, owner: &mut Owner<'_>, deadline: Instant, stage: PlaylistStage, depth: u8)
    -> Result<(String, String), &'static str>
{
    let inspecting = matches!(owner, Owner::Inspect(_));
    fetch_traced_failure(url, owner, deadline, stage, depth)
        .map_err(|failure| if inspecting { failure.preparation_reason() } else { failure.reason })
}

/// Retain checked transport evidence through a live refresh. Admission callers
/// keep their static display errors; an active producer must not erase a
/// deadline/server/connection cause before the source-owned retry policy sees it.
fn fetch_traced_failure(url: &str, owner: &mut Owner<'_>, deadline: Instant, stage: PlaylistStage, depth: u8)
    -> Result<(String, String), FetchFailure>
{
    fetch_in_session(url, owner, &mut None, deadline, stage, depth)
}

fn fetch_in_session(url: &str, owner: &mut Owner<'_>,
    transport: &mut Option<Box<crate::curlio::CurlSource>>, deadline: Instant,
    stage: PlaylistStage, depth: u8) -> Result<(String, String), FetchFailure>
{
    let mut io = PlaylistFetch { url, owner, transport, stage, depth, started: Instant::now() };
    fetch_with_retry(&mut io, deadline, stage)
}

/// A rolling rendition refresh runs inside its playback worker's deadline and
/// shares the segment connection and teardown handle for this source.
pub(super) fn refresh_rendition(url: &str, aq: *mut AuQueue, net: &mut HlsNet, deadline: Instant)
    -> Result<(String, String), HlsExit>
{
    fetch_in_session(url, &mut Owner::Playback(aq), &mut net.curl, deadline, PlaylistStage::Playback, 0)
        .map_err(FetchFailure::into_hls)
}

/// The same manifest request owns every attempt. No retry selects a variant,
/// resolves another source or changes the producer's committed A/V state.
/// Shared VOD/caption readers keep their existing single-request policy.
trait PlaylistFetchIo {
    fn now(&self) -> Instant;
    fn stopped(&self) -> bool;
    fn attempt(&mut self, deadline: Instant) -> Result<(String, String), FetchFailure>;
    fn wait_until(&mut self, deadline: Instant);
    fn retrying(&mut self, number: u8);
}

/// One absolute allowance for the first master→variant walk of a channel start.
/// A cold provider proxy answers its master in seconds (measured 3–11 s) and
/// then needs seconds more for the selected variant; the live refresh keeps its
/// own 15-second allowance.
const STARTUP_PLAYLIST_ALLOWANCE: Duration = Duration::from_secs(30);

fn fetch_with_retry(io: &mut impl PlaylistFetchIo, deadline: Instant, stage: PlaylistStage)
    -> Result<(String, String), FetchFailure>
{
    // The first playback walk is deliberately a different policy from a live
    // refresh. It gets one immediate retry and the same 30-second allowance that
    // lets a cold provider open its upstream (the provider's master→variant hop
    // alone is measured in seconds, and an earlier 3-second cap aborted the cold
    // start on many channels before it could finish). A deadline is terminal
    // for this attempt; the source-owned recovery ladder owns any later retry.
    let startup = matches!(stage, PlaylistStage::Initial | PlaylistStage::Selected);
    let deadline = deadline.min(io.now() + if startup { STARTUP_PLAYLIST_ALLOWANCE } else { Duration::from_secs(15) });
    let attempts = if matches!(stage, PlaylistStage::Shared) { 1 } else if startup { 2 } else { 3 };
    let cancelled = || FetchFailure { reason: "HLS request cancelled",
        outcome: TraceOutcome::Refused, cancelled: true };
    for attempt in 0..attempts {
        if io.stopped() { return Err(cancelled()); }
        let now = io.now();
        if now >= deadline {
            return Err(FetchFailure { reason: stage.timeout(), outcome: TraceOutcome::Deadline, cancelled: false });
        }
        let failure = match io.attempt(deadline) {
            Ok(response) => return if io.stopped() { Err(cancelled()) } else { Ok(response) },
            Err(failure) => failure,
        };
        if io.stopped() { return Err(cancelled()); }
        let retryable = failure.retryable()
            && (!startup || failure.outcome != TraceOutcome::Deadline);
        if !retryable || attempt + 1 == attempts { return Err(failure); }
        let wake = if startup {
            io.now()
        } else {
            io.now() + Duration::from_millis(200 * u64::from(attempt + 1))
        };
        if wake >= deadline { return Err(failure); }
        io.retrying(attempt + 1);
        if wake > io.now() {
            io.wait_until(wake);
        }
    }
    unreachable!("the final manifest attempt always settles")
}

struct PlaylistFetch<'a, 'b> {
    url: &'a str,
    owner: &'a mut Owner<'b>,
    transport: &'a mut Option<Box<crate::curlio::CurlSource>>,
    stage: PlaylistStage,
    depth: u8,
    started: Instant,
}
impl PlaylistFetchIo for PlaylistFetch<'_, '_> {
    fn now(&self) -> Instant { Instant::now() }
    fn stopped(&self) -> bool { self.owner.stopped() }
    fn attempt(&mut self, deadline: Instant) -> Result<(String, String), FetchFailure> {
        fetch_traced_attempt(self.url, self.owner, self.transport, deadline, self.stage, self.depth)
    }
    fn wait_until(&mut self, deadline: Instant) {
        while !self.owner.stopped() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() { break; }
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }
    fn retrying(&mut self, number: u8) {
        FetchTrace { stage: self.stage, depth: self.depth, started: self.started }
            .record("retry", "transient", i32::from(number));
    }
}

pub(super) fn playback_context(url: &str, aq: *mut AuQueue)
    -> Result<Box<crate::curlio::CurlSource>, crate::curlio::OpenErr>
{
    let reserved = crate::curlio::CurlSource::reserve_open()?;
    // SAFETY: the FFI helper's pointer and lifetime preconditions are established above.
    if unsafe { crate::aq::aq_is_aborted(aq) } {
        return Err(crate::curlio::OpenErr::Aborted);
    }
    crate::curlio::CurlSource::new_hls_reserved(url, reserved)
}

fn fetch_traced_attempt(url: &str, owner: &mut Owner<'_>,
    transport: &mut Option<Box<crate::curlio::CurlSource>>, deadline: Instant, stage: PlaylistStage, depth: u8)
    -> Result<(String, String), FetchFailure>
{
    let trace = FetchTrace { stage, depth, started: Instant::now() };
    if owner.stopped() { return Err(trace.open_error(crate::curlio::OpenErr::Stopped)); }
    if Instant::now() >= deadline { return Err(trace.open_error(crate::curlio::OpenErr::Deadline)); }
    let deadline = deadline.min(Instant::now() + Duration::from_secs(15));
    if transport.is_none() {
        let source = match owner {
            Owner::Inspect(_) => crate::curlio::CurlSource::new_hls_private(url),
            Owner::Playback(aq) => playback_context(url, *aq),
        }.map_err(|error| trace.open_error(error))?;
        *transport = Some(source);
    }
    #[allow(clippy::expect_used)] // the allocation above filled an empty transport slot
    let opened = transport.as_mut().expect("allocated HLS transport");
    opened.reopen_until(url, Some(deadline), owner).map_err(|error| trace.open_error(error))?;
    trace.record("open", "ok", 0);
    finish_playlist_response(opened, Vec::new(), owner, deadline, &trace)
}

/// Complete the response already admitted by the checked HTTP transport. A
/// sniffed extensionless manifest carries its consumed prefix here; opening it
/// again would discard the provider's admitted response and start a new session.
fn finish_playlist_response(source: &mut crate::curlio::CurlSource, mut bytes: Vec<u8>,
    owner: &mut Owner<'_>, deadline: Instant, trace: &FetchTrace)
    -> Result<(String, String), FetchFailure>
{
    if owner.stopped() { return Err(trace.open_error(crate::curlio::OpenErr::Stopped)); }
    if source.size() > PLAYLIST_BYTES as i64 || bytes.len() > PLAYLIST_BYTES {
        return Err(trace.fail("body", "size", 0, "HLS playlist exceeds size limit"));
    }
    let landed = source.effective_url().to_owned();
    let mut chunk = [0u8; 8192];
    loop {
        let n = source.read_until(&mut chunk, Some(deadline), owner);
        if n < 0 {
            let (kind, message) = if owner.stopped() || n == crate::curlio::READ_STOPPED {
                ("cancelled", "HLS request cancelled")
            } else if n == crate::curlio::READ_DEADLINE {
                ("deadline", "HLS playlist body transfer timed out")
            } else { ("transport", "HLS playlist transfer failed") };
            let code = source.body_failure().map_or(0, |failure| failure.rc);
            let mut failure = trace.fail("body", kind, code, message);
            failure.cancelled = kind == "cancelled";
            failure.outcome = if kind == "cancelled" { TraceOutcome::Refused }
                else if kind == "deadline" { TraceOutcome::Deadline }
                else { source.body_failure().map_or(TraceOutcome::Inconclusive,
                    |failure| hls_curl_open_outcome(crate::curlio::OpenErr::Transport(failure.rc))) };
            return Err(failure);
        }
        if n == 0 {
            break;
        }
        if bytes.len() + n as usize > PLAYLIST_BYTES {
            return Err(trace.fail("body", "size", 0, "HLS playlist exceeds size limit"));
        }
        bytes.extend_from_slice(&chunk[..n as usize]);
    }
    if source.size() >= 0 && bytes.len() as i64 != source.size() {
        let mut failure = trace.fail("body", "truncated", 0, "Truncated HLS response");
        failure.outcome = TraceOutcome::Transport;
        return Err(failure);
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| trace.fail("validate", "utf8", 0, "HLS playlist is not UTF-8"))?;
    trace.record("complete", "ok", 0);
    Ok((landed, text))
}

/// Admit implemented compressed-stream pairings and expose only fixed codec-pair labels.
/// Unknown probe strings must never carry source text into a player error.
fn codec_refusal(video: &str, audio: &str) -> Option<&'static str> {
    Some(match (video, audio) {
        ("h264", "" | "aac" | "ac3") | ("hevc", "aac" | "ac3") => return None,
        ("hevc", "") => "Native HLS does not support HEVC video without audio",
        ("hevc", "eac3") => "Native HLS does not support HEVC video with E-AC-3 audio",
        ("hevc", "mp2") => "Native HLS does not support HEVC video with MP2 audio",
        ("h264", "eac3") => "Native HLS does not support H.264 video with E-AC-3 audio",
        ("h264", "mp2") => "Native HLS does not support H.264 video with MP2 audio",
        ("h264", "mp3") => "Native HLS does not support H.264 video with MP3 audio",
        ("mpeg2video", "aac") => "Native HLS does not support MPEG-2 video with AAC audio",
        ("mpeg2video", "mp2") => "Native HLS does not support MPEG-2 video with MP2 audio",
        ("mpeg2video", "ac3") => "Native HLS does not support MPEG-2 video with AC-3 audio",
        _ => "Native HLS requires H.264 video and AAC audio",
    })
}

pub(super) fn inspect(
    url: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<super::inspect::MediaInfo, &'static str> {
    inspect_from_first(url, cancelled, None, None)
}

/// Continue a sniffed response without a duplicate GET. The validated request
/// input retains logical ownership; the final redirect URL remains the base
/// for child resources. Neither the deadline nor cancellation owner is renewed.
pub(super) fn inspect_opened(input: &str, mut source: Box<crate::curlio::CurlSource>, prefix: Vec<u8>,
    deadline: Instant, cancelled: Arc<AtomicBool>)
    -> Result<super::inspect::MediaInfo, &'static str>
{
    let source_url = ott_data::ott::http_url(input).ok_or("Invalid HLS address")?;
    let trace = FetchTrace { stage: PlaylistStage::Initial, depth: 0, started: Instant::now() };
    let (landed, text) = finish_playlist_response(&mut source, prefix, &mut Owner::Inspect(&cancelled), deadline, &trace)
        .map_err(FetchFailure::preparation_reason)?;
    inspect_from_first(&source_url, cancelled, Some((landed, text)), Some(source))
}

fn inspect_from_first(url: &str, cancelled: Arc<AtomicBool>, mut first: Option<(String, String)>,
    mut transport: Option<Box<crate::curlio::CurlSource>>)
    -> Result<super::inspect::MediaInfo, &'static str>
{
    let source_url = ott_data::ott::http_url(url).ok_or("Invalid HLS address")?;
    let mut url = source_url.clone();
    let mut subtitle_master = None;
    // A provider may keep one client session per channel and answer a child
    // playlist from an earlier master fetch with an HTTP 200 refusal page, or
    // take longer than the startup allowance while it opens the upstream. One
    // fresh walk from the source URL repairs either without letting a terminal
    // malformed playlist spin.
    let mut retry_from_source = true;
    let mut depth = 0usize;
    while depth < 4 {
        let stage = if depth == 0 { PlaylistStage::Initial } else { PlaylistStage::Selected };
        let fetched = match first.take() {
            Some(response) => Ok(response),
            None => fetch_in_session(&url, &mut Owner::Inspect(&cancelled), &mut transport,
                Instant::now() + STARTUP_PLAYLIST_ALLOWANCE, stage, depth as u8)
                .map_err(FetchFailure::preparation_reason),
        };
        let (landed, text) = match fetched {
            Ok(response) => response,
            Err(reason) => {
                if depth > 0 && retry_from_source && matches!(reason,
                    "Selected HLS playlist request timed out" | "HLS playlist body transfer timed out")
                {
                    retry_from_source = false;
                    depth = 0;
                    url = source_url.clone();
                    subtitle_master = None;
                    continue;
                }
                return Err(reason);
            }
        };
        if text.lines().any(|line| line.trim().strip_prefix("#EXT-X-STREAM-INF:")
            .and_then(|raw| attrs(raw).ok()).is_some_and(|a| a.contains_key("AUDIO")))
        {
            return super::hls_presentation::inspect_master(&source_url, &landed, &text, cancelled);
        }
        let playlist = match parse(&landed, &text) {
            Ok(playlist) => playlist,
            Err(error) => {
                if depth > 0 && retry_from_source && error == "Invalid HLS playlist header" {
                    retry_from_source = false;
                    depth = 0;
                    url = source_url.clone();
                    subtitle_master = None;
                    continue;
                }
                return Err(error);
            }
        };
        match playlist {
            Playlist::Master(mut variants) => {
                variants.sort_by_key(|v| v.bandwidth);
                let selected = &variants[0];
                if selected.subtitles.is_some() {
                    subtitle_master = Some((landed, text, selected.subtitles.clone()));
                }
                url = selected.url.clone();
            }
            Playlist::Media(media) => {
                let segment = media
                    .segments
                    .get(if media.ended {
                        0
                    } else {
                        media.segments.len().saturating_sub(3)
                    })
                    .ok_or("Empty HLS playlist")?;
                let url = format!(
                    "{}{}",
                    segment.inner.resource.origin.base(),
                    segment.inner.resource.path
                );
                let deadline = Instant::now() + Duration::from_secs(15);
                let mut source = transport.take().ok_or("HLS transport context is unavailable")?;
                source.reopen_until(&url, Some(deadline), &mut Owner::Inspect(&cancelled))
                    .map_err(super::inspect::initial_open_failure)?;
                let mut info = super::inspect::raw_opened_http(source, Arc::clone(&cancelled), deadline)?;
                let mp2 = matches!(info.video_codec.as_str(), "h264" | "hevc")
                    && info.audio_codec == "mp2"
                    && info.tracks.audio.first().is_some_and(|track|
                        hls_mp2::format(&track.codec, track.channels, track.sample_rate)
                            && track.decoder_available);
                if let Some(reason) = codec_refusal(&info.video_codec, &info.audio_codec).filter(|_| !mp2) {
                    return Err(reason);
                }
                // This table describes one segment, not all variants/tracks in
                // the presentation. Keep its rows for the existing manual menu.
                // The same answer this start will need; see `ADMITTED_MEDIA`. Keyed by the
                // SOURCE, not by the segment this probe opened.
                note_admitted_media(&source_url, &landed, &text);
                info.tracks.mark_incomplete();
                info.duration_ns = if media.ended {
                    media
                        .segments
                        .iter()
                        .try_fold(0i64, |sum, s| {
                            sum.checked_add(i64::try_from(s.inner.duration.as_nanos()).ok()?)
                        })
                        .ok_or("HLS duration overflow")?
                } else {
                    0
                };
                if !media.ended {
                    if let Some((master_url, master_text, group)) = subtitle_master.as_ref() {
                        info.hls_playback = super::hls_presentation::live_presentation(
                            &source_url, master_url, master_text, group.as_deref(), &landed, &info)?;
                    }
                }
                info.resolved_source = Some(ExternalSource::Hls(inspected_hls_source(
                    &source_url, &landed, media.ended, info.hls_playback.is_some()).to_owned()));
                return Ok(info);
            }
        }
        depth += 1;
    }
    Err("HLS playlist nesting exceeds limit")
}

/// Plain live children may carry a client session issued by the master. Keep
/// the admitted logical input so a new playback worker can establish its own
/// context. Existing finite and rendition/subtitle presentations keep theirs.
fn inspected_hls_source<'a>(source: &'a str, selected: &'a str, ended: bool, presentation: bool) -> &'a str {
    if !ended && !presentation { source } else { selected }
}

trait InitialPlaylistIo {
    fn now(&self) -> Instant;
    fn stopped(&self) -> bool;
    fn begin_startup(&mut self) {}
    fn fetch(&mut self, url: &str, deadline: Instant, depth: u8) -> Result<(String, String), HlsExit>;
}
struct PlaybackPlaylist<'a> {
    owner: Owner<'a>,
    transport: &'a mut Option<Box<crate::curlio::CurlSource>>,
    startup: bool,
}
impl InitialPlaylistIo for PlaybackPlaylist<'_> {
    fn now(&self) -> Instant { Instant::now() }
    fn stopped(&self) -> bool { self.owner.stopped() }
    fn begin_startup(&mut self) { self.startup = true; }
    fn fetch(&mut self, url: &str, deadline: Instant, depth: u8) -> Result<(String, String), HlsExit> {
        let stage = if self.startup {
            if depth == 0 { PlaylistStage::Initial } else { PlaylistStage::Selected }
        } else {
            PlaylistStage::Playback
        };
        fetch_in_session(url, &mut self.owner, self.transport, deadline, stage, depth).map_err(FetchFailure::into_hls)
    }
}

/// **The media playlist admission just read, for the playback start that follows it.**
///
/// A channel change reads this playlist twice: once to inspect the stream's codecs, and once
/// again to start playback — and at this provider the master→variant hop is seconds, so the
/// viewer waits for both. Admission notes its own answer here, and the playback start uses it
/// when it is the SAME source, FRESH, and still parses to a media playlist. Anything else — a
/// different source, an old note, a playlist that became a master — falls back to the walk this
/// start always did, which is what keeps a per-session provider correct.
static ADMITTED_MEDIA: std::sync::Mutex<Option<AdmittedMedia>> = std::sync::Mutex::new(None);

struct AdmittedMedia {
    source: String,
    landed: String,
    text: String,
    at: Instant,
}

/// The longest a note may be reused, in seconds. Admission and playback are seconds apart on a
/// channel change — the segment probe after the note can itself take seconds on a cold proxy —
/// and a step back to a channel read this recently is the same case; a note older than this
/// belongs to a request nobody is starting.
const ADMITTED_MEDIA_MAX_AGE_S: u64 = 15;

/// Provider session tokens rotate between inspection and playback. Keep the
/// stable URL shape, and the names/values of non-credential profile options,
/// while ignoring values that identify only the current provider session.
fn logical_media_source(source: &str) -> String {
    let (base, query) = source.split_once('?').unwrap_or((source, ""));
    let mut key = base.to_owned();
    let stable: Vec<_> = query.split('&').filter_map(|part| {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        let volatile = name.to_ascii_lowercase();
        if volatile.contains("token") || volatile.contains("auth")
            || volatile == "key" || volatile.contains("signature")
            || volatile == "sig" || volatile.contains("session") {
            Some(name.to_owned())
        } else if part.is_empty() {
            None
        } else {
            Some(format!("{name}={value}"))
        }
    }).collect();
    if !stable.is_empty() {
        key.push('?');
        key.push_str(&stable.join("&"));
    }
    key
}

fn note_admitted_media(source: &str, landed: &str, text: &str) {
    let note = AdmittedMedia { source: logical_media_source(source), landed: landed.to_string(),
        text: text.to_string(), at: Instant::now() };
    *ADMITTED_MEDIA.lock().unwrap_or_else(|e| e.into_inner()) = Some(note);
}

/// The note for `source`, if it is fresh and its URL is the one this start would ask for.
fn admitted_media_for(source: &str) -> Option<(String, String)> {
    let mut held = ADMITTED_MEDIA.lock().unwrap_or_else(|e| e.into_inner());
    let note = held.as_ref()?;
    if note.source != logical_media_source(source)
        || note.at.elapsed() > Duration::from_secs(ADMITTED_MEDIA_MAX_AGE_S) {
        *held = None;
        return None;
    }
    Some((note.landed.clone(), note.text.clone()))
}

/// The note for `source`, if it is recent enough to start from.
///
/// It is NOT spent by the start that uses it: a viewer stepping back and forth between two
/// channels returns to a channel whose playlist was read seconds ago, and that return is the second
/// slow change. The age bound is the whole guard — a playlist read longer ago is discarded, and the
/// playback's own refresh follows the live edge from whatever the start used.
fn take_admitted_media(source: &str) -> Option<(String, String)> {
    admitted_media_for(source)
}

/// Establish a fresh plain-HLS context exactly once, before any queue or codec
/// state is committed. One absolute allowance covers the whole master chain.
/// The returned media URL is kept for subsequent refreshes; a live provider
/// that rotates its client session is resolved again by [`refresh_playback_media`].
fn initial_playback_media(source: &str, allow_master: bool, deadline: Instant,
    io: &mut impl InitialPlaylistIo) -> Result<(String, Media), HlsExit>
{
    io.begin_startup();
    // Admission's own answer, when it is this source's and still fresh: the walk below is the
    // fallback, not the only path. A playlist that no longer parses as media — a master, a
    // refusal, an unrelated address — walks as before.
    if let Some((landed, text)) = take_admitted_media(source) {
        if let Ok(Playlist::Media(media)) = parse(&landed, &text) {
            return Ok((landed, media));
        }
    }
    walk_playback_media(source, allow_master, deadline, io, true)
}

fn walk_playback_media(source: &str, allow_master: bool, deadline: Instant,
    io: &mut impl InitialPlaylistIo, startup: bool) -> Result<(String, Media), HlsExit>
{
    let deadline = deadline.min(io.now() + if startup { STARTUP_PLAYLIST_ALLOWANCE } else { Duration::from_secs(15) });
    let mut url = ott_data::ott::http_url(source).ok_or(HlsExit::Failed("Invalid HLS address"))?;
    for depth in 0..4 {
        if io.stopped() { return Err(HlsExit::Aborted); }
        if io.now() >= deadline {
            return Err(HlsExit::OpenFailed { reason: "HLS playlist request timed out", outcome: TraceOutcome::Deadline });
        }
        let (landed, text) = io.fetch(&url, deadline, depth)?;
        if io.stopped() { return Err(HlsExit::Aborted); }
        if io.now() >= deadline {
            return Err(HlsExit::OpenFailed { reason: "HLS playlist request timed out", outcome: TraceOutcome::Deadline });
        }
        match parse(&landed, &text).map_err(HlsExit::Failed)? {
            Playlist::Media(media) => return Ok((landed, media)),
            Playlist::Master(mut variants) if allow_master => {
                // The same deterministic choice used by inspection. Frozen
                // codec/track checks still validate its real segment bytes.
                variants.sort_by_key(|variant| variant.bandwidth);
                url = variants[0].url.clone();
            }
            Playlist::Master(_) => return Err(HlsExit::Failed("HLS media address became a master playlist")),
        }
    }
    Err(HlsExit::Failed("HLS playlist nesting exceeds limit"))
}

fn playback_media_refresh(landed: &str, text: &str) -> Result<Media, HlsExit> {
    match parse(landed, text).map_err(HlsExit::Failed)? {
        Playlist::Media(media) => Ok(media),
        Playlist::Master(_) => Err(HlsExit::Failed("HLS media address became a master playlist")),
    }
}

/// Resolve the admitted live source again after its provider session ended.
fn renew_playback_media(source: &str, media_url: &mut String, deadline: Instant,
    io: &mut impl InitialPlaylistIo) -> Result<(String, Media), HlsExit>
{
    crate::player::log("hls: live media session ended; resolving the live source again");
    let (renewed, media) = walk_playback_media(source, true, deadline, io, false)?;
    *media_url = renewed.clone();
    Ok((renewed, media))
}

/// Refresh the media playlist inside the playback's existing context. A provider
/// may answer the frozen live child with a refusal page, an error status or a
/// fresh master once its client session expires; plain live playback then walks
/// the admitted source again instead of ending the channel with a terminal
/// playlist error. Finite and presentation-owned sources keep their strict
/// media-only refresh.
fn refresh_playback_media(source: &str, media_url: &mut String, allow_master: bool,
    deadline: Instant, io: &mut impl InitialPlaylistIo) -> Result<(String, Media), HlsExit>
{
    let refreshed = io.fetch(media_url, deadline, 0)
        .and_then(|(landed, text)| playback_media_refresh(&landed, &text).map(|media| (landed, media)));
    match refreshed {
        Ok(playlist) => Ok(playlist),
        Err(error) if allow_master && !matches!(error, HlsExit::Aborted) =>
            renew_playback_media(source, media_url, deadline, io),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub(super) fn demux(
    url: &str,
    acodec: &str,
    audio: Option<&hls_audio::Selection>,
    aq: *mut AuQueue,
    aqa: *mut AuQueue,
    hs: *mut HttpStream,
    presentation: Option<&super::hls_presentation::HlsPlayback>,
) -> Result<(), HlsExit> {
    demux_video(url, "h264", acodec, audio, aq, aqa, hs, presentation)
}

/// The inspected video codec is frozen for this native Load; segment discovery
/// may validate it but must never silently change the sink declaration.
#[cfg(test)]
pub(super) fn demux_video(
    url: &str,
    video_codec: &str,
    acodec: &str,
    audio: Option<&hls_audio::Selection>,
    aq: *mut AuQueue,
    aqa: *mut AuQueue,
    hs: *mut HttpStream,
    presentation: Option<&super::hls_presentation::HlsPlayback>,
) -> Result<(), HlsExit> {
    demux_video_for_epoch(0, url, video_codec, acodec, audio, aq, aqa, hs, presentation, None)
}

/// Only the accepted plain-live descriptor may bootstrap a new master chain.
/// Unknown and finite durations, and presentation-owned URLs, retain strict
/// media-only semantics even before the first access unit is published.
fn may_bootstrap_live_entry(duration_ns: Option<i64>, presentation: bool) -> bool {
    duration_ns == Some(0) && !presentation
}

/// `native_epoch` is the Load owned by this worker, never a late-read global.
pub(super) fn demux_video_for_epoch(
    native_epoch: u32,
    url: &str,
    video_codec: &str,
    acodec: &str,
    audio: Option<&hls_audio::Selection>,
    aq: *mut AuQueue,
    aqa: *mut AuQueue,
    hs: *mut HttpStream,
    presentation: Option<&super::hls_presentation::HlsPlayback>,
    entry_duration_ns: Option<i64>,
) -> Result<(), HlsExit> {
    VideoState::fresh(video_codec).map_err(HlsExit::Failed)?;
    if video_codec == "hevc" && !matches!(acodec, "aac" | "ac3" | "mp2") {
        return Err(HlsExit::Failed("HEVC HLS requires AAC, AC-3 or MP2 audio"));
    }
    if let Some(presentation) = presentation { presentation.invalidate_live_clock(); }
    let mut net = HlsNet { hs, curl: None };
    let mut next = None;
    let mut video_continuation: Option<VideoContinuation> = None;
    let mut cold_entry = Some(ColdEntrySearch::new());
    let cold_display_base = SHARED.disp_base.load(Ordering::Acquire);
    let mut mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
    let mut timeline = crate::hls::SegmentTimeline::default();
    let mut media_bitrate = crate::player::media_bitrate::MediaBitrate::default();
    let mut last_progress = Instant::now();
    let mut resyncs = 0_u32;
    let mut renewed_segment = None;
    let recovery_generation = SHARED.hls_candidate_generation.load(Ordering::Acquire);
    let allow_live_bootstrap = may_bootstrap_live_entry(entry_duration_ns, presentation.is_some());
    let (mut media_url, first_media) = initial_playback_media(url, allow_live_bootstrap,
        Instant::now() + STARTUP_PLAYLIST_ALLOWANCE,
        &mut PlaybackPlaylist { owner: Owner::Playback(aq), transport: &mut net.curl, startup: false })?;
    let mut first_media = Some((media_url.clone(), first_media));
    'refresh: loop {
        // SAFETY: the FFI helper's pointer and lifetime preconditions are established above.
        if unsafe { crate::aq::aq_is_aborted(aq) } {
            return Err(HlsExit::Aborted);
        }
        let playlist_deadline = cold_entry.as_ref().and_then(|search| search.deadline)
            .map_or(Instant::now() + Duration::from_secs(15), |at| at.min(Instant::now() + Duration::from_secs(15)));
        let (landed, media) = if let Some(first) = first_media.take() { first } else {
            let previous_url = media_url.clone();
            let (landed, media) = refresh_playback_media(url, &mut media_url, allow_live_bootstrap,
                playlist_deadline,
                    &mut PlaybackPlaylist { owner: Owner::Playback(aq), transport: &mut net.curl, startup: false })?;
            if media_url != previous_url {
                resyncs = 0;
            }
            (landed, media)
        };
        let target = SHARED.seek_to_ns.swap(-1, Ordering::Acquire);
        if target >= 0 {
            media_bitrate.reset();
            SHARED.publish_measured_media_bps(native_epoch, None);
            cold_entry = None; // A seek keeps its existing strict target-entry contract.
            video_continuation = None;
            mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
            if media.ended {
                let (index, start) = seek_start(&media, target).map_err(HlsExit::Failed)?;
                next = Some(media.segments[index].inner.sequence);
                timeline = start;
                SHARED.hls_video_tail_ns.store(-1, Ordering::Release);
                SHARED.hls_audio_tail_ns.store(-1, Ordering::Release);
                SHARED.first_audio_pts.store(i64::MIN, Ordering::Release);
            } else {
                // Live has no durable absolute timeline. Its controls must refuse seeking;
                // a stale command is not permission to reinterpret wall time as media time.
                return Err(HlsExit::Failed("Seeking requires a finite HLS playlist"));
            }
        }
        let expected = next.unwrap_or_else(|| {
            if media.ended {
                media.segments[0].inner.sequence
            } else {
                media.segments[media.segments.len().saturating_sub(3)].inner.sequence
            }
        });
        if media.segments[0].inner.sequence > expected {
            // Mid-stream the live window can slide past the committed cursor when
            // one acquisition runs slow: the window starts newer than the segment
            // this worker wants next. Live television carries no contract with the
            // skipped content, so a bounded resync to the window edge keeps the
            // picture on the same decoder instead of tearing the channel down for
            // the slow same-source recovery ladder. This is NOT a bridge across
            // missing reference pictures: the bounded cold-entry search armed
            // below still refuses a window that does not begin at an IDR.
            if live_edge_resync_allowed(
                media.segments[0].inner.sequence,
                expected,
                media.ended,
                next.is_some(),
                resyncs,
                SHARED.seek_to_ns.load(Ordering::Acquire) >= 0,
            ) {
                resyncs += 1;
                crate::player::log(&format!(
                    "hls: live window advanced past cursor; resync {resyncs} skipped {} segment(s) to the edge",
                    media.segments[0].inner.sequence.saturating_sub(expected)
                ));
                next = Some(media.segments[0].inner.sequence);
                // The window start is a fresh reference epoch: no reused decoder
                // state, no MP2/PCM carry-over and no measured-bitrate history may
                // cross it. `video_continuation` is deliberately RETAINED so the
                // non-contiguous branch below restarts the transport clock at the
                // previous segment's end, exactly as an EXT-X-DISCONTINUITY does.
                cold_entry = Some(ColdEntrySearch::new());
                mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
                media_bitrate.reset();
                SHARED.publish_measured_media_bps(native_epoch, None);
            } else if !media.ended && next.is_some() {
                // This producer has an exact committed cursor, but the live
                // server no longer advertises it and the bounded resync budget is
                // spent. A fresh same-source decoder may recover; never bridge
                // missing reference pictures here.
                return Err(HlsExit::OpenFailed {
                    reason: "HLS live window advanced past playback",
                    outcome: TraceOutcome::ServerState,
                });
            } else {
                return Err(HlsExit::Failed("HLS live window advanced past playback"));
            }
        }
        let mut progressed = false;
        for segment in media.segments.iter().filter(|s| s.inner.sequence >= expected) {
            if SHARED.seek_to_ns.load(Ordering::Acquire) >= 0 {
                continue 'refresh;
            }
            if next.is_some_and(|n| n != segment.inner.sequence) {
                return Err(HlsExit::Failed("HLS segment sequence changed"));
            }
            let mut clock = timeline
                .begin(segment.inner.duration)
                .map_err(|_| HlsExit::Failed("HLS timeline overflow"))?;
            let mut candidate = VideoContinuation::candidate(
                video_continuation.as_ref(), &landed, segment, media.independent, video_codec)
                .map_err(HlsExit::Failed)?;
            // Independent pictures reset decoder parameters, not the transport
            // clock. A new epoch joins the actual committed sample end.
            let mut transport_clock = match video_continuation.as_ref() {
                Some(previous) if previous.contiguous(&landed, segment, video_codec) => previous.clock,
                Some(previous) => crate::hls::TransportClock::restart_at(previous.clock.end_ns()),
                None => crate::hls::TransportClock::default(),
            };
            if video_continuation.as_ref().is_some_and(|previous|
                previous.source != landed || previous.sequence.checked_add(1) != Some(segment.inner.sequence)
                    || previous.discontinuity_sequence != segment.discontinuity_sequence)
            {
                mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
                media_bitrate.reset();
                SHARED.publish_measured_media_bps(native_epoch, None);
            }
            let search_limit = if !media.independent {
                cold_entry.as_mut().map(|search|
                    search.begin(&landed, segment.discontinuity_sequence)).transpose()?
            } else { None };
            let subtitle_segment = super::hls_observed_worker::begin_subtitle_segment(
                url, &landed, segment.discontinuity_sequence, segment.inner.sequence);
            let transport = if media.ended {
                HlsSegmentTransport::External
            } else {
                HlsSegmentTransport::ExternalLive
            };
            // SAFETY: the block's pointer, alignment and lifetime preconditions are established in this scope.
            let output = unsafe {
                hls_demux_segment_path(
                    &segment.inner,
                    HlsSegmentRequest { path: &segment.inner.resource.path, transport, body_limit: Some(search_limit.unwrap_or(64 * 1024 * 1024)), audio, rendition: None,
                        video: match &mut candidate {
                            VideoState::H264(state) => HlsVideoEntry::External(state),
                            VideoState::Hevc(state) => HlsVideoEntry::ExternalHevc(state),
                        }, mp2: mp2.as_mut() },
                    &mut clock,
                    aq,
                    &mut net,
                    acodec,
                    cold_entry.as_ref().and_then(|search| search.deadline)
                        .filter(|_| search_limit.is_some())
                        .map_or_else(|| SegmentAcquisition::for_cursor(None), SegmentAcquisition::cold_entry),
                )
            };
            let mut output = match output {
                Err(HlsExit::NoRandomAccessEntry { bytes }) if search_limit.is_some() => {
                    // SAFETY: the FFI helper's pointer and lifetime preconditions are established above.
                    if unsafe { crate::aq::aq_is_aborted(aq) } { return Err(HlsExit::Aborted); }
                    if SHARED.seek_to_ns.load(Ordering::Acquire) >= 0 { continue 'refresh; }
                    if SHARED.hls_candidate_generation.load(Ordering::Acquire) != recovery_generation {
                        return Err(HlsExit::Aborted);
                    }
                    #[allow(clippy::expect_used)] // a bounded search owns its cold entry
                    let entry = cold_entry.as_mut().expect("bounded cold entry");
                    entry.skipped(bytes)?;
                    // No AU, audio, decoder reference or recovery credit is published.
                    // Only the declared presentation time and cursor advance.
                    timeline.commit(clock);
                    next = Some(segment.inner.sequence.checked_add(1)
                        .ok_or(HlsExit::Failed("HLS sequence overflow"))?);
                    progressed = true;
                    mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
                    continue;
                }
                Err(HlsExit::NoRandomAccessEntry { .. }) =>
                    return Err(HlsExit::Failed("HLS segment does not begin with an IDR")),
                Err(HlsExit::PrimeExpired) if search_limit.is_some() => {
                    crate::player::log("hls: bounded cold-entry search expired");
                    return Err(HlsExit::Failed("HLS segment does not begin with an IDR"));
                }
                Err(HlsExit::OpenFailed { outcome: TraceOutcome::Refused, .. })
                    if allow_live_bootstrap && renewed_segment != Some(segment.inner.sequence) =>
                {
                    renewed_segment = Some(segment.inner.sequence);
                    let deadline = Instant::now() + Duration::from_secs(15);
                    let (landed, renewed) = renew_playback_media(url, &mut media_url, deadline,
                        &mut PlaybackPlaylist { owner: Owner::Playback(aq), transport: &mut net.curl, startup: false })?;
                    first_media = Some((landed, renewed));
                    resyncs = 0;
                    continue 'refresh;
                }
                other => other?,
            };
            let rebased_cold = cold_entry.as_ref().is_some_and(|search| search.requests > 1);
            let source_first = rebased_cold.then(|| output.aus.iter().find(|au| au.es == 1)
                .map(|au| au.pts_ns)).flatten();
            if rebased_cold {
                // Only the new cross-segment cold search discards a whole
                // source prefix. Keep its declared timeline for seek/cursor
                // bookkeeping, but never count that empty prefix as sink runway.
                transport_clock = crate::hls::TransportClock::restart_at(Some(0));
            }
            let subtitle_local_shift = output.transport_timing.and_then(|(raw, local, _, _)| local.checked_sub(raw));
            let before_remap = output.aus.first().map(|au| au.pts_ns);
            output.remap_transport(&mut transport_clock)?;
            let subtitle_shift = before_remap.zip(output.aus.first()).and_then(|(before, after)|
                after.pts_ns.checked_sub(before)).zip(subtitle_local_shift)
                .and_then(|(transport, local)| transport.checked_add(local));
            if media.ended {
                if let Some(source_first) = source_first {
                    #[allow(clippy::expect_used)] // proven above
                    let fed_first = output.aus.iter().find(|au| au.es == 1).expect("validated video").pts_ns;
                    let display_base = source_first.checked_sub(fed_first)
                        .and_then(|removed| cold_display_base.checked_add(removed))
                        .ok_or(HlsExit::Failed("HLS timeline overflow"))?;
                    let published = crate::aq::aq_if_not_aborted(aq, ||
                        SHARED.publish_external_cold_offset(recovery_generation, cold_display_base, display_base))
                        .unwrap_or(false);
                    if !published {
                        if SHARED.seek_to_ns.load(Ordering::Acquire) >= 0 { continue 'refresh; }
                        return Err(HlsExit::Aborted);
                    }
                }
            }
            if !hls_feed_external_segment(&output, segment.inner.duration, recovery_generation, aq, aqa)? {
                video_continuation = None;
                mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
                continue 'refresh;
            }
            // SAFETY: the FFI helper's pointer and lifetime preconditions are established above.
            if unsafe { crate::aq::aq_is_aborted(aq) } { return Err(HlsExit::Aborted); }
            if SHARED.seek_to_ns.load(Ordering::Acquire) >= 0 {
                video_continuation = None;
                mp2 = (acodec == "mp2").then(hls_mp2::Decoder::default);
                continue 'refresh;
            }
            cold_entry = None;
            // Commit references with the sequence/timeline, never on read success
            // alone: a seek may have interrupted feeding partway through the AUs.
            video_continuation = Some(VideoContinuation {
                source: landed.clone(), sequence: segment.inner.sequence,
                discontinuity_sequence: segment.discontinuity_sequence, state: candidate,
                clock: transport_clock,
            });
            timeline.commit(clock);
            // Only a whole main-media interval which this worker actually fed
            // enters the footer. Playlists, captions, probes and partial feeds do not.
            let bps = media_bitrate.observe(segment.inner.sequence, output.transfer.bytes,
                segment.inner.duration);
            SHARED.publish_measured_media_bps(native_epoch, bps);
            if let Some(scope) = super::hls_observed_worker::scope(url, &landed, segment.discontinuity_sequence) {
                if let Some(candidate) = output.observed.take() {
                    // Observation is scoped to the worker that actually fed this whole segment.
                    let _ = super::hls_observed::commit_observed(scope, segment.inner.sequence, candidate);
                } else {
                    super::hls_observed::retire_observed(u32::try_from(scope.worker()).unwrap_or(0));
                }
            }
            subtitle_segment.publish(url, &landed, segment.discontinuity_sequence,
                segment.inner.sequence, subtitle_shift, recovery_generation);
            if let Some(presentation) = presentation {
                presentation.commit_live_clock(&landed, segment.discontinuity_sequence,
                    output.webvtt_clock, transport_clock.end_ns().unwrap_or_else(|| timeline.end_ns()));
            }
            next = Some(
                segment.inner
                    .sequence
                    .checked_add(1)
                    .ok_or(HlsExit::Failed("HLS sequence overflow"))?,
            );
            last_progress = Instant::now();
            progressed = true;
        }
        if media.ended {
            if SHARED.seek_to_ns.load(Ordering::Acquire) >= 0 {
                continue;
            }
            if video_continuation.is_none() {
                return Err(HlsExit::Failed("HLS segment does not begin with an IDR"));
            }
            return Ok(());
        }
        // Feeding can itself spend the whole availability window blocked on
        // bounded A/V queues. Refresh after progress before adding any poll
        // delay; unchanged manifests retain their ordinary bounded wait.
        if progressed { continue; }
        if last_progress.elapsed() > media.target.saturating_mul(6).max(Duration::from_secs(30)) {
            // The live server has supplied only unchanged snapshots for the
            // existing bounded allowance. Reopen the same source through its
            // owner; this is not permission to advance channels or reuse refs.
            return Err(HlsExit::OpenFailed {
                reason: "HLS playlist stopped advancing",
                outcome: TraceOutcome::ServerState,
            });
        }
        hls_wait(
            aq,
            (media.target / 2).clamp(Duration::from_millis(250), Duration::from_secs(3)),
            None,
            &mut Owner::Playback(aq),
        )?;
    }
}

fn seek_start(
    media: &Media,
    target: i64,
) -> Result<(usize, crate::hls::SegmentTimeline), &'static str> {
    let mut timeline = crate::hls::SegmentTimeline::default();
    for (index, segment) in media.segments.iter().enumerate() {
        let next = timeline
            .begin(segment.inner.duration)
            .map_err(|_| "HLS timeline overflow")?;
        if target < next.end().0.saturating_mul(1_000_000) || index + 1 == media.segments.len() {
            return Ok((index, timeline));
        }
        timeline.commit(next);
    }
    Err("Cannot seek an empty HLS playlist")
}

#[cfg(test)]
#[path = "external_hls_fetch_tests.rs"]
mod fetch_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_edge_resync_admits_only_a_midstream_live_cursor_behind_the_window() {
        // A committed live cursor behind a slid window resyncs to the edge.
        assert!(live_edge_resync_allowed(120, 100, false, true, 0, false));
        // A finite playlist's gap is real data loss, never an edge jump.
        assert!(!live_edge_resync_allowed(120, 100, true, true, 0, false));
        // A cold start has no committed cursor to fall behind.
        assert!(!live_edge_resync_allowed(120, 100, false, false, 0, false));
        // A pending seek supersedes this producer's cursor.
        assert!(!live_edge_resync_allowed(120, 100, false, true, 0, true));
        // The budget is bounded per worker.
        assert!(!live_edge_resync_allowed(120, 100, false, true, MAX_LIVE_RESYNCS, false));
        assert!(live_edge_resync_allowed(120, 100, false, true, MAX_LIVE_RESYNCS - 1, false));
        // A window at or before the cursor is not a resync at all.
        assert!(!live_edge_resync_allowed(100, 100, false, true, 0, false));
        assert!(!live_edge_resync_allowed(99, 100, false, true, 0, false));
    }

    #[test]
    fn muxed_codec_admission_accepts_native_pairs_only() {
        for video in ["h264", "hevc", "mpeg2video", "H264", "", "https://private.invalid/source"] {
            for audio in ["", "aac", "ac3", "eac3", "mp2", "mp3", "opus", "AAC"] {
                let supported = (video == "h264" && matches!(audio, "" | "aac" | "ac3"))
                    || (video == "hevc" && matches!(audio, "aac" | "ac3"));
                assert_eq!(codec_refusal(video, audio).is_none(), supported);
            }
        }
    }

    #[test]
    fn codec_diagnostics_name_known_rejected_pairs_without_echoing_unknown_values() {
        for (video, audio, label) in [
            ("hevc", "", "HEVC video without audio"),
            ("hevc", "eac3", "HEVC video with E-AC-3 audio"),
            ("hevc", "mp2", "HEVC video with MP2 audio"),
            ("h264", "eac3", "H.264 video with E-AC-3 audio"),
            ("h264", "mp2", "H.264 video with MP2 audio"),
            ("h264", "mp3", "H.264 video with MP3 audio"),
            ("mpeg2video", "aac", "MPEG-2 video with AAC audio"),
            ("mpeg2video", "mp2", "MPEG-2 video with MP2 audio"),
            ("mpeg2video", "ac3", "MPEG-2 video with AC-3 audio"),
        ] {
            assert_eq!(codec_refusal(video, audio).unwrap(), format!("Native HLS does not support {label}"));
        }
        for (video, audio) in [
            ("h264", "https://private.invalid/source?token=private"),
            ("https://private.invalid/source?token=private", "aac"),
            ("hevc", "untrusted\ntext"), ("vp9", "aac"), ("hevc", "opus"),
        ] {
            assert_eq!(codec_refusal(video, audio), Some("Native HLS requires H.264 video and AAC audio"));
        }
    }
    #[test]
    fn separate_parser_supports_variants_and_cross_origin_without_credentials() {
        let p=parse("https://a.invalid:443/master.m3u8","#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100,CODECS=\"avc1.64001f,mp4a.40.2\"\nhttps://b.invalid/low.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=200\nhigh.m3u8").unwrap();
        let Playlist::Master(v) = p else {
            panic!("master")
        };
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].url, "https://b.invalid:443/low.m3u8");
    }
    #[test]
    fn encrypted_or_mapped_sources_are_explicitly_refused() {
        for tag in [
            "#EXT-X-KEY:METHOD=AES-128,URI=\"key\"",
            "#EXT-X-MAP:URI=\"init.mp4\"",
            "#EXT-X-BYTERANGE:20@0",
        ] {
            assert!(parse(
                "https://a.invalid:443/m.m3u8",
                &format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{tag}\n#EXTINF:4,\n1.ts")
            )
            .is_err());
        }
    }
    #[test]
    fn media_sequences_and_durations_survive_discontinuity() {
        let p=parse("https://a.invalid:443/x/m.m3u8","#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:50\n#EXTINF:3.5,\n1.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4,\n2.ts\n#EXT-X-ENDLIST").unwrap();
        let Playlist::Media(m) = p else {
            panic!("media")
        };
        assert_eq!(m.segments[1].inner.sequence, 51);
        assert_eq!(m.segments[0].inner.duration.as_millis(), 3500);
        assert!(m.ended);
    }
    #[test]
    fn tls_downgrade_and_truncated_playlist_are_rejected() {
        assert!(uri("https://a.invalid:443/x", "http://a.invalid/1.ts").is_err());
        assert!(parse("https://a.invalid:443/x", "#EXTM3U\n#EXTINF:3,").is_err());
    }
    #[test]
    fn seeking_uses_cumulative_duration_and_clamps_to_final_segment() {
        let Playlist::Media(m)=parse("https://a.invalid:443/m.m3u8","#EXTM3U\n#EXT-X-TARGETDURATION:5\n#EXTINF:3,\n1.ts\n#EXTINF:5,\n2.ts\n#EXTINF:4,\n3.ts\n#EXT-X-ENDLIST").unwrap()else{panic!("media")};
        let (index, timeline) = seek_start(&m, 6_000_000_000).unwrap();
        assert_eq!(index, 1);
        assert_eq!(timeline.end_ns(), 3_000_000_000);
        let (index, timeline) = seek_start(&m, 50_000_000_000).unwrap();
        assert_eq!(index, 2);
        assert_eq!(timeline.end_ns(), 8_000_000_000);
        assert_eq!(seek_start(&m, 0).unwrap().0, 0);
    }

    #[test]
    fn discontinuity_tags_are_exact_ordered_and_checked() {
        let parse_media = |body: &str| parse("https://a.invalid:443/m.m3u8",
            &format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{body}"));
        for body in [
            "#EXT-X-DISCONTINUITY-SEQUENCE:-1\n#EXTINF:4,\n1.ts",
            "#EXT-X-DISCONTINUITY-SEQUENCE:+1\n#EXTINF:4,\n1.ts",
            "#EXT-X-DISCONTINUITY-SEQUENCE:1x\n#EXTINF:4,\n1.ts",
            "#EXT-X-DISCONTINUITY-SEQUENCE:1\n#EXT-X-DISCONTINUITY-SEQUENCE:2\n#EXTINF:4,\n1.ts",
            "#EXT-X-DISCONTINUITY\n#EXT-X-DISCONTINUITY-SEQUENCE:1\n#EXTINF:4,\n1.ts",
            "#EXTINF:4,\n1.ts\n#EXT-X-DISCONTINUITY-SEQUENCE:1\n#EXTINF:4,\n2.ts",
            "#EXT-X-DISCONTINUITY-SEQUENCE:18446744073709551615\n#EXT-X-DISCONTINUITY\n#EXTINF:4,\n1.ts",
            "#EXT-X-DISCONTINUITY:1\n#EXTINF:4,\n1.ts",
            "#EXT-X-INDEPENDENT-SEGMENTS:1\n#EXTINF:4,\n1.ts",
        ] {
            assert!(parse_media(body).is_err(), "accepted malformed boundary: {body}");
        }
        let Playlist::Media(media) = parse_media("#EXTINF:4,\n1.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4,\n2.ts").unwrap()
            else { panic!("media") };
        assert_eq!(media.segments[0].discontinuity_sequence, 0);
        assert_eq!(media.segments[1].discontinuity_sequence, 1);
    }

    #[test]
    fn hevc_continuation_reuses_only_committed_same_epoch_matching_codec() {
        fn nal(kind:u8, rbsp:&[u8]) -> Vec<u8> {
            let mut bytes=vec![0,0,0,1,kind<<1,1];
            let mut zeros=0;
            for &byte in rbsp {
                if zeros>=2 && byte<=3 { bytes.push(3); zeros=0; }
                bytes.push(byte);
                zeros=if byte==0 { zeros+1 } else { 0 };
            }
            bytes
        }
        let mut sps=vec![1]; sps.extend_from_slice(&[0;12]); sps.push(0xc0);
        let access=[nal(32,&[8]),nal(33,&sps),nal(34,&[0xe0]),nal(19,&[0xa0])].concat();
        let mut state=super::super::hevc_ts::State::default();
        super::super::hevc_ts::annexb(&access,&mut state,&mut Vec::new()).unwrap();
        assert!(!state.needs_entry());
        let source="https://a.invalid:443/m.m3u8";
        let Playlist::Media(media)=parse(source,"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:4,\n1.ts\n#EXTINF:4,\n2.ts").unwrap()
            else { panic!("media") };
        let previous=VideoContinuation { clock:Default::default(), source:source.into(), sequence:1, discontinuity_sequence:0,
            state:VideoState::Hevc(state) };
        fn candidate(previous: Option<&VideoContinuation>, source: &str,
            segment: &MediaSegment, independent: bool) -> super::super::hevc_ts::State {
            let VideoState::Hevc(state)=VideoContinuation::candidate(previous,source,segment,independent,"hevc").unwrap()
                else { panic!("HEVC candidate") };
            state
        }
        let next=&media.segments[1];
        assert!(!candidate(Some(&previous),source,next,false).needs_entry());
        assert!(candidate(None,source,next,false).needs_entry());
        assert!(candidate(Some(&previous),source,next,true).needs_entry());
        assert!(candidate(Some(&previous),"https://b.invalid:443/m.m3u8",next,false).needs_entry());
        let mut changed=next.clone(); changed.discontinuity_sequence+=1;
        assert!(candidate(Some(&previous),source,&changed,false).needs_entry());
        changed=next.clone(); changed.inner.sequence+=1;
        assert!(candidate(Some(&previous),source,&changed,false).needs_entry());
        let VideoState::H264(state)=VideoContinuation::candidate(Some(&previous),source,next,false,"h264").unwrap()
            else { panic!("H264 candidate") };
        assert!(state.params.is_none());
    }

    #[test]
    fn only_committed_contiguous_same_source_same_epoch_reuses_video_state() {
        fn candidate(previous: Option<&VideoContinuation>, source: &str,
            segment: &MediaSegment, independent: bool) -> H264SegmentState
        {
            let VideoState::H264(state) = VideoContinuation::candidate(previous, source, segment, independent, "h264").unwrap()
                else { panic!("H.264 candidate") };
            state
        }
        let source = "https://a.invalid:443/m.m3u8";
        let media = |body: &str| {
            let Playlist::Media(media) = parse(source,
                &format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{body}")).unwrap()
                else { panic!("media") };
            media
        };
        let old = media("#EXT-X-MEDIA-SEQUENCE:100\n#EXT-X-DISCONTINUITY-SEQUENCE:5\n#EXTINF:4,\n100.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:4,\n101.ts");
        let new = media("#EXT-X-MEDIA-SEQUENCE:101\n#EXT-X-DISCONTINUITY-SEQUENCE:6\n#EXTINF:4,\n101.ts\n#EXTINF:4,\n102.ts");
        assert_eq!(old.segments[1].discontinuity_sequence, new.segments[0].discontinuity_sequence);
        let accepted = VideoContinuation {
            clock: Default::default(),
            source: source.into(), sequence: old.segments[1].inner.sequence,
            discontinuity_sequence: old.segments[1].discontinuity_sequence,
            state: VideoState::H264(H264SegmentState { params: Some(H264ParamSets {
                sps: vec![0, 0, 0, 1, 0x67], pps: vec![0, 0, 0, 1, 0x68],
            }) }),
        };
        let next = &new.segments[1];
        let retained = candidate(Some(&accepted), source, next, false);
        assert_eq!(retained.params.unwrap().sps, vec![0, 0, 0, 1, 0x67]);
        assert!(candidate(None, source, next, false).params.is_none());
        assert!(candidate(Some(&accepted), source, next, true).params.is_none());
        assert!(candidate(Some(&accepted), "https://b.invalid:443/m.m3u8", next, false).params.is_none());
        assert!(candidate(Some(&accepted), source, &new.segments[0], false).params.is_none());
        let mut changed = next.clone();
        changed.discontinuity_sequence += 1;
        assert!(candidate(Some(&accepted), source, &changed, false).params.is_none());
        changed = next.clone();
        changed.inner.sequence += 1;
        assert!(candidate(Some(&accepted), source, &changed, false).params.is_none());
        assert!(matches!(VideoContinuation::candidate(Some(&accepted), source, next, false, "hevc"),
            Ok(VideoState::Hevc(_))), "a codec change starts fresh state of the requested kind");
        assert!(VideoContinuation::candidate(Some(&accepted), source, next, false, "vp9").is_err());
    }
}

pub(super) fn vod_segments(base: &str, text: &str) -> Result<Vec<crate::hls::Segment>, &'static str> {
    match parse(base, text)? {
        Playlist::Media(media) if media.ended => Ok(media.segments.into_iter().map(|segment| segment.inner).collect()),
        _ => Err("Separate HLS audio currently requires a complete VOD playlist"),
    }
}

/// Same grammar as A/V; stronger per-job allocation bounds for a complete sidecar.
pub(super) fn vod_segments_bounded(base: &str, text: &str, segment_limit: usize, uri_bytes_limit: usize)
    -> Result<Vec<crate::hls::Segment>, &'static str>
{
    match parse_with_limits(base, text, segment_limit, Some(uri_bytes_limit))? {
        Playlist::Media(media) if media.ended => Ok(media.segments.into_iter().map(|segment| segment.inner).collect()),
        _ => Err("HLS subtitles require a complete VOD playlist"),
    }
}

/// Subtitle window parser shares the exact transport feature refusals with A/V.
pub(super) fn subtitle_window(base: &str, text: &str)
    -> Result<Vec<(crate::hls::Segment, u64)>, &'static str>
{
    match parse_with_limits(base, text, 64, Some(1024 * 1024))? {
        Playlist::Media(media) => Ok(media.segments.into_iter()
            .map(|s| (s.inner, s.discontinuity_sequence)).collect()),
        _ => Err("HLS subtitle address became a master playlist"),
    }
}

/// Bounded full-segment window for paired live single-lane scheduling.
pub(super) fn rendition_window(base: &str, text: &str)
    -> Result<(Vec<(crate::hls::Segment, u64)>, Duration, bool), &'static str>
{
    match parse_with_limits(base, text, 256, Some(1024 * 1024))? {
        Playlist::Media(media) => Ok((media.segments.into_iter()
            .map(|s| (s.inner, s.discontinuity_sequence)).collect(), media.target, media.ended)),
        _ => Err("HLS rendition address became a master playlist"),
    }
}

#[cfg(test)]
mod cold_entry_tests {
    use super::*;
    #[test]
    fn cold_entry_search_is_bounded_and_cannot_cross_source_or_discontinuity() {
        let mut search = ColdEntrySearch::new();
        assert_eq!(search.begin("source", 1).unwrap(), 64 * 1024 * 1024);
        assert!(search.deadline.is_none(), "normal first acquisition has no extra deadline");
        search.skipped(1024).unwrap();
        let deadline = search.deadline.expect("follow-up bounded search");
        search.skipped(0).unwrap();
        assert_eq!(search.deadline, Some(deadline), "later segments cannot refresh the budget");
        assert!(search.begin("other", 1).is_err());
        assert!(search.begin("source", 2).is_err());
        assert_eq!(search.begin("source", 1).unwrap(), 64 * 1024 * 1024 - 1024);
        assert!(search.begin("source", 1).is_ok());
        assert!(search.begin("source", 1).is_err());
        let mut search = ColdEntrySearch::new();
        search.begin("source", 1).unwrap();
        search.skipped(64 * 1024 * 1024).unwrap();
        assert!(search.begin("source", 1).is_err());
        assert!(search.skipped(1).is_err());
        let mut search = ColdEntrySearch::new();
        search.deadline = Some(Instant::now() - Duration::from_millis(1));
        assert!(search.begin("source", 1).is_err(), "expired search cannot issue another GET");
    }
}

#[cfg(test)]
#[path = "external_hls_session_tests.rs"]
mod session_tests;
