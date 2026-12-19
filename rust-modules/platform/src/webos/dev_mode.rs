//! Developer Mode's own bookkeeping: the one read of `/var/luna/preferences`, at boot.
//!
//! The state model, the thresholds and the row's wording are `tv::dev_mode`'s; this module is the
//! port side of that interface. `webos` is a port namespace that nothing outside the port names
//! (`ci/module-layers.ini`'s [port webos]), so the read stays here beside the other boot probes
//! and the diagnostics row names `ott_platform::tv::dev_mode` instead.
//!
//! `/var/luna/preferences` is bind-mounted **read-only** into every app jail
//! (`/media/developer/jail_app.conf`: `mount ro /var/luna/preferences`), so this read can never
//! write, rename or delete the flag or the counter. The count only changes while the television is
//! off, so one boot-time read is the whole answer; see `tv::dev_mode`'s module doc for the state
//! model and `docs/platform-notes/dev-mode.md` for the four ways the firmware disables it.
use crate::tv::dev_mode;

/// The directory the firmware keeps Developer Mode's state in: emmc's `/mnt/lg/cmn_data/var`,
/// bind-mounted here at boot and read-only in this jail.
const PREFS: &str = "/var/luna/preferences";

/// The flag AND the official session token in one file: 64 printable bytes while the token is
/// valid, and recreated EMPTY by `setDevMode(true)`, which is why the empty case is a fault.
const FLAG: &str = "devmode_enabled";

/// Read it once and log it. Called at boot beside the other probes; safe to call when the
/// directory does not exist, and it never fails a boot.
pub fn probe() {
    let status = read();
    if status.evidence == dev_mode::Evidence::Unreadable {
        // `read` has already said why, and the panel's row says "unreadable" from the default
        // answer rather than from a published zero.
        return;
    }
    let mut line = if status.on {
        format!(
            "devmode: on counter={}/{} token={}B",
            status.counter, dev_mode::LIMIT, status.token_bytes
        )
    } else {
        "devmode: off — the next boot takes every dev-installed app with it".to_string()
    };
    if dev_mode::token_missing(&status) {
        line.push_str(" — no token: the online check deletes the flag");
    }
    if dev_mode::at_risk(&status) {
        line.push_str(&format!(" — AT RISK, {} or more", dev_mode::WARN_AT));
    }
    ott_base::eventlog::log(&line);
    dev_mode::publish(status);
}

/// The flag's size, when the listing says the flag is there. `None` for an absent flag, which is
/// an answer rather than a failure. Present but unreadable would be a token of unknown length; the
/// mount is read-only and the file is 0644, so this is the flag the firmware wrote and its size is
/// the token's.
fn flag_bytes(names: &[String]) -> Option<u64> {
    if !names.iter().any(|n| n == FLAG) {
        return None;
    }
    Some(
        std::fs::metadata(format!("{PREFS}/{FLAG}"))
            .map(|m| m.len())
            .unwrap_or(0),
    )
}

fn read() -> dev_mode::Status {
    match std::fs::read_dir(PREFS) {
        Ok(dir) => {
            let names: Vec<String> = dir
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            dev_mode::status_from(names.iter().map(String::as_str), flag_bytes(&names))
        }
        Err(e) => {
            ott_base::eventlog::log(&format!(
                "devmode: {PREFS} unreadable ({e}) — counter unknown"
            ));
            dev_mode::Status::default()
        }
    }
}
