# Classic parity: the original player's screen menu and its key path

Status: audit + pinned contract. `contracts/classic-screen-menu-v1.json` is the
extracted reference (FOSS `47adabad`, `src/ui/menu-registry.ts`); this file records
what the Classic presentation still does differently and what closing each gap
means. It is the checklist the parity work is graded against, not a claim of
completion.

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
| Player menu | Stats / Audio / Subtitles / Diagnostics rows (modern HUD menu), not the original's action list. | `more_menu.rs::rows_for` |
| Main screen | Channel list is the main screen (matches), with a footer that shows only Back. | `docs/classic-list-settings.md` |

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
design system differences are tracked separately in `plx_ui::classic` and need
the same screenshot-pair treatment.
