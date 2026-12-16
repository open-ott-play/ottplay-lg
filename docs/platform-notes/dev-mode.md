# Developer Mode on the set: what it counts, and what this app may do about it

Measured on the dev set (49SM9000PLA, webOS 4.10.2, `goldilocks2-grampians`) on 2026-12-15, from
the SSH jail and from this repository's own jails.

The app is on the television on Developer Mode's terms. LG turns Developer Mode **off by itself**,
and the next boot with it off runs `rm -rf /media/developer` — which takes every dev-installed app
with it, this one included. So the state of Developer Mode is not trivia about the firmware: it is
how much time the app has left on the set.

## What the firmware counts

`/var/luna/preferences` holds the state, on emmc (`/mnt/lg/cmn_data/var`, bind-mounted there at
boot, and therefore persistent across reboots and power cycles):

| File | Meaning |
| --- | --- |
| `devmode_enabled` | the flag **and** the official 64-byte session token in one file. `setDevMode(true)` recreates it as an **empty** file unless the token is written back. |
| `dc0` … `dc10` | the power-off counter. Written as `dc0` when Developer Mode is enabled; each real power-off renames `dcN` → `dcN+1`; at `dc10` the counter and the flag are deleted together. |

Measured on this set: `devmode_enabled` is 64 bytes, mode `0644`, owned by the Developer Mode app's
own uid (6557); at the time of the measurement there were **no** `dc*` files, i.e. a count of zero.
There is no `devSessionTime` file — the 1000-hour session countdown belongs to the Content Store
app (`com.palmdts.devmode.service` under `/media/cryptofs/apps/`), not to the firmware.

The counter advances in `shutdown.sh`'s POWEROFF branch only, and systemd takes `poweroff.target`
only for a **real** power-off:

- **A real power-off counts.** Long-press power, or the standby button with Quick Start+ off.
- **A reboot does not count.** The branch above exists only for `poweroff.target`.
- **Standby with Quick Start+ on does not count.** `sleepd` suspends the kernel
  (`nyx_system_suspend`) and never reaches that target.
- **The eleventh** real power-off after enabling finds `dc10` and disables Developer Mode.

## The other three ways it is disabled

The counter is only one of four, and only one of them is visible from a jail:

1. **The counter** (above). The one this app can read, and the only one a user can act on.
2. **The boot-time signature check.** At every boot while the flag exists, the Developer Mode app's
   `start-devmode.sh` is sha512-verified against `start-devmode.sig` with `pub.pem`; a failure
   deletes the flag, the counter and the saved session time. `pub.pem` is verify-only, so a modified
   script cannot be re-signed: **never edit `start-devmode.sh`, its `.sig` or `pub.pem`.**
3. **The official online session check.** If the request fails, or the token is empty or invalid,
   the flag is deleted along with everything above. This is why an empty flag is a fault: it
   survives until the television next boots with a working network, and then it is gone.
4. **The whole flag.** Once it is missing, the first boot after that wipes `/media/developer`.

## What this app reads, and why it reads only that

- `/var/luna/preferences` is bind-mounted **read-only** into every app jail
  (`/media/developer/jail_app.conf` carries `mount ro /var/luna/preferences`), so the app can read
  the flag and the counter and can never write, rename or delete either of them.
- `ott_platform::webos::dev_mode` reads the directory **once, at boot** (`webos::probe`), logs one
  line — `devmode: on counter=3/10 token=64B` — and publishes the answer. The count can only change
  while the television is off, so the read-out in the diagnostics panel shows the boot answer
  rather than re-reading a directory for a number that cannot have moved.
- The read-out's Dev Mode row says `on · 3/10 power-offs`, `off`, or `unreadable`, plus `NO TOKEN`
  for the empty flag. It is tinted as a fault when the count reaches 8 (two power-offs of
  headroom), when the flag is missing, when the token has lost its 64 bytes, or when the directory
  could not be read — an unread directory is never printed as a healthy zero.

## What this app deliberately does not do: reset the counter

A reset is an **off→on `setDevMode` cycle**: `setDevMode(false)` writes the flag and counter away
and schedules `reboot`; `setDevMode(true)` rewrites them, so the set comes back with `dc0` and
Developer Mode on. That is the whole design of the companion project below, and it is not in this
app, for four measured reasons:

- **`setDevMode` is not reachable from this app's identity.** The method sits in the
  `system.devmode` LS2 permission group (`api-permissions.d/com.palm.service.devmode.api.json`);
  only `com.palm.service.devmode.test` holds that group
  (`client-permissions.d/com.palm.service.devmode.perm.json`). `default.permission` does list
  `com.palm.service.devmode/setDevMode`, and the companion project reaches it from a **modeless,
  anonymous private palmbus handle** (`new pb.Handle('', false)`). The C API this repository's LS2
  clients use (`LSRegister` with a name, see `storage_service/bus.rs`) has no anonymous form, and
  the jail's own `luna-send` is root-only (`-rwx------ root`) while `luna-send-pub` answers nothing
  for these calls from the SSH jail. Adding it would mean shipping an unverified bus path in the
  app users install, and a call that silently does nothing is the worst shape a "keeps your app
  alive" feature can take.
- **A reset reboots the television.** One controlled reboot per ~8 real power-offs, plus a 24-hour
  cooldown between toggles to keep a failure from becoming a reboot loop. That is a separate
  product with a separate tile, not a feature of a player.
- **Getting it wrong costs everything.** `setDevMode(true)` writes an **empty** flag. Without
  saving the 64-byte token first (through the official Developer Mode service's `download`
  method, then `loginStatus`) the next boot with a network deletes Developer Mode and the app with
  it. A player must not be able to reach a state that uninstalls itself.
- **One app per television.** The companion project is installable from the Homebrew Channel and
  works on its own; two apps toggling the same counter would race each other.

## The companion project

[lennylxx/lg-devmode-forever](https://github.com/lennylxx/lg-devmode-forever) (Apache-2.0, no root
required) is the app that resets the counter, and it is what to install beside this one when a set is
power-cycled often:

```text
https://raw.githubusercontent.com/lennylxx/webos-homebrew/main/repository.json
```

Add that repository in the Homebrew Channel's **Settings → Add repository**, then install **Dev Mode
Forever** from the app list. From a computer with the webOS CLI configured:

```bash
ares-launch --device <tv> org.webosbrew.hbchannel \
  -p '{"launchMode":"addRepository","url":"https://raw.githubusercontent.com/lennylxx/webos-homebrew/main/repository.json"}'
```

Its service starts at every boot from `appinfo.json`'s `previewMetadata.targetEndpoint` (the launcher
fetches a tile's preview metadata early in boot, which activates the service), reads the same
`dc*` files this app reads, and at 8 runs the off→on cycle — after renewing the official session
and saving the token through the official service. Its log is
`/media/internal/devmodeforever/service.log` (falling back to `/tmp/devmodeforever/service.log`).

Operational notes that come with it, and apply to any dev-installed app:

- Keep the official Developer Mode app installed: with its `start-devmode.sh` gone, the first real
  power-off disables Developer Mode.
- Keep Quick Start+ on and use the standby button; long-press power counts as a real power-off.
- The 1000-hour session is independent of the counter, and renewing it needs a valid 64-byte token
  and a network connection. No account password is stored or sent by either app.

## Open questions

- The official service's `download`/`loginStatus` methods were not exercised from this TV's jail, so
  the token-backup path the companion project depends on is unverified here.
- Whether a **native** process can open the anonymous private palmbus handle (what `palmbus`'s
  `new Handle('', false)` does from Node) was not established; `LSRegister`'s C signature takes a
  name, and no documented equivalent exists in the LS2 headers this repository binds.
- The `dc*` files were absent on this set at the time of measurement, so the first non-zero count
  this read-out prints will be the first real confirmation of the parse on hardware.
