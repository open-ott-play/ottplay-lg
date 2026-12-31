# Why a channel change is slower than the original player

Measured on 2026-12-11 against the live M3U provider the reference player uses
(`hls-proxy.2560801.xyz:9999`, 1960 channels), from this Mac, over the same
network the television uses.

## The measurement

Three channels, timed request by request (curl, TTFB):

| Request | Channel A | Channel B | Channel C |
| --- | --- | --- | --- |
| channel playlist (master) | 430 ms | 428 ms | 440 ms |
| variant / media playlist | **3019 ms** | **20005 ms (timeout)** | **7021 ms** |

The provider's second hop — master → variant — is the expensive one: seconds,
sometimes past the 20 s probe. The first hop is a steady ~430 ms.

## What the native path does with those seconds

Two walks, not one:

1. **Admission (`ff::external_hls::inspect`)** fetches the master, then the
   selected variant, then opens one segment and probes its codecs
   (`inspect_from_first`). Two to three sequential requests.
2. **Playback (`ff::external_hls::initial_playback_media`)** establishes a
   *fresh* context and walks the master chain again: master, then variant.

So a zap pays the provider's slow second hop twice. With the numbers above that
is roughly 2 × (0.43 s + 3…7 s) ≈ **7–15 s** of pure provider latency before the
first decoded picture, which matches what the owner sees and what the decoder
priming (~0.7 s) cannot explain.

The original web player walks the same chain **once** and starts on the first
segment it already has. That single difference accounts for most of the gap;
decoder priming, worker spawn and teardown are noise beside it.

## Why the second walk is not simply removed

`initial_playback_media`'s contract says a playback worker must establish its
own context — the provider issues a per-session master, so reusing the
admission response across a new session is not safe in general
(`inspected_hls_source` keeps the admitted input for exactly this reason). The
duplication is deliberate; the cost is the provider's.

## The levers, in order of value

1. **One walk instead of two.** Pass the admission's master→variant result into
   the playback worker as a *prefetch* that it validates against its own
   context, falling back to a fresh walk on any mismatch (401/403, session
   token, changed variant list). Saves 3–7 s on every zap. This is the change
   worth doing, and it needs device verification because the fallback path is
   what protects providers with per-session masters.
2. **Skip the segment probe when the master declares `CODECS=`.** The playlist
   usually names `avc1…/mp4a…`; when it does, admission can validate the
   declaration instead of downloading and demuxing a segment. Saves one request
   and a segment's bytes. Needs the same frozen-codec guarantees the probe
   gives today.
3. **Nothing else in the native path is comparable.** Teardown, worker spawn
   and decoder priming together are under a second on this hardware.

## What is not the cause

- The live-edge resync fix (`ff/external_hls.rs`, v0.5.0) does not touch the
  cold path: a zap is a fresh Load with a fresh cursor.
- Connection reuse across channels is blocked by a documented boundary in
  `curlio` (inspection and playback own separate HTTP contexts), and it would
  save ~0.4 s — an order of magnitude less than lever 1.

## What changed (0.5.9)

Lever 1, in the media layer and without a signature change: admission notes the
media playlist it read (`ADMITTED_MEDIA`, keyed by the source, fifteen seconds
at most), and the playback start uses that note when it is the same source and
still parses to a media playlist. Everything else — another source, an old note, a
playlist that became a master — walks exactly as before, which is what keeps a
provider that issues a session per request correct. On this provider that is one
of the two master→variant hops, measured at 3–7 seconds.

The note is NOT spent by the start that uses it: a viewer stepping back and forth
between two channels returns to one whose playlist was read seconds ago, and that
return is the second slow change. Its age is the whole guard — a note older than
fifteen seconds is discarded, and the playback's own refresh follows the live edge
from whatever the start used. Three tests pin the reuse, the repeated start and the
fallback (`external_hls_fetch_tests`).

## Current `hls-proxy` behaviour (reviewed 2026-12-30)

The live NAS configuration was checked read-only against
`terraform-portainer-synology/deployments/hls-proxy/CONFIG.local.md`:

- `fetchIntervalMultiplier: 1.0` — the remote playlist refreshes at least once per
  segment; the stock `1.5` no longer stretches the variant wait.
- `fastStartChunks` and `fastStartChunksWhenPlaylistIsShort` are absent from
  `local.json`, so the stock `2` / `4` apply instead of the old `1` / `1`
  overrides. The first served window has at least two ready segments.
- `minDownloadPeriod: 3000`, `minDownloadSpeed: 62500`, `speedCheckMultiplier: 0.5`
  remain the tuned slow-source checks.
- The shared frontend keeps HTTP/1.1 upstream keep-alive for playlists and
  `/status.json`; `/status.json` is gzipped, playlists are not gzipped.
  `Access-Control-Allow-Private-Network: true` is present in the frontend
  `http` block. `useUserAgent` stays empty and file logging stays off by default.

These are transport-level changes on the proxy; they do not remove either
master → variant walk described above. The admission-note reuse remains the only
native-side saving measured for the second hop. Physical-TV start latency after
these changes has not been re-measured and remains a human acceptance item.
