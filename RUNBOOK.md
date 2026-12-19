# Runbook: landing a change, cutting a beta, installing the IPK on the TV

Three jobs, in the order they happen: land a change that sits uncommitted in a checkout, cut the
next beta from `main`, and put the published IPK on a television that has Developer Mode only — no
root. Every command below is the one that was actually run for 0.5.13 and 0.5.14; where a step exists
because something failed, the failure is named, because that step is the reason it does not happen
again.

Nothing here carries the television's address or the Developer Mode passphrase. Both are local
configuration — `tools/tv-config.sh host` (also `.tv-host`), `~/.webos/tv/novacom-devices.json` —
and the repository must never commit either, nor a private log or a build output.

## 1. Land a change that sits uncommitted in the checkout

`git status --short` is the list. `logs/` and `pkg/`-shaped output are never committed: they are the
tools' own residue (`rm -rf logs` if it is not ignored). Everything else goes on one branch, with one
commit, signed off (`-s` adds `Signed-off-by:`, which CONTRIBUTING requires):

```sh
git fetch origin main
git switch -c <type>/<topic>-<YYYYMMDD> origin/main
git add <the files of the change>
git commit -s -m "<type>(<scope>): <what changed>" -m "<why, and what was checked>"
git push -u origin <type>/<topic>-<YYYYMMDD>
gh pr create --base main --title "<the commit's headline>" --body-file <body.md>
```

For the Dev Mode row that was:

```sh
git switch -c feat/dev-mode-row-20261216 origin/main
git add rust-modules/platform/src/webos/dev_mode.rs \
        rust-modules/platform/src/webos.rs \
        rust-modules/src/app/diagnostics.rs \
        locales/en/browse.json \
        docs/platform-notes/dev-mode.md docs/platform-notes/README.md
git commit -s -m "feat(ott): Stats for nerds says what Developer Mode has left"
```

The PR waits for the required checks, not only the fast ones: **Source contracts**, **Native host
tests**, **Release contracts**, **ARM shared core**, **Bundled local decoder and C ABI**,
**Controlled renderer replay**, **Nine independent software decoder sessions**, **Player harness
tests**, **Virtual video and audio output**, and the **CI gate** that requires them all. Then:

```sh
gh pr checks <N> --watch
gh pr merge <N> --squash --delete-branch
```

The Auto Merge workflow does not merge these on its own even when they are approved and green — it
runs as a pass and waits. Merge by hand once `CI gate` is green. Squash, so `main` stays one commit
per change (and one per release).

Two failures met along the way, and what each was:

- **`Callback was already called` / `no matching host key type` from `make lint` or CI** — not a code
  failure. `make lint` fails on an unrelated pre-existing `clippy::if_same_then_else` in
  `src/app/ott_guide_runtime.rs`; read the failing line before believing it is yours.
- **`cancelled at 15 minutes` on Native checks** — a concurrency cancellation: the workflow's group
  is per PR (`native-checks-<PR>-<workflow>`, `cancel-in-progress: true`), so repeated
  `gh run rerun --failed` cancels its own run. Put an empty commit on the branch (or push again)
  instead, and do not rerun the same run repeatedly.

## 2. Cut the next beta

A beta is two dispatches' worth of work: a release PR on `main` that commits the version and its
documents, then the pipeline run that builds and publishes. The pipeline refuses a version that is
not already committed to `main` in both manifests, or whose notes file is missing.

### 2.1 The release PR (7 files)

1. Bump the version — the one script that knows every place it is written (`pkg/appinfo.json`,
   `ipkroot/ctl/control`, `rust-modules/Cargo.toml`, `rust-modules/Cargo.lock`):

   ```sh
   python3 ci/bump-version.py patch --dry-run   # prints the next version and the 4 files
   python3 ci/bump-version.py patch             # 0.5.13 -> 0.5.14
   ```

   `patch` is the 0.5.x line's step; the trunk's own rule (`ci/version_rule.py`) would cut the next
   minor, and that is not what this maintenance line does.

2. `ci/ottplay-integration/release/product.json` — the `version`, and the `notes` and `audit` paths
   at `v0.5.14.md`:

   ```json
   {
     "schema": 1,
     "product": "ottplay-native",
     "application_id": "com.openottplay.player.native",
     "version": "0.5.14",
     "notes": "ci/ottplay-integration/release/notes/v0.5.14.md",
     "audit": "ci/ottplay-integration/release/audits/v0.5.14.md",
     "notes_contract": "standalone-native-v1"
   }
   ```

3. `ci/ottplay-integration/release/notes/v0.5.14.md` — what the television owner reads. It must
   contain `Package SHA-256: __IPK_SHA256__` (the one sentinel CI substitutes) and the verification
   line (`shasum -a 256 -c ottplay-lg-0.5.14.sha256`), one source line per paragraph (no hard
   wrapping), absolute links, no emoji, no `@mentions` (GitHub would list the person as a release
   contributor), no other `__SENTINEL__`, and none of the audit's sections.

4. `ci/ottplay-integration/release/audits/v0.5.14.md` — the authored half of the evidence, written
   before the build. It must carry the generated block's markers and the five headings, and nothing
   generated or unknown:

   ```markdown
   ## Device test evidence
   ## External compatibility reports known at release time
   ## Compatibility tiers, and what moved
   ## Known issues at release, with provenance
   ## Release configuration

   <!-- BEGIN GENERATED — ci/gen-release-audit.py. Do not edit by hand. -->

   Generated package evidence belongs to the exact packaged artifact.

   <!-- END GENERATED -->
   ```

   A device result is a person watching a television: never write one that was not taken, never infer
   one from CI. A `__PLACEHOLDER__` left in the authored half publishes literally.

5. Lint both documents before committing, then build the package so the packaging assertions compare
   the version in every place:

   ```sh
   python3 ci/check-package.py --lint-note  ci/ottplay-integration/release/notes/v0.5.14.md
   python3 ci/check-package.py --lint-audit ci/ottplay-integration/release/audits/v0.5.14.md
   make ipk          # check-package.py: the four version files agree, note and audit exist
   ```

6. Commit all seven files on a release branch and open the PR:

   ```sh
   git switch -c release/0.5.14-beta-<YYYYMMDD> origin/main
   git add pkg/appinfo.json ipkroot/ctl/control rust-modules/Cargo.toml rust-modules/Cargo.lock \
           ci/ottplay-integration/release/product.json \
           ci/ottplay-integration/release/notes/v0.5.14.md \
           ci/ottplay-integration/release/audits/v0.5.14.md
   git commit -s -m "Release 0.5.14 (beta): Stats for nerds says what Developer Mode has left"
   git push -u origin release/0.5.14-beta-<YYYYMMDD>
   gh pr create --base main --title "Release 0.5.14 (beta): Stats for nerds says what Developer Mode has left"
   ```

   The channel suffix (`beta`) is release metadata only: it is not in `appinfo.json` and not in the
   IPK filename. Wait for the same required checks and squash-merge.

### 2.2 Dispatch the release pipeline

The workflow is dispatched **from `main`**, after the release PR has merged. `source_sha` must be the
exact commit `main` is at — the workflow compares it with its own `github.sha` and refuses otherwise.
`sequence` is the first unused positive integer for this version and channel; `1` is the first beta.

```sh
git fetch origin main
SOURCE_SHA=$(git rev-parse origin/main)
gh workflow run native-release-pipeline.yml --ref main \
  -f channel=beta -f version=0.5.14 -f source_sha="$SOURCE_SHA" -f sequence=1
gh run list --workflow native-release-pipeline.yml --limit 3
gh run watch <run-id>
```

What the run does: freezes the release plan (repository, channel, version, sequence, tag, source SHA,
run ID and attempt), runs the required CI gate against that exact source, calls the candidate build
(stable flavour, `RELEASE=1`), verifies the IPK bytes, fills the audit's generated half from the
artifact, and publishes the prerelease `vX.Y.Z-beta.N` with the IPK, the sha256 sidecar, the
provenance receipt, the frozen plan and the link evidence. It then downloads its own release and
checks the tag, the prerelease flag and every asset.

When a run fails, first look at whether its tag or GitHub Release was created. If neither was, fix the
cause and dispatch again with the **next** sequence (`2`, `3`, …) — the identity is reserved per
sequence and an existing tag is never replaced. (v0.5.10's first beta run failed on an Ubuntu mirror
404, `libasound2-dev`; the re-dispatch was `sequence=2` and published `v0.5.10-beta.2`.)

A beta needs no `qualifications/vX.Y.Z.json`: that file is a physical acceptance record for an RC
promoted to stable, and it is the only thing a beta cannot be promoted from.

## 3. Install an IPK on the TV (Developer Mode, no root)

### 3.1 What the set allows

On a Developer-Mode-only television the SSH login is `prisoner`, port 9922, with the key in
`~/.webos/tv/novacom-devices.json` (`privateKey.openSsh`, the passphrase the Developer Mode app
shows). There is **no root and no `alpine` password**: the repository's `make deploy` and
`tools/tv-ssh` log in as `root`, and `tv-ssh` will fall back to `sshpass -p alpine`, which a
Developer-Mode-only set refuses. So `make deploy` is not the way in here — install with the webOS
CLI's `ares-install`, which uses the same `prisoner` login the Dev Manager uses.

`make deploy` also wants `TV=<address>` in `.tv-host` or `~/.config/plxnative/tv-host`; `ares-install`
does not use that file at all, it uses the device list below.

The jail mounts matter for what can be checked from the TV's shell afterwards:
`/media/developer` is read-write (the app directory is there), `/var/luna/preferences` is mounted
**read-only**, and `/tmp` is the jail's own, not listable from the `prisoner` shell.

### 3.2 Which IPK, and how to build it

Two flavours, two app ids, installed side by side:

| What | Command | App id | IPK |
| --- | --- | --- | --- |
| Development build | `make ipk` (`FLAVOR=debug`, the default) | `com.openottplay.player.native.debug` | `pkg/com.openottplay.player.native.debug_<ver>_arm.ipk` |
| Beta / release | `make ipk FLAVOR=stable RELEASE=1` or the published release asset | `com.openottplay.player.native` | `com.openottplay.player.native_<ver>_arm.ipk` |

For a published beta, download the asset from its prerelease:

```sh
gh release download v0.5.14-beta.1 --repo open-ott-play/ottplay-lg \
  --pattern 'com.openottplay.player.native_0.5.14_arm.ipk' --dir /tmp/tv-ipk
```

The `.ipk` is the TV app; the manifest and source archives in the same release are not installers.
Check the package against the release checksum before installing it:
`shasum -a 256 -c ottplay-lg-0.5.14.sha256` in the download directory.

### 3.3 `ares-install` under current Node: the isolated copy

The stock CLI (3.2.6, `/opt/homebrew/lib/node_modules/@webos-tools/cli`) fails under Node 24 with
`ares-install ERR! uncaughtException Error: Callback was already called.` — `async`'s `eachOf` calls its
callback twice when the SSH/novacom transport errors. It also offers only `ssh-rsa` host keys against a
set that wants `ssh-rsa`. Neither is fixed by reinstalling; patch a private copy, outside the repo:

```sh
SP="$(mktemp -d /tmp/tv-install.XXXXXX)"
cp -R "$(npm root -g)/@webos-tools/cli" "$SP/cli"
python3 - "$SP/cli" <<'PY'
import sys, pathlib
root = pathlib.Path(sys.argv[1])
a = root / "node_modules/async/dist/async.js"
t = a.read_text()
a.write_text(t.replace('if (fn === null) throw new Error("Callback was already called.");',
                       'if (fn === null) return;'))
n = root / "lib/base/novacom.js"
t = n.read_text()
if 'serverHostKey:' not in t:
    n.write_text(t.replace('this.target.algorithms = {',
        "this.target.algorithms = {\n      serverHostKey: ['ssh-rsa', 'rsa-sha2-256', 'rsa-sha2-512'],"))
PY
```

`$SP` is temporary and never enters the checkout: it holds a decrypted copy of a key.

### 3.4 The device and the key

The CLI reads `$HOME/.webos/tv/novacom-devices.json` and `$HOME/.ssh/<privateKey.openSsh>`. Its device
entry carries the passphrase, but the CLI does not type it into `ssh`; a key with a passphrase just
fails under `BatchMode`. So give the CLI its own `HOME` with a **passphrase-free copy** of the key:

```sh
DEV=lg     # the device's "name" in that file
KEY=$(python3 -c "import json,sys;d=[x for x in json.load(open('$HOME/.webos/tv/novacom-devices.json')) if x['name']=='$DEV'][0];print(d['privateKey']['openSsh'])")
mkdir -p "$SP/home/.ssh" "$SP/home/.webos/tv"
cp "$HOME/.ssh/$KEY" "$SP/home/.ssh/$KEY"
chmod 700 "$SP/home/.ssh"; chmod 600 "$SP/home/.ssh/$KEY"
ssh-keygen -p -P '<passphrase from the device entry>' -N '' -f "$SP/home/.ssh/$KEY"
python3 - "$HOME/.webos/tv/novacom-devices.json" "$SP/home/.webos/tv/novacom-devices.json" "$DEV" <<'PY'
import json, sys
src, dst, name = sys.argv[1:]
json.dump([d for d in json.load(open(src)) if d.get('name') == name], open(dst, 'w'), indent=4)
PY
```

`ssh-keygen -p` writes the key back unencrypted; the device entry keeps its passphrase field and the
CLI ignores it. Deleting `$SP` at the end removes that copy.

### 3.5 Install, launch, verify, remove

```sh
# the device answers and its apps are listed
HOME="$SP/home" node "$SP/cli/bin/ares-install.js" --device "$DEV" --list

# install over the existing app of that id (never uninstall first)
HOME="$SP/home" node "$SP/cli/bin/ares-install.js" --device "$DEV" \
  /tmp/tv-ipk/com.openottplay.player.native_0.5.14_arm.ipk

# the installed app id, so the launch names the same one
HOME="$SP/home" node "$SP/cli/bin/ares-launch.js" --device "$DEV" com.openottplay.player.native

# remove it again, if that is what is wanted
HOME="$SP/home" node "$SP/cli/bin/ares-install.js" --device "$DEV" --remove com.openottplay.player.native
```

Installing over the same id is the update path and keeps its data; a different id is a second install
(`.debug` beside the release one), with its own runtime root and capture port.

From the TV's shell (read-only, same key, `prisoner`):

```sh
ssh -o HostKeyAlgorithms=+ssh-rsa -o PubkeyAcceptedAlgorithms=+ssh-rsa \
    -i "$SP/home/.ssh/$KEY" -p 9922 prisoner@<tv-address> \
    'D=/media/developer/apps/usr/palm/applications/com.openottplay.player.native; \
     ls -l "$D/plxnative"; cat "$D/appinfo.json" | head -5; \
     grep -ac "devmode: on counter=" "$D/plxnative"'
```

The last line is how an installed binary is confirmed to be the build that was meant: the string is
in the shipped `plxnative`. The app's own event log is `/tmp/<app id>/plxnative-events.log` in **its**
jail, which the `prisoner` shell cannot list — the log is read in the app, not from the shell.

### 3.6 Developer Mode expiry, which removes the app

Developer Mode is turned off by LG after a real power-off counter reaches `dc10` or an expired session;
the next boot with it off runs `rm -rf /media/developer`, and the installed app goes with it. The
watchdog for that is the companion [Dev Mode Forever](https://github.com/lennylxx/lg-devmode-forever)
app (Homebrew repository
`https://raw.githubusercontent.com/lennylxx/webos-homebrew/main/repository.json`); record the state it
reads in `docs/platform-notes/dev-mode.md`.
