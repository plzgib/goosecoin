//! The proxy setting (the maintainer's pick, 12-02): every connection the wallet makes (its node's peers, the
//! pool) goes through it when it is set, and so does the BOINC client it runs (`bundle.rs`; a BOINC
//! the person installed has a proxy setting of its own, which the wallet leaves alone). `socks5://host:port` (names resolved by the proxy, so Tor
//! works) or `http://host:port` (CONNECT).

pub fn set(text: &str) -> Result<(), String> {
    goose_node::net::client::set_proxy(parse(text)?);
    Ok(())
}

/// The settings could not be read, so whether there is a proxy is not known: nothing goes out until the person has
/// looked at them (`Settings::unread`).
pub fn hold(on: bool) {
    goose_node::net::client::set_closed(on);
}

/// Checks the setting without using it (None: no proxy).
pub fn parse(text: &str) -> Result<Option<goose_node::net::client::Proxy>, String> {
    let t = text.trim();
    if t.is_empty() {
        Ok(None)
    } else {
        goose_node::net::client::Proxy::parse(t).map(Some)
    }
}
