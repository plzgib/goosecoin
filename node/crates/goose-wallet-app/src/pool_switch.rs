//! The backup goose pool: goosecoin-main's built-in pool has a built-in backup on another host. When the
//! main pool stays silent while the wallet mines for it, mining moves to the backup, and comes back once the
//! main pool answers again (g, 1.0.3).
//!
//! - Only the built-in pool: a pool the person typed in (or mining alone) is never changed.
//! - Only while mining for the pool is on: it never turns mining or science on, and the main pool is asked
//!   if it is back only while mining runs on the backup (no other connections: minimal footprint).
//! - Silence, not refusal: a pool that answers "no" is there, and moving would not help.
//! - The setting stays the main pool, so the next start begins there.
//!
//! Both pools take sign-ins for the main pool's name (the backup runs with `POOL_NAME pool.plzgib.info`), so
//! the one sign-in works at either. Each pool pays its own share window in its own blocks: a move costs at
//! most the unpaid tail of one window, the same as a pool restart.

use crate::backend::MAIN_POOL;

/// goosecoin-main's backup goose pool (a name on plzgib.info, never a hosting provider's own hostname).
pub const MAIN_BACKUP_POOL: &str = "https://pool2.plzgib.info";
/// The name both built-in pools sign in for.
pub const MAIN_POOL_NAME: &str = "pool.plzgib.info";
/// The main pool silent this long (seconds): mining moves to the backup.
pub const SILENT_SECS: u64 = 60;
/// On the backup, the main pool is asked if it is back this often (seconds) ...
pub const ASK_SECS: u64 = 120;
/// ... and mining goes back after this many answers in a row.
pub const BACK_AFTER: u32 = 2;

/// The backup of a pool: only goosecoin-main's built-in pool has one.
pub fn backup_of(net: &str, pool_url: &str) -> Option<&'static str> {
    (net == "goosecoin-main" && pool_url == MAIN_POOL).then_some(MAIN_BACKUP_POOL)
}

/// The name a built-in pool signs in for (known, so a start while the main pool is down still signs in);
/// None for any other pool, whose own `/pool/info` names it.
pub fn builtin_name(net: &str, url: &str) -> Option<&'static str> {
    (net == "goosecoin-main" && (url == MAIN_POOL || url == MAIN_BACKUP_POOL)).then_some(MAIN_POOL_NAME)
}

/// What the wallet does after a look.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Stay,
    /// Mining moves to the backup pool.
    ToBackup,
    /// Ask the main pool if it is back (`asked` with the answer).
    Ask,
    /// Mining moves back to the main pool.
    ToMain,
}

#[derive(Default, Debug)]
pub struct Switch {
    pub on_backup: bool,
    next_ask: u64,
    answers: u32,
}

impl Switch {
    /// A look, every tick. `mining`: mining for the built-in pool is on (nothing else is ever moved);
    /// `quiet`: seconds the pool mined for has not answered at all.
    pub fn look(&mut self, now: u64, mining: bool, quiet: u64) -> Step {
        if !mining {
            // mining off, or another pool chosen: the next start begins at the main pool
            *self = Switch::default();
            return Step::Stay;
        }
        if !self.on_backup {
            if quiet >= SILENT_SECS {
                self.on_backup = true;
                self.next_ask = now + ASK_SECS;
                self.answers = 0;
                return Step::ToBackup;
            }
            return Step::Stay;
        }
        if now >= self.next_ask {
            self.next_ask = now + ASK_SECS;
            return Step::Ask;
        }
        Step::Stay
    }

    /// The main pool's answer to `Step::Ask`.
    pub fn asked(&mut self, answered: bool) -> Step {
        if !self.on_backup {
            return Step::Stay;
        }
        if !answered {
            self.answers = 0;
            return Step::Stay;
        }
        self.answers += 1;
        if self.answers >= BACK_AFTER {
            *self = Switch::default();
            return Step::ToMain;
        }
        Step::Stay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_built_in_main_pool_has_a_backup() {
        assert_eq!(backup_of("goosecoin-main", MAIN_POOL), Some(MAIN_BACKUP_POOL));
        assert_eq!(backup_of("goosecoin-main", "https://my.pool.example"), None);
        assert_eq!(backup_of("goosecoin-main", ""), None, "mining alone is never moved");
        assert_eq!(backup_of("goosecoin-main-rehearsal", MAIN_POOL), None);
        assert_eq!(backup_of("goosecoin-3", MAIN_POOL), None);
        assert_eq!(
            builtin_name("goosecoin-main", MAIN_BACKUP_POOL),
            Some("pool.plzgib.info")
        );
        assert_eq!(builtin_name("goosecoin-main", MAIN_POOL), Some("pool.plzgib.info"));
        assert_eq!(builtin_name("goosecoin-main", "https://my.pool.example"), None);
        assert_eq!(builtin_name("goosecoin-3", MAIN_POOL), None);
    }

    #[test]
    fn a_short_silence_stays_and_a_long_one_moves() {
        let mut s = Switch::default();
        assert_eq!(s.look(1000, true, 0), Step::Stay);
        assert_eq!(s.look(1003, true, SILENT_SECS - 1), Step::Stay);
        assert_eq!(s.look(1006, true, SILENT_SECS), Step::ToBackup);
        assert!(s.on_backup);
        assert_eq!(
            s.look(1009, true, 500),
            Step::Stay,
            "on the backup its own silence moves nothing"
        );
    }

    #[test]
    fn back_only_after_two_answers_in_a_row() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(ASK_SECS - 1, true, 0), Step::Stay, "not asked before its time");
        assert_eq!(s.look(ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(true), Step::Stay);
        assert_eq!(s.look(2 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(false), Step::Stay, "a miss starts the count again");
        assert_eq!(s.look(3 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(true), Step::Stay);
        assert_eq!(s.look(4 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(true), Step::ToMain);
        assert!(!s.on_backup);
        assert_eq!(s.look(4 * ASK_SECS + 3, true, 0), Step::Stay);
    }

    #[test]
    fn mining_off_forgets_the_backup_and_never_asks() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(10, false, 0), Step::Stay);
        assert!(!s.on_backup, "the next start begins at the main pool");
        assert_eq!(
            s.look(10 + ASK_SECS * 5, false, 0),
            Step::Stay,
            "mining off: the main pool is never asked"
        );
        assert_eq!(s.asked(true), Step::Stay);
    }
}
