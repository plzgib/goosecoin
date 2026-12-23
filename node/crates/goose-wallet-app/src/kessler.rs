//! The Kessler@Home account on the wallet's own BOINC client: signing in, making a new account, and joining team 79.
//!
//! What the person types is the Kessler@Home account's email and password. The password is used once, here:
//!
//! - it becomes BOINC's login hash (`md5(password + lower-case email)`, what the BOINC client itself sends to
//!   a project's `lookup_account.php` and `create_account.php`) and is dropped; it is never written to a file, never logged, never put
//!   in a command line and never sent as typed;
//! - the project answers with the account key (its "authenticator"); the key goes to the wallet's own BOINC
//!   client (over its control port, never on a command line) and to the project's own web site (the team join), and nowhere else.
//!   The wallet keeps no copy: BOINC keeps its own, in the client's folder, as it does for any account.
//!
//! The key also reads the account's user ID and name (`am_get_info.php`) and sets the name through the site's own
//! edit form, so that the wallet can put its link code in the name (`account.rs`).
//!
//! Every answer the project gives is turned into fixed words: nothing the server printed is passed on.
//! All traffic goes through the wallet's proxy setting. The wallet makes an account only when the person fills in the form
//! for one and presses the button (issue #104), and changes nothing in one but the user name, where it puts its link code.

use zeroize::Zeroizing;

pub const HOST: &str = "kesslerathome.org";
pub const URL: &str = "https://kesslerathome.org/";
pub const TEAM: u32 = 79;
/// The name team 79 has on Kessler@Home, as the BOINC client reports it.
pub const TEAM_NAME: &str = "GOOSECOIN";
/// The invite code that Kessler@Home shows to everyone on its front page. The form fills it in, and the person can
/// change it there when the project has.
pub const INVITE: &str = "iridiumcosmos";
/// The shortest password Kessler@Home takes (`min_passwd_length` of its `get_project_config.php`).
const PASSWORD_MIN: usize = 6;
/// The most of any page the wallet reads.
const PAGE_MAX: usize = 512 * 1024;

// ------------------------------------------------------------------ the login hash

/// MD5 (RFC 1321). Only BOINC's account protocol needs it: it is not used for anything the wallet protects.
pub fn md5(data: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14,
        20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6,
        10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut m = Zeroizing::new(data.to_vec());
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for chunk in m.chunks(64) {
        let w: Vec<u32> = chunk
            .chunks(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(w[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// What BOINC sends in place of the password: `md5(password + lower-case email)`, in hex.
pub fn passwd_hash(password: &str, email: &str) -> String {
    let mut text = Zeroizing::new(String::with_capacity(password.len() + email.len()));
    text.push_str(password);
    text.push_str(&email.to_ascii_lowercase());
    goose_update::hex(&md5(text.as_bytes()))
}

/// Percent-encoding for a query value (everything but letters, digits and `-._~`).
pub fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ------------------------------------------------------------------ the web

pub struct Page {
    pub status: u16,
    pub body: String,
    /// The `Location` of a redirect.
    pub location: Option<String>,
}

/// kesslerathome.org over HTTPS. A trait so that the tests can stand in for the site.
pub trait Web: Send + Sync {
    /// `cookie`: the value of the `auth` cookie (the account key), for pages that need the person logged in.
    fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String>;
    fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String>;
}

/// The real site, through the wallet's proxy setting. A dropped connection is tried again a few times (the
/// project's server sometimes drops a TLS handshake).
pub struct Site;

impl Site {
    fn request(&self, method: &str, target: &str, cookie: Option<&str>, form: Option<&str>) -> Result<Page, String> {
        let lim = goose_node::net::limits::NetLimits::default();
        let mut cookie_line = String::new();
        if let Some(c) = cookie {
            cookie_line = format!("auth={c}");
        }
        let headers: Vec<(&str, &str)> = if cookie.is_some() {
            vec![("Cookie", &cookie_line)]
        } else {
            vec![]
        };
        let mut last = String::new();
        for pause in [2u64, 4, 8, 0] {
            match goose_node::net::client::fetch_page(
                "https",
                HOST,
                443,
                method,
                target,
                &headers,
                form.map(str::as_bytes),
                PAGE_MAX,
                &lim,
            ) {
                Ok((status, body, location)) => {
                    return Ok(Page {
                        status,
                        body: String::from_utf8_lossy(&body).into_owned(),
                        location,
                    })
                }
                Err(e) => last = e.kind.to_string(),
            }
            if pause > 0 {
                std::thread::sleep(std::time::Duration::from_secs(pause));
            }
        }
        Err(format!("the wallet could not reach Kessler@Home ({last})"))
    }
}

impl Web for Site {
    fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
        self.request("GET", target, cookie, None)
    }
    fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
        self.request("POST", target, Some(cookie), Some(form))
    }
}

// ------------------------------------------------------------------ signing in

/// An account key as BOINC projects give it: 32 hex digits (a full key), or `<user id>_<32 hex>` (a weak one).
pub fn is_key(k: &str) -> bool {
    let hex32 = |s: &str| s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    match k.split_once('_') {
        None => hex32(k),
        Some((id, h)) => !id.is_empty() && id.len() <= 12 && id.bytes().all(|c| c.is_ascii_digit()) && hex32(h),
    }
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find(&format!("</{name}>"))? + i;
    Some(xml[i..j].trim())
}

/// The project's answer to `lookup_account.php`: the account key, or plain words (fixed ones).
pub fn parse_lookup(xml: &str) -> Result<String, String> {
    if let Some(k) = tag(xml, "authenticator") {
        return if is_key(k) {
            Ok(k.to_string())
        } else {
            Err("Kessler@Home sent something the wallet does not understand".into())
        };
    }
    let code: i32 = tag(xml, "error_num").and_then(|c| c.parse().ok()).unwrap_or(0);
    Err(match code {
        -136 => "Kessler@Home has no account with that email.".into(),
        -206 => "Kessler@Home says the password is wrong.".into(),
        -137 => "Kessler@Home does not take that email address.".into(),
        _ => "Kessler@Home did not accept the sign-in.".into(),
    })
}

/// Asks the project for the account key. The password is turned into BOINC's hash first and dropped by the
/// caller; only the hash is used here.
pub fn lookup(web: &dyn Web, email: &str, hash: &str) -> Result<String, String> {
    let target = format!(
        "/lookup_account.php?email_addr={}&passwd_hash={}",
        urlencode(email),
        hash
    );
    let page = web.get(&target, None)?;
    if page.status != 200 {
        return Err("Kessler@Home did not answer the sign-in".into());
    }
    parse_lookup(&page.body)
}

// ------------------------------------------------------------------ a new account (issue #104)

/// What the person typed for a new account, checked before anything is sent (words when it will not do). The site
/// cannot check the password itself: only its hash is sent, so its web form's own rules are applied here.
pub fn new_account_ok(name: &str, email: &str, password: &str, invite: &str) -> Result<(), String> {
    if name.is_empty() || email.is_empty() || password.is_empty() || invite.is_empty() {
        return Err("a user name, an email, a password and the invite code are all needed".into());
    }
    // the wallet's code goes behind the name after the sign-in: a space and the code must still fit
    // (BOINC takes no name that PHP reads as a number: 1.5, -12 and 1e5 too)
    let number = name.bytes().any(|c| c.is_ascii_digit()) && name.parse::<f64>().is_ok();
    if number || !name_ok(name) || name.chars().count() + 1 + OLD_CODE_LEN > NAME_MAX {
        return Err(BAD_NAME.into());
    }
    let at = email.find('@').unwrap_or(0);
    if at == 0 || at + 1 == email.len() || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Kessler@Home does not take that email address.".into());
    }
    if password.len() < PASSWORD_MIN || !password.is_ascii() {
        return Err("Kessler@Home wants a password of 6 characters or more, with no accents or other special letters.".into());
    }
    Ok(())
}

/// The project's answer to `create_account.php`: the new account's key, or plain words (fixed ones).
pub fn parse_create(xml: &str) -> Result<String, String> {
    if tag(xml, "authenticator").is_some() {
        return parse_lookup(xml);
    }
    let code: i32 = tag(xml, "error_num").and_then(|c| c.parse().ok()).unwrap_or(0);
    let said = tag(xml, "error_msg").unwrap_or("");
    Err(match code {
        -137 => "Kessler@Home knows that email already: sign in instead, or use another email.".into(),
        -188 => BAD_NAME.into(),
        -205 => "Kessler@Home does not take that email address.".into(),
        -1 if said.to_ascii_lowercase().contains("invit") => {
            "Kessler@Home does not take that invite code: look for the new one on its front page.".into()
        }
        // switched off for programs, or anything else: the web site is the way
        _ => NOT_MADE.into(),
    })
}

const BAD_NAME: &str = "Kessler@Home does not take that user name: no quotes, < > or &, and not only digits.";
/// Kessler@Home refused, or did not answer as BOINC does: the wallet stops there and points to the web site.
const NOT_MADE: &str = "Kessler@Home did not make the account: sign up on its web site, then sign in here.";

/// Makes an account with BOINC's own call for programs (`create_account.php`), as the BOINC client does. A no is
/// final: nothing else is tried. The caller has turned the password into BOINC's hash and dropped it. Asked twice
/// with the same email and password (a dropped connection), the project gives the key of the account it made the
/// first time, so a retry never makes a second one.
pub fn create_account(web: &dyn Web, name: &str, email: &str, hash: &str, invite: &str) -> Result<String, String> {
    let target = format!(
        "/create_account.php?email_addr={}&passwd_hash={}&user_name={}&invite_code={}",
        urlencode(email),
        hash,
        urlencode(name),
        urlencode(invite)
    );
    let page = web.get(&target, None)?;
    if page.status != 200 {
        return Err(NOT_MADE.into());
    }
    parse_create(&page.body)
}

// ------------------------------------------------------------------ team 79

/// Whether this page (the account's home page) links to team 79.
fn names_team(page: &str) -> bool {
    let needle = format!("team_display.php?teamid={TEAM}");
    page.match_indices(&needle)
        .any(|(i, _)| !page.as_bytes().get(i + needle.len()).is_some_and(u8::is_ascii_digit))
}

/// Whether text names `teamid=79` and no longer number.
fn is_team(s: &str) -> bool {
    let needle = format!("teamid={TEAM}");
    s.match_indices(&needle).any(|(i, _)| !s.as_bytes().get(i + needle.len()).is_some_and(u8::is_ascii_digit))
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// The first `href="...team_join..."` of a page.
fn join_link(page: &str) -> Option<String> {
    let mut rest = page;
    while let Some(i) = rest.find("href=\"") {
        rest = &rest[i + 6..];
        let j = rest.find('"')?;
        if rest[..j].contains("team_join") && is_team(&unescape(&rest[..j])) {
            return Some(unescape(&rest[..j]));
        }
    }
    None
}

/// A `<form>` whose action names team_join: (action, "name=value&..." of its inputs that have a name and a value).
fn join_form(page: &str) -> Option<(String, String)> {
    let low = page.to_ascii_lowercase(); // ASCII only: the offsets are the page's own
    let mut at = 0;
    while let Some(i) = low[at..].find("<form") {
        let start = at + i;
        let end = low[start..].find("</form>").map(|e| start + e)?;
        let (form, fl) = (&page[start..end], &low[start..end]);
        if let Some(action) = attr(form, "action").filter(|a| a.contains("team_join")) {
            let (mut fields, mut off) = (vec![], 0);
            while let Some(k) = fl[off..].find("<input") {
                let s = off + k;
                let e = fl[s..].find('>').map(|e| s + e).unwrap_or(fl.len());
                if let (Some(n), Some(v)) = (attr(&form[s..e], "name"), attr(&form[s..e], "value")) {
                    fields.push(format!("{}={}", urlencode(&unescape(&n)), urlencode(&unescape(&v))));
                }
                off = e;
            }
            // only the form that joins team 79 (a team's own text can hold links and forms of its own)
            let form_says = format!("&{}&{}&", fields.join("&"), unescape(&action).replace('?', "&"));
            if !is_team(&form_says) {
                at = end;
                continue;
            }
            return Some((unescape(&action), fields.join("&")));
        }
        at = end;
    }
    None
}

/// The value of `name="..."` (or `'...'`) inside one tag's text.
fn attr(tag_text: &str, name: &str) -> Option<String> {
    let low = tag_text.to_ascii_lowercase();
    let key = format!("{name}=");
    let mut from = 0;
    while let Some(i) = low[from..].find(&key) {
        let p = from + i;
        let boundary = p == 0 || !low.as_bytes()[p - 1].is_ascii_alphanumeric() && low.as_bytes()[p - 1] != b'-';
        if boundary {
            let q = tag_text[p + key.len()..].chars().next()?;
            if q == '"' || q == '\'' {
                let body = &tag_text[p + key.len() + 1..];
                return body.find(q).map(|j| body[..j].to_string());
            }
        }
        from = p + key.len();
    }
    None
}

/// A target on the project's own site, from a link or form action the site gave (never another host).
fn local_target(link: &str) -> Option<String> {
    let l = link.trim();
    if l.contains(['\r', '\n', ' ']) {
        return None;
    }
    if let Some(rest) = l.strip_prefix(URL) {
        return Some(format!("/{rest}"));
    }
    if l.starts_with("http://") || l.starts_with("https://") || l.starts_with("//") {
        return None;
    }
    Some(if l.starts_with('/') {
        l.to_string()
    } else {
        format!("/{l}")
    })
}

/// Joins team 79 the way the web site's "Join this team" button does, logged in with the account key as the
/// site's own cookie. Ok when the account's page shows the team afterwards.
pub fn join_team(web: &dyn Web, key: &str) -> Result<(), String> {
    if !is_key(key) {
        return Err("no account key".into());
    }
    let sorry =
        "Kessler@Home did not let the wallet join the team: join it on the web site (Science, Kessler@Home team page)";
    let on_team = |w: &dyn Web| -> Result<bool, String> { Ok(names_team(&w.get("/home.php", Some(key))?.body)) };
    if on_team(web)? {
        return Ok(());
    }
    let page = web.get(&format!("/team_display.php?teamid={TEAM}"), Some(key))?;
    let link = join_link(&page.body).and_then(|l| local_target(&l)).ok_or(sorry)?;
    let confirm = web.get(&link, Some(key))?;
    if let Some((action, form)) = join_form(&confirm.body) {
        let target = local_target(&action).ok_or(sorry)?;
        web.post(&target, key, &form)?;
    }
    if on_team(web)? {
        Ok(())
    } else {
        Err(sorry.into())
    }
}

// ------------------------------------------------------------------ the account's ID and name

/// The longest Kessler name the wallet writes (BOINC keeps names in a 254-character field).
pub const NAME_MAX: usize = 254;

/// What `am_get_info.php` says about an account: its user ID, and its name exactly as the project keeps it.
#[derive(Debug, PartialEq)]
pub struct Info {
    pub id: u32,
    pub name: String,
}

/// PHP's `urlencode` undone: `+` is a space, `%XX` a byte. None for broken text.
fn url_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let h = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// The project's answer to `am_get_info.php`, in fixed words when it is not one.
pub fn parse_info(xml: &str) -> Result<Info, String> {
    if xml.contains("<success/>") {
        let id = tag(xml, "id").and_then(|i| i.parse::<u32>().ok()).filter(|&i| i >= 1);
        let name = tag(xml, "name").and_then(url_decode).filter(|n| !n.trim().is_empty());
        return match (id, name) {
            (Some(id), Some(name)) => Ok(Info { id, name }),
            _ => Err("Kessler@Home sent something the wallet does not understand".into()),
        };
    }
    let code: i32 = tag(xml, "error_num").and_then(|c| c.parse().ok()).unwrap_or(0);
    Err(match code {
        -136 => "Kessler@Home no longer knows this sign-in: sign in to Kessler@Home again".into(),
        _ => "Kessler@Home did not say which account this is".into(),
    })
}

/// The account's user ID and name, asked of the project with the account key (BOINC's account-manager call).
pub fn account_info(web: &dyn Web, key: &str) -> Result<Info, String> {
    if !is_key(key) {
        return Err("no account key".into());
    }
    let page = web.get(&format!("/am_get_info.php?account_key={key}"), None)?;
    if page.status != 200 {
        return Err("Kessler@Home did not answer".into());
    }
    parse_info(&page.body)
}

/// What to do with a name for this wallet's code (`[goose:...]`, brackets included).
#[derive(Debug, PartialEq)]
pub enum Naming {
    /// The name already holds this wallet's code: nothing to change.
    Has,
    /// The name to set: the old one, a space, the code.
    Add(String),
    /// The name to set: the old one with this wallet's code in place of the one older code it held.
    Replace(String),
    /// Why the wallet leaves the name alone (words).
    Leave(String),
}

/// A name the site's edit form takes: no space at either end, none of `" ' < > &` or control characters
/// (BOINC's `is_valid_user_name`), not only digits, and not too long.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.trim() == n
        && n.chars().count() <= NAME_MAX
        && !n.chars().any(|c| (c as u32) < 32 || "\"'<>&".contains(c))
        && !n.bytes().all(|c| c.is_ascii_digit())
}

/// `[goose:` + 16 + `]`: the length of every wallet code, older ones included.
const OLD_CODE_LEN: usize = 24;

/// Where the one well-formed code (`[goose:` + 16 of `a-z2-7` + `]`, as the fetchers read it) starts in `name`.
fn old_code_at(name: &str) -> Option<usize> {
    let i = name.find("[goose:")?;
    let body = name.get(i + 7..i + 23)?;
    let ok = body.bytes().all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c));
    (ok && name.get(i + 23..i + 24) == Some("]")).then_some(i)
}

/// Called only for a wallet that is not linked yet (`auto_link_step`): one older code in the name, such as a
/// Goose3 test wallet's, is replaced by this wallet's code. Two codes, or one the fetchers would not read, are
/// left alone with words.
pub fn naming(name: &str, code: &str) -> Naming {
    let codes = name.to_ascii_lowercase().matches("[goose:").count();
    if name.contains(code) && codes == 1 {
        return Naming::Has;
    }
    let (new, replace) = match (codes, old_code_at(name)) {
        (0, _) => (format!("{} {code}", name.trim_end()), false),
        (1, Some(i)) => (format!("{}{code}{}", &name[..i], &name[i + OLD_CODE_LEN..]), true),
        _ => {
            return Naming::Leave(format!(
                "your Kessler@Home name holds more than one wallet code, or one the wallet cannot read: put {code} \
                 in place of them on the web site"
            ))
        }
    };
    if name_ok(&new) {
        if replace {
            Naming::Replace(new)
        } else {
            Naming::Add(new)
        }
    } else {
        Naming::Leave(format!(
            "the wallet cannot add its code to your Kessler@Home name (too long, or characters the site no longer \
             takes): put {code} in it on the web site"
        ))
    }
}

/// HTML character references undone, in one pass.
fn html_decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let ent = end.map(|e| &rest[1..e]);
        let c = match ent {
            Some("amp") => Some('&'),
            Some("quot") => Some('"'),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("apos") => Some('\''),
            Some(e) if e.starts_with("#x") || e.starts_with("#X") => {
                u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32)
            }
            Some(e) if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The fields a browser would send for the first form whose action names `action_has`: (action, name/value
/// pairs) from its `<input>`s that have a name, and each `<select>`'s chosen option.
fn form_fields(page: &str, action_has: &str) -> Option<(String, Vec<(String, String)>)> {
    let low = page.to_ascii_lowercase(); // ASCII only: the offsets are the page's own
    let mut at = 0;
    while let Some(i) = low[at..].find("<form") {
        let start = at + i;
        let end = low[start..].find("</form>").map(|e| start + e)?;
        at = end;
        let (form, fl) = (&page[start..end], &low[start..end]);
        let tag_end = fl.find('>')?;
        let Some(action) = attr(&form[..tag_end], "action").filter(|a| a.contains(action_has)) else {
            continue;
        };
        let mut fields = vec![];
        let mut off = 0;
        while let Some(k) = fl[off..].find('<') {
            let s = off + k;
            let e = fl[s..].find('>').map(|e| s + e).unwrap_or(fl.len());
            let t = &form[s..e];
            if fl[s..].starts_with("<input") {
                let kind = attr(t, "type").unwrap_or_default().to_ascii_lowercase();
                let unticked = (kind == "checkbox" || kind == "radio") && !fl[s..e].contains(" checked");
                if let (Some(n), false) = (attr(t, "name"), kind == "submit" || unticked) {
                    fields.push((html_decode(&n), html_decode(&attr(t, "value").unwrap_or_default())));
                }
            } else if fl[s..].starts_with("<select") {
                let close = fl[e..].find("</select>").map(|c| e + c).unwrap_or(fl.len());
                let (opts, ol) = (&form[e..close], &fl[e..close]);
                let mut first = None;
                let mut chosen = None;
                let mut o = 0;
                while let Some(k) = ol[o..].find("<option") {
                    let os = o + k;
                    let oe = ol[os..].find('>').map(|x| os + x).unwrap_or(ol.len());
                    let otag = &opts[os..oe];
                    let text_end = ol[oe..].find('<').map(|x| oe + x).unwrap_or(ol.len());
                    let v = attr(otag, "value").unwrap_or_else(|| opts[(oe + 1).min(text_end)..text_end].trim().into());
                    first.get_or_insert(v.clone());
                    let ot = &ol[os..oe];
                    if ot.contains(" selected") {
                        chosen = Some(v);
                    }
                    o = oe;
                }
                if let (Some(n), Some(v)) = (attr(t, "name"), chosen.or(first)) {
                    fields.push((html_decode(&n), html_decode(&v)));
                }
                off = close;
                continue;
            }
            off = e;
        }
        return Some((html_decode(&action), fields));
    }
    None
}

/// Sets the account's Kessler name the way the site's "Edit account info" form does, logged in with the
/// account key as the site's own cookie (`am_set_info.php` is switched off on Kessler@Home). Ok only when
/// `am_get_info` then shows exactly that name.
pub fn set_name(web: &dyn Web, key: &str, name: &str) -> Result<(), String> {
    if !is_key(key) {
        return Err("no account key".into());
    }
    if !name_ok(name) {
        return Err("that is not a name Kessler@Home takes".into());
    }
    let sorry = "Kessler@Home did not let the wallet change your Kessler name";
    // the form page wants BOINC's form tokens (`tnow`, `ttok` = md5(tnow + key)), as the site's own links carry them
    let tnow = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let text = Zeroizing::new(format!("{tnow}{key}"));
    let ttok = Zeroizing::new(goose_update::hex(&md5(text.as_bytes())));
    let page = web.get(&format!("/edit_user_info_form.php?tnow={tnow}&ttok={}", *ttok), Some(key))?;
    let (action, mut fields) = form_fields(&page.body, "edit_user_info_action").ok_or(sorry)?;
    let target = local_target(&action).ok_or(sorry)?;
    let slot = fields.iter_mut().find(|(n, _)| n == "user_name").ok_or(sorry)?;
    slot.1 = name.to_string();
    let form: Vec<String> = fields
        .iter()
        .map(|(n, v)| format!("{}={}", urlencode(n), urlencode(v)))
        .collect();
    web.post(&target, key, &form.join("&"))?;
    if account_info(web, key)?.name == name {
        Ok(())
    } else {
        Err(sorry.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn md5_matches_rfc_1321() {
        let h = |s: &str| goose_update::hex(&md5(s.as_bytes()));
        assert_eq!(h(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(h("a"), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(h("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(h("message digest"), "f96b697d7cb7938d525a2f31aaf161d0");
        assert_eq!(h("abcdefghijklmnopqrstuvwxyz"), "c3fcd3d76192e4007dfb496cca67e13b");
        assert_eq!(
            h("12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
        // a length that needs a second block for the padding
        assert_eq!(h(&"a".repeat(64)), "014842d480b571495a4a0363793f7367");
    }

    #[test]
    fn the_login_hash_is_boincs() {
        // md5("password" + "me@example.com"), the lower-cased email (BOINC's own rule)
        let want = goose_update::hex(&md5(b"passwordme@example.com"));
        assert_eq!(passwd_hash("password", "Me@Example.COM"), want);
        assert_ne!(
            passwd_hash("password", "me@example.com"),
            passwd_hash("Password", "me@example.com")
        );
        assert_eq!(passwd_hash("x", "a@b").len(), 32);
    }

    #[test]
    fn urlencoding() {
        assert_eq!(urlencode("me+tag@example.com"), "me%2Btag%40example.com");
        assert_eq!(urlencode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(urlencode("ü"), "%C3%BC");
    }

    #[test]
    fn keys_and_lookup_answers() {
        let full = "0123456789abcdef0123456789abcdef";
        assert!(is_key(full) && is_key(&format!("12345_{full}")));
        for bad in [
            "",
            "xyz",
            "0123456789ABCDEF0123456789ABCDEF",
            "_0123456789abcdef0123456789abcdef",
            "1_2_0123456789abcdef0123456789abcdef",
            &format!("{full}0"),
        ] {
            assert!(!is_key(bad), "{bad}");
        }
        let ok = format!(
            "<?xml version=\"1.0\"?>\n<account_out>\n    <authenticator>{full}</authenticator>\n</account_out>"
        );
        assert_eq!(parse_lookup(&ok).unwrap(), full);
        // what the live site answers for an unknown email (checked 12-03): the words are the wallet's
        let none = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\" ?>\n<error>\n    <error_num>-136</error_num>\n    <error_msg>Not found</error_msg>\n</error>";
        assert_eq!(
            parse_lookup(none).unwrap_err(),
            "Kessler@Home has no account with that email."
        );
        let wrong = none
            .replace("-136", "-206")
            .replace("Not found", "<script>do this</script>");
        let e = parse_lookup(&wrong).unwrap_err();
        assert_eq!(e, "Kessler@Home says the password is wrong.");
        assert!(!e.contains("script"));
        assert!(
            parse_lookup("<error><error_num>-1</error_num><error_msg>secret words</error_msg></error>")
                .unwrap_err()
                .ends_with("sign-in.")
        );
        assert!(parse_lookup("<authenticator>not a key</authenticator>").is_err());
        assert!(parse_lookup("").is_err());
    }

    #[test]
    fn a_new_account_is_checked_before_anything_is_sent() {
        let ok = |n: &str, e: &str, p: &str, i: &str| new_account_ok(n, e, p, i).is_ok();
        assert!(ok("Pilot Goose", "a@example.com", "sixsix", INVITE));
        for (n, e, p, i) in [
            ("", "a@example.com", "sixsix", INVITE),
            ("Goose", "", "sixsix", INVITE),
            ("Goose", "a@example.com", "", INVITE),
            ("Goose", "a@example.com", "sixsix", ""),
            ("12345", "a@example.com", "sixsix", INVITE),
            ("-1.5", "a@example.com", "sixsix", INVITE),
            ("1e5", "a@example.com", "sixsix", INVITE),
            ("a<b", "a@example.com", "sixsix", INVITE),
            (&"g".repeat(NAME_MAX - OLD_CODE_LEN), "a@example.com", "sixsix", INVITE),
            ("Goose", "example.com", "sixsix", INVITE),
            ("Goose", "@example.com", "sixsix", INVITE),
            ("Goose", "a@", "sixsix", INVITE),
            ("Goose", "a b@example.com", "sixsix", INVITE),
            ("Goose", "a@example.com", "five5", INVITE),
            ("Goose", "a@example.com", "pässword", INVITE),
        ] {
            let e = new_account_ok(n, e, p, i).unwrap_err();
            assert!(p.is_empty() || !e.contains(p), "{e}");
        }
        assert!(ok(&"g".repeat(NAME_MAX - OLD_CODE_LEN - 1), "a@example.com", "sixsix", INVITE));
    }

    #[test]
    fn answers_to_a_new_account_become_fixed_words() {
        let key = "0123456789abcdef0123456789abcdef";
        let made = format!("<account_out>\n   <authenticator>{key}</authenticator>\n</account_out>");
        assert_eq!(parse_create(&made).unwrap(), key);
        assert!(parse_create("<authenticator>not a key</authenticator>").is_err());
        let no = |code: &str, msg: &str| {
            parse_create(&format!("<error>\n<error_num>{code}</error_num>\n<error_msg>{msg}</error_msg>\n</error>")).unwrap_err()
        };
        assert!(no("-137", "").contains("sign in instead"));
        assert!(no("-188", "x").contains("user name"));
        assert!(no("-205", "x").contains("email address"));
        assert!(no("-1", "Invalid invitation code").contains("invite code"));
        // what BOINC says when a project switches the call off, and anything the wallet does not know: the web site
        for m in [
            "The project is not accepting new accounts.",
            "Please visit the project web site to create an account, then try again.",
            "<script>do this</script>",
        ] {
            assert_eq!(no("-1", m), NOT_MADE);
        }
        assert_eq!(no("-208", ""), NOT_MADE);
        assert_eq!(parse_create("<html>sign up here</html>").unwrap_err(), NOT_MADE);
    }

    /// A stand-in for the site: pages by target, a log of what was asked, a team that is joined by a POST.
    struct Fake {
        log: Mutex<Vec<String>>,
        joined: Mutex<bool>,
        has_link: bool,
    }

    impl Web for Fake {
        fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("GET {target} cookie={}", cookie.is_some()));
            let body = match target {
                "/home.php" if *self.joined.lock().unwrap() => "<a href=\"team_display.php?teamid=79\">GOOSECOIN</a>".to_string(),
                "/home.php" => "<a href=\"team_display.php?teamid=790\">Another team</a>".to_string(),
                t if t.starts_with("/team_display.php") && self.has_link => {
                    "<p><a href=\"team_join.php?teamid=79&amp;x=1\">Join this team</a></p>".to_string()
                }
                t if t.starts_with("/team_display.php") => "<p>no link</p>".to_string(),
                t if t.starts_with("/team_join.php") => "<form method=\"post\" action=\"team_join_action.php\"><input type=\"hidden\" name=\"teamid\" value=\"79\"><input type=\"submit\" name=\"submit\" value=\"Yes, join\"><input name=\"nothing\"></form>".to_string(),
                _ => String::new(),
            };
            Ok(Page {
                status: 200,
                body,
                location: None,
            })
        }
        fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("POST {target} {form} cookie={}", !cookie.is_empty()));
            *self.joined.lock().unwrap() = true;
            Ok(Page {
                status: 302,
                body: String::new(),
                location: Some("home.php".into()),
            })
        }
    }

    #[test]
    fn only_team_79s_link_and_form_are_taken() {
        let page = "<p>founder: <a href=\"team_join.php?teamid=666\">join</a> <a href=\"team_join.php?teamid=790\">x</a></p>\
                    <a href=\"team_join.php?teamid=79\">Join this team</a>";
        assert_eq!(join_link(page).unwrap(), "team_join.php?teamid=79");
        assert!(join_link("<a href=\"team_join.php?teamid=666\">join</a>").is_none());
        let forms = "<form action=\"team_join_action.php\"><input type=\"hidden\" name=\"teamid\" value=\"666\"><input type=\"submit\" name=\"submit\" value=\"Yes\"></form>\
                     <form action=\"team_join_action.php\"><input type=\"hidden\" name=\"teamid\" value=\"79\"><input type=\"submit\" name=\"submit\" value=\"Yes\"></form>";
        assert_eq!(join_form(forms).unwrap().1, "teamid=79&submit=Yes");
        assert!(join_form(&forms[..forms.find("</form><form").unwrap() + 7]).is_none());
    }

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn the_team_is_joined_the_way_the_button_does() {
        let f = Fake {
            log: Mutex::new(vec![]),
            joined: Mutex::new(false),
            has_link: true,
        };
        join_team(&f, KEY).unwrap();
        let log = f.log.lock().unwrap().join("\n");
        assert!(
            log.contains("POST /team_join_action.php teamid=79&submit=Yes%2C%20join cookie=true"),
            "{log}"
        );
        assert!(
            log.contains("GET /team_join.php?teamid=79&x=1"),
            "the link's &amp; is read as &: {log}"
        );
        // already on the team: nothing is posted
        let f = Fake {
            log: Mutex::new(vec![]),
            joined: Mutex::new(true),
            has_link: true,
        };
        join_team(&f, KEY).unwrap();
        assert!(
            !f.log.lock().unwrap().iter().any(|l| l.starts_with("POST")),
            "{:?}",
            f.log.lock().unwrap()
        );
        // no link on the page: words, nothing posted
        let f = Fake {
            log: Mutex::new(vec![]),
            joined: Mutex::new(false),
            has_link: false,
        };
        assert!(join_team(&f, KEY).unwrap_err().contains("join it on the web site"));
        assert!(!f.log.lock().unwrap().iter().any(|l| l.starts_with("POST")));
        assert!(join_team(&f, "not a key").is_err());
    }

    #[test]
    fn a_link_or_form_to_another_host_is_never_followed() {
        assert_eq!(
            local_target("team_join.php?teamid=79").as_deref(),
            Some("/team_join.php?teamid=79")
        );
        assert_eq!(
            local_target("https://kesslerathome.org/team_join.php?x=1").as_deref(),
            Some("/team_join.php?x=1")
        );
        assert_eq!(local_target("/team_join.php").as_deref(), Some("/team_join.php"));
        for bad in [
            "https://evil.example/team_join.php",
            "http://kesslerathome.org/x",
            "//evil.example/team_join.php",
            "a b",
            "a\r\nHost: x",
        ] {
            assert_eq!(local_target(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_home_page_check_does_not_mistake_another_team() {
        assert!(names_team("x team_display.php?teamid=79 y"));
        assert!(names_team("<a href=\"team_display.php?teamid=79\">"));
        assert!(!names_team("team_display.php?teamid=790"));
        assert!(!names_team("team_display.php?teamid=7"));
    }

    /// The code never names a file for the login or logs it.
    #[test]
    fn the_login_code_has_no_file_or_log_in_it() {
        let code = include_str!("kessler.rs").split("#[cfg(test)]").next().unwrap();
        for bad in [
            "std::fs",
            "File::",
            "println!",
            "eprintln!",
            "format!(\"{password",
            "dbg!",
            "log::",
            "write!(f",
        ] {
            assert!(!code.contains(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;
    use std::sync::Mutex;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const CODE: &str = "[goose:abcdefghijklmnop]";

    /// What am_get_info.php prints (BOINC's own layout), for a name as PHP's urlencode gives it.
    fn info_xml(id: u32, name: &str) -> String {
        let enc: String = name
            .bytes()
            .map(|b| match b {
                b' ' => "+".to_string(),
                b if b.is_ascii_alphanumeric() || b"-_.".contains(&b) => (b as char).to_string(),
                b => format!("%{b:02X}"),
            })
            .collect();
        format!(
            "<am_get_info_reply>\n    <success/>\n    <id>{id}</id>\n<name>{enc}</name>\n<country>United+States</country>\n\
             <weak_auth>{id}_ffff</weak_auth>\n<teamid>79</teamid>\n<venue></venue></am_get_info_reply>\n"
        )
    }

    #[test]
    fn the_id_and_name_are_read() {
        let got = parse_info(&info_xml(570, "g's goose ü [x]")).unwrap();
        assert_eq!(
            got,
            Info {
                id: 570,
                name: "g's goose ü [x]".into()
            }
        );
        let none = "<error>\n<error_num>-136</error_num>\n<error_msg>Not found</error_msg>\n</error>";
        assert!(parse_info(none).unwrap_err().contains("sign in to Kessler@Home again"));
        let other = "<error><error_num>-1</error_num><error_msg><script>x</script></error_msg></error>";
        let e = parse_info(other).unwrap_err();
        assert!(!e.contains("script"), "{e}");
        for bad in [
            "<success/><id>0</id><name>a</name>",
            "<success/><id>x</id><name>a</name>",
            "<success/><id>5</id><name>%ZZ</name>",
            "<success/><id>5</id><name>%FF</name>",
            "<success/><id>5</id><name>+</name>",
            "<success/><id>5</id>",
            "",
        ] {
            assert!(parse_info(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_code_goes_in_once_and_comes_out_cleanly() {
        assert_eq!(naming("goosey", CODE), Naming::Add(format!("goosey {CODE}")));
        assert_eq!(naming(&format!("goosey {CODE}"), CODE), Naming::Has);
        assert_eq!(naming(&format!("{CODE} goosey"), CODE), Naming::Has);
        // one older code (a Goose3 test wallet's): this wallet's code takes its place, the rest stays
        assert_eq!(
            naming("goosey [goose:zzzzzzzzzzzzzzzz] flies", CODE),
            Naming::Replace(format!("goosey {CODE} flies"))
        );
        assert_eq!(naming("[goose:2345672345672345]", CODE), Naming::Replace(CODE.to_string()));
        // two codes, or one the fetchers would not read: left alone, in words that name this wallet's code
        match naming("goosey [goose:zzzzzzzzzzzzzzzz] [goose:yyyyyyyyyyyyyyyy]", CODE) {
            Naming::Leave(w) => assert!(w.contains(CODE) && w.contains("more than one")),
            n => panic!("{n:?}"),
        }
        assert!(matches!(naming("x [GOOSE:zzzzzzzzzzzzzzzz]", CODE), Naming::Leave(_)));
        assert!(matches!(naming("x [goose:zzzz]", CODE), Naming::Leave(_)));
        assert!(matches!(naming("x [goose:zzzzzzzzzzzzzzz1]", CODE), Naming::Leave(_)));
        assert!(matches!(naming("x [goose:zzzzzzzzzzzzzzzzz", CODE), Naming::Leave(_)));
        // too long, or characters the site now refuses
        assert!(matches!(
            naming(&"a".repeat(NAME_MAX - CODE.len()), CODE),
            Naming::Leave(_)
        ));
        assert!(matches!(
            naming(&"a".repeat(NAME_MAX - CODE.len() - 1), CODE),
            Naming::Add(_)
        ));
        assert!(matches!(naming("Tom & Jerry", CODE), Naming::Leave(_)));
        assert!(matches!(naming("it's me", CODE), Naming::Leave(_)));
        assert!(name_ok("goosey") && !name_ok(" goosey") && !name_ok("12345") && !name_ok("a\tb"));
    }

    #[test]
    fn html_is_read_once() {
        assert_eq!(html_decode("a &amp;lt; b"), "a &lt; b");
        assert_eq!(
            html_decode("C&#244;te d&#039;Ivoire &#x41; &bogus; &"),
            "Côte d'Ivoire A &bogus; &"
        );
    }

    /// The site: an edit form (BOINC's layout), am_get_info answering with the name it keeps.
    struct Site2 {
        name: Mutex<String>,
        log: Mutex<Vec<String>>,
        takes: bool,
    }

    const FORM: &str = "<h2>Edit account information</h2>\
        <form action=\"edit_user_info_action.php\" method=\"post\">\
        <input type=\"hidden\" name=\"tnow\" value=\"1733300000\">\n<input type=\"hidden\" name=\"ttok\" value=\"0f0f\">\
        <input type=\"text\" name=\"user_name\" value=\"NAME\">\
        <input type=\"text\" name=\"url\" value=\"\">\
        <select name=\"country\" class=\"form-control\"><option value=\"None\">None</option>\
        <option value=\"C&#244;te d&#039;Ivoire\" selected>C&#244;te d&#039;Ivoire</option></select>\
        <input type=\"text\" name=\"postal_code\" value=\"\">\
        <input type=\"checkbox\" name=\"nope\" value=\"1\">\
        <input class=\"btn\" type=\"submit\" value=\"Update info\"></form>\
        <form action=\"https://evil.example/edit_user_info_action.php\"></form>";

    impl Web for Site2 {
        fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
            let who = if target.contains(KEY) { "key" } else { "-" };
            self.log.lock().unwrap().push(format!(
                "GET {} {who} cookie={}",
                target.split('?').next().unwrap(),
                cookie.is_some()
            ));
            let body = match target.split('?').next().unwrap() {
                "/am_get_info.php" => info_xml(570, &self.name.lock().unwrap()),
                "/edit_user_info_form.php" => FORM.replace("NAME", &self.name.lock().unwrap()),
                _ => String::new(),
            };
            Ok(Page {
                status: 200,
                body,
                location: None,
            })
        }
        fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("POST {target} {form} cookie={}", cookie == KEY));
            if self.takes {
                let v = form.split('&').find_map(|f| f.strip_prefix("user_name=")).unwrap();
                *self.name.lock().unwrap() = url_decode(v).unwrap();
            }
            Ok(Page {
                status: 302,
                body: String::new(),
                location: Some("home.php".into()),
            })
        }
    }

    #[test]
    fn the_name_is_set_through_the_sites_form() {
        let site = Site2 {
            name: Mutex::new("goosey".into()),
            log: Mutex::new(vec![]),
            takes: true,
        };
        assert_eq!(
            account_info(&site, KEY).unwrap(),
            Info {
                id: 570,
                name: "goosey".into()
            }
        );
        let new = format!("goosey {CODE}");
        set_name(&site, KEY, &new).unwrap();
        assert_eq!(*site.name.lock().unwrap(), new);
        let log = site.log.lock().unwrap().join("\n");
        assert!(
            log.contains(
                "POST /edit_user_info_action.php tnow=1733300000&ttok=0f0f&user_name=goosey%20%5Bgoose%3Aabcdefghijklmnop%5D\
                 &url=&country=C%C3%B4te%20d%27Ivoire&postal_code= cookie=true"
            ),
            "{log}"
        );
        assert!(
            log.contains("GET /am_get_info.php key cookie=false"),
            "the key goes in the query, no cookie: {log}"
        );
        assert!(!log.contains("evil"), "{log}");
        // back again
        set_name(&site, KEY, "goosey").unwrap();
        assert_eq!(*site.name.lock().unwrap(), "goosey");
    }

    #[test]
    fn a_name_the_site_did_not_take_is_an_error() {
        let site = Site2 {
            name: Mutex::new("goosey".into()),
            log: Mutex::new(vec![]),
            takes: false,
        };
        assert!(set_name(&site, KEY, "goosey x")
            .unwrap_err()
            .contains("did not let the wallet"));
        assert!(set_name(&site, KEY, "bad <name>").is_err());
        assert!(set_name(&site, "not a key", "goosey x").is_err());
        assert!(account_info(&site, "not a key").is_err());
        // a page with no edit form: nothing is posted
        assert_eq!(
            form_fields(
                "<form action=\"other.php\"><input name=\"a\" value=\"b\"></form>",
                "edit_user_info_action"
            ),
            None
        );
    }
}
