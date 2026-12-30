# Modern provider browsing

Modern presents provider, profile and category choices as native collection
cards using the same card components as media libraries. Opening a card performs
its existing canonical navigation action; it does not manufacture playback or
preview authority. Add/Edit/Connect and disabled choices remain in the shared
Browse controls, so one management row cannot turn the whole catalogue into a
text form. Actual settings and editors retain their normal form controls.

Category cards use real current membership counts and, within a bounded display
budget, representative member artwork. A member's plot is not presented as its
folder's synopsis, and profiles do not borrow another profile's old catalogue art.
Containers can display explicitly supplied descriptions through the shared reader.

The Modern OTT catalogue shows a presentation-only **All** row followed by a
horizontal row for each real provider category. It uses the same catalogue,
category membership and user-defined ordering as the Classic channel list. Native Plex Home continues to use its
server-provided hubs; the OTT catalogue does not invent Plex recommendations.

## One Modern design system

Modern cards, shelves and the player HUD share the tokens in
`ott_ui::modern`, with Plex as the reference:

- **Type scale:** one ladder for hero/HUD title, shelf heading, bold card title,
  card meta/programme line and badge.
- **Card anatomy:** media, live channel and provider-folder cards share the same
  radius, focus scale, two-pixel focus keyline, title/meta roles and line clamps.
  Sources differ only in artwork fit (cover for film/episode, contained logo for
  a live channel or folder) and in whether a programme/progress line is real.
- **Shelf rhythm:** one heading height and row gap for every shelf.
- **Player HUD:** scrims, title/context/detail blocks, transport row, rail,
  badges and control icons read one set of sizes and alphas.

These are presentation roles, not per-source styles. Classic keeps its own
presentation unchanged.

## All providers in one Modern view

In the unfiltered Modern channel list, when at least two enabled profiles exist
across all providers, a **Providers** folder shelf is placed above **All** and the
category shelves. Every enabled profile is a portrait container card at the same
time; provider registry order and the saved profile order decide placement.
Profiles hidden by a managed Plex server and disabled profiles are omitted. A
single enabled profile keeps the original folderless shelves.

Each folder card performs the existing canonical `SelectProfile` container
action; it never carries a playback locator. Its state comes from real runtime
facts: the active profile shows Loading while its catalogue is loading, Active
when complete, or Offline after a catalogue failure (still selectable for retry);
a configured background profile shows Ready; a profile with no source shows Not
set and cannot be selected. Selecting a folder keeps the canonical profile and
source binding for later playback; it never carries a playback locator itself.
The current active catalogue stays below the folder shelf, and Up/Down/Left/Right
and navigation memory treat the folder shelf like any other row.

### Retained provider catalogues

The runtime keeps the last complete catalogue observed for each enabled profile
in a presentation-only cache guarded by the profile id and configured source. On
a profile switch or catalogue completion the previous complete catalogue is
retained, so Modern can show several providers at once without reloading them:

- The folder shelf remains at the top in provider registry order and saved
  profile order. Folder state is honest: active Loading/Active/Offline/Empty,
  and background providers show Loading while their own request is in flight,
  Ready once its complete catalogue is retained, Empty for a successful empty
  scan, Sign in required for an authorization failure, or Offline for any other
  failure. Only a Ready retained catalogue contributes provider shelves.
- After the active All and category shelves, every retained provider contributes
  one **All** shelf (titled `<provider> · All`) and one shelf per real category
  (`<provider> · <category>`), using that provider's own category membership.
- Retained rows are namespaced (`provider-item:<profile>:<entry>`) but keep the
  canonical `Play(entry_id)` action. Entries whose canonical id already belongs
  to the active catalogue or an earlier provider are skipped, so an id never
  points at two owners.
- Up/Down move across provider folders, active categories and retained provider
  shelves; Left/Right move inside the current shelf. Existing shelf memory keeps
  each row's remembered item and scroll, and Enter on a provider folder still
  performs the canonical `SelectProfile` action.
- A disabled or removed profile, or a profile whose source changed, retires its
  cached shelves instead of showing stale rows.

Folder cards, All shelves and every category occurrence share the same
50,000-occurrence limit. Exceeding it, or a malformed row/shelf map, falls back
to the complete flat grid with the canonical rows; no provider is truncated.

### Background loading and playing retained rows

At startup and while Modern is loaded, the runtime fills the retained cache
with one bounded background request at a time, in provider registry and saved
profile order. Each request uses only the provider's normal catalogue transport
and scans the enabled, configured, non-active profiles that do not yet have a
current retained catalogue. It is skipped for Plex (which requires the App
capture owner) and filesystem Local profiles (which require a verified folder
grant); HTTP server-library Local profiles are ordinary network sources and may
be prefetched. A failed or empty profile is not retried in a loop for the same
source; changing its source, selecting it explicitly or disabling it prunes the
attempted record. Results, cancellation and stale tokens are accepted only while
the profile still exists, is enabled, keeps the same source, is not hidden by a
managed Plex server and has not become the active owner. A cancelled request
records no outcome and remains eligible. Prefetch never selects a profile,
answers a remote command, or grants playback authority.

Pressing Play on a retained non-active provider row is a canonical profile
switch: when exactly one enabled non-active Ready cached catalogue owns the
item's canonical id, the runtime saves the profile selection and defers the item
until that provider's own catalogue has finished loading. The deferred Play is
replayed only if the fresh active catalogue still owns the item; otherwise the
intent is retired and the status reports that the item is no longer available
from its provider. Ambiguous or unknown ids are refused, never guessed, and any
other viewer action, profile change or failed catalogue retires the pending
intent. The cached snapshot itself never authorizes playback, and the ordinary
parental, policy and source-binding gates run again when the Play is replayed.

In the unfiltered **All** view, Left and Right move within a category. Up and
Down, including the mouse wheel, move between rows and return to that row's
remembered item. Each row keeps its own horizontal scroll. Opening an item's
actions or returning through navigation memory preserves the position while
the source is unchanged. This is application navigation memory, not a new
persisted profile setting or a guarantee across process restarts.

A title may belong to multiple categories. Each occurrence has an independent
focus position, but Play, Preview and Favorites still address the same canonical
item. Category rows reference one shared metadata table; they do not copy each
film's description and media locator into every row.

Search, Favorites, a selected category, temporary Local sessions and Classic
retain their existing list/grid presentation. Empty categories have no shelf.
The All row contains every canonical item, including uncategorized items; it is
not a fabricated provider category. Real category overlap references the same
canonical rows. Progressive discovery can append to these rows without selecting
or playing a new item.
The presentation admits at most 50,000 total occurrences, including the All row.
Deeper or larger overlap falls back to the complete flat All grid; it never truncates
categories or content. Removed shelf focus keys are retired on refresh rather
than accumulating across source replacements.

Source replacement retires row memory, including provider/profile/category card
focus and open descriptions. Returning through navigation retains the caller's
focus only while its current source remains valid. Live M3U rows use their explicit
live metadata for landscape cards and programme captions. Channel logos and
collection thumbnails fit inside their card; film and episode covers retain the
existing cover treatment.

Catalogue appends, navigation tokens and
presentation updates do not grant permission to reuse old playback requests;
those requests still use the current source-bound command contract.

## VPortal descriptions and artwork

The source parser converts recognised formatting tags and one layer of HTML
entities into plain text. Paragraph and line breaks remain. Unknown or malformed
angle-bracket prose is retained as text; the native player does not execute it.
Double-escaped text is not repeatedly decoded.

The source marks where the synopsis starts after its generated year, duration
and age facts. Classic and Modern previews start there, rather than spending
their limited space on those facts. **Description** retains the facts and the
entire admitted text. No title/year-looking sentence is guessed or removed.
The annotation is checked against the complete text during projection; painting
uses a constant-time checked slice, and stale annotations fall back to full text.

Native VPortal artwork supports explicit HTTP and HTTPS addresses and relative
paths, including inherited episode artwork. Its explicit portrait `img` is
preferred to `imglr`; validated inherited artwork remains a fallback. The image
request does not
borrow VPortal or Plex authentication headers. Existing request, byte and decode
limits remain in force; no browser artwork proxy or HTTPS downgrade was added.
The selected-item detail panel retains its shared aspect-fit image renderer. A
supplied URL still needs a successful fetch and sufficient panel space.

## Local artwork retention

Already discovered ordinary Local covers can remain visible after focus moves.
The source-owned RAM cache retains at most 64 positive artwork proofs and 256 KiB
of accounted model data. It retains no media-file copies or full descriptions and
starts no extra scan. Each lookup checks the current profile, canonical item and
locator, and authorized root receipt; stale proof cannot authorize artwork reads.
Favorite previews retain their separate selected-item guards. The shared image
store continues to own texture loading and eviction.

## Verification scope

Host regressions exercise the real focus dispatcher, per-row memory, catalogue
updates, full-description reader inputs and a loopback HTTP JPEG request. These
checks do not establish physical-TV appearance or a new installed package.
Use the source revision and delivery receipt when qualifying a later LG build.
