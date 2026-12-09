//! 06 §2: the built-in networks' first-block constants, pinned in the program.
//!
//! "Every program has the `CHAIN_ID` of each network it supports built in as a constant. At start it
//! rebuilds the first block from its own parameters and refuses to run if the id differs." This module
//! holds those constants (`PARAMS_HASH`, the root of the first state and `CHAIN_ID`, as published in
//! 06 §2) and the check a program runs at start. A changed default in [`Values::network`] therefore
//! stops the program instead of silently starting a different chain, with one exception:
//! `VERSION_SCHEDULE` is in none of the three constants (06 §2), so the pin cannot catch a changed
//! default schedule.
//!
//! goosecoin-3 is pinned (it launched 2026-12-04). goosecoin-main is **not pinned yet**: its launch keys are
//! built in (`crate::launch_main`, from `spec/launch-keys-mainnet.json`), and its first time is set by g at
//! launch. Until its row holds the published constants, [`check_built_in`] refuses it, and it refuses any
//! value changed on purpose on goosecoin-main for good. The steps below were written for goosecoin-3;
//! `node/tools/pin_launch.py --net goosecoin-main` does steps 1 and 2 for the main chain.
//!
//! # Pinning goosecoin-3 at launch
//!
//! All of these, in one change, once g has made the launch keys and picked the first time:
//!
//! 1. Build `GENESIS_TIME` into [`Values::network`]`("goosecoin-3")` (today 0, which `Params::new`
//!    refuses). `ADMIN_PK`, `DEV_ADDR` and `ORACLE_KEYS` are built in already (`crate::launch`, from
//!    `spec/launch-keys.json`).
//! 2. Publish the three constants those values rebuild in 06 §2 ("The constants of goosecoin-3, ..."
//!    and its table), and put the same hex in goosecoin-3's row of [`PINNED`] as `Pinned::Yes`.
//! 3. Remove the hard refusals that stand in front of this check today: the `goosecoin-3` refusal in
//!    goosenode's `build()` (`goose-node/src/main.rs`) and the one in `params_for`
//!    (`goose-wallet/src/lib.rs`).
//! 4. Update the tests that say goosecoin-3 is refused: `goosecoin_3_is_not_pinned_yet_and_is_refused`
//!    (`goose-rules/tests/pinned.rs`), `goosecoin_3_does_not_start` (`goose-node/tests/start_check.rs`)
//!    and the `sorted(tables) == [...]` assertion of the Python reference
//!    (`chain3/tests/test_params.py`), which lists the networks 06 §2 publishes.

use crate::codec::to_hex;
use crate::errors::ParamError;
use crate::params::{Params, Values};

/// The three constants of 06 §2 for one network, as lowercase hex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub params_hash: &'static str,
    pub first_state_root: &'static str,
    pub chain_id: &'static str,
}

/// Whether a built-in network's constants are fixed in this program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pinned {
    Yes(Pin),
    /// The launch values do not exist yet (06 §1 "set at launch"). Pin before launch.
    NotYet,
}

/// goosecoin-3's GENESIS_TIME (06 §1, set at launch), seconds since 1970; 0 until the launch pin.
/// `node/tools/pin_launch.py --net goosecoin-3` set it together with goosecoin-3's row of [`PINNED`].
pub const LAUNCH_GENESIS_TIME: u64 = 1796376600;

/// goosecoin-main's GENESIS_TIME (06 §1, set at launch), seconds since 1970; 0 until the launch pin,
/// which `Params::new` refuses. `node/tools/pin_launch.py --net goosecoin-main` sets it together with
/// goosecoin-main's row of [`PINNED`].
pub const MAIN_GENESIS_TIME: u64 = 1796864400;

/// goosecoin-main's LAUNCH_SEED (06 §1, set at launch, issue 28): the hash of a named Bitcoin block, as hex the way
/// block explorers show it; all zero until the launch pin, which `Params::new` refuses.
/// `node/tools/pin_launch.py --net goosecoin-main --launch-seed` sets it with MAIN_GENESIS_TIME.
pub const MAIN_LAUNCH_SEED: &str = "0000000000000000000081ac7ea68ccb121deb5c39e1c4e0f96d815859205fa6";

/// One row for every name in [`crate::params::NETWORKS`], in the same order (a test keeps them in step).
pub const PINNED: [(&str, Pinned); 6] = [
    // Set at launch: g makes the launch keys and picks the first time, then 06 §2 publishes the
    // three constants and they go here. Until then the program refuses to start goosecoin-3.
    ("goosecoin-3",
        Pinned::Yes(Pin {
            params_hash: "013123dd9af7bc87f4012b9d28745cbda43df72f88e385284374911a5add082e",
            first_state_root: "2f5007113f92d627d47dca9c6d8384ee164b4977d3982b708cde80849088c4fa",
            chain_id: "39f574a79020d4b7f4c5fab7db63bd7a1bf82143bdbf12b771383b631d1c4482",
        }),
    ),
    (
        "goosecoin-3-test",
        Pinned::Yes(Pin {
            params_hash: "8e637d1a305871ee886ec4ccc7e210d81e8b4ab9a31a318b8b126e1ea1006a4b",
            first_state_root: "c19224b413fce6474237f0339733d4722361a4aa96bb5f204cbfeca2e8c5ea59",
            chain_id: "7d272681a63705b1763e437010fb3d9c351d1689f5e3af48a7fca60927110bf6",
        }),
    ),
    (
        "goosecoin-3-rehearsal",
        Pinned::Yes(Pin {
            params_hash: "9abd55d36edb06df137042201bb0d296243a307029abe33aed20e35b57e1c498",
            first_state_root: "08502cd14bd95f6a7b1ccc76d7e18bc7a7a9f62f3e8b09d7eb86164141af402b",
            chain_id: "ec6848b87248d236d1925837850fc9305dfcf9175134bfdf7544a01a86946370",
        }),
    ),
    // 06 §2 (issue 159): the XMRig-header network. Written by the Python reference, spec/vectors-xmrig/nets/xmrig.json.
    (
        "goosecoin-3-xmrig",
        Pinned::Yes(Pin {
            params_hash: "d113c8b3d51c6999cf19579e3183908c6a374834809423161194ed45cf920a6a",
            first_state_root: "5dd0dbe4bb484a24d4ff68918b20a96d95e0b291fb34c171125e06e88eaa44ee",
            chain_id: "d4e6a5f27a4e5735488a4516ec998b0c8d1aae3eee75f3c08eea83a69bc59149",
        }),
    ),
    // Set at launch: g picks the first time, then 06 §2 publishes the three constants and they go here.
    // Until then the program refuses to start goosecoin-main.
    ("goosecoin-main",
        Pinned::Yes(Pin {
            params_hash: "7918881afc6d10e28c56131d7796f847eb2866f916744f780f36e8b49447d464",
            first_state_root: "0a9cee557b125556a80f16bcc849a3454866e6068fe1006a7ed8c6736255d583",
            chain_id: "d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810",
        }),
    ),
    // 06 §2: goosecoin-main's values with the public test keys. Written by the Python reference.
    (
        "goosecoin-main-rehearsal",
        Pinned::Yes(Pin {
            params_hash: "449587f277dde39a2b6fc38d20321c7e340eccc345cd6e0f00faf49bda5e9c33",
            first_state_root: "2038cbdfacfa9f315b459ddac7e4f3a68e35018668bde344023f8458543f72fe",
            chain_id: "ffa5e089fd9ed2f3818943fc48015f22c2d789f9b7c879b13584417104e3dc2e",
        }),
    ),
];

/// The row of a built-in network (None: not a built-in network).
pub fn pin_of(net_id: &str) -> Option<Pinned> {
    PINNED.iter().find(|r| r.0 == net_id).map(|r| r.1)
}

/// The pinned constants of `net`, or why a program may not start it: not a built-in network, or one
/// whose constants are not published yet (goosecoin-3 before launch).
pub fn pin_for(net: &str) -> Result<Pin, ParamError> {
    match pin_of(net) {
        None => Err(ParamError(format!("{net} is not a built-in network"))),
        Some(Pinned::NotYet) => Err(ParamError(format!(
            "{net} has no CHAIN_ID built in yet: 06 §2 publishes it when the launch keys and first \
             time are set, and only a program with it built in may start {net}"
        ))),
        Some(Pinned::Yes(pin)) => Ok(pin),
    }
}

/// What a start changed on purpose, with the options a node already has for a test or rehearsal
/// network. Each one makes the constants it changes not comparable; the others are still compared.
/// goosecoin-3 takes none of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deliberate {
    /// Test parameters were changed (`--test-param`): `PARAMS_HASH` and `CHAIN_ID` differ.
    pub params: bool,
    /// The first block has its own time (`--genesis-time`): `CHAIN_ID` differs, and it must be the
    /// id of the built-in values with that time.
    pub genesis_time: bool,
    /// The chain starts from a state file (`--first-state`): the root, `GENESIS_HEIGHT` and
    /// `CHAIN_ID` differ.
    pub first_state: bool,
}

/// The three constants of `p`'s first block, rebuilt from its parameters, as hex.
fn rebuilt(p: &Params) -> (String, String, String) {
    (
        to_hex(&p.params_hash),
        to_hex(&p.genesis_state_root()),
        to_hex(&p.chain_id()),
    )
}

fn differs(net: &str, what: &str, got: &str, pinned: &str, whose: &str) -> ParamError {
    ParamError(format!(
        "{whose} of {net} give {what} {got}, but this program has {pinned} built in (06 §2): \
         its parameters differ from the rulebook, so it does not start"
    ))
}

/// goosecoin-3, goosecoin-3-xmrig and goosecoin-main (06 §1: "no state file and no start option that
/// changes a value") start only with their built-in values: no test parameter, first time or first state.
/// goosecoin-main-rehearsal takes one change only: a first time of its own (`--genesis-time`).
fn launch_takes_no_change(net: &str, deliberate: Deliberate) -> Result<(), ParamError> {
    let none = net == "goosecoin-3" || net == "goosecoin-3-xmrig" || net == crate::params::MAIN_NET;
    if none && deliberate != Deliberate::default() {
        return Err(ParamError(format!(
            "{net} starts only with its built-in values: a test parameter, a first time or a first \
             state changed on purpose is refused on it"
        )));
    }
    if net == crate::params::MAIN_REHEARSAL_NET && (deliberate.params || deliberate.first_state) {
        return Err(ParamError(format!(
            "{net} takes only a first time of its own: a test parameter or a first state is refused on it"
        )));
    }
    Ok(())
}

/// 06 §2: the start-up check of a built-in network: [`check_against`] with the program's own
/// built-in values ([`Values::network`]) and pinned constants ([`PINNED`]).
pub fn check_built_in(p: &Params, deliberate: Deliberate) -> Result<(), ParamError> {
    let net = p.net_id.as_str();
    launch_takes_no_change(net, deliberate)?;
    let pin = pin_for(net)?;
    check_against(p, deliberate, &Values::network(net)?, &pin)
}

/// The comparison of [`check_built_in`], with the built-in values and their pinned constants given.
///
/// 1. goosecoin-3, goosecoin-3-xmrig and goosecoin-main take no change made on purpose;
///    goosecoin-main-rehearsal takes only a first time of its own.
/// 2. `built_in` is rebuilt into a first block and all three constants must equal `pin`, whatever was
///    changed on purpose.
/// 3. The first block of `p`, the parameters this start really runs with, is rebuilt and each constant
///    that `deliberate` does not change must equal the pinned one too; with nothing changed on purpose
///    that is all three. `GENESIS_TIME` must be the built-in one unless it was given, and
///    `GENESIS_HEIGHT` unless a first state was. With only a first time given, `CHAIN_ID` must be the
///    id of `built_in` with that time.
pub fn check_against(p: &Params, deliberate: Deliberate, built_in: &Values, pin: &Pin) -> Result<(), ParamError> {
    let net = p.net_id.as_str();
    if built_in.net_id != net {
        return Err(ParamError(format!(
            "the built-in values are those of {}, not of {net}",
            built_in.net_id
        )));
    }
    launch_takes_no_change(net, deliberate)?;
    let defaults = Params::new(built_in.clone())?;
    let (ph, root, id) = rebuilt(&defaults);
    let whose = "the built-in values";
    if ph != pin.params_hash {
        return Err(differs(net, "PARAMS_HASH", &ph, pin.params_hash, whose));
    }
    if root != pin.first_state_root {
        return Err(differs(net, "the first state root", &root, pin.first_state_root, whose));
    }
    if id != pin.chain_id {
        return Err(differs(net, "CHAIN_ID", &id, pin.chain_id, whose));
    }
    let whose = "the values this start uses";
    if !deliberate.params {
        let ph = to_hex(&p.params_hash);
        if ph != pin.params_hash {
            return Err(differs(net, "PARAMS_HASH", &ph, pin.params_hash, whose));
        }
    }
    if !deliberate.first_state {
        // no state file: the first state is the empty one, which cannot break an invariant
        let root = to_hex(&p.genesis_state_root());
        if root != pin.first_state_root {
            return Err(differs(net, "the first state root", &root, pin.first_state_root, whose));
        }
    }
    let id = to_hex(&p.chain_id());
    if deliberate == Deliberate::default() {
        // the one constant that covers everything the first block holds
        if id != pin.chain_id {
            return Err(differs(net, "CHAIN_ID", &id, pin.chain_id, whose));
        }
        return Ok(());
    }
    // CHAIN_ID differs on purpose: the header values it also holds are compared one by one
    if !deliberate.first_state && p.genesis_height != built_in.genesis_height {
        return Err(ParamError(format!(
            "{whose} of {net} give GENESIS_HEIGHT {}, but the built-in values have {} and no first \
             state was given, so it does not start",
            p.genesis_height, built_in.genesis_height
        )));
    }
    if !deliberate.genesis_time && p.genesis_time != built_in.genesis_time {
        return Err(ParamError(format!(
            "{whose} of {net} give GENESIS_TIME {}, but the built-in values have {} and no first \
             time was given, so it does not start",
            p.genesis_time, built_in.genesis_time
        )));
    }
    if deliberate
        == (Deliberate {
            genesis_time: true,
            ..Deliberate::default()
        })
    {
        // only the time differs: the id is that of the built-in values carrying this time
        let mut v = built_in.clone();
        v.genesis_time = p.genesis_time;
        let want = to_hex(&Params::new(v)?.chain_id());
        if id != want {
            return Err(ParamError(format!(
                "{whose} of {net} give CHAIN_ID {id}, but its built-in values with GENESIS_TIME {} \
                 give {want}: its parameters differ from the rulebook, so it does not start",
                p.genesis_time
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::NETWORKS;

    #[test]
    fn one_row_for_every_built_in_network_in_order() {
        let names: Vec<&str> = PINNED.iter().map(|r| r.0).collect();
        assert_eq!(names, NETWORKS);
    }
}
