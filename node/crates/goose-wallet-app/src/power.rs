//! Is this PC on battery? GPU science pauses on battery by default (laptops ran hot and crashed
//! their GPU drivers with science on, 12-02). None when the wallet cannot tell.

#[cfg(target_os = "linux")]
pub fn on_battery() -> Option<bool> {
    on_battery_in(std::path::Path::new("/sys/class/power_supply"))
}

#[cfg(target_os = "linux")]
fn on_battery_in(supplies: &std::path::Path) -> Option<bool> {
    // a mains adapter that is offline, on a machine that has a battery
    let dir = std::fs::read_dir(supplies).ok()?;
    let (mut mains, mut battery) = (None, false);
    for e in dir.flatten() {
        let p = e.path();
        // the battery of a mouse or a headset is not this PC's
        if std::fs::read_to_string(p.join("scope")).unwrap_or_default().trim() == "Device" {
            continue;
        }
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Mains" | "USB" => {
                let online = std::fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1";
                mains = Some(mains.unwrap_or(false) || online);
            }
            "Battery" => battery = true,
            _ => {}
        }
    }
    if !battery {
        return Some(false);
    }
    mains.map(|m| !m)
}

#[cfg(windows)]
pub fn on_battery() -> Option<bool> {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    extern "system" {
        fn GetSystemPowerStatus(s: *mut SystemPowerStatus) -> i32;
    }
    let mut s = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    // SAFETY: a plain struct the call fills in
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return None;
    }
    match s.ac_line_status {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn on_battery() -> Option<bool> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_wireless_mouse_is_not_this_pcs_battery() {
        let d = std::env::temp_dir().join(format!("goose-power-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let supply = |name: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(d.join(name)).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(name).join(f), format!("{v}\n")).unwrap();
            }
        };
        // a desktop: a USB-C port with nothing on it, and a wireless mouse
        supply("ucsi-source-psy-1", &[("type", "USB"), ("online", "0")]);
        supply("hidpp_battery_0", &[("type", "Battery"), ("scope", "Device")]);
        assert_eq!(on_battery_in(&d), Some(false), "a desktop is never on battery");
        // a laptop's own battery still counts: it has no scope file, or one that says System
        supply("BAT0", &[("type", "Battery")]);
        assert_eq!(on_battery_in(&d), Some(true));
        supply("BAT0", &[("type", "Battery"), ("scope", "System")]);
        assert_eq!(on_battery_in(&d), Some(true));
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        assert_eq!(on_battery_in(&d), Some(false));
        let _ = std::fs::remove_dir_all(&d);
    }
}
