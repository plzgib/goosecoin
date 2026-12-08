//! A released wallet that joins goosecoin-3 by itself refuses the test networks unless `--dev-test-net` is given.

use goose_wallet_app::backend::check_net;

#[test]
fn a_wallet_that_joins_goosecoin_3_refuses_the_test_networks_without_the_dev_flag() {
    for other in ["goosecoin-3-test", "goosecoin-3-rehearsal", "anything-else"] {
        let e = check_net("goosecoin-3", other, false).unwrap_err();
        assert!(e.contains("--dev-test-net") && e.contains(other), "{e}");
        assert!(check_net("goosecoin-3", other, true).is_ok(), "{other} on purpose");
    }
    assert!(check_net("goosecoin-3", "goosecoin-3", false).is_ok());
}

#[test]
fn a_program_whose_plain_start_is_not_goosecoin_3_refuses_nothing_here() {
    assert!(check_net("goosecoin-3-test", "goosecoin-3-test", false).is_ok());
    assert!(check_net("goosecoin-3-test", "goosecoin-3-rehearsal", false).is_ok());
    assert!(check_net("goosecoin-3-test", "goosecoin-3", false).is_ok(), "goosecoin-3 itself is refused elsewhere when it is not pinned");
}

#[test]
fn a_wallet_that_joins_goosecoin_main_refuses_every_other_network_without_the_dev_flag() {
    for other in ["goosecoin-3", "goosecoin-3-test", "goosecoin-main-rehearsal"] {
        let e = check_net("goosecoin-main", other, false).unwrap_err();
        assert!(e.contains("goosecoin-main") && e.contains("--dev-test-net") && e.contains(other), "{e}");
        assert!(check_net("goosecoin-main", other, true).is_ok(), "{other} on purpose");
    }
    assert!(check_net("goosecoin-main", "goosecoin-main", false).is_ok());
}

#[test]
fn a_goosecoin_3_wallet_also_refuses_goosecoin_main_without_the_dev_flag() {
    assert!(check_net("goosecoin-3", "goosecoin-main", false).is_err(), "testnet wallets never hop to mainnet");
}

#[test]
fn mainnet_and_testnet_wallets_keep_different_data_folders() {
    use goose_wallet_app::backend::data_folder_name;
    assert_eq!(data_folder_name("goosecoin-main"), "goosecoin");
    assert_eq!(data_folder_name("goosecoin-main-rehearsal"), "goosecoin");
    assert_eq!(data_folder_name("goosecoin-3"), "goosecoin-3");
    assert_eq!(data_folder_name("goosecoin-3-test"), "goosecoin-3");
}
