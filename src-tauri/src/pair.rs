//! Which browsers may open the page for other devices.
//!
//! Tailscale says which person a request comes from, not which browser, and for a request
//! made on this computer itself it names the computer's owner whichever local account made
//! it. So the page asks for more: a browser has to be paired once, with a code that only
//! the app's own window shows (Settings, "Pair a device"). The code works once and for a
//! few minutes. The browser gets a long random token in a cookie in exchange; of the token
//! only a hash is kept here, in `page-devices.json` beside the settings, for this user alone.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Held as _;

/// How long a code can be used after it was made, in milliseconds.
pub const CODE_LIFE_MS: i64 = 10 * 60 * 1000;
/// Wrong codes that are answered as wrong within one minute. More are told to wait. The
/// right code is taken whatever came before it: a code of 128 random bits is not found by
/// trying, so the limit only slows a guesser down and is no way to stop the owner pairing.
pub const WRONG_A_MINUTE: usize = 5;
/// How long a browser stays paired without opening the page, and the life of its cookie.
pub const DEVICE_LIFE_MS: i64 = 400 * 24 * 3600 * 1000;
/// A cookie is sent again when the last one is older than this.
const RENEW_AFTER_MS: i64 = 24 * 3600 * 1000;
/// "Last seen" is written to the file when it moved by this much; in between it is kept in memory.
const SEEN_STEP_MS: i64 = 10 * 60 * 1000;
/// The most browsers that are kept. The one unused for longest makes room.
const MOST: usize = 30;
const FILE: &str = "page-devices.json";

/// One paired browser, as the file keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Device {
    /// A short name for this pairing, for Settings and for the push subscriptions that belong to it.
    pub id: String,
    /// SHA-256 of the cookie's token, in hex. The token itself is only in the browser.
    hash: String,
    /// What kind of browser it said it was, like "Safari on iPhone".
    pub name: String,
    /// Milliseconds since 1970.
    pub paired: i64,
    pub seen: i64,
    /// When its cookie was last sent.
    #[serde(default)]
    renewed: i64,
    /// The watches this browser may see, by id. None: all of them, also ones made later.
    /// For the browser a watch that is not in the list does not exist.
    #[serde(default)]
    pub watches: Option<Vec<String>>,
}

impl Device {
    pub fn sees(&self, watch: &str) -> bool {
        self.watches.as_ref().is_none_or(|list| list.iter().any(|id| id == watch))
    }
}

/// A paired browser a request came from.
pub struct Known {
    pub id: String,
    /// Its cookie is due to be sent again.
    pub renew: bool,
    watches: Option<Vec<String>>,
}

impl Known {
    /// Whether this browser may see the watch. Decided here, on the computer, from the
    /// cookie's browser: never from anything the page says.
    pub fn sees(&self, watch: &str) -> bool {
        self.watches.as_ref().is_none_or(|list| list.iter().any(|id| id == watch))
    }
}

/// Why a code was not taken.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// No code is out, it is too old, it was used, or this is not it. One answer for all.
    Wrong,
    /// Too many wrong ones within a minute.
    TooMany,
}

struct Code {
    /// What the browser that hands it in will be allowed to see.
    watches: Option<Vec<String>>,
    hash: [u8; 32],
    made: i64,
    wrong: usize,
    lately: VecDeque<i64>,
}

#[derive(Default)]
struct Inner {
    code: Option<Code>,
    /// Read from the file at the first use.
    devices: Option<Vec<Device>>,
}

pub struct Pairing {
    dir: PathBuf,
    inner: Mutex<Inner>,
}

fn random_hex(bytes: usize) -> Result<String, String> {
    let mut raw = vec![0u8; bytes];
    getrandom::getrandom(&mut raw).map_err(|e| format!("Could not make a random code: {e}"))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

fn sha(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether two byte strings are the same, in a time that does not tell where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |all, (x, y)| all | (x ^ y)) == 0
}

/// What kind of browser a User-Agent line is, in two words at most a side. Only for the
/// list in Settings: nothing is decided by it.
pub fn family(agent: &str) -> String {
    let has = |word: &str| agent.contains(word);
    let system = if has("iPhone") {
        "iPhone"
    } else if has("iPad") {
        "iPad"
    } else if has("Android") {
        "Android"
    } else if has("Windows") {
        "Windows"
    } else if has("Mac OS X") || has("Macintosh") {
        "Mac"
    } else if has("CrOS") {
        "ChromeOS"
    } else if has("Linux") {
        "Linux"
    } else {
        ""
    };
    let browser = if has("Edg/") || has("EdgA/") || has("EdgiOS/") {
        "Edge"
    } else if has("OPR/") {
        "Opera"
    } else if has("SamsungBrowser/") {
        "Samsung Internet"
    } else if has("Firefox/") || has("FxiOS/") {
        "Firefox"
    } else if has("Chrome/") || has("CriOS/") {
        "Chrome"
    } else if has("Safari/") {
        "Safari"
    } else {
        ""
    };
    match (browser, system) {
        ("", "") => "A browser".into(),
        (b, "") => b.into(),
        ("", s) => format!("A browser on {s}"),
        (b, s) => format!("{b} on {s}"),
    }
}

impl Pairing {
    /// `dir` is the settings folder. Nothing is read or made until it is needed.
    pub fn new(dir: PathBuf) -> Pairing {
        Pairing { dir, inner: Mutex::new(Inner::default()) }
    }

    fn load(&self, inner: &mut Inner, now: i64) {
        if inner.devices.is_none() {
            let mut list: Vec<Device> = std::fs::read_to_string(self.dir.join(FILE)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            list.retain(|d| now - d.seen < DEVICE_LIFE_MS);
            inner.devices = Some(list);
        }
    }

    fn write(&self, list: &[Device]) {
        let _ = crate::store::private::folder(&self.dir);
        let tmp = self.dir.join(format!("{FILE}.tmp"));
        if crate::store::private::create(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, &serde_json::to_vec(list).unwrap_or_default())).is_ok() {
            let _ = std::fs::rename(tmp, self.dir.join(FILE));
        }
    }

    /// Makes a new code and gives it back, for the window to show. A code made before is no
    /// good from now on. The code is kept in memory only, and only as a hash.
    #[cfg(test)]
    pub fn new_code(&self, now: i64) -> Result<String, String> {
        self.new_code_for(now, None)
    }

    /// As `new_code`, for a browser that will see only `watches` (None: all).
    pub fn new_code_for(&self, now: i64, watches: Option<Vec<String>>) -> Result<String, String> {
        let code = random_hex(16)?;
        self.inner.held().code = Some(Code { watches, hash: sha(&code), made: now, wrong: 0, lately: VecDeque::new() });
        Ok(code)
    }

    /// How many wrong codes were handed in while the code that is out was out, for Settings to show.
    pub fn code_wrong(&self) -> usize {
        self.inner.held().code.as_ref().map_or(0, |c| c.wrong)
    }

    /// The cookie of this browser was sent again just now: it is not due for another day.
    pub fn cookie_sent(&self, id: &str, now: i64) {
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        if let Some(device) = list.iter_mut().find(|d| d.id == id) {
            device.renewed = now;
            self.write(list);
        }
    }

    /// Changes what a paired browser may see. False when it is not paired.
    pub fn set_access(&self, id: &str, watches: Option<Vec<String>>, now: i64) -> bool {
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        let Some(device) = list.iter_mut().find(|d| d.id == id) else { return false };
        device.watches = watches;
        self.write(list);
        true
    }

    /// A watch is gone: it is taken out of every browser's list.
    pub fn forget_watch(&self, watch: &str, now: i64) {
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        let mut changed = false;
        for list in list.iter_mut().filter_map(|d| d.watches.as_mut()) {
            let before = list.len();
            list.retain(|id| id != watch);
            changed |= list.len() != before;
        }
        if changed {
            self.write(list);
        }
    }

    /// Takes the code back before it was used.
    pub fn drop_code(&self) {
        self.inner.held().code = None;
    }

    /// How long the code that is out can still be used, in milliseconds. None when none is out.
    pub fn code_left(&self, now: i64) -> Option<i64> {
        let mut inner = self.inner.held();
        if inner.code.as_ref().is_some_and(|c| now - c.made >= CODE_LIFE_MS) {
            inner.code = None;
        }
        inner.code.as_ref().map(|c| CODE_LIFE_MS - (now - c.made))
    }

    /// A browser hands in a code. When it is the one that is out, the browser is paired: the
    /// code is used up, and the token for the browser's cookie comes back.
    pub fn exchange(&self, code: &str, agent: &str, now: i64) -> Result<String, Refused> {
        let mut inner = self.inner.held();
        let Some(out) = inner.code.as_mut() else { return Err(Refused::Wrong) };
        if now - out.made >= CODE_LIFE_MS {
            inner.code = None;
            return Err(Refused::Wrong);
        }
        // as it is shown, whatever the hand or the keyboard made of it on the way
        let code = code.trim().to_ascii_lowercase();
        if !same(&sha(&code), &out.hash) {
            out.wrong = out.wrong.saturating_add(1);
            while out.lately.front().is_some_and(|t| now - *t > 60_000) {
                out.lately.pop_front();
            }
            if out.lately.len() >= WRONG_A_MINUTE {
                return Err(Refused::TooMany);
            }
            out.lately.push_back(now);
            return Err(Refused::Wrong);
        }
        let watches = inner.code.take().and_then(|c| c.watches);
        let (Ok(token), Ok(id)) = (random_hex(32), random_hex(6)) else { return Err(Refused::Wrong) };
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        list.push(Device { id, hash: hex(&sha(&token)), name: family(agent), paired: now, seen: now, renewed: now, watches });
        if list.len() > MOST {
            list.sort_by_key(|d| d.seen);
            let extra = list.len() - MOST;
            list.drain(..extra);
        }
        self.write(list);
        Ok(token)
    }

    /// The paired browser this token belongs to, if any. Notes that it was seen.
    pub fn known(&self, token: &str, now: i64) -> Option<Known> {
        // a token is 64 hex characters; anything else is not looked up
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let hash = hex(&sha(token));
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        // every entry is compared, found or not
        let at = list.iter().enumerate().fold(None, |found, (i, d)| if same(d.hash.as_bytes(), hash.as_bytes()) { Some(i) } else { found })?;
        if now - list[at].seen >= DEVICE_LIFE_MS {
            list.remove(at);
            self.write(list);
            return None;
        }
        // due until `cookie_sent` says it went out: not every answer carries a cookie
        let renew = now - list[at].renewed >= RENEW_AFTER_MS;
        let save = now - list[at].seen >= SEEN_STEP_MS;
        list[at].seen = now;
        let known = Known { id: list[at].id.clone(), renew, watches: list[at].watches.clone() };
        if save {
            self.write(list);
        }
        Some(known)
    }

    /// The paired browsers, the one seen last first.
    pub fn devices(&self, now: i64) -> Vec<Device> {
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let mut list = inner.devices.clone().unwrap_or_default();
        list.sort_by_key(|d| -d.seen);
        list
    }

    pub fn ids(&self, now: i64) -> Vec<String> {
        self.devices(now).into_iter().map(|d| d.id).collect()
    }

    /// Takes one browser's pairing away. Its cookie is worth nothing from now on.
    pub fn remove(&self, id: &str, now: i64) -> bool {
        let mut inner = self.inner.held();
        self.load(&mut inner, now);
        let list = inner.devices.as_mut().expect("loaded");
        let before = list.len();
        list.retain(|d| d.id != id);
        let gone = list.len() < before;
        if gone {
            self.write(list);
        }
        gone
    }

    /// Takes every pairing away, and the code that is out.
    pub fn forget_all(&self) {
        let mut inner = self.inner.held();
        inner.code = None;
        inner.devices = Some(Vec::new());
        self.write(&[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("region-watch-pair-{name}-{}-{}", std::process::id(), crate::store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const T0: i64 = 1_800_000_000_000;
    const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";

    #[test]
    fn a_code_pairs_one_browser_once_and_only_for_a_while() {
        let dir = temp("code");
        let pairing = Pairing::new(dir.clone());
        // no code is out
        assert_eq!(pairing.exchange("00000000000000000000000000000000", PHONE, T0), Err(Refused::Wrong));
        let code = pairing.new_code(T0).unwrap();
        assert!(code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()), "128 random bits, in hex");
        assert_ne!(code, pairing.new_code(T0).unwrap(), "a new one each time");
        let code = pairing.new_code(T0).unwrap();
        assert_eq!(pairing.code_left(T0 + 60_000), Some(CODE_LIFE_MS - 60_000));
        // the right code, once
        let token = pairing.exchange(&code, PHONE, T0 + 1000).unwrap();
        assert!(token.len() == 64 && token != code);
        assert_eq!(pairing.exchange(&code, PHONE, T0 + 2000), Err(Refused::Wrong), "a code is used up by its first use");
        assert_eq!(pairing.code_left(T0 + 2000), None);
        // too old
        let old = pairing.new_code(T0).unwrap();
        assert_eq!(pairing.exchange(&old, PHONE, T0 + CODE_LIFE_MS), Err(Refused::Wrong));
        assert_eq!(pairing.exchange(&old, PHONE, T0 + 1), Err(Refused::Wrong), "and it does not come back");
        // a code replaced by a newer one
        let first = pairing.new_code(T0).unwrap();
        let second = pairing.new_code(T0).unwrap();
        assert_eq!(pairing.exchange(&first, PHONE, T0), Err(Refused::Wrong));
        assert!(pairing.exchange(&second, PHONE, T0).is_ok());
        // taken back
        let taken = pairing.new_code(T0).unwrap();
        pairing.drop_code();
        assert_eq!(pairing.exchange(&taken, PHONE, T0), Err(Refused::Wrong));

        // the browser is known by its token, and by nothing near it
        let Known { id, renew, .. } = pairing.known(&token, T0 + 5000).unwrap();
        assert!(!renew, "its cookie is new");
        assert_eq!(pairing.known(&token.to_uppercase().to_lowercase(), T0).map(|k| k.id), Some(id.clone()));
        let mut near = token.clone();
        near.replace_range(63.., if token.ends_with('0') { "1" } else { "0" });
        for wrong in [near.as_str(), "", "x", &token[..63], &code, &"0".repeat(64), &format!("{token}0")] {
            assert!(pairing.known(wrong, T0).is_none(), "{wrong}");
        }
        let listed = pairing.devices(T0);
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|d| d.name == "Safari on iPhone" && d.paired >= T0));
        // the file holds no token and no code, only hashes
        let file = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!file.contains(&token) && !file.contains(&code) && file.contains(&hex(&sha(&token))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wrong_codes_are_counted_and_slowed_and_never_stop_the_right_one() {
        let pairing = Pairing::new(temp("wrong"));
        let code = pairing.new_code(T0).unwrap();
        let wrong = "ffffffffffffffffffffffffffffffff";
        for n in 0..WRONG_A_MINUTE as i64 {
            assert_eq!(pairing.exchange(wrong, PHONE, T0 + n), Err(Refused::Wrong));
        }
        // within the minute more wrong ones are told to wait
        assert_eq!(pairing.exchange(wrong, PHONE, T0 + 100), Err(Refused::TooMany));
        // the right code works all the same: nobody who can reach the page can stop a pairing
        assert!(pairing.exchange(&code, PHONE, T0 + 200).is_ok());

        // however many wrong ones come, the code lives its ten minutes
        let code = pairing.new_code(T0).unwrap();
        for n in 0..40 {
            assert!(pairing.exchange(wrong, PHONE, T0 + n * 10_000).is_err(), "{n}");
        }
        assert!(pairing.code_left(T0 + 400_000).is_some());
        assert_eq!(pairing.code_wrong(), 40, "and Settings can say how many there were");
        assert!(pairing.exchange(&code, PHONE, T0 + 400_001).is_ok());
    }

    #[test]
    fn a_code_typed_in_capitals_or_with_spaces_around_it_is_the_same_code() {
        let pairing = Pairing::new(temp("capitals"));
        let code = pairing.new_code(T0).unwrap();
        assert!(pairing.exchange(&format!(" {}\n", code.to_uppercase()), PHONE, T0).is_ok());
    }

    #[test]
    fn two_browsers_handing_in_one_code_at_once_pair_one() {
        let pairing = std::sync::Arc::new(Pairing::new(temp("at-once")));
        for _ in 0..20 {
            let code = pairing.new_code(T0).unwrap();
            let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
            let tries: Vec<_> = (0..2).map(|_| { let (p, c, g) = (pairing.clone(), code.clone(), gate.clone()); std::thread::spawn(move || { g.wait(); p.exchange(&c, PHONE, T0).is_ok() }) }).collect();
            let took: Vec<bool> = tries.into_iter().map(|t| t.join().unwrap()).collect();
            assert_eq!(took.iter().filter(|ok| **ok).count(), 1, "{took:?}");
            pairing.forget_all();
        }
    }

    #[test]
    fn a_list_of_browsers_that_cannot_be_read_pairs_nobody() {
        let dir = temp("corrupt");
        let token = { let p = Pairing::new(dir.clone()); p.exchange(&p.new_code(T0).unwrap(), PHONE, T0).unwrap() };
        for junk in ["", "{", "[{\"id\":1}]", "null", "\u{1}not json"] {
            std::fs::write(dir.join(FILE), junk).unwrap();
            let pairing = Pairing::new(dir.clone());
            assert!(pairing.known(&token, T0 + 1).is_none(), "{junk:?}");
            assert_eq!(pairing.devices(T0 + 1).len(), 0);
            // and pairing works again from there
            let fresh = pairing.exchange(&pairing.new_code(T0 + 2).unwrap(), PHONE, T0 + 2).unwrap();
            assert!(Pairing::new(dir.clone()).known(&fresh, T0 + 3).is_some());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pairing_can_be_taken_away_and_does_not_work_on_another_computer() {
        let (dir, other) = (temp("mine"), temp("other"));
        let pairing = Pairing::new(dir.clone());
        let pair = |p: &Pairing, t: i64| p.exchange(&p.new_code(t).unwrap(), PHONE, t).unwrap();
        let (phone, tablet, laptop) = (pair(&pairing, T0), pair(&pairing, T0 + 1), pair(&pairing, T0 + 2));
        // the same after the app was closed and opened again
        let again = Pairing::new(dir.clone());
        assert_eq!(again.devices(T0 + 10).len(), 3);
        let id = again.known(&tablet, T0 + 10).unwrap().id;
        // one removed: its token is worth nothing, the others are as before
        assert!(again.remove(&id, T0 + 20));
        assert!(!again.remove(&id, T0 + 20) && !again.remove("nobody", T0 + 20));
        assert!(again.known(&tablet, T0 + 30).is_none());
        assert!(again.known(&phone, T0 + 30).is_some() && again.known(&laptop, T0 + 30).is_some());
        assert_eq!(Pairing::new(dir.clone()).devices(T0 + 30).len(), 2, "written down");
        // another computer's Region Watch does not know these browsers
        let elsewhere = Pairing::new(other.clone());
        pair(&elsewhere, T0);
        assert!(elsewhere.known(&phone, T0 + 30).is_none());
        // forget all: nobody is left, and a code that was out is gone too
        let out = again.new_code(T0 + 40).unwrap();
        again.forget_all();
        assert_eq!((again.known(&phone, T0 + 50).is_none(), again.known(&laptop, T0 + 50).is_none(), again.devices(T0 + 50).len()), (true, true, 0));
        assert_eq!(again.exchange(&out, PHONE, T0 + 50), Err(Refused::Wrong));
        assert_eq!(Pairing::new(dir.clone()).devices(T0 + 50).len(), 0);
        let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(other));
    }

    #[test]
    fn a_browser_is_remembered_while_it_comes_back_and_its_cookie_is_renewed() {
        let dir = temp("life");
        let pairing = Pairing::new(dir.clone());
        let token = pairing.exchange(&pairing.new_code(T0).unwrap(), PHONE, T0).unwrap();
        // seen again the next day: the cookie is due once, not on every request
        assert_eq!(pairing.known(&token, T0 + RENEW_AFTER_MS).map(|k| k.renew), Some(true));
        // an answer that carried no cookie does not count as having sent it
        let due = pairing.known(&token, T0 + RENEW_AFTER_MS + 1000).unwrap();
        assert!(due.renew);
        pairing.cookie_sent(&due.id, T0 + RENEW_AFTER_MS + 1000);
        assert_eq!(pairing.known(&token, T0 + RENEW_AFTER_MS + 5000).map(|k| k.renew), Some(false));
        assert_eq!(pairing.known(&token, T0 + 2 * RENEW_AFTER_MS + 1000).map(|k| k.renew), Some(true), "and again a day later");
        assert_eq!(Pairing::new(dir.clone()).devices(T0).first().map(|d| d.seen), Some(T0 + 2 * RENEW_AFTER_MS + 1000), "last seen is written down, now and then");
        // coming back within the life keeps it; staying away for all of it ends it
        let almost = T0 + RENEW_AFTER_MS + 5000 + DEVICE_LIFE_MS - 1;
        assert!(pairing.known(&token, almost).is_some());
        assert!(pairing.known(&token, almost + DEVICE_LIFE_MS).is_none());
        assert_eq!(pairing.devices(almost + DEVICE_LIFE_MS).len(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_browser_sees_all_watches_or_only_the_ones_it_was_given() {
        let dir = temp("access");
        let pairing = Pairing::new(dir.clone());
        let some = |ids: &[&str]| Some(ids.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        // paired for all: also a watch made later
        let all = pairing.exchange(&pairing.new_code(T0).unwrap(), PHONE, T0).unwrap();
        assert!(pairing.known(&all, T0).is_some_and(|k| k.sees("w1") && k.sees("made-later")));
        // paired for a list: only those. What a code gives is fixed when it is made: another
        // choice is another code, and the first is worth nothing from then on
        let narrow = pairing.new_code_for(T0, some(&["w1"])).unwrap();
        let code = pairing.new_code_for(T0, some(&["w1", "w2"])).unwrap();
        assert_eq!(pairing.exchange(&narrow, PHONE, T0 + 1), Err(Refused::Wrong));
        let two = pairing.exchange(&code, PHONE, T0 + 1).unwrap();
        let sees = |token: &str| { let k = pairing.known(token, T0 + 2).unwrap(); ["w1", "w2", "w3", ""].map(|w| k.sees(w)) };
        assert_eq!(sees(&two), [true, true, false, false]);
        // an empty list sees nothing at all
        let none = pairing.exchange(&pairing.new_code_for(T0, some(&[])).unwrap(), PHONE, T0 + 3).unwrap();
        assert_eq!(sees(&none), [false; 4]);
        // changed later in Settings, and kept after the app was closed
        let id = pairing.known(&two, T0 + 4).unwrap().id;
        assert!(pairing.set_access(&id, some(&["w3"]), T0 + 5) && !pairing.set_access("nobody", None, T0 + 5));
        assert_eq!(sees(&two), [false, false, true, false]);
        let again = Pairing::new(dir.clone());
        assert!(again.known(&two, T0 + 6).is_some_and(|k| k.sees("w3") && !k.sees("w1")));
        assert!(again.known(&all, T0 + 6).is_some_and(|k| k.sees("anything")));
        // a deleted watch leaves the lists; "all" stays all
        again.forget_watch("w3", T0 + 7);
        assert!(again.known(&two, T0 + 8).is_some_and(|k| !k.sees("w3")));
        assert_eq!(again.devices(T0 + 8).iter().find(|d| d.id == id).unwrap().watches, Some(vec![]));
        assert!(again.known(&all, T0 + 8).is_some_and(|k| k.sees("w3")), "for that browser there is simply no such watch to ask for");
        assert!(again.set_access(&id, None, T0 + 9) && again.known(&two, T0 + 9).is_some_and(|k| k.sees("w1")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_list_of_browsers_is_kept_for_the_user_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp("rights").join("settings");
        let pairing = Pairing::new(dir.clone());
        pairing.exchange(&pairing.new_code(T0).unwrap(), PHONE, T0).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&dir.join(FILE))), (0o700, 0o600));
    }

    #[test]
    fn a_browser_is_named_by_its_family() {
        for (agent, name) in [
            (PHONE, "Safari on iPhone"),
            ("Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36", "Chrome on Android"),
            ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0", "Edge on Windows"),
            ("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15", "Safari on Mac"),
            ("Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0", "Firefox on Linux"),
            ("Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0 Mobile/15E148 Safari/604.1", "Chrome on iPad"),
            ("curl/8.5.0", "A browser"),
            ("", "A browser"),
        ] {
            assert_eq!(family(agent), name, "{agent}");
        }
    }
}
