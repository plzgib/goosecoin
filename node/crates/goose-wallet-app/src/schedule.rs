//! The weekly schedule (issue 81): at set times on set days the wallet switches to one of the three presets, or
//! to Rest, like a thermostat program. Off by default.
//!
//! - A change acts once, when its time comes (or when the schedule is switched on or edited): it sets the CPU
//!   threads and the GPU work dial as the preset button does, and starts mining. Anything the person changes by
//!   hand afterwards lasts until the next change.
//! - Rest stops mining and holds GPU science for as long as it is the change in force (a timed hold, as for the
//!   battery). It never turns science on: science that is off or paused stays so, and the GPU work dial only
//!   ever slows science that runs anyway.
//! - Times are the PC's own clock (local time). Where the wallet cannot read it, the schedule does nothing.

use serde_json::{json, Value};

/// At most this many changes.
pub const MAX: usize = 8;
/// Minutes in a week. Week minutes count from Monday 00:00.
pub const WEEK: u32 = 7 * 1440;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Quiet,
    Balanced,
    Flat,
    Rest,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Quiet => "quiet",
            Level::Balanced => "balanced",
            Level::Flat => "flat",
            Level::Rest => "rest",
        }
    }

    fn parse(s: &str) -> Option<Level> {
        [Level::Quiet, Level::Balanced, Level::Flat, Level::Rest]
            .into_iter()
            .find(|l| l.name() == s)
    }

    /// (CPU threads, GPU work percent), as the Settings presets give them on a PC with `max` threads for mining.
    /// None for Rest.
    pub fn preset(self, max: usize) -> Option<(usize, u64)> {
        let max = max.max(1);
        match self {
            Level::Quiet => Some((1, 30)),
            Level::Balanced => Some((max.div_ceil(2).max(1), 60)),
            Level::Flat => Some((max, 100)),
            Level::Rest => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// The days it acts on: bit 0 is Monday, bit 6 Sunday.
    pub days: u8,
    /// Minute of the day, 0 to 1439.
    pub at: u16,
    pub level: Level,
}

/// The list as `settings.set` takes it: `[{days, at, level}]`. A wrong entry is refused in words.
pub fn parse(v: &Value) -> Result<Vec<Change>, String> {
    let a = v.as_array().ok_or("the schedule is a list")?;
    if a.len() > MAX {
        return Err(format!("the schedule holds at most {MAX} changes"));
    }
    a.iter()
        .map(|c| {
            let days = c["days"]
                .as_u64()
                .filter(|d| (1..128).contains(d))
                .ok_or("days is 1 to 127 (Monday is 1)")?;
            let at = c["at"]
                .as_u64()
                .filter(|&m| m < 1440)
                .ok_or("at is a minute of the day, 0 to 1439")?;
            let level = c["level"]
                .as_str()
                .and_then(Level::parse)
                .ok_or("level is quiet, balanced, flat or rest")?;
            Ok(Change {
                days: days as u8,
                at: at as u16,
                level,
            })
        })
        .collect()
}

/// Read back from settings.json: entries that do not read are left out.
pub fn load(v: Option<&Value>) -> Vec<Change> {
    let Some(a) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    a.iter()
        .take(MAX)
        .filter_map(|c| parse(&json!([c])).ok()?.pop())
        .collect()
}

pub fn to_json(list: &[Change]) -> Value {
    Value::Array(
        list.iter()
            .map(|c| json!({"days": c.days, "at": c.at, "level": c.level.name()}))
            .collect(),
    )
}

/// Every time a change acts in the week, in week minutes, in order.
fn times(list: &[Change]) -> Vec<(u32, Level)> {
    let mut t: Vec<(u32, Level)> = list
        .iter()
        .flat_map(|c| {
            (0..7u32)
                .filter(move |d| c.days & (1 << d) != 0)
                .map(move |d| (d * 1440 + u32::from(c.at), c.level))
        })
        .collect();
    t.sort_by_key(|x| x.0); // stable: of two changes at the same time, the one lower in the list wins
    t
}

/// The change in force at week minute `w`: (the week minute it began, its level). The last one before `w`, or
/// the last of the week when none is (it began last week). None for an empty list.
pub fn current(list: &[Change], w: u32) -> Option<(u32, Level)> {
    let t = times(list);
    t.iter().rev().find(|x| x.0 <= w).or(t.last()).copied()
}

/// A change's time in the week (week minute) and its level.
pub type At = (u32, Level);

/// The next change after week minute `w`.
pub fn next(list: &[Change], w: u32) -> Option<At> {
    let t = times(list);
    t.iter().find(|x| x.0 > w).or(t.first()).copied()
}

/// When the change in force began, in seconds since 1970 (whole minutes), for `now` at week minute `w`. The
/// wallet keeps it, so that a change acts once and not again at the next start.
pub fn began(start: u32, w: u32, now: u64) -> u64 {
    let ago = (w + WEEK - start) % WEEK;
    (now / 60).saturating_sub(u64::from(ago)) * 60
}

/// The PC's local time as a week minute (Monday 00:00 is 0), or None when it cannot be read.
#[cfg(windows)]
pub fn local_week_minute() -> Option<u32> {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16, // 0 is Sunday
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    extern "system" {
        fn GetLocalTime(t: *mut SystemTime);
    }
    let mut t = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 7,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        ms: 0,
    };
    // SAFETY: a plain struct the call fills in
    unsafe { GetLocalTime(&mut t) };
    week_minute(u32::from(t.day_of_week), u32::from(t.hour), u32::from(t.minute))
}

#[cfg(unix)]
pub fn local_week_minute() -> Option<u32> {
    // struct tm: nine ints (sec, min, hour, mday, mon, year, wday, yday, isdst), then fields that differ by
    // system; the buffer is made larger than any of them
    #[repr(C)]
    struct Tm {
        f: [i32; 9],
        rest: [u64; 8],
    }
    extern "C" {
        fn time(t: *mut i64) -> i64;
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm {
        f: [-1; 9],
        rest: [0; 8],
    };
    // SAFETY: time_t is 64 bits on every system the wallet is built for; localtime_r fills in the buffer
    let ok = unsafe {
        let now = time(std::ptr::null_mut());
        !localtime_r(&now, &mut tm).is_null()
    };
    if !ok {
        return None;
    }
    let f = tm.f.map(|x| u32::try_from(x).unwrap_or(99));
    week_minute(f[6], f[2], f[1])
}

#[cfg(not(any(windows, unix)))]
pub fn local_week_minute() -> Option<u32> {
    None
}

/// `wday` counts from Sunday (0), as both systems do.
#[allow(dead_code)]
fn week_minute(wday: u32, hour: u32, minute: u32) -> Option<u32> {
    (wday < 7 && hour < 24 && minute < 60).then(|| ((wday + 6) % 7) * 1440 + hour * 60 + minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(days: u8, h: u16, level: Level) -> Change {
        Change {
            days,
            at: h * 60,
            level,
        }
    }

    #[test]
    fn the_change_in_force() {
        // weekdays 07:00 quiet, every day 23:00 flat, weekends 19:00 rest
        let l = [
            ch(31, 7, Level::Quiet),
            ch(127, 23, Level::Flat),
            ch(96, 19, Level::Rest),
        ];
        let at = |d: u32, h: u32| current(&l, d * 1440 + h * 60).unwrap().1;
        assert_eq!(at(0, 6), Level::Flat); // Monday 06:00: since Sunday 23:00 (last week)
        assert_eq!(at(0, 7), Level::Quiet);
        assert_eq!(at(2, 22), Level::Quiet);
        assert_eq!(at(2, 23), Level::Flat);
        assert_eq!(at(5, 12), Level::Flat); // Saturday: no 07:00 change
        assert_eq!(at(5, 20), Level::Rest);
        assert_eq!(current(&l, 0).unwrap().0, 6 * 1440 + 23 * 60);
        assert_eq!(current(&[], 100), None);
        assert_eq!(next(&l, 5 * 1440 + 20 * 60), Some((5 * 1440 + 23 * 60, Level::Flat)));
        assert_eq!(next(&l, 6 * 1440 + 23 * 60), Some((7 * 60, Level::Quiet))); // Sunday night: Monday 07:00
    }

    #[test]
    fn began_counts_back_over_the_week() {
        let now = 1_800_000_000u64;
        assert_eq!(began(100, 100, now), now / 60 * 60);
        assert_eq!(began(WEEK - 60, 0, now), (now / 60 - 60) * 60);
    }

    #[test]
    fn presets_and_parse() {
        assert_eq!(Level::Balanced.preset(7), Some((4, 60)));
        assert_eq!(Level::Flat.preset(1), Some((1, 100)));
        assert_eq!(Level::Rest.preset(8), None);
        let v = json!([{"days": 31, "at": 420, "level": "quiet"}]);
        assert_eq!(to_json(&parse(&v).unwrap()), v);
        assert!(parse(&json!([{"days": 0, "at": 1, "level": "quiet"}])).is_err());
        assert!(parse(&json!([{"days": 1, "at": 1440, "level": "quiet"}])).is_err());
        assert!(parse(&json!([{"days": 1, "at": 1, "level": "max"}])).is_err());
        assert!(parse(&Value::Array(vec![v[0].clone(); MAX + 1])).is_err());
        // settings.json keeps what reads
        assert_eq!(load(Some(&json!([v[0], {"days": 9}]))).len(), 1);
        assert_eq!(week_minute(0, 23, 0), Some(6 * 1440 + 23 * 60)); // Sunday
        assert_eq!(week_minute(1, 0, 0), Some(0));
        assert!(local_week_minute().is_none_or(|w| w < WEEK));
    }
}
