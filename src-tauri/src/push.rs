//! Notifications in a browser on another device ("web push").
//!
//! A browser that turns notifications on hands over an address at its maker's push service
//! and two keys. To tell it something, the message is encrypted for those keys and posted
//! to that address, signed with this app's own key pair so the service knows it is the same
//! sender each time. The key pair and the list of browsers live beside the settings file,
//! never in the pictures folder and never where the web page can read them.

use crate::Held as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike as _, ES256KeyPair};
use web_push_native::p256::PublicKey;
use web_push_native::{Auth, WebPushBuilder};

/// The push services ask for a contact. No real address is given out.
const CONTACT: &str = "mailto:notify@region-watch.invalid";
const MOST: usize = 50;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Keys {
    pub p256dh: String,
    pub auth: String,
}

/// One browser that asked to be told, as `pushManager.subscribe()` describes it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Subscription {
    pub endpoint: String,
    pub keys: Keys,
    /// The paired browser it belongs to (`pair::Device::id`). Set here, never by the page.
    /// Empty for one made before browsers were paired: those are told nothing any more.
    #[serde(default)]
    pub device: String,
    /// The watches this browser does not want to be told about, by id. A watch that is not
    /// here notifies it, so one made later does too.
    #[serde(default)]
    pub off: Vec<String>,
}

impl Subscription {
    /// Only the push services of the browsers, over https. The address comes from the page,
    /// and this computer sends to it: any other name could point back into the home network.
    fn builder(&self) -> Option<WebPushBuilder> {
        let uri: http::Uri = self.endpoint.parse().ok()?;
        if uri.scheme_str() != Some("https") || !known_service(uri.host()?) || uri.port_u16().is_some_and(|p| p != 443) {
            return None;
        }
        let key = PublicKey::from_sec1_bytes(&B64.decode(&self.keys.p256dh).ok()?).ok()?;
        let auth = Auth::try_from(&*B64.decode(&self.keys.auth).ok()?).ok()?;
        Some(WebPushBuilder::new(uri, key, auth).with_valid_duration(Duration::from_secs(3600)))
    }
}

/// Chrome, Edge on Android and the Chromium family (FCM), Firefox, Edge on Windows, Safari.
fn known_service(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let under = |domain: &str| host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.') && rest.len() > 1);
    host == "fcm.googleapis.com" || host == "web.push.apple.com" || under("push.services.mozilla.com") || under("notify.windows.com") || under("push.apple.com")
}

pub struct Push {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Push {
    /// `dir` is where the key pair and the list are kept. Nothing is read or made until it is needed.
    pub fn new(dir: PathBuf) -> Push {
        Push { dir, lock: Mutex::new(()) }
    }

    fn key_pair(&self) -> Result<ES256KeyPair, String> {
        let file = self.dir.join("push-key.json");
        let _guard = self.lock.held();
        if let Some(private) = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<String>(&s).ok()) {
            let bytes = B64.decode(private).map_err(|e| e.to_string())?;
            return ES256KeyPair::from_bytes(&bytes).map_err(|e| e.to_string());
        }
        let pair = ES256KeyPair::generate();
        crate::store::private::folder(&self.dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string(&B64.encode(pair.to_bytes())).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut crate::store::private::create(&file).map_err(|e| e.to_string())?, text.as_bytes()).map_err(|e| e.to_string())?;
        Ok(pair)
    }

    /// The public half of the key pair, as browsers want it for `applicationServerKey`.
    pub fn public_key(&self) -> Result<String, String> {
        Ok(B64.encode(self.key_pair()?.public_key().public_key().to_bytes_uncompressed()))
    }

    fn list(&self) -> Vec<Subscription> {
        std::fs::read_to_string(self.dir.join("push-browsers.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn write(&self, list: &[Subscription]) {
        let _ = crate::store::private::folder(&self.dir);
        let tmp = self.dir.join("push-browsers.json.tmp");
        if crate::store::private::create(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, &serde_json::to_vec(list).unwrap_or_default())).is_ok() {
            let _ = std::fs::rename(tmp, self.dir.join("push-browsers.json"));
        }
    }

    /// Remembers a browser, as belonging to the paired browser `device`. False when what it
    /// sent is not a usable subscription.
    pub fn add(&self, mut sub: Subscription, device: &str) -> bool {
        sub.device = device.to_string();
        if device.is_empty() || sub.builder().is_none() {
            return false;
        }
        let _guard = self.lock.held();
        let all = self.list();
        // an address another paired browser subscribed with is that browser's: with it would
        // go its notifications and its choices
        if all.iter().any(|s| s.endpoint == sub.endpoint && !s.device.is_empty() && s.device != sub.device) {
            return false;
        }
        // the same browser again, with a new address or the old one: its choices stay
        if let Some(before) = all.iter().find(|s| s.endpoint == sub.endpoint).or_else(|| all.iter().find(|s| s.device == sub.device)) {
            sub.off = before.off.clone();
        } else {
            sub.off.clear();
        }
        // one address a paired browser
        let mut list: Vec<_> = all.into_iter().filter(|s| s.endpoint != sub.endpoint && s.device != sub.device).collect();
        list.push(sub);
        let extra = list.len().saturating_sub(MOST);
        self.write(&list[extra..]);
        true
    }

    /// The paired browser `device` turns its notifications off. Another browser's are not its to remove.
    pub fn remove(&self, endpoint: &str, device: &str) {
        let _guard = self.lock.held();
        let list: Vec<_> = self.list().into_iter().filter(|s| !(s.endpoint == endpoint && s.device == device)).collect();
        self.write(&list);
    }

    /// The watches the paired browser `device` switched off, or None when it has no
    /// notifications on at all.
    pub fn off_for(&self, device: &str) -> Option<Vec<String>> {
        self.list().into_iter().find(|s| s.device == device).map(|s| s.off)
    }

    /// The paired browser `device` wants, or no longer wants, to be told about `watch`.
    /// False when it has no notifications on.
    pub fn set_watch(&self, device: &str, watch: &str, on: bool) -> bool {
        let _guard = self.lock.held();
        let mut list = self.list();
        let Some(sub) = list.iter_mut().find(|s| s.device == device) else { return false };
        sub.off.retain(|id| id != watch);
        if !on {
            sub.off.push(watch.to_string());
        }
        self.write(&list);
        true
    }

    /// A watch is gone: no browser's choice about it is kept.
    pub fn forget_watch(&self, watch: &str) {
        let _guard = self.lock.held();
        let mut list = self.list();
        if list.iter().any(|s| s.off.iter().any(|id| id == watch)) {
            list.iter_mut().for_each(|s| s.off.retain(|id| id != watch));
            self.write(&list);
        }
    }

    /// Forgets every browser that does not belong to one of the paired ones in `paired`.
    pub fn keep_only(&self, paired: &[String]) {
        let _guard = self.lock.held();
        let all = self.list();
        let list: Vec<_> = all.iter().filter(|s| paired.contains(&s.device)).cloned().collect();
        if list.len() != all.len() {
            self.write(&list);
        }
    }

    /// Tells every browser that asked and is still paired (`paired` are the ids of those).
    /// The others are forgotten, and so is one that is gone for good.
    /// `url` is where a tap on the notification leads, relative to the page. Returns how many were told.
    pub fn send_all(&self, title: &str, body: &str, url: &str, paired: &[String]) -> usize {
        self.send(title, body, url, paired, &|_| true)
    }

    /// As `send_all`, about a change of `watch`: only to the browsers that may see that
    /// watch (`sees`, asked with the paired browser's id) and did not switch it off.
    pub fn send_for(&self, watch: &str, title: &str, body: &str, url: &str, paired: &[String], sees: &dyn Fn(&str) -> bool) -> usize {
        self.send(title, body, url, paired, &|sub| wanted(sub, watch, sees))
    }

    /// The addresses `send_for` would send to, without sending.
    pub fn would_tell(&self, watch: &str, paired: &[String], sees: &dyn Fn(&str) -> bool) -> Vec<String> {
        self.to(paired, &|sub| wanted(sub, watch, sees)).into_iter().map(|s| s.endpoint).collect()
    }

    /// The browsers a message goes to: those still paired (the others are forgotten here) that `to` picks.
    fn to(&self, paired: &[String], to: &dyn Fn(&Subscription) -> bool) -> Vec<Subscription> {
        self.keep_only(paired);
        self.list().into_iter().filter(|s| to(s)).collect()
    }

    fn send(&self, title: &str, body: &str, url: &str, paired: &[String], to: &dyn Fn(&Subscription) -> bool) -> usize {
        let list = self.to(paired, to);
        if list.is_empty() {
            return 0;
        }
        let Ok(pair) = self.key_pair() else { return 0 };
        let message = serde_json::json!({ "title": title, "body": body, "url": url }).to_string();
        let agent = crate::net::agent(Duration::from_secs(15), true);
        let mut told = 0;
        for sub in list {
            let Some(request) = sub.builder().and_then(|b| b.with_vapid(&pair, CONTACT).build(message.clone()).ok()) else { continue };
            match agent.run(request) {
                // only a plain yes counts: an answer that points elsewhere told nobody
                Ok(answer) if answer.status().is_success() => told += 1,
                Ok(_) => {}
                Err(ureq::Error::StatusCode(404 | 410)) => self.remove(&sub.endpoint, &sub.device),
                Err(_) => {}
            }
        }
        told
    }
}

/// Whether a browser is told about a change of `watch`: it may see the watch, and it did
/// not switch the watch off for itself.
fn wanted(sub: &Subscription, watch: &str, sees: &dyn Fn(&str) -> bool) -> bool {
    sees(&sub.device) && !sub.off.iter().any(|id| id == watch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_browser_chooses_the_watches_it_is_told_about() {
        let dir = temp("choice");
        let push = Push::new(dir.clone());
        assert!(!push.set_watch("phone", "w1", false), "no notifications on, nothing to choose");
        assert_eq!(push.off_for("phone"), None);
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/phone"), "phone") && push.add(browser("https://web.push.apple.com/tablet"), "tablet"));
        assert_eq!(push.off_for("phone"), Some(vec![]), "every watch is on to begin with, also one made later");
        assert!(push.set_watch("phone", "w1", false) && push.set_watch("phone", "w1", false) && push.set_watch("phone", "w2", false) && push.set_watch("phone", "w2", true));
        assert_eq!((push.off_for("phone"), push.off_for("tablet")), (Some(vec!["w1".to_string()]), Some(vec![])));
        // who is told about a change of w1, w2 and a watch made later; the tablet may not see w2
        let sees_w2 = |device: &str| device != "tablet";
        let told = |watch: &str, sees: &dyn Fn(&str) -> bool| push.list().iter().filter(|s| wanted(s, watch, sees)).map(|s| s.device.clone()).collect::<Vec<_>>();
        assert_eq!(told("w1", &|_| true), ["tablet"]);
        assert_eq!(told("w2", &sees_w2), ["phone"]);
        assert_eq!(told("made-later", &|_| true), ["phone", "tablet"]);
        // the page keeping the computer's list in step, or the browser's address changing, keeps the choice
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/phone"), "phone"));
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/phone-new"), "phone"));
        assert_eq!(push.off_for("phone"), Some(vec!["w1".to_string()]));
        assert_eq!(push.list().len(), 2, "one address a browser");
        // another paired browser cannot take that address over, with its notifications and choices
        assert!(!push.add(browser("https://fcm.googleapis.com/fcm/send/phone-new"), "tablet"), "the phone's address, handed in by the tablet");
        assert_eq!(push.off_for("phone"), Some(vec!["w1".to_string()]));
        assert_eq!(push.off_for("tablet"), Some(vec![]), "and the tablet keeps its own");
        assert_eq!(told("w2", &|_| true).len(), 2);
        // a deleted watch is dropped
        push.forget_watch("w1");
        assert_eq!(push.off_for("phone"), Some(vec![]));
        // notifications switched off and on again start with every watch on
        push.set_watch("phone", "w2", false);
        push.remove("https://fcm.googleapis.com/fcm/send/phone-new", "tablet");
        assert_eq!(push.off_for("phone"), Some(vec!["w2".to_string()]), "another browser cannot remove it");
        push.remove("https://fcm.googleapis.com/fcm/send/phone-new", "phone");
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/phone-3"), "phone"));
        assert_eq!(push.off_for("phone"), Some(vec![]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("region-watch-push-{name}-{}", crate::store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A subscription as a browser would send it, made with a fresh key.
    fn browser(endpoint: &str) -> Subscription {
        let key = ES256KeyPair::generate().public_key().public_key().to_bytes_uncompressed();
        Subscription { endpoint: endpoint.into(), keys: Keys { p256dh: B64.encode(key), auth: B64.encode([7u8; 16]) }, device: String::new(), off: Vec::new() }
    }

    /// The private key and the browsers' addresses and keys are nobody else's to read.
    #[cfg(unix)]
    #[test]
    fn the_key_and_the_browsers_are_kept_for_the_user_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = temp("private").join("made-by-the-app");
        let push = Push::new(dir.clone());
        push.public_key().unwrap();
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/abc"), "https://fcm.googleapis.com/fcm/send/abc"));
        assert_eq!((mode(&dir), mode(&dir.join("push-key.json")), mode(&dir.join("push-browsers.json"))), (0o700, 0o600, 0o600));
        // a list an earlier version left open is tightened when it is next written
        std::fs::set_permissions(dir.join("push-browsers.json"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/def"), "https://fcm.googleapis.com/fcm/send/def"));
        assert_eq!(mode(&dir.join("push-browsers.json")), 0o600);
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_key_pair_is_made_once_and_kept() {
        let dir = temp("keys");
        let first = Push::new(dir.clone()).public_key().unwrap();
        assert_eq!(B64.decode(&first).unwrap().len(), 65, "an uncompressed P-256 point");
        assert_eq!(Push::new(dir.clone()).public_key().unwrap(), first);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_real_push_addresses_are_kept_and_each_once() {
        let dir = temp("list");
        let push = Push::new(dir.clone());
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/abc"), "https://fcm.googleapis.com/fcm/send/abc"));
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/abc"), "https://fcm.googleapis.com/fcm/send/abc"), "the same browser again replaces itself");
        assert!(push.add(browser("https://fcm.googleapis.com/fcm/send/def"), "https://fcm.googleapis.com/fcm/send/def"));
        assert!(push.add(browser("https://updates.push.services.mozilla.com/wpush/v2/x"), "https://updates.push.services.mozilla.com/wpush/v2/x") && push.add(browser("https://db5p.notify.windows.com/w/?token=x"), "https://db5p.notify.windows.com/w/?token=x") && push.add(browser("https://web.push.apple.com/x"), "https://web.push.apple.com/x"));
        for known in ["https://updates.push.services.mozilla.com/wpush/v2/x", "https://db5p.notify.windows.com/w/?token=x", "https://web.push.apple.com/x"] {
            push.remove(known, known);
        }
        // a name of one's own can point anywhere, also back into the home network
        for bad in ["http://fcm.googleapis.com/fcm/send/x", "https://127.0.0.1/x", "https://localhost/x", "https://[::1]/x", "nonsense", "https://push.example.com/x", "https://fcm.googleapis.com.example.com/x", "https://evilnotify.windows.com/x", "https://notify.windows.com/x", "https://fcm.googleapis.com:8443/x", "https://router.lan/x"] {
            assert!(!push.add(browser(bad), bad), "{bad}");
        }
        let mut broken = browser("https://fcm.googleapis.com/fcm/send/ghi");
        broken.keys.auth = "short".into();
        assert!(!push.add(broken, "d1"));
        assert_eq!(push.list().iter().map(|s| s.endpoint.as_str()).collect::<Vec<_>>(), ["https://fcm.googleapis.com/fcm/send/abc", "https://fcm.googleapis.com/fcm/send/def"]);
        push.remove("https://fcm.googleapis.com/fcm/send/abc", "https://fcm.googleapis.com/fcm/send/abc");
        assert_eq!(push.list().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_message_is_encrypted_and_signed_for_the_browser() {
        let pair = ES256KeyPair::generate();
        let request = browser("https://fcm.googleapis.com/fcm/send/abc").builder().unwrap().with_vapid(&pair, CONTACT).build("hello").unwrap();
        assert_eq!(request.uri().to_string(), "https://fcm.googleapis.com/fcm/send/abc");
        assert_eq!(request.headers()["content-encoding"], "aes128gcm");
        assert!(request.headers()["authorization"].to_str().unwrap().starts_with("vapid t="));
        assert!(!request.body().windows(5).any(|w| w == b"hello"), "the text is not sent in the clear");
    }
}
