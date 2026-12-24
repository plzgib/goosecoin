//! The backup goose pool: goosecoin-main's built-in pool has a built-in backup on another host. When the
//! main pool stays silent while the wallet mines for it, mining moves to the backup, and comes back once the
//! main pool answers again (g, 1.0.3).
//!
//! - Only the built-in pool: a pool the person typed in (or mining alone) is never changed.
//! - Only while mining for the pool is on: it never turns mining or science on, and the main pool is asked
//!   if it is back only while mining runs on the backup (no other connections: minimal footprint).
//! - Silence, not refusal: a pool that answers "no" is there, and moving would not help.
//! - The backup silent too: nothing is mined, so the main pool is asked sooner, and one answer is enough.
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
/// The main pool silent this long (seconds): mining moves to the backup. The backup silent this long: the main pool is
/// asked if it is back twice as often as else.
pub const SILENT_SECS: u64 = 60;
/// On the backup, the main pool is asked if it is back this often (seconds) ...
pub const ASK_SECS: u64 = 120;
/// ... and mining goes back after this many answers in a row (one while the backup is silent).
pub const BACK_AFTER: u32 = 2;
/// Moved away again this soon after coming back (the main pool answers its page but not its mining): the main
/// pool is asked half as often each time, at most every `ASK_MAX_SECS`.
pub const BOUNCE_SECS: u64 = 600;
pub const ASK_MAX_SECS: u64 = 1800;

fn same(url: &str, builtin: &str) -> bool {
    url.trim_end_matches('/') == builtin
}

/// The backup of a pool: only goosecoin-main's built-in pool has one.
pub fn backup_of(net: &str, pool_url: &str) -> Option<&'static str> {
    (net == "goosecoin-main" && same(pool_url, MAIN_POOL)).then_some(MAIN_BACKUP_POOL)
}

/// The name a built-in pool signs in for (known, so a start while the main pool is down still signs in);
/// None for any other pool, whose own `/pool/info` names it.
pub fn builtin_name(net: &str, url: &str) -> Option<&'static str> {
    (net == "goosecoin-main" && (same(url, MAIN_POOL) || same(url, MAIN_BACKUP_POOL))).then_some(MAIN_POOL_NAME)
}

/// What the wallet does after a look.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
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
    /// when the main pool was last asked, or left
    asked_at: u64,
    answers: u32,
    ask_secs: u64,
    /// when mining last came back to the main pool
    back_at: Option<u64>,
    /// a move that did not take is tried again from this time
    hold_until: u64,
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
        // the computer's clock was set back: the waits do not grow by it
        self.asked_at = self.asked_at.min(now);
        self.hold_until = self.hold_until.min(now + SILENT_SECS);
        self.back_at = self.back_at.map(|t| t.min(now));
        if !self.on_backup {
            if quiet >= SILENT_SECS && now >= self.hold_until {
                let bounced = self.back_at.is_some_and(|t| now.saturating_sub(t) < BOUNCE_SECS);
                self.ask_secs = if bounced {
                    (self.ask_secs * 2).clamp(ASK_SECS, ASK_MAX_SECS)
                } else {
                    ASK_SECS
                };
                self.on_backup = true;
                self.asked_at = now;
                self.answers = 0;
                return Step::ToBackup;
            }
            return Step::Stay;
        }
        let silent = quiet >= SILENT_SECS;
        let pace = if silent { self.ask_secs / 2 } else { self.ask_secs };
        if now >= self.asked_at + pace {
            self.asked_at = now;
            if silent {
                self.answers = BACK_AFTER - 1;
            }
            return Step::Ask;
        }
        Step::Stay
    }

    /// The main pool's answer to `Step::Ask`.
    pub fn asked(&mut self, now: u64, answered: bool) -> Step {
        if !self.on_backup {
            return Step::Stay;
        }
        if !answered {
            self.answers = 0;
            return Step::Stay;
        }
        self.answers += 1;
        if self.answers >= BACK_AFTER {
            self.on_backup = false;
            self.answers = 0;
            self.back_at = Some(now);
            return Step::ToMain;
        }
        Step::Stay
    }

    /// A move that did not take: the switch says again where mining really is, and the move is tried again
    /// later (a move to the backup after another silence, a move back at the next ask).
    pub fn undo(&mut self, step: Step, now: u64) {
        match step {
            Step::ToBackup => {
                self.on_backup = false;
                self.ask_secs /= 2; // the next try doubles it again: only a move that takes makes it longer
                self.hold_until = now + SILENT_SECS;
            }
            Step::ToMain => {
                self.on_backup = true;
                self.answers = 0;
                self.back_at = None;
                self.asked_at = now;
            }
            _ => {}
        }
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
            "the main pool was left a moment ago: not asked on every tick"
        );
    }

    #[test]
    fn back_only_after_two_answers_in_a_row() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(ASK_SECS - 1, true, 0), Step::Stay, "not asked before its time");
        assert_eq!(s.look(ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, true), Step::Stay);
        assert_eq!(s.look(2 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, false), Step::Stay, "a miss starts the count again");
        assert_eq!(s.look(3 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, true), Step::Stay);
        assert_eq!(s.look(4 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, true), Step::ToMain);
        assert!(!s.on_backup);
        assert_eq!(s.look(4 * ASK_SECS + 3, true, 0), Step::Stay);
    }

    #[test]
    fn a_silent_backup_asks_the_main_pool_now_and_one_answer_is_enough() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        let mut t = SILENT_SECS;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::Ask);
        assert_eq!(s.asked(t, false), Step::Stay);
        assert_eq!(s.look(t + 3, true, SILENT_SECS + 3), Step::Stay, "not asked on every tick");
        t += SILENT_SECS;
        assert_eq!(s.look(t, true, 2 * SILENT_SECS), Step::Ask);
        assert_eq!(s.asked(t, true), Step::ToMain);
        // the main pool answered its page but not its mining: away again, and a backup that answers keeps the mining
        // through the longer pace and the two answers
        t += SILENT_SECS;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(t + ASK_SECS, true, 0), Step::Stay);
        assert_eq!(s.look(t + 2 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(t + 2 * ASK_SECS, true), Step::Stay);
        // the backup falls silent then: two minutes after the last ask, not four
        t += 2 * ASK_SECS + SILENT_SECS;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::Stay);
        t += SILENT_SECS;
        assert_eq!(s.look(t, true, 2 * SILENT_SECS), Step::Ask);
        assert_eq!(s.asked(t, true), Step::ToMain);
    }

    #[test]
    fn two_pools_that_answer_but_give_no_work_are_swapped_less_and_less_often() {
        let mut s = Switch::default();
        let (mut moved, mut moves) = (0, 0);
        for t in 0..2 * 3600 {
            let step = match s.look(t, true, t - moved) {
                Step::Ask => s.asked(t, true),
                step => step,
            };
            if step != Step::Stay {
                (moved, moves) = (t, moves + 1);
            }
        }
        assert!(moves <= 24, "{moves} moves in two hours");
    }

    #[test]
    fn a_clock_set_back_does_not_make_the_waits_longer() {
        let (then, back) = (10_000, 1_000);
        let mut s = Switch::default();
        assert_eq!(s.look(then, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(back, true, 0), Step::Stay);
        assert_eq!(s.look(back + ASK_SECS, true, 0), Step::Ask);
        let mut s = Switch::default();
        assert_eq!(s.look(then, true, SILENT_SECS), Step::ToBackup);
        s.undo(Step::ToBackup, then);
        assert_eq!(s.look(back, true, SILENT_SECS), Step::Stay);
        assert_eq!(s.look(back + SILENT_SECS, true, 2 * SILENT_SECS), Step::ToBackup);
        // away again ten minutes after mining came back: no bounce, so the main pool is asked at the normal pace
        let mut s = Switch::default();
        assert_eq!(s.look(then, true, SILENT_SECS), Step::ToBackup);
        s.asked(then, true);
        assert_eq!(s.asked(then, true), Step::ToMain);
        assert_eq!(s.look(back, true, 0), Step::Stay);
        assert_eq!(s.look(back + BOUNCE_SECS, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(back + BOUNCE_SECS + ASK_SECS, true, 0), Step::Ask);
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
        assert_eq!(s.asked(0, true), Step::Stay);
    }

    #[test]
    fn a_move_that_did_not_take_is_undone_and_tried_again() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        s.undo(Step::ToBackup, 0);
        assert!(!s.on_backup, "mining is still at the main pool");
        assert_eq!(s.look(3, true, SILENT_SECS + 3), Step::Stay, "not tried on every tick");
        assert_eq!(s.look(SILENT_SECS, true, 2 * SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(SILENT_SECS + ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, true), Step::Stay);
        assert_eq!(s.look(SILENT_SECS + 2 * ASK_SECS, true, 0), Step::Ask);
        assert_eq!(s.asked(0, true), Step::ToMain);
        s.undo(Step::ToMain, SILENT_SECS + 2 * ASK_SECS);
        assert!(s.on_backup, "mining is still on the backup");
        assert_eq!(
            s.look(SILENT_SECS + 3 * ASK_SECS, true, 0),
            Step::Ask,
            "the move back is tried at the next ask"
        );
    }

    #[test]
    fn a_bounce_asks_less_often() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        for t in [ASK_SECS, 2 * ASK_SECS] {
            assert_eq!(s.look(t, true, 0), Step::Ask);
            s.asked(t, true);
        }
        assert!(!s.on_backup);
        // silent again soon after coming back: away again, and the main pool is asked every 4 minutes
        let t = 2 * ASK_SECS + SILENT_SECS + 10;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(t + ASK_SECS, true, 0), Step::Stay);
        assert_eq!(s.look(t + 2 * ASK_SECS, true, 0), Step::Ask);
        // a silence long after coming back: the normal pace again
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        for t in [ASK_SECS, 2 * ASK_SECS] {
            s.look(t, true, 0);
            s.asked(t, true);
        }
        let t = 2 * ASK_SECS + BOUNCE_SECS + 1;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(t + ASK_SECS, true, 0), Step::Ask);
    }

    #[test]
    fn a_move_that_did_not_take_does_not_make_the_pace_slower() {
        let mut s = Switch::default();
        assert_eq!(s.look(0, true, SILENT_SECS), Step::ToBackup);
        s.asked(0, true);
        assert_eq!(s.asked(0, true), Step::ToMain);
        // silent again at once, and the first three moves are refused
        for n in 1..=3 {
            assert_eq!(s.look(n * SILENT_SECS, true, SILENT_SECS), Step::ToBackup);
            s.undo(Step::ToBackup, n * SILENT_SECS);
        }
        let t = 4 * SILENT_SECS;
        assert_eq!(s.look(t, true, SILENT_SECS), Step::ToBackup);
        assert_eq!(s.look(t + ASK_SECS, true, 0), Step::Stay);
        assert_eq!(s.look(t + 2 * ASK_SECS, true, 0), Step::Ask, "one bounce: asked every 4 minutes, not every 30");
    }

    #[test]
    fn a_trailing_slash_is_the_same_pool() {
        assert_eq!(
            backup_of("goosecoin-main", "https://pool.plzgib.info/"),
            Some(MAIN_BACKUP_POOL)
        );
    }
}
