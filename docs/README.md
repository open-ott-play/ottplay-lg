# Documentation

Start with [the migration plan](port-plan.md) and
[installation and acceptance](ott-native-delivery.md).

For paired controller banners and camera snapshots, see
[Home Assistant notifications](home-assistant-notifications.md).

For category rows, synopsis previews and native artwork handling, see
[Modern provider browsing](modern-provider-browsing.md).

For scanned LG channels, LG Channels and system-player handoff, see
[System television](system-television.md).

Lifecycle labels: **current** describes the code in this checkout and is kept in
step with it; **frozen** is a measurement or an accepted result recorded at a
date; **historical** is an earlier investigation or an upstream document,
retained for provenance.

The native source import also retains implementation references and historical
upstream investigations. They document code behavior and original experiments;
they do not certify a new OTTPlay LG package or our hardware. Source provenance,
current build receipts and explicit acceptance results take precedence when
identifying a deliverable.

## Sections

- [Using the app](using-the-app/README.md) — installation, sources, settings, Favorites and other owner-facing behaviour.
- [Playback](playback/README.md) — the playback pipeline, controls, subtitle handling and media formats.
- [Remote control and CLI](remote-control/README.md) — the key map and the authenticated command surfaces.
- [Plex](plex/README.md) — the PMS API layer, its design history and Plex-specific behaviour.
- [UI and rendering](ui-and-rendering/README.md) — the retained UI framework, the design system and the measured frame budget.
- [Architecture and development](development/README.md) — module layout, build, code rules and the audits behind them.
- [Delivery and releases](delivery/README.md) — packaging, the native release pipeline and release evidence.
- [Platform notes](platform-notes/README.md) — webOS version measurements, the webOS 5+ port and localisation.

The [design system index](DESIGN.md) points at the files that enforce each
design claim, and [TODOS](TODOS.md) holds the open work list.
