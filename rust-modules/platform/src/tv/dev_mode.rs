//! Developer Mode's own bookkeeping, as the diagnostics read-out and the boot log show it: is it
//! still ON, and how many REAL power-offs it has counted against the ten the firmware allows.
//!
//! # Why a player states this at all
//!
//! A dev-installed app lives on the television on Developer Mode's terms. LG turns Developer Mode off
//! by itself after **eleven real power-offs** — reboots and standby do not count — and the next boot
//! with the flag missing runs `rm -rf /media/developer`, which takes every dev-installed app with it,
//! this one included. So the count is not trivia about the firmware: it is how much time the app has
//! left on the set, and the one number a user can act on before the app disappears.
//!
//! # What the firmware counts, and what it does not
//!
//! `/var/luna/preferences` carries `devmode_enabled` (the flag AND the official 64-byte session
//! token) and `dc0` … `dc10` (the power-off counter). `shutdown.sh`'s POWEROFF branch runs only
//! when systemd takes `poweroff.target`: it renames `dcN` to `dcN+1`, and at `dc10` it deletes the
//! counter and the flag together. A reboot does not log `poweroff.target`, so a reboot does not
//! count; standby with Quick Start+ on suspends the kernel and never reaches that target, so standby
//! does not count either. The count therefore only ever changes while the television is OFF, which is
//! why the port reads it once at boot and this module publishes that answer rather than re-reading a
//! directory for a number that cannot have moved.
//!
//! # Where the read lives, and what the jail allows
//!
//! Measured on the dev set: `/var/luna/preferences` is bind-mounted **read-only** into every app
//! jail (`/media/developer/jail_app.conf` carries `mount ro /var/luna/preferences`), so the flag
//! and the counter can be read and can never be written. The read is `webos::dev_mode::probe` (the
//! port — `webos` is a port namespace that nothing outside the port names); this module is the
//! interface it publishes to, like `tv::device` for the set's identity. Resetting the counter means
//! asking the platform to (an off→on `setDevMode` cycle, which reboots the set), not touching these
//! files; `docs/platform-notes/dev-mode.md` records that path, the four ways the firmware disables
//! Developer Mode, and the companion app that resets it.
use std::sync::OnceLock;

/// The counter value at which the firmware deletes the counter and the flag together: the
/// **eleventh** real power-off after Developer Mode was turned on.
pub const LIMIT: u32 = 10;

/// Where a count stops being informational: two real power-offs of headroom, which is the value
/// `lg-devmode-forever` resets at and the one this module marks the row with.
pub const WARN_AT: u32 = 8;

/// The official token's exact size. Any other length is a token the boot-time online check rejects,
/// and a rejected token costs the flag too.
pub const TOKEN_BYTES: u64 = 64;

/// The directory entry's prefix for the counter: `dc0` … `dc10`.
const COUNTER: &str = "dc";

/// Whether the state was actually read. A closed vocabulary, so a status that was never read and
/// one the firmware answers cannot be printed as the same thing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// The boot probe has not published yet (a read racing ahead of boot, a host build), or
    /// `/var/luna/preferences` could not be listed in this jail at all. NOT "off" and NOT "zero".
    #[default]
    Unreadable,
    /// The directory was listed. `counter` and `on` are then the firmware's own answer, and a count
    /// of zero really is a count of zero.
    Read,
}

/// What Developer Mode says about itself: [`Evidence::Unreadable`] until the boot probe answers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Status {
    pub evidence: Evidence,
    /// `devmode_enabled` exists. False is either "never enabled" or "already disabled", and to an
    /// app that needs it the two are the same thing.
    pub on: bool,
    /// The flag's size: 64 for a valid token, 0 for the empty file `setDevMode(true)` writes.
    pub token_bytes: u64,
    /// The highest `dcN` in the directory, 0 when there is none.
    pub counter: u32,
}

static STATUS: OnceLock<Status> = OnceLock::new();
static NO_STATUS: Status = Status {
    evidence: Evidence::Unreadable,
    on: false,
    token_bytes: 0,
    counter: 0,
};

/// What Developer Mode said at boot. A plain `get()` (never `get_or_init`), so a read that races
/// ahead of the boot probe sees the unreadable answer and leaves the cell for [`publish`].
pub fn status() -> &'static Status {
    STATUS.get().unwrap_or(&NO_STATUS)
}

/// The boot probe's answer. First write wins, like the `OnceLock` it lands in.
pub fn publish(status: Status) {
    let _ = STATUS.set(status);
}

/// PURE: the number in one directory entry, or None. Strictly `dc` plus ASCII digits, so
/// `devmode_enabled`, `dc` on its own, `dc.md5` and a hand-made `dcx` are all not counters.
fn counter_of(name: &str) -> Option<u32> {
    let digits = name.strip_prefix(COUNTER)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// PURE: the highest counter in a directory listing, 0 when it holds none. The highest rather than
/// the number of files: `shutdown.sh` renames `dcN` to `dcN+1` and never leaves two behind, and a
/// leftover from an interrupted power-off is the real count, not "one power-off done".
pub fn counter_from<'a>(names: impl IntoIterator<Item = &'a str>) -> u32 {
    names.into_iter().filter_map(counter_of).max().unwrap_or(0)
}

/// PURE: the whole status from one listing and the flag's size, so every state is host-testable
/// without a television. A listing — even an empty one — is [`Evidence::Read`]; an unread directory
/// is not passed here at all.
pub fn status_from<'a>(names: impl IntoIterator<Item = &'a str>, flag_bytes: Option<u64>) -> Status {
    Status {
        evidence: Evidence::Read,
        on: flag_bytes.is_some(),
        token_bytes: flag_bytes.unwrap_or(0),
        counter: counter_from(names),
    }
}

/// Whether Developer Mode is on with a token the boot check will reject: the empty flag
/// `setDevMode(true)` writes, or a truncated one. Only answerable when the directory was read.
pub fn token_missing(s: &Status) -> bool {
    s.evidence == Evidence::Read && s.on && s.token_bytes != TOKEN_BYTES
}

/// Whether the next power-offs wipe the app: [`WARN_AT`] and up, with Developer Mode still on.
pub fn at_risk(s: &Status) -> bool {
    s.evidence == Evidence::Read && s.on && s.counter >= WARN_AT
}

/// Whether one row can say "this needs attention": unreadable, disabled, a token the boot check
/// rejects, or a count that is [`WARN_AT`] or more. The panel has one tone, so this is the one rule
/// its row is painted with.
pub fn fault(s: &Status) -> bool {
    s.evidence != Evidence::Read || !s.on || token_missing(s) || at_risk(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The counter is the highest `dcN`, and nothing that merely starts with `dc` is one.
    #[test]
    fn the_counter_is_the_highest_number_and_only_a_dc_file_has_one() {
        let names = ["dc0", "dc3", "devmode_enabled", "caption", "dc", "dcx", "dc.md5"];
        assert_eq!(counter_from(names), 3);
        assert_eq!(counter_from(["dc7", "dc10"]), 10);
        assert_eq!(counter_from(Vec::<&str>::new()), 0);
        // A leftover from an interrupted power-off is the real count, not "one power-off done"
        // and not the number of files.
        assert_eq!(counter_from(["dc1", "dc2"]), 2);
    }

    /// An empty listing is a real answer — this set has never been power-cycled with Developer
    /// Mode on — while an unreadable directory is not, and the two must not print the same.
    #[test]
    fn a_listing_is_an_answer_and_an_unread_directory_is_not() {
        let read = status_from(Vec::<&str>::new(), Some(TOKEN_BYTES));
        assert_eq!(read.evidence, Evidence::Read);
        assert!(read.on);
        assert_eq!(read.counter, 0);
        assert!(!fault(&read), "a fresh enable is healthy");

        let unread = Status::default();
        assert_eq!(unread.evidence, Evidence::Unreadable);
        assert!(fault(&unread), "an unread counter is not a healthy zero");
    }

    /// The flag IS the token: a listing with the flag but no bytes is the state
    /// `setDevMode(true)` leaves behind, and the next boot with a network deletes Developer Mode.
    #[test]
    fn an_empty_flag_is_a_token_fault_and_not_off() {
        let empty = status_from(["devmode_enabled"], Some(0));
        assert!(empty.on, "the flag exists");
        assert_eq!(empty.token_bytes, 0);
        assert!(token_missing(&empty));
        assert!(fault(&empty));

        let truncated = status_from(["devmode_enabled"], Some(63));
        assert!(token_missing(&truncated));

        let fine = status_from(["devmode_enabled"], Some(TOKEN_BYTES));
        assert!(!token_missing(&fine));

        let disabled = status_from(Vec::<&str>::new(), None);
        assert!(!disabled.on);
        assert!(!token_missing(&disabled), "absent is not a broken token");
        assert!(fault(&disabled));
    }

    /// The threshold is two power-offs of headroom, and it is only a warning while Developer Mode
    /// is still on: `dc10` is already the end of it.
    #[test]
    fn the_warning_starts_two_power_offs_before_the_limit() {
        for (counter, risk) in [(0, false), (7, false), (8, true), (9, true), (10, true)] {
            let s = status_from([format!("dc{counter}").as_str()], Some(TOKEN_BYTES));
            assert_eq!(at_risk(&s), risk, "dc{counter}");
        }
        let unread = Status::default();
        assert!(!at_risk(&unread), "an unread counter is not a risk, it is unknown");
        assert!(WARN_AT < LIMIT);
    }
}
