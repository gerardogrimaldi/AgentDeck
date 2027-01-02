//! Push notifications to paired phones (Web Push).
//!
//! A phone that has the page on its Home Screen over HTTPS can subscribe: the browser hands the
//! page an address at its push service (Apple's, Google's, Mozilla's or Microsoft's) and two
//! keys. The page gives them to the PC (`/api/push/subscribe`), and the PC sends each
//! notification there, encrypted for that phone (RFC 8291), so the push service only carries
//! bytes it can't read. Each request is signed with this PC's own key (VAPID, RFC 8292), made
//! once and kept in `state/push-vapid.p8`.
//!
//! Subscriptions are kept in `state/push.json`, each with the phone it belongs to: revoking a
//! phone drops its subscriptions. Only addresses at the known push services are accepted, so a
//! phone can't make this PC send requests anywhere else.

use anyhow::{bail, Context, Result};
use aws_lc_rs::{aead, agreement, hkdf, rand, signature};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One phone's subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    /// The paired phone (see `phone::Paired::id`).
    pub phone: String,
    pub endpoint: String,
    /// The browser's public key (P-256, uncompressed, base64url) and its auth secret.
    pub p256dh: String,
    pub auth: String,
    pub created: u64,
}

/// The push services a subscription may point at (the host, or a dot and the host).
const SERVICES: [&str; 6] = [
    "web.push.apple.com",
    "fcm.googleapis.com",
    "android.googleapis.com",
    "push.services.mozilla.com",
    "updates.push.services.mozilla.com",
    "notify.windows.com",
];

/// Who the PC is, for push services that want a contact (VAPID `sub`): the project, not the user.
const CONTACT: &str = "https://github.com/gerardogrimaldi/AgentDeck";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn subs_path(home: &Path) -> PathBuf {
    home.join("state").join("push.json")
}

fn last_path(home: &Path) -> PathBuf {
    home.join("state").join("push-last.json")
}

/// The last notification sent to each phone: (phone id → (console, when)), so the page can
/// open that console when it is brought up by a tap (an iPhone doesn't run the page's tap code
/// reliably).
pub fn last_sent(home: &Path, phone: &str) -> Option<(String, u64)> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(last_path(home)).ok()?).ok()?;
    let e = &v[phone];
    Some((e["target"].as_str()?.to_string(), e["at"].as_u64()?))
}

fn note_sent(home: &Path, phones: &[String], target: &str) {
    let mut v: serde_json::Value = std::fs::read_to_string(last_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    for p in phones {
        v[p.as_str()] = serde_json::json!({ "target": target, "at": now() });
    }
    let _ = std::fs::write(last_path(home), v.to_string());
}

fn vapid_path(home: &Path) -> PathBuf {
    home.join("state").join("push-vapid.p8")
}

/// The lock for `push.json` (the window and the background host both use it).
fn locked() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn list(home: &Path) -> Vec<Subscription> {
    std::fs::read_to_string(subs_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(home: &Path, v: &[Subscription]) -> Result<()> {
    std::fs::create_dir_all(home.join("state"))?;
    let tmp = subs_path(home).with_extension("json.tmp");
    crate::util::write_private(&tmp, serde_json::to_string_pretty(v)?.as_bytes())?;
    std::fs::rename(tmp, subs_path(home))?;
    Ok(())
}

/// Whether `endpoint` is an HTTPS address at one of the known push services.
pub fn allowed_endpoint(endpoint: &str) -> bool {
    let Some(rest) = endpoint.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // no user info, no port tricks
    if host.contains('@') || host.contains(':') || host.is_empty() {
        return false;
    }
    SERVICES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// Keep phone `phone`'s subscription (one per endpoint; a phone may have a few, one per copy).
pub fn subscribe(home: &Path, phone: &str, endpoint: &str, p256dh: &str, auth: &str) -> Result<()> {
    if !allowed_endpoint(endpoint) || endpoint.len() > 2048 {
        bail!("that isn't a push service address");
    }
    let key = b64d(p256dh).context("the phone's key")?;
    let secret = b64d(auth).context("the phone's secret")?;
    if key.len() != 65 || key[0] != 4 || secret.len() != 16 {
        bail!("the phone's keys aren't right");
    }
    let _g = locked();
    let mut v = list(home);
    v.retain(|s| s.endpoint != endpoint);
    // a few per phone at most: someone subscribing over and over doesn't grow the file
    while v.iter().filter(|s| s.phone == phone).count() >= 4 {
        if let Some(i) = v.iter().position(|s| s.phone == phone) {
            v.remove(i);
        }
    }
    v.push(Subscription {
        phone: phone.into(),
        endpoint: endpoint.into(),
        p256dh: p256dh.into(),
        auth: auth.into(),
        created: now(),
    });
    save(home, &v)
}

pub fn unsubscribe(home: &Path, phone: &str, endpoint: &str) {
    let _g = locked();
    let mut v = list(home);
    let before = v.len();
    v.retain(|s| !(s.phone == phone && s.endpoint == endpoint));
    if v.len() != before {
        let _ = save(home, &v);
    }
}

/// Drop the subscriptions of phones that aren't paired any more.
pub fn keep_only(home: &Path, phones: &[String]) {
    let _g = locked();
    let mut v = list(home);
    let before = v.len();
    v.retain(|s| phones.contains(&s.phone));
    if v.len() != before {
        let _ = save(home, &v);
    }
}

/// This PC's signing key for push requests, made the first time.
fn vapid_key(home: &Path) -> Result<signature::EcdsaKeyPair> {
    let alg = &signature::ECDSA_P256_SHA256_FIXED_SIGNING;
    if let Ok(der) = std::fs::read(vapid_path(home)) {
        if let Ok(k) = signature::EcdsaKeyPair::from_pkcs8(alg, &der) {
            return Ok(k);
        }
    }
    let rng = rand::SystemRandom::new();
    let doc = signature::EcdsaKeyPair::generate_pkcs8(alg, &rng)
        .map_err(|_| anyhow::anyhow!("couldn't make a key"))?;
    std::fs::create_dir_all(home.join("state"))?;
    crate::util::write_private(&vapid_path(home), doc.as_ref())?;
    signature::EcdsaKeyPair::from_pkcs8(alg, doc.as_ref())
        .map_err(|_| anyhow::anyhow!("couldn't read the key it made"))
}

/// The public half of the signing key, base64url: what the page subscribes with.
pub fn public_key(home: &Path) -> Result<String> {
    use signature::KeyPair;
    Ok(b64e(vapid_key(home)?.public_key().as_ref()))
}

/// What a notification says; the page's service worker shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Message<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// The console it is about ("space/pane"), opened when the notification is tapped.
    pub target: &'a str,
}

/// Send `msg` to every subscribed phone (or only phone `only`). Returns how many got it.
/// Subscriptions the push service says are gone are dropped.
pub fn send(home: &Path, msg: &Message, only: Option<&str>) -> usize {
    if muted(home, msg.target) {
        return 0;
    }
    let subs: Vec<Subscription> = list(home)
        .into_iter()
        .filter(|s| only.is_none_or(|p| s.phone == p))
        .collect();
    if subs.is_empty() {
        return 0;
    }
    let Ok(key) = vapid_key(home) else {
        return 0;
    };
    let payload = serde_json::to_vec(msg).unwrap_or_default();
    let mut sent = 0;
    let mut gone = Vec::new();
    let mut reached: Vec<String> = Vec::new();
    for s in &subs {
        match send_one(&key, s, &payload) {
            Ok(()) => {
                sent += 1;
                if !reached.contains(&s.phone) {
                    reached.push(s.phone.clone());
                }
            }
            Err(Gone) => gone.push(s.endpoint.clone()),
        }
    }
    if !msg.target.is_empty() && !reached.is_empty() {
        let _g = locked();
        note_sent(home, &reached, msg.target);
    }
    if !gone.is_empty() {
        let _g = locked();
        let mut v = list(home);
        v.retain(|s| !gone.contains(&s.endpoint));
        let _ = save(home, &v);
        crate::log::write(
            home,
            "phone",
            &format!(
                "dropped {} push subscription(s) the phone no longer has",
                gone.len()
            ),
        );
    }
    sent
}

/// Whether console `target` ("space/pane") is muted for phones, itself or its space.
pub fn muted(home: &Path, target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    let space = target.split('/').next().unwrap_or("");
    crate::store::Home::found_at(home)
        .load()
        .map(|c| c.settings.phone.mute)
        .unwrap_or_default()
        .iter()
        .any(|m| m == target || m == space)
}

/// The push service said the subscription is gone (or the send failed for good).
struct Gone;

fn send_one(
    key: &signature::EcdsaKeyPair,
    s: &Subscription,
    payload: &[u8],
) -> std::result::Result<(), Gone> {
    if !allowed_endpoint(&s.endpoint) {
        return Err(Gone);
    }
    let body = encrypt(&s.p256dh, &s.auth, payload).map_err(|_| Gone)?;
    let auth = vapid_header(key, &s.endpoint).map_err(|_| Gone)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    match agent
        .post(&s.endpoint)
        .header("Authorization", &auth)
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", "3600")
        .header("Urgency", "high")
        .send(&body[..])
    {
        Ok(r) => match r.status().as_u16() {
            200..=299 => Ok(()),
            // the phone unsubscribed, or the key changed: drop it
            404 | 410 | 403 => Err(Gone),
            _ => Ok(()), // the service is busy: try again next time, keep it
        },
        Err(_) => Ok(()), // no network now: keep it
    }
}

/// `vapid t=<signed token>, k=<public key>` for a request to `endpoint`.
fn vapid_header(key: &signature::EcdsaKeyPair, endpoint: &str) -> Result<String> {
    use signature::KeyPair;
    let rest = endpoint.strip_prefix("https://").context("not https")?;
    let host = rest.split('/').next().unwrap_or_default();
    let head = b64e(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({
        "aud": format!("https://{host}"),
        "exp": now() + 12 * 3600,
        "sub": CONTACT,
    });
    let body = b64e(claims.to_string().as_bytes());
    let signing_input = format!("{head}.{body}");
    let sig = key
        .sign(&rand::SystemRandom::new(), signing_input.as_bytes())
        .map_err(|_| anyhow::anyhow!("couldn't sign"))?;
    Ok(format!(
        "vapid t={signing_input}.{}, k={}",
        b64e(sig.as_ref()),
        b64e(key.public_key().as_ref())
    ))
}

/// A length for HKDF output.
struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf_expand(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Result<Vec<u8>> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(ikm);
    let info = [info];
    let okm = prk
        .expand(&info, Len(len))
        .map_err(|_| anyhow::anyhow!("hkdf"))?;
    let mut out = vec![0u8; len];
    okm.fill(&mut out).map_err(|_| anyhow::anyhow!("hkdf"))?;
    Ok(out)
}

/// The payload encrypted for the phone (RFC 8291, `aes128gcm`, one record).
pub fn encrypt(p256dh: &str, auth: &str, payload: &[u8]) -> Result<Vec<u8>> {
    let ua_public = b64d(p256dh).context("key")?;
    let auth_secret = b64d(auth).context("secret")?;
    let rng = rand::SystemRandom::new();
    let mine = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
        .map_err(|_| anyhow::anyhow!("key"))?;
    let as_public = mine
        .compute_public_key()
        .map_err(|_| anyhow::anyhow!("key"))?
        .as_ref()
        .to_vec();
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, ua_public.clone());
    let shared =
        agreement::agree_ephemeral(mine, &peer, anyhow::anyhow!("agree"), |s| Ok(s.to_vec()))?;
    // the input key: from the shared secret, the phone's auth secret and both public keys
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(&ua_public);
    key_info.extend_from_slice(&as_public);
    let ikm = hkdf_expand(&auth_secret, &shared, &key_info, 32)?;
    let mut salt = [0u8; 16];
    rand::SecureRandom::fill(&rng, &mut salt).map_err(|_| anyhow::anyhow!("random"))?;
    let cek = hkdf_expand(&salt, &ikm, b"Content-Encoding: aes128gcm\0", 16)?;
    let nonce = hkdf_expand(&salt, &ikm, b"Content-Encoding: nonce\0", 12)?;
    let mut data = payload.to_vec();
    data.push(2); // the last (only) record
    let k = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, &cek).map_err(|_| anyhow::anyhow!("aes"))?,
    );
    let n = aead::Nonce::try_assume_unique_for_key(&nonce).map_err(|_| anyhow::anyhow!("nonce"))?;
    k.seal_in_place_append_tag(n, aead::Aad::empty(), &mut data)
        .map_err(|_| anyhow::anyhow!("seal"))?;
    let mut out = salt.to_vec();
    out.extend_from_slice(&4096u32.to_be_bytes());
    out.push(as_public.len() as u8);
    out.extend_from_slice(&as_public);
    out.extend_from_slice(&data);
    Ok(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url without padding.
pub fn b64e(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..(c.len() + 1) {
            out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Standard base64 with padding (PowerShell's -EncodedCommand wants this one).
pub fn b64_std(data: &[u8]) -> String {
    let mut s = b64e(data).replace('-', "+").replace('_', "/");
    while !s.len().is_multiple_of(4) {
        s.push('=');
    }
    s
}

/// base64url (or plain base64), padding optional.
pub fn b64d(s: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for ch in s.trim().trim_end_matches('=').bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_round_trip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\xff\xfe\x00"] {
            assert_eq!(b64d(&b64e(data)).unwrap(), data);
        }
        assert_eq!(b64e(b"\xfb\xff"), "-_8");
        assert_eq!(b64_std(b"Man"), "TWFu");
        assert_eq!(b64_std(b"Ma"), "TWE=");
        assert_eq!(b64_std(b"\xfb\xff"), "+/8=");
    }

    #[test]
    fn only_push_services() {
        assert!(allowed_endpoint("https://web.push.apple.com/QAbc"));
        assert!(allowed_endpoint("https://fcm.googleapis.com/fcm/send/x"));
        assert!(allowed_endpoint(
            "https://wns2-by3p.notify.windows.com/w/?token=x"
        ));
        assert!(!allowed_endpoint("http://web.push.apple.com/x"));
        assert!(!allowed_endpoint("https://evil.com/web.push.apple.com"));
        assert!(!allowed_endpoint("https://web.push.apple.com.evil.com/x"));
        assert!(!allowed_endpoint("https://user@web.push.apple.com/x"));
        assert!(!allowed_endpoint("https://web.push.apple.com:8443/x"));
        assert!(!allowed_endpoint("https://127.0.0.1/x"));
    }

    /// Decrypt as a browser would, to check `encrypt` against RFC 8291.
    #[test]
    fn a_phone_can_read_what_is_sent() {
        let rng = rand::SystemRandom::new();
        let ua = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let ua_pub = ua.compute_public_key().unwrap().as_ref().to_vec();
        let auth = [7u8; 16];
        let msg = br#"{"title":"claude needs you"}"#;
        let body = encrypt(&b64e(&ua_pub), &b64e(&auth), msg).unwrap();
        let salt = &body[..16];
        let idlen = body[20] as usize;
        let as_pub = body[21..21 + idlen].to_vec();
        let mut ct = body[21 + idlen..].to_vec();
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_pub.clone());
        let shared = agreement::agree_ephemeral(ua, &peer, (), |s| Ok(s.to_vec())).unwrap();
        let mut info = b"WebPush: info\0".to_vec();
        info.extend_from_slice(&ua_pub);
        info.extend_from_slice(&as_pub);
        let ikm = hkdf_expand(&auth, &shared, &info, 32).unwrap();
        let cek = hkdf_expand(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16).unwrap();
        let nonce = hkdf_expand(salt, &ikm, b"Content-Encoding: nonce\0", 12).unwrap();
        let k = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let plain = k
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(&nonce).unwrap(),
                aead::Aad::empty(),
                &mut ct,
            )
            .unwrap();
        assert_eq!(&plain[..plain.len() - 1], msg);
        assert_eq!(plain[plain.len() - 1], 2);
    }

    #[test]
    fn the_signed_token_checks_out() {
        use signature::KeyPair;
        let home = std::env::temp_dir().join(format!("agentdeck-push-{}", std::process::id()));
        let key = vapid_key(&home).unwrap();
        let h = vapid_header(&key, "https://web.push.apple.com/abc").unwrap();
        let t = h
            .strip_prefix("vapid t=")
            .unwrap()
            .split(", k=")
            .next()
            .unwrap();
        let (input, sig) = t.rsplit_once('.').unwrap();
        let pub_key = signature::UnparsedPublicKey::new(
            &signature::ECDSA_P256_SHA256_FIXED,
            key.public_key().as_ref().to_vec(),
        );
        assert!(pub_key
            .verify(input.as_bytes(), &b64d(sig).unwrap())
            .is_ok());
        let claims = b64d(input.split('.').nth(1).unwrap()).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        // the same key the next time
        assert_eq!(public_key(&home).unwrap(), b64e(key.public_key().as_ref()));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn muted_spaces_and_consoles() {
        let home = std::env::temp_dir().join(format!("agentdeck-mute-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("agentdeck.toml"),
            "version = 1\n\n[settings.phone]\nmute = [\"work\", \"home/api\"]\n",
        )
        .unwrap();
        assert!(muted(&home, "work/claude"), "the whole space");
        assert!(muted(&home, "home/api"), "one console");
        assert!(!muted(&home, "home/ui"));
        assert!(!muted(&home, ""), "not about a console: never muted");
        let _ = std::fs::remove_dir_all(&home);
    }
}
