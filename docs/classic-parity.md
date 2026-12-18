# Classic parity: the original player's screen menu and its key path

Status: audit + pinned contract. `contracts/classic-screen-menu-v1.json` is the
extracted reference (FOSS `47adabad`, `src/ui/menu-registry.ts`); this file records
what the Classic presentation still does differently and what closing each gap
means. It is the checklist the parity work is graded against, not a claim of
completion.

## Measured against the running reference (2026-12-11)

The reference is the original web player served by the local controller
(`http://localhost:8443/`, OTT-play FOSS 1.1.75, demo provider) captured at
1280×800; the native side is the simulator (`plxnative-sim`, fixture M3U,
`PLXNATIVE_WIN=1920x1080`) captured at 1920×1080. Both are the Classic screen.

**Palette: exact match.** The reference's computed styles are
`#0E1114` background, `#F0F3F1` text, `#A3AFA9` secondary, selected row
`#E7F1EB` with `#112119` ink and `#4A6255` programme text. The native
constants are the same values (`theme::STUDIO_950/0/350`, `STUDIO_900`,
`CLASSIC_SECONDARY_ON_SELECTION`).

**Geometry: aligned.** Reference at 1280×720-equivalent: caption band 74 px,
preview 440×248 at (40, 100), list at x 520 with 24 px rows, footer band 74 px.
Native: identical (caption 74, preview 440×248 at (40, 100), list x 520, rows
24, footer 74). The 11 px offset in the raw captures is the 800-vs-720 window
height, not a layout difference.

**Deltas found by the captures, in the order they should be closed:**

| # | Delta | Reference | Native (before) | State |
| --- | --- | --- | --- | --- |
| E1 | Alert question alignment | centred over the answers | left-aligned | **fixed** (`decision_alert::question_view` now centres; `ott_ui` 1530 tests green) |
| E2 | Alert answer style | key-hint chips `ENTER Yes` · `✖ No` | filled/outline pills | open — shared widget, needs a device decision |
| E3 | Alert question copy | "Do you want to exit the player?" | "Exit OTTPlay?" (`ott_exit.json`) | open — brand copy, not a layout defect |
| E4 | Clock format | 24-hour `21:13:07` | locale preference (12-hour in the sim) | by design — matches on a 24-hour TV |

**Withdrawn after the populated capture.** An earlier pass compared the
*first-run* empty list (Providers / Refresh / Back, `Loaded: 0`) and reported the
empty-state chrome and a two-item footer as deltas. That screen is the first-run
provider setup, not the channel list. Driving the repo's own scenario against a
local M3U fixture (`tools/classic-ui-local.py`) produced the real populated
list, and against it the two remaining claims do not hold:

- The footer carries the reference's coloured hints — `EPG` on red,
  `Category` on blue, `Actions` on yellow — plus plain chips. The reference's
  `INFO 2 Description` and `W 5 Open in PiP` are replaced by `OK Description`
  and the native affordances, which is the documented platform adaptation:
  webOS has no INFO key and its digits tune channels, so a fictitious INFO
  scancode or stealing `2` would be worse than the difference.
- The empty-state chrome is the first-run screen's own control list, not
  something the Classic list grows.

Evidence: `scratchpad/screenshots/reference-classic-*.jpg` (reference),
`scratchpad/classic-run/channel-list-classic.png` (native populated list),
`scratchpad/lgshots2/after-4.png` (native alert, after E1). Captures of the two
running players, not mockups.

## The reference: what the original Classic does

The original player's Classic UI has ONE screen-menu model behind every
presentation: a fixed list of actions with stable ids, each reachable by a
number or a colour on the remote, independent of the translated label. The
table (contract `actions`) is:

| action | key | what it does |
| --- | --- | --- |
| `app.exit` | 0 | Exit player |
| `audio.track` | 1 / AUDIO | Switch sound track |
| `information.open` | 2 | Information |
| `channel.previous` | 3 | Return to previous channel |
| `archive.seek` | 4 | Rewind (shows the rewind window) |
| `pip.toggle` | 5 | Call PiP / PiP exchange |
| `pip.close` | 6 | Close PiP |
| `playback.live` | 7 | Restart stream / Live |
| `app.restart` | 8 | Restart player |
| `settings.open` | 9 / TOOLS | Settings |
| `channels.categories` | BLUE / PREV | Category selection |
| `guide.open` | RED / EPG | Show EPG and archive for channel |
| `archive.records` | GREEN | List of channel archive records |
| `media.open` | YELLOW | Show Media Library |
| `video.aspect` | ASPECT | Toggle Aspect Ratio |
| `video.zoom` | ZOOM | Toggle Zoom Mode |
| `subtitle.track` | SUBTITLE | Switch subtitle |
| `playback.toggle` | (play) | Pause/Play |
| `favorites.open` | menu row | Favorite lists |

## What the LG Classic does today (evidence)

| Area | LG behaviour | Where |
| --- | --- | --- |
| Menu model | One merged **Browse** action list (Providers, Profiles, Channel list, Categories, Favorites, Settings, Search, Actions, Description, Play, Guide, Records, Favorite). No number/colour keys, no per-screen menu. | `rust-modules/screens/src/ott/navigation.rs::available_at` |
| Digits during live | Channel-number tuning with a two-second multi-digit window (a deliberate LG feature the original does not have in this screen). | `docs/playback-navigation.md`, `rust-modules/src/app/*` |
| Colour keys | BLUE = Categories and GREEN = Records only; RED/EPG and YELLOW are not bound to guide/media in the classic list. | `docs/remote-keys.md` §9 |
| Rewind window | `1/3` seek steps and FF/REW taps, no "rewind window" overlay with its own key. | `docs/playback-navigation.md` |
| PiP | Not a classic action (multiview is the modern equivalent). | `docs/native-multiview.md` |
| Aspect / zoom | Not exposed as classic menu actions (HUD has no such rows). | `rust-modules/appkit/src/more_menu.rs` |
| Player menu | Stats / Audio / Subtitles / Diagnostics plus the source-bound player actions the player advertises (categories, guide, records, pause/play, restart stream, return live, description, Favorites, chapters, from beginning, go to detail); the Modern `…` menu and the screen menu share this offer. | `more_menu.rs::rows_for`; `app/ott_playback_menu.rs::capabilities` |
| Main screen | Channel list is the main screen (matches), with a footer that shows only Back. | `docs/classic-list-settings.md` |
| Screen menu keys (since 2026-12-17) | LEFT opens the original's rows with its remote keys on them — `1` sound track, `3` previous channel, `7` restart stream, `9` settings, `0` exit player, and the colours `BLUE` categories, `RED` EPG, `GREEN` records — and a fresh press of one selects and performs its row, as the contract's `bindings` say. `Description` and `Full screen` are not rows (the original's information is this application's HUD card; full screen is a desktop window control). Settings opens from the menu without a catalogue above the player. | `more_menu.rs::screen_menu_rows`, `screen_menu_binding`; `overlay.rs`'s `ScreenEvent::Input`; `ott_player_browse.rs::menu_owner` |

So the design is close at the *screens* level and different at the *menu* level:
the original is a numbered/coloured action menu per screen, LG is a single list
of destinations plus a small HUD menu.

## Deltas, in the order they should be closed

1. **D1 — Classic action menu with number/colour bindings.** Implement the
   contract's action list as the Classic menu for fullscreen playback and the
   channel list, with the exact number/colour bindings. This is the change that
   makes the "menu path" the same.
2. **D2 — Digits.** In the original the digits are menu functions; LG uses them
   for tuning. Keeping tuning is an LG-only extension; the parity-correct
   behaviour is the original's function mapping. Decide per screen: the contract
   says playback digits are functions. (Needs device confirmation of the
   desired UX before switching; recorded here as the open decision.)
3. **D3 — Information (2).** The original opens an Information list; LG shows
   the programme card on the second Up. Route `2` to the same information.
4. **D4 — Previous channel (3).** The original returns to the previous channel;
   LG has no such history binding.
5. **D5 — Rewind window (4).** A key-opened rewind overlay with a duration
   choice, distinct from the seek steps.
6. **D6 — Restart stream (7), Restart player (8).** LG has Reload stream in the
   player menu; the original binds them to keys.
7. **D7 — Aspect (ASPECT) and zoom (ZOOM).** Not implemented as actions.
8. **D8 — PiP (5/6).** Not applicable on this player (no PiP plane); the
   contract row stays as a documented non-goal.
9. **D9 — YELLOW media library.** LG's local-video screen exists; the key is
   unbound.
10. **D10 — Footer.** The original's classic screen shows the function key
    hints; LG's footer shows Back only.

## How to verify closure

- Contract parity: a host test that loads `classic-screen-menu-v1.json` and
  asserts every action the LG screen *offers* maps to a contract id, and that
  every bound key resolves to the same action id as the contract's `bindings`.
  Missing actions fail with a named reason, so an intentional non-goal (PiP)
  must be listed in the test's exceptions.
- Screens: the simulator's classic scenes (`tests/manifest.json`) plus a
  reference capture of the original at the same resolution, compared as
  `docs/screenshots` pairs. No reference capture exists in the tree yet; that
  pair is the acceptance artifact.

## Not claimed

Visual identity (type scale, spacing, colour ramp) has not been compared against
a reference capture; only the structure and key path above are pinned. The
design system differences are tracked separately in `ott_ui::classic` and need
the same screenshot-pair treatment.
