use super::*;
fn triple(field: u8, hi: u8, lo: u8) -> [u8; 3] { [0xfc | field, parity(hi), parity(lo)] }
fn sei(triples: &[[u8; 3]]) -> Vec<u8> {
    let mut payload = b"\xb5\x00\x31GA94\x03".to_vec();
    payload.extend_from_slice(&[0x40 | triples.len() as u8, 0xff]);
    for triple in triples { payload.extend_from_slice(triple); }
    payload.push(0xff);
    let mut out = vec![0, 0, 1, 6, 4, payload.len() as u8];
    out.extend(payload); out.push(0x80); out
}
#[test]
fn ga94_registered_caption_payload_survives_multiple_sei_and_nal_messages() {
    let triples = [triple(0, 0x14, 0x29), triple(0, b'H', b'I')];
    assert_eq!(extract_annexb(&sei(&triples)).unwrap(), triples);
    let mut packet = vec![0, 0, 1, 9, 0xf0];
    packet.extend(sei(&triples));
    packet.extend_from_slice(&[0, 0, 1, 5, 0x88]);
    assert_eq!(extract_annexb(&packet).unwrap(), triples);
}
#[test]
fn malformed_sei_sizes_and_limits_fail_without_partial_caption_output() {
    assert!(extract_annexb(&vec![0; AU_BYTES + 1]).is_err());
    let valid = sei(&[triple(0, 0x14, 0x29)]);
    for end in 6..valid.len() { assert!(extract_annexb(&valid[..end]).is_err()); }
    assert!(unescape(&[0, 0, 3]).is_err());
    assert!(unescape(&[0, 0, 3, 4]).is_err());
    assert_eq!(unescape(&[0, 0, 3, 1]).unwrap(), [0, 0, 1]);
}
#[test]
fn services_are_attributed_by_field_and_control_channel_without_decoding_708() {
    let triples = [triple(0, 0x14, 0x29), triple(0, b'A', b'A'),
        triple(0, 0x1c, 0x29), triple(0, b'B', b'B'),
        triple(1, 0x14, 0x29), triple(1, b'C', b'C'),
        [0xff, parity(b'D'), parity(b'D')]];
    let mut channels = Channels::default();
    let cc1 = channels.select(Service::Cc1, &triples);
    assert!(cc1.chunks_exact(3).any(|t| t[1] & 0x7f == b'A'));
    assert!(!cc1.chunks_exact(3).any(|t| matches!(t[1] & 0x7f, b'B' | b'C' | b'D')));
    let cc2 = Channels::default().select(Service::Cc2, &triples);
    assert!(cc2.chunks_exact(3).any(|t| t[1] & 0x7f == b'B'));
    assert_eq!(cc2[1] & 0x7f, 0x14, "selected secondary control is normalized for single-channel decoder");
    assert!(cc2.iter().skip(1).enumerate().filter(|(index, _)| index % 3 != 2)
        .all(|(_, value)| value.count_ones() % 2 == 1));
    let cc3 = Channels::default().select(Service::Cc3, &triples);
    assert!(cc3.chunks_exact(3).any(|t| t[1] & 0x7f == b'C'));
}
#[test]
fn unattributed_text_and_bad_parity_never_change_the_selected_service() {
    let data = [triple(0, b'H', b'I'), [0xfc, 0x14, 0x29]];
    assert!(Channels::default().select(Service::Cc1, &data).is_empty());
}

// These are real EIA-608 paint-on / erase-display-memory control vectors,
// carried in valid ATSC cc_data triples with odd parity. This test deliberately
// requires the rebuilt pinned FFmpeg bundle; decoder absence is a failure.
#[test]
fn bundled_cc_dec_decodes_primary_secondary_and_second_field_then_clears_screen() {
    let _serial = plx_base::testlock::serial();
    let _ffmpeg = crate::ff::image_subtitle_tests::bind_host_ffmpeg();
    assert!(Decoder::available(), "rebuild the bundled host FFmpeg with ccaption enabled");
    for (service, field, channel_control) in [
        (Service::Cc1, 0, 0x14), (Service::Cc2, 0, 0x1c),
        (Service::Cc3, 1, 0x14), (Service::Cc4, 1, 0x1c),
    ] {
        let mut decoder = unsafe { Decoder::open(service) }.unwrap();
        let visible = [triple(field, channel_control, 0x29),
            triple(field, channel_control, 0x60), triple(field, b'H', b'I')];
        let video_packet = sei(&visible);
        let observed = extract_annexb(&video_packet).unwrap();
        let screen = unsafe { decoder.decode(&observed, 1_000_000_000) }.unwrap().expect("real decoded screen");
        assert_eq!(screen.pts_ns, 1_000_000_000);
        assert!(screen.ass.iter().any(|line| line.windows(2).any(|text| text == b"HI")), "decoder emitted the selected service text");
        let erased = unsafe { decoder.decode(&[triple(field, channel_control, 0x2c)], 3_000_000_000) }
            .unwrap().expect("explicit decoded clear");
        assert_eq!(erased.pts_ns, 3_000_000_000);
        assert!(erased.ass.is_empty());
        assert!(unsafe { decoder.decode(&[[0xff, parity(b'X'), parity(b'X')]], 4_000_000_000) }.unwrap().is_none(),
            "708 data never becomes608 service text");
    }
}
