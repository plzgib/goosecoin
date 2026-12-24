//! 06: every parameter of a network, the derived values, the constraint checks, PARAMS_HASH, the
//! first block and CHAIN_ID. Mirrors `chain3/goose3/params.py`.
//!
//! The one-time state change of a version (01 §9, `STATE_CHANGES` in Python) has its place here
//! ([`STATE_CHANGES`], [`Params::state_change_at`]); no version defines one today.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use crate::bigint::U512;
use crate::codec::{HEADER_CLASSIC, HEADER_XMRIG};
use crate::crypto;
use crate::errors::{InvariantError, ParamError};
use crate::hash::{address_of, h, is_reserved, sha3, Addr, Hash, BURN, KINDS};
use crate::state::{state_root, Pk, SciState, State};

pub const POW_RANDOMX: u64 = 1;
pub const POW_TEST: u64 = 2;

/// 06 §1 and 08 §3.3: every oracle set, the launch set and each one the admin key names later, is
/// exactly `ORACLE_COUNT` keys of which `ORACLE_SET_K` must sign a snapshot. Fixed in the rules: the
/// admin key chooses the three keys, never how many there are or how many must sign.
pub const ORACLE_SET_K: u8 = 2;
pub const ORACLE_COUNT: usize = 3;

/// 06 §1 policy constant that a constraint refers to (one day of 30-second blocks). Not hashed.
pub const REORG_LIMIT: u64 = 2_880;

/// The public wallet secret of 06 §1 (31 zero bytes, then 0x01): the test admin key.
pub const TEST_SECRET: [u8; 32] = {
    let mut s = [0u8; 32];
    s[31] = 1;
    s
};
/// The three public oracle secrets: 31 zero bytes, then 0x02, 0x03 and 0x04.
pub const ORACLE_SECRETS: [[u8; 32]; 3] = {
    let mut s = [[0u8; 32]; 3];
    s[0][31] = 2;
    s[1][31] = 3;
    s[2][31] = 4;
    s
};
/// The public dev wallet secret: 24 zero bytes, then "goosedev".
pub const DEV_SECRET: [u8; 32] = *b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0goosedev";

/// 01 §9: a version's one-time change to the state, a function from S to S'.
pub type StateChange = fn(&State) -> State;

/// 01 §9: the one-time changes to the state, as pairs (version, change). A version that defines one
/// adds it here. Like VERSION_SCHEDULE it is not hashed (06 §3). No version defines one: the list
/// is empty on every goosecoin-3 network.
pub const STATE_CHANGES: &[(u64, StateChange)] = &[];

pub const NETWORKS: [&str; 6] = [
    "goosecoin-3",
    "goosecoin-3-test",
    "goosecoin-3-rehearsal",
    "goosecoin-3-xmrig",
    "goosecoin-main",
    "goosecoin-main-rehearsal",
];

/// The main chain (06 §1): fresh balances at height 0, its own launch keys, and the four values that
/// differ from goosecoin-3 ([`MAIN_DAY_BLOCKS`], [`MAIN_WINDOW_DAYS`], [`MAIN_MIN_ACCOUNTS`], [`MAIN_DEV_SHARE`]).
pub const MAIN_NET: &str = "goosecoin-main";
/// The main chain's rehearsal network (06 §1): goosecoin-main's values with the public test keys.
pub const MAIN_REHEARSAL_NET: &str = "goosecoin-main-rehearsal";
/// goosecoin-main's payout day: 2,880 blocks, one day of 30-second blocks (the maintainer, 2026-12-05).
pub const MAIN_DAY_BLOCKS: u64 = 2_880;
/// goosecoin-main's science credit window: 7 payout days (the maintainer, 2026-12-05; ISSUES O2).
pub const MAIN_WINDOW_DAYS: u64 = 7;
/// goosecoin-main's fewest science accounts for a payout (the maintainer, 2026-12-07: lowered from 25 to 3).
pub const MAIN_MIN_ACCOUNTS: u64 = 3;
/// goosecoin-main's DEV_SHARE: 0, no dev share (the maintainer, 2026-12-08). Every goosecoin-3 network has 1.
pub const MAIN_DEV_SHARE: u64 = 0;
/// goosecoin-main's ASERT_HALF_LIFE (04 §2; issue 29, the maintainer 2026-12-08): 3,600 seconds. Every goosecoin-3
/// network has 0 (the 60-block average rule for every block).
pub const MAIN_ASERT_HALF_LIFE: u64 = 3_600;
/// goosecoin-main-rehearsal's built-in GENESIS_TIME; a rehearsal may start with its own (`--genesis-time`).
pub const MAIN_REHEARSAL_GENESIS_TIME: u64 = 1_800_000_000;
/// goosecoin-main-rehearsal only (06 §1; the maintainer, 2026-12-08 "short rehearsal, launch tonight"):
/// goosecoin-main's payout day and vault at 1/12 the length, so one rehearsal sees a payout day and a vault hold and
/// drip in about 3 hours.
/// A 2-hour payout day. goosecoin-main keeps [`MAIN_DAY_BLOCKS`].
pub const MAIN_REHEARSAL_DAY_BLOCKS: u64 = 240;
/// goosecoin-main-rehearsal's vault hold: 1 hour (goosecoin-main: 1,440, 12 hours).
pub const MAIN_REHEARSAL_HOLD_BLOCKS: u64 = 120;
/// goosecoin-main-rehearsal's vault drip: 2 hours (goosecoin-main: 2,880, 24 hours).
pub const MAIN_REHEARSAL_VAULT_DRIP_BLOCKS: u64 = 240;

/// Whether `net_id` has goosecoin-main's values (goosecoin-main and its rehearsal network).
pub fn has_main_values(net_id: &str) -> bool {
    net_id == MAIN_NET || net_id == MAIN_REHEARSAL_NET
}

/// goosecoin-3-xmrig's GENESIS_TIME (06 §1), built in like the rehearsal's: 2026-12-07 00:00:00 UTC.
pub const XMRIG_GENESIS_TIME: u64 = 1_796_601_600;

/// goosecoin-3's admin key (06 §1, set at launch), from [`crate::launch`].
pub fn launch_admin_pk() -> Vec<u8> {
    crate::codec::from_hex(crate::launch::ADMIN_PK_HEX).expect("launch.rs holds hex")
}

/// goosecoin-3's dev wallet (06 §1, set at launch), from [`crate::launch`].
pub fn launch_dev_addr() -> Addr {
    crate::codec::from_hex(crate::launch::DEV_ADDR_HEX).expect("launch.rs holds hex").try_into().expect("32 bytes")
}

/// goosecoin-3's launch oracle set (06 §1, set at launch), in ascending byte order.
pub fn launch_oracle_keys() -> Vec<Vec<u8>> {
    crate::launch::ORACLE_KEYS_HEX.iter().map(|k| crate::codec::from_hex(k).expect("launch.rs holds hex")).collect()
}

/// goosecoin-main's admin key (06 §1), from [`crate::launch_main`].
pub fn main_admin_pk() -> Vec<u8> {
    crate::codec::from_hex(crate::launch_main::ADMIN_PK_HEX).expect("launch_main.rs holds hex")
}

/// goosecoin-main's dev wallet (06 §1), from [`crate::launch_main`].
pub fn main_dev_addr() -> Addr {
    crate::codec::from_hex(crate::launch_main::DEV_ADDR_HEX)
        .expect("launch_main.rs holds hex")
        .try_into()
        .expect("32 bytes")
}

/// goosecoin-main's launch oracle set (06 §1), in ascending byte order.
pub fn main_oracle_keys() -> Vec<Vec<u8>> {
    crate::launch_main::ORACLE_KEYS_HEX
        .iter()
        .map(|k| crate::codec::from_hex(k).expect("launch_main.rs holds hex"))
        .collect()
}

/// Whether any of the three key roles of `v` (ADMIN_PK, DEV_ADDR, ORACLE_KEYS) holds one of `pks` or,
/// for DEV_ADDR, the address of one of them.
fn uses_any(v: &Values, pks: &[Vec<u8>], addrs: &[Addr]) -> bool {
    pks.contains(&v.admin_pk)
        || addrs.iter().any(|a| a[..] == v.dev_addr[..])
        || v.oracle_keys.iter().any(|k| pks.contains(k))
}

/// goosecoin-3's launch keys (its admin key, dev key address and three oracle keys) as keys and
/// addresses. goosecoin-main refuses all of them, so no key of the test chain is reused on the main chain.
fn goosecoin_3_launch_keys_and_addresses() -> (Vec<Vec<u8>>, Vec<Addr>) {
    let mut pks = vec![launch_admin_pk()];
    pks.extend(launch_oracle_keys());
    let mut addrs: Vec<Addr> = pks.iter().map(|k| address_of(k)).collect();
    addrs.push(launch_dev_addr());
    (pks, addrs)
}

pub fn public_test_pk() -> &'static [u8] {
    static K: OnceLock<Vec<u8>> = OnceLock::new();
    K.get_or_init(|| crypto::wallet_keys(&TEST_SECRET).0)
}

pub fn public_dev_address() -> Addr {
    static A: OnceLock<Addr> = OnceLock::new();
    *A.get_or_init(|| address_of(&crypto::wallet_keys(&DEV_SECRET).0))
}

/// The public keys of the three public oracle secrets, in ascending byte order.
pub fn public_oracle_pks() -> &'static [Vec<u8>] {
    static K: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    K.get_or_init(|| {
        let mut v: Vec<Vec<u8>> = ORACLE_SECRETS.iter().map(|s| crypto::wallet_keys(s).0).collect();
        v.sort();
        v
    })
}

/// The five public test keys of 06 §1 (the test admin key, the dev key and the three oracle keys)
/// and their addresses. goosecoin-3 refuses every one of them in every role.
pub fn public_test_keys_and_addresses() -> &'static (Vec<Vec<u8>>, Vec<Addr>) {
    static K: OnceLock<(Vec<Vec<u8>>, Vec<Addr>)> = OnceLock::new();
    K.get_or_init(|| {
        let mut pks = vec![public_test_pk().to_vec(), crypto::wallet_keys(&DEV_SECRET).0];
        pks.extend(public_oracle_pks().iter().cloned());
        let addrs = pks.iter().map(|k| address_of(k)).collect();
        (pks, addrs)
    })
}

/// The values of 06 §1 for one network, before any check.
#[derive(Clone, Debug)]
pub struct Values {
    pub net_id: String,
    pub coin: u64,
    pub max_supply: u64,
    pub emission_k: u64,
    pub block_time: u64,
    pub retarget_window: u64,
    pub day_blocks: u64,
    pub window_days: u64,
    pub min_accounts: u64,
    pub cap_milli_per_sec: u64,
    pub floor_milli: u64,
    pub hold_blocks: u64,
    pub vault_drip_blocks: u64,
    pub min_fee: u64,
    pub max_txs: u64,
    pub max_split: u64,
    pub max_new_members: u64,
    pub max_body_bytes: u64,
    pub max_weight: u64,
    pub epoch_blocks: u64,
    pub sci_team: u64,
    pub max_snap_entries: u64,
    pub max_snap_confirms: u64,
    pub max_oracles: u64,
    pub oracle_delay_blocks: u64,
    pub rebind_blocks: u64,
    pub snap_age_blocks: u64,
    pub spread_days: u64,
    pub pow_algo: u64,
    /// 01 §5, 06 §1: 1 (the 194-byte header) or 2 (the 190-byte XMRig layout and little-endian work check).
    /// Kept wide so that a value out of range is refused by a constraint. Hashed (06 §3) only when it is 2.
    pub header_format: u64,
    /// 03 §3.1, §4.1, 06 §1: 1, the dev wallet takes 1% of each block reward and 30% of each fee (every
    /// goosecoin-3 network); 0, no dev share (goosecoin-main, the maintainer 2026-12-08): the reward is split 20%
    /// miners, 30% goose pool, the rest to the science vault, and a fee 70% goose pool, 30% burned. Kept wide so
    /// that a value out of range is refused by a constraint. Hashed (06 §3) only when it is 0.
    pub dev_share: u64,
    /// 04 §2, 06 §1 (issue 29): 0, the 60-block average rule for every block (every goosecoin-3 network);
    /// otherwise the half-life in seconds of the ASERT rule that takes over after block `2 + 4 * RETARGET_WINDOW`
    /// (goosecoin-main and its rehearsal: 3,600). Hashed (06 §3) only when it is not 0.
    pub asert_half_life: u64,
    /// Kept wide so that a value over 256 bits is refused by a constraint, not by a parser.
    pub start_target: U512,
    pub pow_limit: U512,
    pub version_schedule: Vec<(u64, u64)>,
    pub admin_pk: Vec<u8>,
    pub dev_addr: Vec<u8>,
    pub genesis_time: u64,
    pub genesis_height: u64,
    pub oracle_k: u64,
    pub oracle_keys: Vec<Vec<u8>>,
    /// 08a §2: the science projects (id, team) in priority order. Kept wide so that a value out of
    /// range is refused by a constraint, not by a parser.
    pub sci_projects: Vec<(u64, u64)>,
    /// 06 §1, §3 (issue 28): 32 bytes nobody knew before launch day, set at launch (the hash of a named Bitcoin
    /// block). All zero means none: every goosecoin-3 network and goosecoin-main-rehearsal. goosecoin-main needs
    /// one. Hashed only when it is not all zero, so it is in the first block and so in `CHAIN_ID` and every block
    /// after: no block of goosecoin-main can be mined before the value is known. Kept wide so that a value of
    /// another length is refused by a constraint, not by a parser.
    pub launch_seed: Vec<u8>,
}

/// The 27 numbers hashed into PARAMS_HASH, in the order of 06 §3.
pub const HASHED_U64: [&str; 27] = [
    "COIN",
    "MAX_SUPPLY",
    "EMISSION_K",
    "BLOCK_TIME",
    "RETARGET_WINDOW",
    "DAY_BLOCKS",
    "WINDOW_DAYS",
    "MIN_ACCOUNTS",
    "CAP_MILLI_PER_SEC",
    "FLOOR_MILLI",
    "HOLD_BLOCKS",
    "VAULT_DRIP_BLOCKS",
    "MIN_FEE",
    "MAX_TXS",
    "MAX_SPLIT",
    "MAX_NEW_MEMBERS",
    "MAX_BODY_BYTES",
    "MAX_WEIGHT",
    "EPOCH_BLOCKS",
    "SCI_TEAM",
    "MAX_SNAP_ENTRIES",
    "MAX_SNAP_CONFIRMS",
    "MAX_ORACLES",
    "ORACLE_DELAY_BLOCKS",
    "REBIND_BLOCKS",
    "SNAP_AGE_BLOCKS",
    "SPREAD_DAYS",
];

impl Values {
    /// A number of 06 §1 by its name in the rulebook (the names of `HASHED_U64`, `POW_ALGO`, `HEADER_FORMAT` and
    /// `DEV_SHARE`).
    pub fn get(&self, name: &str) -> Option<u64> {
        Some(match name {
            "COIN" => self.coin,
            "MAX_SUPPLY" => self.max_supply,
            "EMISSION_K" => self.emission_k,
            "BLOCK_TIME" => self.block_time,
            "RETARGET_WINDOW" => self.retarget_window,
            "DAY_BLOCKS" => self.day_blocks,
            "WINDOW_DAYS" => self.window_days,
            "MIN_ACCOUNTS" => self.min_accounts,
            "CAP_MILLI_PER_SEC" => self.cap_milli_per_sec,
            "FLOOR_MILLI" => self.floor_milli,
            "HOLD_BLOCKS" => self.hold_blocks,
            "VAULT_DRIP_BLOCKS" => self.vault_drip_blocks,
            "MIN_FEE" => self.min_fee,
            "MAX_TXS" => self.max_txs,
            "MAX_SPLIT" => self.max_split,
            "MAX_NEW_MEMBERS" => self.max_new_members,
            "MAX_BODY_BYTES" => self.max_body_bytes,
            "MAX_WEIGHT" => self.max_weight,
            "EPOCH_BLOCKS" => self.epoch_blocks,
            "SCI_TEAM" => self.sci_team,
            "MAX_SNAP_ENTRIES" => self.max_snap_entries,
            "MAX_SNAP_CONFIRMS" => self.max_snap_confirms,
            "MAX_ORACLES" => self.max_oracles,
            "ORACLE_DELAY_BLOCKS" => self.oracle_delay_blocks,
            "REBIND_BLOCKS" => self.rebind_blocks,
            "SNAP_AGE_BLOCKS" => self.snap_age_blocks,
            "SPREAD_DAYS" => self.spread_days,
            "POW_ALGO" => self.pow_algo,
            "HEADER_FORMAT" => self.header_format,
            "DEV_SHARE" => self.dev_share,
            "ASERT_HALF_LIFE" => self.asert_half_life,
            _ => return None,
        })
    }

    pub fn set(&mut self, name: &str, v: u64) -> bool {
        let slot = match name {
            "COIN" => &mut self.coin,
            "MAX_SUPPLY" => &mut self.max_supply,
            "EMISSION_K" => &mut self.emission_k,
            "BLOCK_TIME" => &mut self.block_time,
            "RETARGET_WINDOW" => &mut self.retarget_window,
            "DAY_BLOCKS" => &mut self.day_blocks,
            "WINDOW_DAYS" => &mut self.window_days,
            "MIN_ACCOUNTS" => &mut self.min_accounts,
            "CAP_MILLI_PER_SEC" => &mut self.cap_milli_per_sec,
            "FLOOR_MILLI" => &mut self.floor_milli,
            "HOLD_BLOCKS" => &mut self.hold_blocks,
            "VAULT_DRIP_BLOCKS" => &mut self.vault_drip_blocks,
            "MIN_FEE" => &mut self.min_fee,
            "MAX_TXS" => &mut self.max_txs,
            "MAX_SPLIT" => &mut self.max_split,
            "MAX_NEW_MEMBERS" => &mut self.max_new_members,
            "MAX_BODY_BYTES" => &mut self.max_body_bytes,
            "MAX_WEIGHT" => &mut self.max_weight,
            "EPOCH_BLOCKS" => &mut self.epoch_blocks,
            "SCI_TEAM" => &mut self.sci_team,
            "MAX_SNAP_ENTRIES" => &mut self.max_snap_entries,
            "MAX_SNAP_CONFIRMS" => &mut self.max_snap_confirms,
            "MAX_ORACLES" => &mut self.max_oracles,
            "ORACLE_DELAY_BLOCKS" => &mut self.oracle_delay_blocks,
            "REBIND_BLOCKS" => &mut self.rebind_blocks,
            "SNAP_AGE_BLOCKS" => &mut self.snap_age_blocks,
            "SPREAD_DAYS" => &mut self.spread_days,
            "POW_ALGO" => &mut self.pow_algo,
            "HEADER_FORMAT" => &mut self.header_format,
            "DEV_SHARE" => &mut self.dev_share,
            "ASERT_HALF_LIFE" => &mut self.asert_half_life,
            _ => return false,
        };
        *slot = v;
        // 08a §2: the team of the first project is SCI_TEAM
        if name == "SCI_TEAM" {
            if let Some(r) = self.sci_projects.first_mut() {
                r.1 = v;
            }
        }
        true
    }

    /// The common values of 06 §1 (the maintainer, 2026-12-02: 10,000,000 GOOSE, 30-second blocks, 3-year half-life,
    /// fee 0.01 GOOSE, 48-hour credit window; 2026-12-04: 12-hour hold and 24 hours of drip) for `net_id`, with the
    /// test keys where the network uses them. goosecoin-3 has its launch keys built in (ADMIN_PK,
    /// DEV_ADDR, ORACLE_KEYS from [`crate::launch`]); its GENESIS_TIME is 0 until the launch pin, and
    /// `Params::new` refuses goosecoin-3 at time 0. [`Values::launch`] sets all four (tests).
    pub fn network(net_id: &str) -> Result<Values, ParamError> {
        if !NETWORKS.contains(&net_id) {
            return Err(ParamError(format!("unknown network {net_id}")));
        }
        let max = U512::pow2(256).sub(&U512::from_u64(1));
        let test = net_id == "goosecoin-3-test";
        let launch = net_id == "goosecoin-3";
        let xmrig = net_id == "goosecoin-3-xmrig";
        let main = net_id == MAIN_NET;
        // 06 §1: goosecoin-main and its rehearsal network differ from goosecoin-3 in four values only
        let main_values = has_main_values(net_id);
        // 06 §1 (the maintainer, 2026-12-08): the rehearsal network alone has a short payout day and vault
        let rehearsal = net_id == MAIN_REHEARSAL_NET;
        Ok(Values {
            net_id: net_id.to_string(),
            coin: 100_000_000,
            max_supply: 1_000_000_000_000_000,
            emission_k: 4_549_684,
            block_time: 30,
            retarget_window: 60,
            day_blocks: if rehearsal {
                MAIN_REHEARSAL_DAY_BLOCKS
            } else if main_values {
                MAIN_DAY_BLOCKS
            } else {
                120
            },
            window_days: if main_values { MAIN_WINDOW_DAYS } else { 48 },
            min_accounts: if main_values { MAIN_MIN_ACCOUNTS } else { 1 },
            cap_milli_per_sec: 40_000,
            floor_milli: 1_000,
            hold_blocks: if rehearsal { MAIN_REHEARSAL_HOLD_BLOCKS } else { 1_440 },
            vault_drip_blocks: if rehearsal { MAIN_REHEARSAL_VAULT_DRIP_BLOCKS } else { 2_880 },
            min_fee: 1_000_000,
            max_txs: 80,
            max_split: 1_024,
            max_new_members: 16,
            max_body_bytes: 524_288,
            max_weight: 1_000_000_000,
            epoch_blocks: 4_096,
            sci_team: 79,
            max_snap_entries: 2_048,
            max_snap_confirms: 2_048,
            max_oracles: 8,
            oracle_delay_blocks: 20_160,
            rebind_blocks: 20_160,
            snap_age_blocks: 240,
            spread_days: 24,
            pow_algo: if test { POW_TEST } else { POW_RANDOMX },
            // 06 §1 (the maintainer, 2026-12-07): only goosecoin-3-xmrig (and a test variant) has the 190-byte header
            header_format: if xmrig { HEADER_XMRIG as u64 } else { HEADER_CLASSIC as u64 },
            // 06 §1 (the maintainer, 2026-12-08): no dev share on the main networks
            dev_share: if main_values { MAIN_DEV_SHARE } else { 1 },
            // 04 §2 (issue 29, the maintainer 2026-12-08): ASERT on the main networks
            asert_half_life: if main_values { MAIN_ASERT_HALF_LIFE } else { 0 },
            // test: half the difficulty of 60-second blocks; otherwise about 2,000 hashes a second for 30 s
            start_target: if test {
                max.divrem_u64(1 << 11).0
            } else {
                max.divrem_u64(60_000).0
            },
            pow_limit: max.divrem_u64(1 << 8).0,
            version_schedule: vec![(0, 1)],
            admin_pk: if launch {
                launch_admin_pk()
            } else if main {
                main_admin_pk()
            } else {
                public_test_pk().to_vec()
            },
            dev_addr: if launch {
                launch_dev_addr().to_vec()
            } else if main {
                main_dev_addr().to_vec()
            } else {
                public_dev_address().to_vec()
            },
            genesis_time: if launch {
                crate::pinned::LAUNCH_GENESIS_TIME
            } else if main {
                crate::pinned::MAIN_GENESIS_TIME
            } else if xmrig {
                XMRIG_GENESIS_TIME
            } else if net_id == MAIN_REHEARSAL_NET {
                MAIN_REHEARSAL_GENESIS_TIME
            } else {
                1_800_000_000
            },
            genesis_height: 0,
            oracle_k: 2,
            oracle_keys: if launch {
                launch_oracle_keys()
            } else if main {
                main_oracle_keys()
            } else {
                public_oracle_pks().to_vec()
            },
            // 08a §2: every built-in network launches with Kessler@Home alone (the maintainer, 2026-12-03:
            // Asteroids@home comes after launch, as a rule change at a block height).
            sci_projects: vec![(1, 79)],
            // 06 §1 (issue 28): only goosecoin-main has one, set with the launch pin
            launch_seed: if main {
                crate::codec::from_hex(crate::pinned::MAIN_LAUNCH_SEED).expect("MAIN_LAUNCH_SEED is hex")
            } else {
                vec![0; 32]
            },
        })
    }

    /// goosecoin-3's values "set at launch" (06 §1): the launch keys are made by the maintainer on their own machine.
    pub fn launch(
        admin_pk: Vec<u8>,
        dev_addr: Addr,
        genesis_time: u64,
        oracle_keys: Vec<Vec<u8>>,
    ) -> Result<Values, ParamError> {
        let mut v = Values::network("goosecoin-3")?;
        v.admin_pk = admin_pk;
        v.dev_addr = dev_addr.to_vec();
        v.genesis_time = genesis_time;
        v.oracle_keys = oracle_keys;
        Ok(v)
    }
}

/// The checked parameters of one network, with everything derived from them.
#[derive(Clone)]
pub struct Params {
    pub net_id: String,
    /// SHA3-256 of the NET_ID: which network a remembered hash was made for.
    pub net_fp: Hash,
    pub coin: u64,
    pub max_supply: u64,
    pub emission_k: u64,
    pub block_time: u64,
    pub retarget_window: u64,
    pub day_blocks: u64,
    pub window_days: u64,
    pub min_accounts: u64,
    pub cap_milli_per_sec: u64,
    pub floor_milli: u64,
    pub hold_blocks: u64,
    pub vault_drip_blocks: u64,
    pub min_fee: u64,
    pub max_txs: u64,
    pub max_split: u64,
    pub max_new_members: u64,
    pub max_body_bytes: u64,
    pub max_weight: u64,
    pub epoch_blocks: u64,
    pub sci_team: u64,
    pub max_snap_entries: u64,
    pub max_snap_confirms: u64,
    pub max_oracles: u64,
    pub oracle_delay_blocks: u64,
    pub rebind_blocks: u64,
    pub snap_age_blocks: u64,
    pub spread_days: u64,
    pub pow_algo: u64,
    /// 01 §5: 1 or 2 (a checked [`Values::header_format`]).
    pub header_format: u8,
    /// 03 §3.1, §4.1: whether the dev wallet takes its share (a checked [`Values::dev_share`]).
    pub dev_share: bool,
    /// 04 §2: 0, the average rule; otherwise the ASERT half-life in seconds (a checked [`Values::asert_half_life`]).
    pub asert_half_life: u64,
    pub start_target: [u8; 32],
    pub pow_limit: [u8; 32],
    pub version_schedule: Vec<(u64, u64)>,
    pub admin_pk: Vec<u8>,
    pub dev_addr: Addr,
    pub genesis_time: u64,
    pub genesis_height: u64,
    pub oracle_k: u8,
    pub oracle_keys: Vec<Pk>,
    /// 08a §2: (id, team) in priority order; the first row is (1, SCI_TEAM).
    pub sci_projects: Vec<(u8, u32)>,
    /// 05 §5: a first state given to a test or rehearsal network (None: the empty first state).
    pub first_state: Option<Arc<State>>,
    /// 01 §9: the one-time changes to the state, [`STATE_CHANGES`] unless a test gives others
    /// ([`Params::with_state_changes`]). Not hashed.
    pub state_changes: Vec<(u64, StateChange)>,
    pub ctx_tx: Vec<u8>,
    pub ctx_admin: Vec<u8>,
    pub ctx_snap: Vec<u8>,
    pub ctx_bind: Vec<u8>,
    pub ctx_agree: Vec<u8>,
    pub ctx_keep: Vec<u8>,
    pub params_hash: Hash,
    pub values: Values,
    genesis: Arc<OnceLock<(State, Hash, Vec<u8>, Hash)>>,
}

fn need(cond: bool, msg: &str) -> Result<(), ParamError> {
    if cond {
        Ok(())
    } else {
        Err(ParamError(msg.to_string()))
    }
}

/// 06 §1 'Constraints', item for item and in the order written there. A node MUST refuse to start
/// with parameters that break any of them.
pub fn check_constraints(v: &Values, has_first_state: bool) -> Result<(), ParamError> {
    // Every number in the table except the two targets fits in 64 bits: true of a u64.
    for name in [
        "HOLD_BLOCKS",
        "DAY_BLOCKS",
        "WINDOW_DAYS",
        "VAULT_DRIP_BLOCKS",
        "EMISSION_K",
        "RETARGET_WINDOW",
        "EPOCH_BLOCKS",
        "MIN_ACCOUNTS",
        "FLOOR_MILLI",
        "BLOCK_TIME",
        "COIN",
        "MAX_SUPPLY",
        "SCI_TEAM",
        "ORACLE_DELAY_BLOCKS",
        "REBIND_BLOCKS",
        "SNAP_AGE_BLOCKS",
    ] {
        need(v.get(name).unwrap() >= 1, &format!("{name} must be at least 1"))?;
    }
    need(
        (1..=254).contains(&v.spread_days),
        "SPREAD_DAYS must be between 1 and 254",
    )?;
    need(v.max_supply <= 1 << 56, "MAX_SUPPLY must be at most 2^56")?;
    need(v.day_blocks <= 1 << 20, "DAY_BLOCKS must be at most 2^20")?;
    for name in [
        "HOLD_BLOCKS",
        "WINDOW_DAYS",
        "VAULT_DRIP_BLOCKS",
        "RETARGET_WINDOW",
        "EPOCH_BLOCKS",
        "MIN_ACCOUNTS",
        "BLOCK_TIME",
        "CAP_MILLI_PER_SEC",
        "SCI_TEAM",
        "ORACLE_DELAY_BLOCKS",
        "REBIND_BLOCKS",
        "SNAP_AGE_BLOCKS",
    ] {
        need(v.get(name).unwrap() < 1 << 32, &format!("{name} must fit in 32 bits"))?;
    }
    need(v.genesis_height < 1 << 32, "GENESIS_HEIGHT must fit in 32 bits")?;
    // Both factors fit in 32 bits and 20 bits here, so the product cannot overflow u128.
    let window_blocks = v.day_blocks as u128 * v.window_days as u128;
    need(window_blocks < 1 << 32, "WINDOW_BLOCKS must fit in 32 bits")?;
    let cap_milli = v.cap_milli_per_sec as u128 * v.block_time as u128 * window_blocks;
    need(cap_milli < (1u128 << 63), "CAP_MILLI must be at most 2^63 - 1")?;
    let max = U512::pow2(256).sub(&U512::from_u64(1));
    need(
        U512::from_u64(1) <= v.start_target && v.start_target <= v.pow_limit && v.pow_limit <= max,
        "need 1 <= START_TARGET <= POW_LIMIT <= MAX",
    )?;
    need(
        v.floor_milli as u128 <= cap_milli,
        "FLOOR_MILLI must be at most CAP_MILLI",
    )?;
    need(
        v.max_new_members <= v.max_split,
        "MAX_NEW_MEMBERS must be at most MAX_SPLIT",
    )?;
    for name in [
        "MAX_SPLIT",
        "MAX_TXS",
        "MAX_WEIGHT",
        "MAX_SNAP_ENTRIES",
        "MAX_SNAP_CONFIRMS",
    ] {
        need(v.get(name).unwrap() < 1 << 32, &format!("{name} must fit in 32 bits"))?;
    }
    need(
        (ORACLE_COUNT as u64..=8).contains(&v.max_oracles),
        "MAX_ORACLES must be between 3 and 8",
    )?;
    let keys = &v.oracle_keys;
    need(
        keys.len() == ORACLE_COUNT && keys.iter().all(|k| k.len() == 1312),
        "ORACLE_KEYS must hold exactly 3 keys of 1,312 bytes",
    )?;
    need(
        keys.windows(2).all(|w| w[0] < w[1]),
        "ORACLE_KEYS must be in strictly ascending byte order",
    )?;
    need(v.oracle_k == ORACLE_SET_K as u64, "ORACLE_K must be 2")?;
    need(
        v.pow_algo == POW_RANDOMX || v.pow_algo == POW_TEST,
        "POW_ALGO must be 1 or 2",
    )?;
    need(
        !v.net_id.is_empty() && v.net_id.chars().all(|c| ('\u{21}'..='\u{7e}').contains(&c)),
        "NET_ID must not be empty and every byte must be between 0x21 and 0x7E",
    )?;
    need(
        KINDS.iter().all(|k| v.net_id.len() + 1 + k.len() < 256),
        "every hash tag must be shorter than 256 bytes",
    )?;
    need(v.admin_pk.len() == 1312, "ADMIN_PK must be 1,312 bytes")?;
    need(
        v.dev_addr.len() == 32 && !is_reserved(v.dev_addr[..].try_into().unwrap()),
        "DEV_ADDR must be 32 bytes and not a reserved address",
    )?;
    let vs = &v.version_schedule;
    need(
        !vs.is_empty() && vs[0].0 == v.genesis_height,
        "VERSION_SCHEDULE must start at GENESIS_HEIGHT",
    )?;
    for w in vs.windows(2) {
        need(
            w[1].0 > w[0].0 && w[1].1 > w[0].1,
            "VERSION_SCHEDULE must be strictly ascending in both",
        )?;
    }
    need(
        vs.iter().all(|&(_, ver)| ver < 1 << 16),
        "every version in VERSION_SCHEDULE must fit in 16 bits",
    )?;
    // 08a §2
    let sp = &v.sci_projects;
    need(
        (1..=8).contains(&sp.len()),
        "SCI_PROJECTS must hold between 1 and 8 rows",
    )?;
    need(
        sp.iter().all(|&(id, team)| (1..=8).contains(&id) && (1..1 << 32).contains(&team)),
        "every SCI_PROJECTS id must be between 1 and 8 and every team between 1 and 2^32 - 1",
    )?;
    need(
        sp.iter().enumerate().all(|(i, a)| sp[..i].iter().all(|b| b.0 != a.0)),
        "the SCI_PROJECTS ids must be distinct",
    )?;
    need(
        sp[0] == (1, v.sci_team),
        "the first row of SCI_PROJECTS must be (1, SCI_TEAM)",
    )?;
    need(
        REORG_LIMIT < v.epoch_blocks,
        "REORG_LIMIT must be less than EPOCH_BLOCKS (07 §5)",
    )?;
    // 06 §1: HEADER_FORMAT is 1 or 2; goosecoin-3 and goosecoin-3-rehearsal are format 1 and goosecoin-3-xmrig is
    // format 2; a variant of goosecoin-3-test may have either.
    need(
        v.header_format == HEADER_CLASSIC as u64 || v.header_format == HEADER_XMRIG as u64,
        "HEADER_FORMAT must be 1 or 2",
    )?;
    if v.net_id == "goosecoin-3" || v.net_id == "goosecoin-3-rehearsal" || has_main_values(&v.net_id) {
        need(v.header_format == HEADER_CLASSIC as u64, "this network has HEADER_FORMAT 1")?;
    }
    if v.net_id == "goosecoin-3-xmrig" {
        need(v.header_format == HEADER_XMRIG as u64, "goosecoin-3-xmrig has HEADER_FORMAT 2")?;
    }
    // 06 §1: DEV_SHARE is 1 or 0; the goosecoin-3 networks keep the dev share, the main networks have none, a
    // variant of goosecoin-3-test may have either.
    need(v.dev_share <= 1, "DEV_SHARE must be 0 or 1")?;
    if v.net_id == "goosecoin-3" || v.net_id == "goosecoin-3-rehearsal" || v.net_id == "goosecoin-3-xmrig" {
        need(v.dev_share == 1, "this network has DEV_SHARE 1")?;
    }
    if has_main_values(&v.net_id) {
        need(v.dev_share == MAIN_DEV_SHARE, "this network has DEV_SHARE 0 (no dev share)")?;
    }
    // 04 §2, 06 §1 (issue 29): ASERT_HALF_LIFE is 0 (the average rule) or from BLOCK_TIME to 2^32 seconds; 0 on every
    // goosecoin-3 network, 3,600 on the main networks
    need(
        v.asert_half_life == 0 || (v.block_time <= v.asert_half_life && v.asert_half_life <= 1 << 32),
        "ASERT_HALF_LIFE must be 0 or from BLOCK_TIME to 2^32",
    )?;
    if v.net_id == "goosecoin-3" || v.net_id == "goosecoin-3-rehearsal" || v.net_id == "goosecoin-3-xmrig" {
        need(v.asert_half_life == 0, "this network has ASERT_HALF_LIFE 0")?;
    }
    if has_main_values(&v.net_id) {
        need(v.asert_half_life == MAIN_ASERT_HALF_LIFE, "this network has ASERT_HALF_LIFE 3,600")?;
    }
    // 06 §1: LAUNCH_SEED is 32 bytes; all zero (none) on every goosecoin-3 network and on goosecoin-main-rehearsal
    need(v.launch_seed.len() == 32, "LAUNCH_SEED must be 32 bytes")?;
    let no_seed = v.launch_seed.iter().all(|&b| b == 0);
    if ["goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig", MAIN_REHEARSAL_NET].contains(&v.net_id.as_str()) {
        need(no_seed, "this network has no LAUNCH_SEED")?;
    }
    if v.net_id == "goosecoin-3" {
        // A node refuses the public test keys on goosecoin-3, with no option to override: none of
        // the five public keys or their addresses may appear in any role.
        let (pks, addrs) = public_test_keys_and_addresses();
        need(
            !pks.contains(&v.admin_pk)
                && !addrs.iter().any(|a| a[..] == v.dev_addr[..])
                && !v.oracle_keys.iter().any(|k| pks.contains(k)),
            "goosecoin-3 must not use a public test key",
        )?;
        // 05 §5: goosecoin-3 starts with fresh balances, from the empty first state at height 0.
        need(
            v.genesis_height == 0 && !has_first_state,
            "goosecoin-3 starts from the empty first state at height 0 (05 §5)",
        )?;
        // 06 §1: GENESIS_TIME is set at launch; until then the built-in value is 0 and is refused.
        need(v.genesis_time != 0, "goosecoin-3 needs GENESIS_TIME (set at launch)")?;
    }
    if v.net_id == MAIN_NET {
        // 06 §1: goosecoin-main refuses the public test keys and goosecoin-3's launch keys, with no option
        // to override: none of them or their addresses may appear in any role.
        let (pks, addrs) = public_test_keys_and_addresses();
        need(!uses_any(v, pks, addrs), "goosecoin-main must not use a public test key")?;
        let (pks, addrs) = goosecoin_3_launch_keys_and_addresses();
        need(!uses_any(v, &pks, &addrs), "goosecoin-main must not use a launch key of goosecoin-3")?;
        // 05 §5, 09: goosecoin-main starts with fresh balances, from the empty first state at height 0.
        need(
            v.genesis_height == 0 && !has_first_state,
            "goosecoin-main starts from the empty first state at height 0 (05 §5)",
        )?;
        // 06 §1: its four values are fixed in the rules (a value changed on purpose is refused here too)
        need(
            v.day_blocks == MAIN_DAY_BLOCKS
                && v.window_days == MAIN_WINDOW_DAYS
                && v.min_accounts == MAIN_MIN_ACCOUNTS
                && v.dev_share == MAIN_DEV_SHARE,
            "goosecoin-main has DAY_BLOCKS 2,880, WINDOW_DAYS 7, MIN_ACCOUNTS 3 and DEV_SHARE 0",
        )?;
        // 06 §1: GENESIS_TIME is set at launch; until then the built-in value is 0 and is refused.
        need(v.genesis_time != 0, "goosecoin-main needs GENESIS_TIME (set at launch)")?;
        // 06 §1 (issue 28): a value nobody knew before launch day is in the first block, so no block can be
        // mined early; until the launch pin the built-in value is all zero and is refused.
        need(!no_seed, "goosecoin-main needs LAUNCH_SEED (set at launch)")?;
    }
    Ok(())
}

impl Params {
    /// Checks the constraints of 06 §1 and derives the rest. A first state, when given, must pass
    /// the invariants of 03 §5 and, on a rehearsal network, hold the starting science state
    /// (05 §5, 05 §6 item 6): [`Params::with_first_state`].
    pub fn new(v: Values) -> Result<Params, ParamError> {
        Params::build(v, None)
    }

    /// The same parameters with a first state (05 §5). The constraints are checked again.
    pub fn with_first_state(&self, s: State) -> Result<Params, ParamError> {
        let mut p = Params::build(self.values.clone(), Some(Arc::new(s)))?;
        p.state_changes = self.state_changes.clone();
        Ok(p)
    }

    /// The same parameters with other one-time changes to the state (01 §9), as pairs (version,
    /// change). For tests: no goosecoin-3 network defines one ([`STATE_CHANGES`]). The changes are
    /// not hashed, so PARAMS_HASH and CHAIN_ID stay the same.
    pub fn with_state_changes(&self, changes: Vec<(u64, StateChange)>) -> Params {
        let mut p = self.clone();
        p.state_changes = changes;
        p
    }

    fn build(v: Values, first_state: Option<Arc<State>>) -> Result<Params, ParamError> {
        check_constraints(&v, first_state.is_some())?;
        let n = |s: &str| {
            let mut c = v.net_id.as_bytes().to_vec();
            c.extend_from_slice(s.as_bytes());
            c
        };
        let start_target = v.start_target.to_be32().unwrap();
        let pow_limit = v.pow_limit.to_be32().unwrap();
        // 06 §3
        let mut data = Vec::new();
        for name in HASHED_U64 {
            data.extend_from_slice(&v.get(name).unwrap().to_le_bytes());
        }
        data.push(v.pow_algo as u8);
        data.extend_from_slice(&start_target);
        data.extend_from_slice(&pow_limit);
        data.extend_from_slice(&h(&v.net_id, "admin-key", &v.admin_pk));
        data.extend_from_slice(&v.dev_addr);
        // 06 §3: HEADER_FORMAT is hashed only when it is not 1, so no format-1 network's hash changes
        if v.header_format != HEADER_CLASSIC as u64 {
            data.push(v.header_format as u8);
        }
        // 06 §3: DEV_SHARE is hashed only when it is 0, so no goosecoin-3 network's hash changes
        if v.dev_share != 1 {
            data.push(v.dev_share as u8);
        }
        // 06 §3 (issue 28): LAUNCH_SEED is hashed only when it is not all zero, so no other network's hash changes
        if v.launch_seed.iter().any(|&b| b != 0) {
            data.extend_from_slice(&v.launch_seed);
        }
        // 06 §3 (issue 29): ASERT_HALF_LIFE is hashed only when it is not 0, so no goosecoin-3 network's hash changes
        if v.asert_half_life != 0 {
            data.extend_from_slice(b"asert");
            data.extend_from_slice(&v.asert_half_life.to_le_bytes());
        }
        // 08a §2: with more than one project, u8(rows) || per row (u8(id) || u32(team)) at the end
        if v.sci_projects.len() > 1 {
            data.push(v.sci_projects.len() as u8);
            for &(id, team) in &v.sci_projects {
                data.push(id as u8);
                data.extend_from_slice(&(team as u32).to_le_bytes());
            }
        }
        let params_hash = h(&v.net_id, "params", &data);
        Ok(Params {
            net_id: v.net_id.clone(),
            net_fp: sha3(v.net_id.as_bytes()),
            coin: v.coin,
            max_supply: v.max_supply,
            emission_k: v.emission_k,
            block_time: v.block_time,
            retarget_window: v.retarget_window,
            day_blocks: v.day_blocks,
            window_days: v.window_days,
            min_accounts: v.min_accounts,
            cap_milli_per_sec: v.cap_milli_per_sec,
            floor_milli: v.floor_milli,
            hold_blocks: v.hold_blocks,
            vault_drip_blocks: v.vault_drip_blocks,
            min_fee: v.min_fee,
            max_txs: v.max_txs,
            max_split: v.max_split,
            max_new_members: v.max_new_members,
            max_body_bytes: v.max_body_bytes,
            max_weight: v.max_weight,
            epoch_blocks: v.epoch_blocks,
            sci_team: v.sci_team,
            max_snap_entries: v.max_snap_entries,
            max_snap_confirms: v.max_snap_confirms,
            max_oracles: v.max_oracles,
            oracle_delay_blocks: v.oracle_delay_blocks,
            rebind_blocks: v.rebind_blocks,
            snap_age_blocks: v.snap_age_blocks,
            spread_days: v.spread_days,
            pow_algo: v.pow_algo,
            header_format: v.header_format as u8,
            dev_share: v.dev_share == 1,
            asert_half_life: v.asert_half_life,
            start_target,
            pow_limit,
            version_schedule: v.version_schedule.clone(),
            admin_pk: v.admin_pk.clone(),
            dev_addr: v.dev_addr[..].try_into().unwrap(),
            genesis_time: v.genesis_time,
            genesis_height: v.genesis_height,
            oracle_k: v.oracle_k as u8,
            oracle_keys: v.oracle_keys.iter().map(|k| Pk::from(&k[..])).collect(),
            sci_projects: v.sci_projects.iter().map(|&(id, team)| (id as u8, team as u32)).collect(),
            first_state,
            state_changes: STATE_CHANGES.to_vec(),
            ctx_tx: n("/tx"),
            ctx_admin: n("/admin"),
            ctx_snap: n("/snap"),
            ctx_bind: n("/bind"),
            ctx_agree: n("/agree"),
            ctx_keep: n("/keep"),
            params_hash,
            values: v,
            genesis: Arc::new(OnceLock::new()),
        })
    }

    /// 04 §2 (issue 29): the height of the ASERT anchor block, `GENESIS_HEIGHT + 2 + 4 * RETARGET_WINDOW`, on a
    /// network with `ASERT_HALF_LIFE` not 0; None on the others (the average rule for every block).
    pub fn asert_anchor_height(&self) -> Option<u64> {
        (self.asert_half_life != 0).then(|| self.genesis_height + 2 + 4 * self.retarget_window)
    }

    pub fn h(&self, kind: &str, data: &[u8]) -> Hash {
        h(&self.net_id, kind, data)
    }

    /// 08a §6: team(p), the team of project p in SCI_PROJECTS (None: not a project of this network).
    pub fn team_of(&self, project: u8) -> Option<u32> {
        self.sci_projects.iter().find(|r| r.0 == project).map(|r| r.1)
    }

    pub fn window_blocks(&self) -> u64 {
        self.day_blocks * self.window_days
    }

    pub fn cap_milli(&self) -> u64 {
        self.cap_milli_per_sec * self.block_time * self.window_blocks()
    }

    /// 01 §9: the version of the last pair whose height is <= h.
    pub fn version_at(&self, h: u64) -> Option<u64> {
        let mut out = None;
        for &(height, ver) in &self.version_schedule {
            if height <= h {
                out = Some(ver);
            } else {
                break;
            }
        }
        out
    }

    /// 01 §9: the one-time change to apply before the block at height h, or None. It is the change
    /// of the version that block starts: the block's height is the activation height of a schedule
    /// entry (not the first block, which no rule checks). None at every height today.
    pub fn state_change_at(&self, h: u64) -> Option<StateChange> {
        if h <= self.genesis_height {
            return None;
        }
        let v = self.version_at(h);
        if v == self.version_at(h - 1) {
            return None;
        }
        let v = v?;
        self.state_changes.iter().find(|c| c.0 == v).map(|c| c.1)
    }

    /// 01 §9: the state that the block at height h reads, given the state `s` after its parent: S'
    /// when that block is the first of a version with a one-time change, and `s` itself otherwise.
    pub fn state_for_block<'a>(&self, s: &'a State, h: u64) -> Cow<'a, State> {
        match self.state_change_at(h) {
            Some(change) => Cow::Owned(change(s)),
            None => Cow::Borrowed(s),
        }
    }

    /// GENESIS_STATE (05 §5): the first state given, or the empty state with the launch oracle set.
    /// A first state given is checked against the invariants of 03 §5 and 05 §6 item 6 here.
    pub fn genesis_state(&self) -> Result<State, InvariantError> {
        match &self.first_state {
            Some(s) => {
                crate::invariants::check_state(self, s, self.genesis_height, true)?;
                crate::statefile::check_first_state(self, s).map_err(|e| InvariantError(e.to_string()))?;
                Ok((**s).clone())
            }
            None => Ok(State::from_accounts(
                Vec::new(),
                0,
                0,
                SciState::initial(self.oracle_k, self.oracle_keys.clone(), &self.sci_projects),
            )),
        }
    }

    fn genesis(&self) -> &(State, Hash, Vec<u8>, Hash) {
        self.genesis.get_or_init(|| {
            let s = self
                .genesis_state()
                .expect("the first state breaks an invariant of 03 §5");
            let root = state_root(self, &s);
            // 06 §2: the first block's header, in the network's format (01 §5)
            let first = crate::codec::Header {
                version: 1,
                height: self.genesis_height,
                prev: [0; 32],
                time: self.genesis_time,
                target: self.start_target,
                miner: BURN,
                body_root: self.params_hash,
                state_root: root,
                extranonce: 0,
                nonce: 0,
            };
            let hb = first.encode_for(self.header_format).expect("a nonce of 0 is encodable");
            let chain_id = self.h("block", &hb);
            (s, root, hb, chain_id)
        })
    }

    /// The first state (05 §5), checked.
    pub fn first_state(&self) -> State {
        self.genesis().0.clone()
    }

    /// 05 §5: the root of GENESIS_STATE.
    pub fn genesis_state_root(&self) -> Hash {
        self.genesis().1
    }

    /// The header bytes of the first block: 194 in format 1, 190 in format 2.
    pub fn genesis_header(&self) -> Vec<u8> {
        self.genesis().2.clone()
    }

    /// 01 §5: the length of this network's header (194 or 190).
    pub fn header_len(&self) -> usize {
        crate::codec::header_len(self.header_format)
    }

    /// 01 §5: (offset, size) of the nonce in this network's header.
    pub fn nonce_span(&self) -> (usize, usize) {
        crate::codec::nonce_span(self.header_format)
    }

    /// CHAIN_ID = block_id of the first block.
    pub fn chain_id(&self) -> Hash {
        self.genesis().3
    }
}
