# Playback navigation

## Live channels and catalogue actions

For a live OTT channel, the remote's **CH+/CH−** buttons select the next or
previous item in the current list in both Classic and Modern. They work with
the video controls visible or hidden; hiding the transport HUD does not consume
these channel-specific buttons. Number keys select a channel by its
displayed number; a visible information banner does not block number entry.
Multi-digit entry waits for the existing two-second input window before opening
the selected channel. Finite-video seek shortcuts keep their separate rules.

Browsing a different category does not replace the list admitted for the
currently playing item. Fullscreen CH+/CH− continue that admitted list until a
new item is explicitly opened. Source replacement, removal or changed media
authority invalidates the old list; browsing alone does not. An explicit
category selection focuses the playing item when its unique occurrence is
present in that category.

After a live-channel playback failure, CH+/CH− and number entry remain available
only while the original profile, source and list are still current. Switching
sources, stopping or suspending playback retires that recovery context. These
keys do not grant transport control over the failed decoder or bypass kiosk and
parental checks.

A destination can also be refused before the decoder is replaced. In that case,
the previous channel keeps playing, and the visible selection and player footer
return to that playing channel instead of staying on the destination that never
started. A refused destination does not run its own background retry while
another channel holds the picture; the next CH+/CH− press steps from the
playing channel, so a slow channel that has meanwhile warmed up is tried again.
Direct multiplexed MPEG-TS HLS currently
requires H.264 video with AAC audio, qualified embedded MP2 audio, or no audio;
a refusal names common known codec pairs. [Embedded MP2](native-hls-mp2.md)
uses the existing PCM audio pipeline after device capability checks.
This is a limitation of the application's HLS segment handling,
not a statement about the television's decoder capabilities. Playback of the
same codecs from progressive files follows a different path.

The Modern channel-list header offers **Search** and **Add/remove Favorite** for
the selected playable item, followed by **Description** when space permits.
Long category names shorten before these primary actions. In **Browse**, the
current Channel list item retains focus: Down once reaches Search and Down twice
reaches Add/remove Favorite when both actions are available. Returning from
Browse preserves the selected item; adding a Favorite does not start playback.
Installation-level menu visibility and source capabilities still apply.

## Finite video transport

**Modern** includes **Previous/Next** in the default control row for an episode with a
neighbor in its existing PlayQueue; there is no setting for them. Movies, extras and a queue
without either neighbor omit both, leaving the other three discs at the same positions.

**Classic** uses compact channel/programme information and a timeline instead of that disc
row and the bottom Info/Chapters tabs. Open **Menu** for the available audio, subtitle and
playback actions. Contextual Skip and Up Next offers retain their controls.

Settings → Video & playback has one per-profile option, **Instant D-pad seeking**, Off by
default. Off preserves reveal → target → OK for Left/Right. On makes a fresh Left/Right press
jump immediately by the configured Skip interval when the controls are hidden. With controls
visible, it still previews and waits for OK. Holding the D-pad in this optional
hidden-controls path does not start a scrub.

Dedicated **rewind/fast-forward** keys work independently of that option. A tap commits one
Skip interval jump on release, without opening the controls or requiring OK. Waiting for the
release lets a hold use the existing shared held-key mechanism without first seeking. A hold
raises the scrubber, moves its pending target continuously and waits for OK; Back cancels it.

Immediate jumps preserve pause. Fresh taps no more than 1.5 seconds apart accumulate from the
last clamped requested target, including when reversing direction. An earlier keyframe landing
therefore cannot erase the requested travel. After a longer gap, the next tap starts from the
current intended playhead. Another control, pointer interaction, a held scrub or a new item
ends the burst; a same-item seek reload preserves it. A dismissed immediate seek stays hidden
through the first new picture; ordinary rebuffering and failures retain their diagnostic read-out.

The Modern default control row is **Previous, Next**, a wider gap, then **Subtitles, Audio, More**.
Previous restarts at five seconds or later and shows the restart arrow. Before five seconds it
plays the preceding queue item. Unavailable buttons are dimmed, have no pointer stop and are
skipped by keyboard focus. Entering the row focuses Next when enabled, otherwise its first
enabled button. Marker offers and Up Next retain their precedence over this row.

## Queue continuity and maintenance

The feature reuses the existing player screen, focus engine, transport widget, seek request and
stop/resolve/start transaction. It does not copy a player renderer or change native decoding.
Its main files are:

| File under `rust-modules/` | Responsibility |
| --- | --- |
| `screens/src/player/seek_jump.rs` | FF/REW tap policy and optional D-pad jumps |
| `appkit/src/player_hud/seek_jump.rs` | Short-burst requested-target accumulation |
| `appkit/src/player_hud/state.rs` | One default disc row and its availability |
| `appkit/src/player_hud/classic.rs` | The row's icons and shared HStack geometry |
| `media/src/route/queue_navigation.rs` | Queue neighbors, continuation and five-second rule |
| `plex/src/plex/session/playback_options.rs` | Independent preference types and defaults |
| `plex/src/plex/queue_window.rs` | Read the existing PlayQueue around a target item |
| `src/app/playback/queue_transport.rs` | Queue handoff shared with Up Next |

Queue handoffs preserve the PlayQueue ID, selected item ID and known rows through the shared
resolve environment. Creating a replacement queue from its remaining tail would lose Previous.
Each handoff reads the existing window around the target item ID using
`GET /playQueues/{playQueueId}` with `center`, `window`, `includeBefore`, `includeAfter` and
`own=0`, as specified in `docs/plex-openapi.json`. Expired, unavailable or mismatched windows
retain the known snapshot. The queue-window behavior is shared with automatic advance.

## OTT fullscreen menu

The source-bound Menu offers **Description** when the accepted playing metadata
contains a synopsis or current programme information. This includes finite
VPortal and local videos; missing metadata does not invent an EPG. **Favorites**
uses the normal durable category choice before opening the mixed list. Changing
the source or navigating away invalidates a delayed selection result.

The remote's Green key opens **Records** only when the current channel advertises
an available archive. Failed/loading playback does not borrow this capability
from a retained channel. Audio and subtitle menus continue to use the actual
current track inventory and its supported operations.

The D-pad option serves remotes without dedicated FF/REW keys. It can also make frequent jumps
through filler sections in anime more convenient while preserving the ordinary D-pad default.

## Live-proxy session behaviour (reviewed 2026-12-30)

The native client opens one admission walk and, when the 15 s admission note is
fresh, one playback start for the same source; a refused destination does not run
its own background retry while another channel holds the picture, and CH+/CH−
steps from the playing channel. Return to a recently admitted channel reuses the
note without spending it. Combined with the NAS proxy's keep-alive playlists and
`fetchIntervalMultiplier: 1.0` (see `docs/native-zap-latency.md`), a zap or
return does not leave a second active proxy session behind. This was verified from
the source and the read-only live configuration, not from a packet capture or a
physical television; live session counts under real zapping remain a human
acceptance item.

## Synthetic regression

Use a fresh evidence directory for each run. No household account is needed:

```sh
make sim-macos
python3 tests/fixtures/make_fixtures.py --only mockverify --out /tmp/navigation-media
python3 tests/playback_navigation_sim.py --sim rust-modules/target-sim/debug/plxnative-sim \
  --media /tmp/navigation-media --out /tmp/navigation-evidence
```

This exercises queue continuity, restart after five seconds, an immediate hidden-HUD FF tap,
and visible-HUD D-pad confirmation. Add `--instant-dpad` to exercise the optional D-pad path.
For a repeated-keyframe regression, make a copy with 12-second keyframes (24 fps):

```sh
mkdir -p /tmp/navigation-long-gop
ffmpeg -y -i /tmp/navigation-media/mockverify-v1.mkv -t 60 -map 0 \
  -c:v libx264 -preset ultrafast -b:v 8M -minrate 8M -maxrate 8M -bufsize 16M \
  -x264-params nal-hrd=cbr -g 288 -keyint_min 288 -sc_threshold 0 \
  -c:a copy -c:s copy /tmp/navigation-long-gop/mockverify-v1.mkv
cp /tmp/navigation-media/mockverify-v2.mkv /tmp/navigation-media/mockverify-v2.eng.srt /tmp/navigation-long-gop/
python3 tests/playback_navigation_sim.py --sim rust-modules/target-sim/debug/plxnative-sim \
  --media /tmp/navigation-long-gop --out /tmp/navigation-burst --rapid-seeks
```

The burst regression uses FF taps with the D-pad option Off. Three requested targets advance by
exactly ten seconds while two adjacent taps land on the same keyframe and the sequence reaches
a later keyframe. Host tests also cover REW reversal, intervals, bounds, clock wrap, expiry,
reset, tap versus hold, disabled focus, row spacing and title fitting. Simulator checks do not
establish LG decoding, text rasterization or hardware video-plane behavior; use `tv-session`
for those before shipping.
