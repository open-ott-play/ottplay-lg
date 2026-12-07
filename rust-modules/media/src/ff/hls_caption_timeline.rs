//! Committed caption screens form a media-time timeline, not a demux-latest
//! overlay. Pure owned data: the caller supplies its source/decoder/selection
//! authority and playback cursor; this module starts no worker and reads no clock.
use std::collections::VecDeque;
use std::sync::Arc;
use crate::player::ass::{Content, Event, Origin, Source};

const HISTORY_NS: i64 = 60_000_000_000;
const AHEAD_NS: i64 = 120_000_000_000;
const MAX_UPDATES: usize = 512;
const MAX_RECTS: usize = 32;
const MAX_RECT_BYTES: usize = 64 * 1024;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const UPDATE_OVERHEAD: usize = 128;

/// The owning route must create this from accepted identities. A PID or service
/// number alone never authorizes a late worker to publish into another playback.
#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    pub source: String,
    pub native_generation: u64,
    pub discontinuity: u64,
    pub selection_generation: u64,
    pub transport_stream_id: u16,
    pub program_id: u16,
    pub video_pid: u16,
    /// CEA-608 CC1..CC4. No CEA-708 service is represented by this type.
    pub service: u8,
}
/// One whole decoder-produced screen. Empty rectangles explicitly clear it.
pub struct Update { pub pts_ns: i64, pub ass: Vec<Vec<u8>> }
#[derive(Clone)]
struct Screen { pts_ns: i64, ass: Arc<[Arc<[u8]>]>, cost: usize }

/// Immutable publication. A renderer may reuse the ordinary media clock,
/// subtitle offset, libass worker, geometry, mailbox and texture path.
#[derive(Clone)]
pub struct Snapshot {
    scope: Scope,
    pub source: Arc<Source>,
    floor_ns: i64,
    screens: Arc<[Screen]>,
}
impl Snapshot {
    pub fn matches(&self, scope: &Scope) -> bool { self.scope == *scope }
    /// The most recent committed screen at/before the actual playhead. Future
    /// decoded screens are retained, but cannot replace it early.
    pub fn screen_at(&self, scope: &Scope, playhead_ns: i64) -> Option<&[Arc<[u8]>]> {
        if !self.matches(scope) || playhead_ns < self.floor_ns { return None; }
        self.screens.iter().rev().find(|screen| screen.pts_ns <= playhead_ns)
            .filter(|screen| !screen.ass.is_empty()).map(|screen| screen.ass.as_ref())
    }
}

pub struct Timeline {
    scope: Scope,
    source_id: u64,
    revision: u64,
    header: Arc<[u8]>,
    screens: VecDeque<Screen>,
    floor_ns: i64,
}
impl Timeline {
    /// Start a new source identity on epoch/selection reset. The caller drops
    /// the old publication at once on Off or loss of source authority.
    pub fn new(scope: Scope, source_id: u64, header: Vec<u8>) -> Result<Self, &'static str> {
        if source_id == 0 || scope.source.is_empty() || scope.source.len() > 16 * 1024 || !(1..=4).contains(&scope.service)
            || scope.video_pid == 0 || scope.video_pid >= 8191
            || header.is_empty() || header.len() > MAX_HEADER_BYTES || header.contains(&0) {
            return Err("Invalid caption timeline identity or header");
        }
        Ok(Self { scope, source_id, revision: 0, header: header.into(), screens: VecDeque::new(), floor_ns: 0 })
    }
    /// Atomically adopt a complete, already-committed segment's screen updates.
    /// Invalid/stale/oversized input preserves the previous accepted timeline.
    pub fn commit(&mut self, scope: &Scope, updates: Vec<Update>, cursor_ns: i64) -> Result<Snapshot, &'static str> {
        if self.scope != *scope { return Err("Caption timeline authority changed"); }
        if updates.len() > MAX_UPDATES { return Err("Caption update count exceeds limit"); }
        let cursor_ns = cursor_ns.max(0);
        let floor_ns = self.floor_ns.max(cursor_ns.saturating_sub(HISTORY_NS));
        let mut screens = self.screens.clone();
        // Keep the active predecessor even when it began before the history
        // floor; its interval is clipped to the floor in the libass publication.
        while screens.len() > 1 && screens[1].pts_ns <= floor_ns { screens.pop_front(); }
        for update in updates {
            if update.pts_ns < 0 || update.pts_ns > cursor_ns.saturating_add(AHEAD_NS)
                || screens.back().is_some_and(|last| update.pts_ns < last.pts_ns) {
                return Err("Caption updates are outside the chronological window");
            }
            if update.ass.len() > MAX_RECTS { return Err("Caption screen rectangle count exceeds limit"); }
            let mut cost = UPDATE_OVERHEAD;
            let mut rects = Vec::new();
            for rect in update.ass {
                if rect.is_empty() || rect.len() > MAX_RECT_BYTES || rect.contains(&0)
                    || !valid_ass_packet(&rect) { return Err("Invalid caption ASS rectangle"); }
                cost = cost.checked_add(rect.len()).filter(|bytes| *bytes <= MAX_BYTES)
                    .ok_or("Caption screen exceeds byte limit")?;
                rects.push(Arc::<[u8]>::from(rect));
            }
            let screen = Screen { pts_ns: update.pts_ns, ass: rects.into(), cost };
            if screens.back().is_some_and(|last| last.pts_ns == screen.pts_ns) { screens.pop_back(); }
            screens.push_back(screen);
            if screens.len() > MAX_UPDATES { return Err("Caption history exceeds update limit"); }
        }
        let bytes = screens.iter().try_fold(self.header.len(), |bytes, screen| bytes.checked_add(screen.cost))
            .filter(|bytes| *bytes <= MAX_BYTES).ok_or("Caption history exceeds byte limit")?;
        let _ = bytes;
        let revision = self.revision.checked_add(1).ok_or("Caption timeline revision exhausted")?;
        let mut events = Vec::new();
        for (index, screen) in screens.iter().enumerate() {
            let start_ms = screen.pts_ns.max(floor_ns) / 1_000_000;
            let end_ms = screens.get(index + 1).map_or(i64::MAX, |next| next.pts_ns / 1_000_000);
            if end_ms <= start_ms { continue; }
            for payload in screen.ass.iter() {
                events.push(Event { start_ms, duration_ms: end_ms - start_ms, payload: payload.clone() });
            }
        }
        let source = Arc::new(Source { id: self.source_id, revision, origin: Origin::Authored,
            content: Content::Embedded { header: self.header.clone(), events: events.into(), fonts: Arc::from([]) } });
        // Use the existing renderer's actual validation as the final adoption
        // gate when integrated; this pure module enforces the same byte/timing floor.
        self.screens = screens;
        self.floor_ns = floor_ns;
        self.revision = revision;
        Ok(Snapshot { scope: self.scope.clone(), source, floor_ns, screens: self.screens.iter().cloned().collect::<Vec<_>>().into() })
    }
}
fn valid_ass_packet(packet: &[u8]) -> bool {
    // libavcodec's ASS packet grammar: ReadOrder,Layer,Style,Name,MarginL,
    // MarginR,MarginV,Effect,Text. The text may itself contain commas.
    let mut parts = packet.splitn(9, |byte| *byte == b',');
    let integer = |bytes: &[u8]| !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit);
    let Some(readorder) = parts.next() else { return false; };
    let Some(layer) = parts.next() else { return false; };
    integer(readorder) && integer(layer) && parts.count() == 7
}

#[cfg(test)]
#[path = "hls_caption_timeline_tests.rs"]
mod tests;
