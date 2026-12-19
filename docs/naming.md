# Naming: `ott` in code, `plx` only where it is data

The library crates carry the `ott` prefix (`ott_ui`, `ott_screens`, `ott_media`,
`ott_machine`, `ott_platform`, `ott_plex`, `ott_appkit`, `ott_base`, `ott_data`,
`ott_gfx`, `ott_net`, `ott_session`, `ott_telemetry`, `ott_shared_core`). Rust
paths, types, Cargo package names and CI commands use those names.

Four identities keep the older name on purpose. Each is written or read outside
this process, so renaming it would change behaviour for an install that already
exists:

| Kept | Why |
| --- | --- |
| DB8 object ids `ottstate.stable`, `ottstate.debug`, `ottstate.night` (`ci/install-identities.json`) | The record the television already holds its session, profiles and settings in. A rename reads a different, empty record: the upgrade looks like a sign-out. |
| `plxnative-state`, `plxnative-record`, `plxnative-session-auth` | The formats inside that record and inside the on-disk helper backups. A renamed reader refuses the record the previous version wrote. |
| `plxnative-recordings`, `plxnative-token`, `plxnative-events.log`, `plxnative-control.json`, `plxnative-profile.json` | Files in the application's private directory that the installed version created. |
| `plxnative-focus`, `plxnative-rec`, `plxnative-app-init`, `plxnative-noidle`, … | Trigger file names written by the harness and read by the same binary; the replay manifests bind their exact strings. |

`vendor/ottplay-core.js` is a pinned third-party payload with a byte receipt:
it is not editable text, and a substitution inside it fails the receipt rather
than renaming anything.

The bundled FFmpeg and libass keep their `libavcodec-plx` / `libass-plx`
SONAMEs: they are the names of the linked shared objects in the package, and
changing them means rebuilding both distributions.
