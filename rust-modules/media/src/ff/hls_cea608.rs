//! Bounded H.264 GA94 caption extraction and the bundled FFmpeg 608 decoder.
//! No video decode, network IO, global selection, or renderer mutation occurs.
//! CEA-708 (cc_type 2/3) is deliberately never decoded as 608.
use super::*;

const AU_BYTES: usize = 1024 * 1024;
const SEI_BYTES: usize = 64 * 1024;
const TRIPLE_LIMIT: usize = 1024;
const OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service { Cc1, Cc2, Cc3, Cc4 }
impl Service {
    fn field(self) -> u8 { match self { Self::Cc1 | Self::Cc2 => 0, Self::Cc3 | Self::Cc4 => 1 } }
    fn secondary(self) -> bool { matches!(self, Self::Cc2 | Self::Cc4) }
}
/// Extract only registered ITU-T T.35 / ATSC GA94 cc_data triples. Every size
/// is checked before an owned copy; unknown SEI messages remain video metadata.
pub(super) fn extract_annexb(data: &[u8]) -> Result<Vec<[u8; 3]>, &'static str> {
    if data.len() > AU_BYTES { return Err("HLS caption access unit exceeds limit"); }
    let mut cursor = 0;
    let mut nals = 0;
    let mut triples = Vec::new();
    while let Some((start, prefix)) = annexb_start(data, cursor) {
        nals += 1;
        if nals > 256 { return Err("HLS caption NAL count exceeds limit"); }
        let payload = start + prefix;
        let end = annexb_start(data, payload).map_or(data.len(), |(next, _)| next);
        if payload >= end { return Err("Empty HLS caption NAL"); }
        if data[payload] & 0x1f == 6 {
            if end - payload > SEI_BYTES { return Err("HLS caption SEI exceeds limit"); }
            let rbsp = unescape(&data[payload + 1..end])?;
            extract_sei(&rbsp, &mut triples)?;
        }
        cursor = end;
        if cursor >= data.len() { break; }
    }
    Ok(triples)
}
fn unescape(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    let mut index = 0;
    while index < data.len() {
        let byte = data[index];
        if zeros >= 2 && byte == 3 {
            if data.get(index + 1).is_none_or(|next| *next > 3) { return Err("Invalid HLS caption emulation prevention"); }
            zeros = 0;
        } else {
            out.push(byte);
            zeros = if byte == 0 { zeros + 1 } else { 0 };
        }
        index += 1;
    }
    Ok(out)
}
fn variable(data: &[u8], index: &mut usize) -> Result<usize, &'static str> {
    let mut value = 0usize;
    loop {
        let byte = *data.get(*index).ok_or("Truncated HLS caption SEI")?;
        *index += 1;
        value = value.checked_add(byte as usize).filter(|value| *value <= SEI_BYTES)
            .ok_or("HLS caption SEI value exceeds limit")?;
        if byte != 255 { return Ok(value); }
    }
}
fn extract_sei(rbsp: &[u8], triples: &mut Vec<[u8; 3]>) -> Result<(), &'static str> {
    let mut index = 0;
    let mut messages = 0;
    while index < rbsp.len() {
        if rbsp[index] == 0x80 && rbsp[index + 1..].iter().all(|byte| *byte == 0) { return Ok(()); }
        messages += 1;
        if messages > 256 { return Err("HLS caption SEI message count exceeds limit"); }
        let kind = variable(rbsp, &mut index)?;
        let size = variable(rbsp, &mut index)?;
        let end = index.checked_add(size).filter(|end| *end <= rbsp.len()).ok_or("Truncated HLS caption SEI payload")?;
        let payload = &rbsp[index..end];
        if kind == 4 && payload.starts_with(b"\xb5\x00\x31GA94") {
            if payload.len() < 11 { return Err("Truncated GA94 caption data"); }
            if payload[7] == 3 && payload[8] & 0x40 != 0 {
                let count = (payload[8] & 31) as usize;
                let tail = 10 + count * 3;
                if payload.len() <= tail || payload[tail] != 0xff { return Err("Truncated GA94 caption triples"); }
                if triples.len().checked_add(count).is_none_or(|count| count > TRIPLE_LIMIT) { return Err("HLS caption triple count exceeds limit"); }
                for triple in payload[10..tail].chunks_exact(3) { triples.push([triple[0], triple[1], triple[2]]); }
            }
        }
        index = end;
    }
    Err("Missing HLS caption SEI trailing bits")
}
#[derive(Default)]
struct Channels { current: [Option<bool>; 2] }
impl Channels {
    fn select(&mut self, service: Service, triples: &[[u8; 3]]) -> Vec<u8> {
        let mut selected = Vec::new();
        for &[flags, hi, lo] in triples {
            let field = flags & 3;
            if flags & 4 == 0 || field > 1 || hi.count_ones() % 2 == 0 || lo.count_ones() % 2 == 0 { continue; }
            let text_hi = hi & 0x7f;
            let text_lo = lo & 0x7f;
            if (0x10..=0x1f).contains(&text_hi) && (0x20..=0x7f).contains(&text_lo) {
                self.current[field as usize] = Some(text_hi & 8 != 0);
            }
            if field != service.field() || self.current[field as usize] != Some(service.secondary()) { continue; }
            // ff_ccaption_dec handles a single logical channel. Normalize only
            // already-attributed secondary control codes, preserving odd parity.
            let normalized = if (0x10..=0x1f).contains(&text_hi) { parity(text_hi & !8) } else { hi };
            selected.extend_from_slice(&[flags, normalized, lo]);
        }
        selected
    }
}
fn parity(byte: u8) -> u8 { let byte = byte & 0x7f; byte | if byte.count_ones() % 2 == 0 { 0x80 } else { 0 } }

/// A real-time decoded screen update. An empty screen clears the old one;
/// otherwise it stays until the next committed update or explicit scope reset.
/// The caller owns source/PID/epoch guards and renderer acceptance evidence.
pub(super) struct Screen { pub pts_ns: i64, pub ass: Vec<Vec<u8>> }
pub(super) struct Decoder { context: *mut AVCodecContext, service: Service, channels: Channels }
impl Drop for Decoder {
    fn drop(&mut self) { if !self.context.is_null() { unsafe { avcodec_free_context(&mut self.context); } } }
}
impl Decoder {
    pub(super) fn available() -> bool { unsafe { !avcodec_find_decoder_by_name(c"cc_dec".as_ptr()).is_null() } }
    pub(super) unsafe fn open(service: Service) -> Result<Self, &'static str> {
        let codec = avcodec_find_decoder_by_name(c"cc_dec".as_ptr());
        if codec.is_null() { return Err("Bundled CEA-608 decoder unavailable"); }
        let context = avcodec_alloc_context3(codec);
        if context.is_null() { return Err("Could not allocate CEA-608 decoder"); }
        let decoder = Self { context, service, channels: Channels::default() };
        let field = if service.field() == 0 { c"0" } else { c"1" };
        if av_opt_set(context as *mut c_void, c"real_time".as_ptr(), c"1".as_ptr(), 1) < 0
            || av_opt_set(context as *mut c_void, c"real_time_latency_msec".as_ptr(), c"0".as_ptr(), 1) < 0
            || av_opt_set(context as *mut c_void, c"data_field".as_ptr(), field.as_ptr(), 1) < 0
            || av_opt_set(context as *mut c_void, c"pkt_timebase".as_ptr(), c"1/1000000".as_ptr(), 0) < 0
            || avcodec_open2(context, codec, std::ptr::null_mut()) < 0 { return Err("Could not configure CEA-608 decoder"); }
        Ok(decoder)
    }
    /// Decoder state must be discarded if the caller cannot commit this segment.
    pub(super) unsafe fn decode(&mut self, triples: &[[u8; 3]], pts_ns: i64) -> Result<Option<Screen>, &'static str> {
        if triples.len() > TRIPLE_LIMIT { return Err("HLS caption triple count exceeds limit"); }
        let mut bytes = self.channels.select(self.service, triples);
        if bytes.is_empty() { return Ok(None); }
        let size = bytes.len();
        bytes.resize(size + 64, 0); // AV_INPUT_BUFFER_PADDING_SIZE in the bundled headers.
        let mut packet: AVPacket = std::mem::zeroed();
        packet.data = bytes.as_mut_ptr(); packet.size = size as c_int;
        packet.pts = pts_ns / 1000; packet.dts = packet.pts;
        struct Display(AVSubtitle);
        impl Drop for Display { fn drop(&mut self) { unsafe { avsubtitle_free(&mut self.0); } } }
        let mut display = Display(std::mem::zeroed());
        let mut got = 0;
        if avcodec_decode_subtitle2(self.context, &mut display.0, &mut got, &mut packet) < 0 { return Err("CEA-608 decode failed"); }
        if got == 0 { return Ok(None); }
        let sub = &display.0;
        if sub.num_rects > 32 || sub.num_rects != 0 && sub.rects.is_null() { return Err("CEA-608 output exceeds rectangle limit"); }
        let mut ass = Vec::new();
        let mut retained = 0usize;
        for index in 0..sub.num_rects as usize {
            let rect = *sub.rects.add(index);
            if rect.is_null() || (*rect).type_ != 3 || (*rect).ass.is_null() { return Err("CEA-608 decoder returned non-ASS output"); }
            let ptr = (*rect).ass as *const u8;
            let mut length = 0;
            while length < 64 * 1024 && *ptr.add(length) != 0 { length += 1; }
            if length == 64 * 1024 { return Err("CEA-608 output line exceeds limit"); }
            retained = retained.checked_add(length).filter(|bytes| *bytes <= OUTPUT_BYTES).ok_or("CEA-608 output exceeds byte limit")?;
            let payload = std::slice::from_raw_parts(ptr, length);
            // cc_dec emits one ASS rectangle per successive whole-screen
            // update, not independent layers. The final update at this packet's
            // timestamp supersedes earlier ones, including an explicit clear.
            let text = payload.splitn(9, |byte| *byte == b',').nth(8)
                .ok_or("CEA-608 decoder returned invalid ASS packet")?;
            ass.clear();
            if !text.is_empty() { ass.push(payload.to_vec()); }
        }
        // real_time updates describe the screen at this actual video PES
        // timestamp. cc_dec's sub.pts may name the previous buffered screen's
        // start (notably for erase-display-memory); it cannot date a new clear.
        Ok(Some(Screen { pts_ns, ass }))
    }
}

#[cfg(test)]
#[path = "hls_cea608_tests.rs"]
mod tests;
