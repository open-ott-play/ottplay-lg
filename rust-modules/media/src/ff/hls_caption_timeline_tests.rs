use super::*;
fn scope() -> Scope {
    Scope { source: "source-one".into(), native_generation: 9, discontinuity: 4,
        selection_generation: 8, transport_stream_id: 10, program_id: 1, video_pid: 256, service: 1 }
}
fn header() -> Vec<u8> {
    b"[Script Info]\nScriptType: v4.00+\n[V4+ Styles]\n[Events]\n".to_vec()
}
fn update(seconds: i64, text: &str) -> Update {
    Update { pts_ns: seconds * 1_000_000_000, ass: vec![format!("0,0,Default,,0,0,0,,{text}").into_bytes()] }
}
fn body<'a>(snapshot: &'a Snapshot, scope: &Scope, seconds: i64) -> Option<&'a [u8]> {
    snapshot.screen_at(scope, seconds * 1_000_000_000).map(|rects| rects[0].as_ref())
}
fn events(snapshot: &Snapshot) -> &[Event] {
    let Content::Embedded { events, .. } = &snapshot.source.content else { panic!("embedded source"); };
    events
}
#[test]
fn demux_ahead_screens_do_not_replace_the_playheads_current_screen() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    let snapshot = timeline.commit(&scope, vec![update(2, "First"), update(8, "Ahead")], 3_000_000_000).unwrap();
    assert!(body(&snapshot, &scope, 3).unwrap().ends_with(b"First"));
    assert!(body(&snapshot, &scope, 8).unwrap().ends_with(b"Ahead"));
    assert!(body(&snapshot, &scope, 0).is_none());
    assert_eq!(events(&snapshot)[0].start_ms, 2000);
    assert_eq!(events(&snapshot)[0].duration_ms, 6000);
    assert_eq!(events(&snapshot)[1].start_ms.checked_add(events(&snapshot)[1].duration_ms), Some(i64::MAX));
}
#[test]
fn explicit_clear_closes_open_screen_without_inventing_a_four_second_lifetime() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    let before = timeline.commit(&scope, vec![update(1, "Held")], 0).unwrap();
    assert!(body(&before, &scope, 50).is_some(), "screen is still open at the real playhead");
    let cleared = timeline.commit(&scope, vec![Update { pts_ns: 70_000_000_000, ass: Vec::new() }], 10_000_000_000).unwrap();
    assert!(body(&cleared, &scope, 69).is_some());
    assert!(body(&cleared, &scope, 70).is_none());
    assert_eq!(events(&cleared).len(), 1);
    assert_eq!(events(&cleared)[0].duration_ms, 69_000);
    assert!(cleared.source.revision > before.source.revision);
    assert!(body(&before, &scope, 70).is_some(), "old immutable publication was not mutated");
}
#[test]
fn rejected_late_scope_or_partial_batch_preserves_the_accepted_history() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    timeline.commit(&scope, vec![update(1, "Held")], 0).unwrap();
    for changed in 0..7 {
        let mut stale = scope.clone();
        match changed {
            0 => stale.source = "other".into(), 1 => stale.native_generation += 1,
            2 => stale.discontinuity += 1, 3 => stale.selection_generation += 1,
            4 => stale.program_id += 1, 5 => stale.video_pid += 1, _ => stale.service += 1,
        }
        assert!(timeline.commit(&stale, vec![update(2, "Stale")], 0).is_err());
    }
    assert!(timeline.commit(&scope, vec![update(2, "Would be valid"), update(1, "Backwards")], 0).is_err());
    let snapshot = timeline.commit(&scope, Vec::new(), 0).unwrap();
    assert!(body(&snapshot, &scope, 3).unwrap().ends_with(b"Held"));
    assert_eq!(events(&snapshot).len(), 1);
}
#[test]
fn bounded_history_keeps_the_active_predecessor_and_nearby_future() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    timeline.commit(&scope, vec![update(0, "Old"), update(30, "Current"), update(80, "Future")], 0).unwrap();
    let snapshot = timeline.commit(&scope, Vec::new(), 100_000_000_000).unwrap();
    assert!(body(&snapshot, &scope, 39).is_none(), "evicted history has no fabricated screen");
    assert!(body(&snapshot, &scope, 40).unwrap().ends_with(b"Current"));
    assert!(body(&snapshot, &scope, 80).unwrap().ends_with(b"Future"));
    assert_eq!(snapshot.screens.len(), 2);
    assert_eq!(events(&snapshot)[0].start_ms, 40_000);
}
#[test]
fn future_count_text_and_byte_limits_refuse_without_dropping_current_screen() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    timeline.commit(&scope, vec![update(0, "Current")], 0).unwrap();
    assert!(timeline.commit(&scope, vec![update(121, "Too far ahead")], 0).is_err());
    let oversized = Update { pts_ns: 1, ass: vec![vec![b'A'; MAX_RECT_BYTES + 1]] };
    assert!(timeline.commit(&scope, vec![oversized], 0).is_err());
    let updates = (0..=MAX_UPDATES).map(|index| Update { pts_ns: index as i64, ass: Vec::new() }).collect();
    assert!(timeline.commit(&scope, updates, 0).is_err());
    let snapshot = timeline.commit(&scope, Vec::new(), 0).unwrap();
    assert!(body(&snapshot, &scope, 1).unwrap().ends_with(b"Current"));
}
#[test]
fn equal_timestamp_updates_replace_the_whole_screen_and_scope_reset_changes_identity() {
    let scope = scope();
    let mut timeline = Timeline::new(scope.clone(), 1, header()).unwrap();
    timeline.commit(&scope, vec![update(1, "First"), update(1, "Final")], 0).unwrap();
    let snapshot = timeline.commit(&scope, Vec::new(), 0).unwrap();
    assert_eq!(events(&snapshot).len(), 1);
    assert!(body(&snapshot, &scope, 1).unwrap().ends_with(b"Final"));
    let mut next = scope.clone(); next.discontinuity += 1;
    let fresh = Timeline::new(next.clone(), 2, header()).unwrap().commit(&next, Vec::new(), 0).unwrap();
    assert!(fresh.screen_at(&scope, 1_000_000_000).is_none());
    assert!(fresh.screen_at(&next, 1_000_000_000).is_none());
    assert_ne!(snapshot.source.id, fresh.source.id);
}
