//! QR pairing: a member device gives a new device the vault identity (spec, "Joining a device").
//!
//! 1. The member shows a pairing code (as a QR code and as text) with a pairing id, a one-time 256-bit
//!    secret, an ephemeral X25519 public key and the time it was made.
//! 2. The new device writes a hello record to the rendezvous: its own ephemeral public key, and its name
//!    and platform sealed under a key from the secret. Only a device that read the code can write one.
//! 3. Both devices derive a session key and a 6-digit code from X25519 plus the secret, over the whole
//!    transcript. The new device shows the code, and the user types it on the member device.
//! 4. If it matches, the member writes a seal record: `keys.json` without Touch ID, sealed under the session
//!    key. The new device still needs the passphrase to open it.
//!
//! The rendezvous is a CloudKit zone in the user's private database. Its record names are HMACs under the
//! secret, and both records live for 5 minutes. The seal goes as soon as the new device reads it. The hello
//! stays until the code expires, so a second use of the same code finds its name taken and fails.
//! Nothing here touches iCloud Keychain.

use std::sync::Mutex;

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle_eq::equal;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{
    error::{AppError, Result},
    vault::crypto::random,
};

/// How long a pairing code works, from when the member made it.
pub const LIFETIME_MS: u64 = 5 * 60 * 1000;
/// The text form starts with this. The rest is uppercase hex, so a QR code holds it in alphanumeric mode.
const PREFIX: &str = "NURA1";
const VERSION: u8 = 1;
const ID: usize = 16;
const NONCE: usize = 24;
/// The pairing code's bytes: version, id, secret, member key, time.
const TICKET: usize = 1 + ID + 32 + 32 + 8;
/// The most a hello or seal record may hold. `keys.json` is under 2 KiB.
const MAX_RECORD: usize = 64 * 1024;

/// The zone that holds the rendezvous records. Every device of one Apple ID uses the same one, and its
/// name says nothing about the vault.
pub fn zone() -> String {
    hex::encode(Sha256::digest(b"nura/pairing/zone/v1"))
}

/// Where the member and the new device meet: two records by name in the user's private iCloud database.
pub trait Rendezvous {
    /// Saves a new record. `false` when a record already has that name.
    fn put(&self, name: &str, bytes: &[u8]) -> Result<bool>;
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>>;
    /// Removes a record that may already be gone.
    fn delete(&self, name: &str) -> Result<()>;
}

/// What a new device says about itself. The member shows it before the user confirms.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub name: String,
    pub platform: String,
}

/// What the pairing code carries.
struct Ticket {
    id: [u8; ID],
    secret: Zeroizing<[u8; 32]>,
    member: [u8; 32],
    created_ms: u64,
}

impl Ticket {
    fn encode(&self) -> String {
        let mut bytes = Zeroizing::new(Vec::with_capacity(TICKET));
        bytes.push(VERSION);
        bytes.extend_from_slice(&self.id);
        bytes.extend_from_slice(&*self.secret);
        bytes.extend_from_slice(&self.member);
        bytes.extend_from_slice(&self.created_ms.to_be_bytes());
        format!("{PREFIX}{}", hex::encode_upper(&*bytes))
    }

    /// Reads a pairing code typed, pasted or scanned. Spaces and case don't matter.
    fn parse(text: &str) -> Result<Self> {
        let clean: Zeroizing<String> =
            Zeroizing::new(text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase());
        let rest = clean.strip_prefix(PREFIX).ok_or(AppError::PairInvalid)?;
        let bytes = Zeroizing::new(hex::decode(rest).map_err(|_| AppError::PairInvalid)?);
        if bytes.len() != TICKET || bytes[0] != VERSION {
            return Err(AppError::PairInvalid);
        }
        let take = |from: usize, to: usize| -> [u8; 32] { bytes[from..to].try_into().unwrap_or([0; 32]) };
        let mut id = [0; ID];
        id.copy_from_slice(&bytes[1..1 + ID]);
        let secret = Zeroizing::new(take(1 + ID, 1 + ID + 32));
        let member = take(1 + ID + 32, 1 + ID + 64);
        let created_ms =
            u64::from_be_bytes(bytes[1 + ID + 64..].try_into().map_err(|_| AppError::PairInvalid)?);
        Ok(Self { id, secret, member, created_ms })
    }

    fn expires_ms(&self) -> u64 {
        self.created_ms.saturating_add(LIFETIME_MS)
    }

    fn expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_ms()
    }

    /// A record name: `HMAC(secret, purpose | id)`, 64 hex digits like every other name Nura gives CloudKit.
    fn name(&self, purpose: &str) -> String {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&*self.secret).expect("HMAC takes any key length");
        mac.update(b"nura/pair/v1/name/");
        mac.update(purpose.as_bytes());
        mac.update(&self.id);
        hex::encode(mac.finalize().into_bytes())
    }

    fn hello_name(&self) -> String {
        self.name("hello")
    }

    fn seal_name(&self) -> String {
        self.name("seal")
    }

    /// The key a hello is sealed under. Only a device that read the code has it.
    fn hello_key(&self) -> Zeroizing<[u8; 32]> {
        expand(&*self.secret, &self.id, "nura/pair/v1/hello")
    }
}

fn expand(ikm: &[u8], salt: &[u8], info: &str) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info.as_bytes(), &mut *out)
        .expect("32 bytes is a valid HKDF length");
    out
}

/// Authenticated data: each part with its length in front.
fn aad(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = b"nura/pair/v1".to_vec();
    for part in parts {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

fn seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let nonce: [u8; NONCE] = random();
    let sealed = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| AppError::Storage)?;
    let mut out = Vec::with_capacity(1 + NONCE + sealed.len());
    out.push(VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn open(key: &[u8; 32], aad: &[u8], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if bytes.len() <= 1 + NONCE || bytes.len() > MAX_RECORD || bytes[0] != VERSION {
        return Err(AppError::Damaged);
    }
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(&bytes[1..1 + NONCE]), Payload { msg: &bytes[1 + NONCE..], aad })
        .map(Zeroizing::new)
        .map_err(|_| AppError::Damaged)
}

/// A hello record: the new device's public key, then its sealed name and platform.
fn hello_bytes(ticket: &Ticket, joiner: &[u8; 32], hello: &Hello) -> Result<Vec<u8>> {
    let plain = Zeroizing::new(serde_json::to_vec(hello).map_err(|_| AppError::Storage)?);
    let sealed = seal(&ticket.hello_key(), &aad(&[b"hello", &ticket.id, joiner]), &plain)?;
    Ok([joiner.as_slice(), &sealed].concat())
}

fn read_hello(ticket: &Ticket, bytes: &[u8]) -> Result<([u8; 32], Hello)> {
    let joiner: [u8; 32] = bytes.get(..32).and_then(|b| b.try_into().ok()).ok_or(AppError::Damaged)?;
    let plain = open(&ticket.hello_key(), &aad(&[b"hello", &ticket.id, &joiner]), &bytes[32..])?;
    let hello: Hello = serde_json::from_slice(&plain).map_err(|_| AppError::Damaged)?;
    if hello.name.chars().count() > 200 || hello.platform.len() > 20 {
        return Err(AppError::Damaged);
    }
    Ok((joiner, hello))
}

/// What both sides derive once they hold both public keys: the key the identity is sealed under, the code
/// both screens show, and the transcript hash the seal is bound to.
struct Session {
    key: Zeroizing<[u8; 32]>,
    code: String,
    transcript: [u8; 32],
}

fn session(ticket: &Ticket, shared: &[u8; 32], joiner: &[u8; 32], hello: &[u8]) -> Session {
    let mut hash = Sha256::new();
    for part in [
        b"nura/pair/v1/transcript".as_slice(),
        &ticket.id,
        &ticket.member,
        joiner,
        &ticket.created_ms.to_be_bytes(),
        hello,
    ] {
        hash.update((part.len() as u32).to_be_bytes());
        hash.update(part);
    }
    let transcript: [u8; 32] = hash.finalize().into();
    let ikm = Zeroizing::new([shared.as_slice(), &*ticket.secret].concat());
    let key = expand(&ikm, &transcript, "nura/pair/v1/seal");
    let digits = expand(&ikm, &transcript, "nura/pair/v1/code");
    let number = u32::from_be_bytes([digits[0], digits[1], digits[2], digits[3]]) % 1_000_000;
    Session { key, code: format!("{number:06}"), transcript }
}

/// What the seal record holds: the vault identity, or a refusal.
#[derive(Serialize, Deserialize)]
struct Sealed {
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<serde_json::Value>,
}

fn seal_record(ticket: &Ticket, session: &Session, plain: &Sealed) -> Result<Vec<u8>> {
    let text = Zeroizing::new(serde_json::to_vec(plain).map_err(|_| AppError::Storage)?);
    seal(&session.key, &aad(&[b"seal", &ticket.id, &session.transcript]), &text)
}

/// Where a pairing on the member device stands.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "stage")]
pub enum OfferStage {
    /// The code is showing. No device has used it yet.
    Waiting,
    /// A device used the code. The user types the code it shows.
    Confirm { device: Hello },
    /// The identity is sealed. The new device hasn't picked it up yet.
    Sent { device: Hello },
    /// The new device has the identity.
    Done { device: Hello },
}

enum Step {
    Waiting,
    Confirm {
        hello: Hello,
        session: Session,
    },
    Sent {
        hello: Hello,
    },
    Done {
        hello: Hello,
    },
    /// Ended: a wrong code, or cancelled. Only the cleanup at expiry is left.
    Ended,
}

/// A pairing code this device showed, as a member.
pub struct Offer {
    ticket: Ticket,
    ephemeral: StaticSecret,
    step: Step,
}

impl Offer {
    pub fn new(now_ms: u64) -> Self {
        let ephemeral = StaticSecret::from(random::<32>());
        let member = *PublicKey::from(&ephemeral).as_bytes();
        let ticket = Ticket { id: random(), secret: Zeroizing::new(random()), member, created_ms: now_ms };
        Self { ticket, ephemeral, step: Step::Waiting }
    }

    /// The text form of the pairing code, which the QR code holds.
    pub fn code_text(&self) -> Zeroizing<String> {
        Zeroizing::new(self.ticket.encode())
    }

    pub fn expires_ms(&self) -> u64 {
        self.ticket.expires_ms()
    }

    fn stage(&self) -> Result<OfferStage> {
        Ok(match &self.step {
            Step::Waiting => OfferStage::Waiting,
            Step::Confirm { hello, .. } => OfferStage::Confirm { device: hello.clone() },
            Step::Sent { hello } => OfferStage::Sent { device: hello.clone() },
            Step::Done { hello } => OfferStage::Done { device: hello.clone() },
            Step::Ended => return Err(AppError::PairRefused),
        })
    }

    /// Looks for the new device's hello, or for the new device having taken the identity. After the code
    /// expires, the rendezvous records are deleted, and a pairing that didn't finish fails with
    /// `PairExpired`.
    pub fn poll(&mut self, rendezvous: &dyn Rendezvous, now_ms: u64) -> Result<OfferStage> {
        if self.ticket.expired(now_ms) {
            self.clean_up(rendezvous)?;
            return match &self.step {
                Step::Done { hello } => Ok(OfferStage::Done { device: hello.clone() }),
                _ => Err(AppError::PairExpired),
            };
        }
        match &self.step {
            Step::Waiting => {
                if let Some(bytes) = rendezvous.get(&self.ticket.hello_name())? {
                    let (joiner, hello) = read_hello(&self.ticket, &bytes)?;
                    let shared = self.ephemeral.diffie_hellman(&PublicKey::from(joiner));
                    if !shared.was_contributory() {
                        return Err(AppError::Damaged);
                    }
                    let session = session(&self.ticket, shared.as_bytes(), &joiner, &bytes);
                    self.step = Step::Confirm { hello, session };
                }
            }
            Step::Sent { hello } => {
                // The new device deletes the seal once it has it.
                if rendezvous.get(&self.ticket.seal_name())?.is_none() {
                    self.step = Step::Done { hello: hello.clone() };
                }
            }
            _ => {}
        }
        self.stage()
    }

    /// The user typed the code the new device shows. A match seals `identity` to the new device. Any
    /// other code ends this pairing, tells the new device, and fails with `PairWrongCode`: a second try
    /// needs a new code.
    pub fn confirm(
        &mut self,
        rendezvous: &dyn Rendezvous,
        typed: &str,
        identity: impl FnOnce() -> Result<serde_json::Value>,
        now_ms: u64,
    ) -> Result<OfferStage> {
        if self.ticket.expired(now_ms) {
            self.clean_up(rendezvous)?;
            return Err(AppError::PairExpired);
        }
        let Step::Confirm { session, .. } = &self.step else { return self.stage() };
        let typed: String = typed.chars().filter(char::is_ascii_digit).collect();
        if !equal(typed.as_bytes(), session.code.as_bytes()) {
            let refusal = seal_record(&self.ticket, session, &Sealed { ok: false, identity: None })?;
            self.step = Step::Ended;
            // The new device hears about it. If this fails, it waits until the code expires.
            let _ = rendezvous.put(&self.ticket.seal_name(), &refusal);
            return Err(AppError::PairWrongCode);
        }
        let identity = identity()?;
        let bytes = seal_record(&self.ticket, session, &Sealed { ok: true, identity: Some(identity) })?;
        if !rendezvous.put(&self.ticket.seal_name(), &bytes)? {
            self.step = Step::Ended;
            return Err(AppError::PairUsed);
        }
        let Step::Confirm { hello, .. } = std::mem::replace(&mut self.step, Step::Ended) else {
            return Err(AppError::Storage);
        };
        self.step = Step::Sent { hello };
        self.stage()
    }

    /// Stops this pairing. The sealed identity, if any, is deleted now. The hello stays until the code
    /// expires, so the code can't be used again.
    pub fn cancel(&mut self, rendezvous: &dyn Rendezvous) -> Result<()> {
        if !matches!(self.step, Step::Done { .. }) {
            self.step = Step::Ended;
        }
        rendezvous.delete(&self.ticket.seal_name())
    }

    /// Deletes both rendezvous records.
    pub fn clean_up(&mut self, rendezvous: &dyn Rendezvous) -> Result<()> {
        rendezvous.delete(&self.ticket.seal_name())?;
        rendezvous.delete(&self.ticket.hello_name())
    }

    /// The names of both rendezvous records, for the cleanup a later launch does.
    pub fn names(&self) -> [String; 2] {
        [self.ticket.hello_name(), self.ticket.seal_name()]
    }
}

/// The names of both rendezvous records of a pairing code, for the live check that they are gone.
#[cfg(feature = "live")]
pub fn names_of(text: &str) -> Result<[String; 2]> {
    let ticket = Ticket::parse(text)?;
    Ok([ticket.hello_name(), ticket.seal_name()])
}

/// A pairing on the new device, after it read the code.
pub struct Joining {
    ticket: Ticket,
    session: Session,
    identity: Option<Zeroizing<String>>,
}

impl Joining {
    /// Reads a pairing code, writes the hello, and gives back the 6-digit code to show.
    pub fn start(rendezvous: &dyn Rendezvous, text: &str, me: &Hello, now_ms: u64) -> Result<Self> {
        let ticket = Ticket::parse(text)?;
        if ticket.expired(now_ms) {
            return Err(AppError::PairExpired);
        }
        let ephemeral = StaticSecret::from(random::<32>());
        let joiner = *PublicKey::from(&ephemeral).as_bytes();
        let shared = ephemeral.diffie_hellman(&PublicKey::from(ticket.member));
        if !shared.was_contributory() {
            return Err(AppError::PairInvalid);
        }
        let hello = hello_bytes(&ticket, &joiner, me)?;
        if !rendezvous.put(&ticket.hello_name(), &hello)? {
            return Err(AppError::PairUsed);
        }
        let session = session(&ticket, shared.as_bytes(), &joiner, &hello);
        Ok(Self { ticket, session, identity: None })
    }

    /// The code both screens show.
    pub fn code(&self) -> &str {
        &self.session.code
    }

    pub fn expires_ms(&self) -> u64 {
        self.ticket.expires_ms()
    }

    /// Looks for the sealed identity. `true` once this device has it. The seal record is deleted then.
    pub fn poll(&mut self, rendezvous: &dyn Rendezvous, now_ms: u64) -> Result<bool> {
        if self.identity.is_some() {
            return Ok(true);
        }
        let Some(bytes) = rendezvous.get(&self.ticket.seal_name())? else {
            if self.ticket.expired(now_ms) {
                return Err(AppError::PairExpired);
            }
            return Ok(false);
        };
        let plain =
            open(&self.session.key, &aad(&[b"seal", &self.ticket.id, &self.session.transcript]), &bytes)?;
        rendezvous.delete(&self.ticket.seal_name())?;
        let sealed: Sealed = serde_json::from_slice(&plain).map_err(|_| AppError::Damaged)?;
        match (sealed.ok, sealed.identity) {
            (true, Some(identity)) => {
                let text = serde_json::to_string(&identity).map_err(|_| AppError::Damaged)?;
                self.identity = Some(Zeroizing::new(text));
                Ok(true)
            }
            _ => Err(AppError::PairRefused),
        }
    }

    /// The vault identity the member sealed, once `poll` returned `true`.
    pub fn identity(&self) -> Option<&str> {
        self.identity.as_deref().map(String::as_str)
    }
}

/// Compares two byte strings in time that depends only on their length.
mod subtle_eq {
    pub fn equal(a: &[u8], b: &[u8]) -> bool {
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

/// The pairing this app runs, one at a time: as a member, or as the new device.
pub enum Current {
    Offer(Offer),
    Joining(Joining),
}

pub static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

pub fn current() -> std::sync::MutexGuard<'static, Option<Current>> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The rendezvous records of pairings that ended before their code expired, with when it expires. Each
/// keeps its hello until then, so the code can't be used again, and the worker deletes both records after.
/// A quit before that leaves them to the sweep at the next launch.
static LEFT: Mutex<Vec<([String; 2], u64)>> = Mutex::new(vec![]);

fn left() -> std::sync::MutexGuard<'static, Vec<([String; 2], u64)>> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hands an ended pairing's records to the cleanup at expiry.
pub fn retire(offer: &Offer) {
    left().push((offer.names(), offer.expires_ms()));
}

/// Whether a retired pairing's code has expired, so `tidy` has work.
pub fn tidy_due(now_ms: u64) -> bool {
    left().iter().any(|(_, expires)| *expires <= now_ms)
}

/// Deletes the rendezvous records of retired pairings whose code expired. One that fails stays for the
/// next try.
pub fn tidy(rendezvous: &dyn Rendezvous, now_ms: u64) {
    let due: Vec<([String; 2], u64)> = {
        let mut all = left();
        let (due, wait) = all.drain(..).partition(|(_, expires)| *expires <= now_ms);
        *all = wait;
        due
    };
    for (names, expires) in due {
        if names.iter().any(|name| rendezvous.delete(name).is_err()) {
            left().push((names, expires));
        }
    }
}

/// A QR code for the pairing text, as an SVG path of its dark modules on a `size` by `size` grid with a
/// 4-module quiet zone.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Qr {
    pub size: usize,
    pub path: String,
}

pub fn qr(text: &str) -> Result<Qr> {
    let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|_| AppError::Storage)?;
    let width = code.width();
    let colors = code.to_colors();
    let mut path = String::new();
    for (n, color) in colors.iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (x, y) = (n % width + 4, n / width + 4);
            path.push_str(&format!("M{x} {y}h1v1h-1z"));
        }
    }
    Ok(Qr { size: width + 8, path })
}

#[cfg(test)]
pub mod tests {
    use std::{cell::RefCell, collections::BTreeMap};

    use super::*;

    /// The rendezvous zone, in memory.
    #[derive(Default)]
    pub struct FakeRendezvous {
        pub records: RefCell<BTreeMap<String, Vec<u8>>>,
    }

    impl Rendezvous for FakeRendezvous {
        fn put(&self, name: &str, bytes: &[u8]) -> Result<bool> {
            let mut records = self.records.borrow_mut();
            if records.contains_key(name) {
                return Ok(false);
            }
            records.insert(name.to_owned(), bytes.to_vec());
            Ok(true)
        }

        fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
            Ok(self.records.borrow().get(name).cloned())
        }

        fn delete(&self, name: &str) -> Result<()> {
            self.records.borrow_mut().remove(name);
            Ok(())
        }
    }

    pub fn mac(name: &str) -> Hello {
        Hello { name: name.into(), platform: "mac".into() }
    }

    const NOW: u64 = 1_800_000_000_000;

    fn identity() -> Result<serde_json::Value> {
        Ok(serde_json::json!({ "vault_id": "v", "passphrase": "wrapped" }))
    }

    fn joined(cloud: &FakeRendezvous) -> (Offer, Joining) {
        let mut offer = Offer::new(NOW);
        assert_eq!(offer.poll(cloud, NOW).unwrap(), OfferStage::Waiting);
        let joining = Joining::start(cloud, &offer.code_text(), &mac("Studio"), NOW + 1000).unwrap();
        (offer, joining)
    }

    #[test]
    fn the_new_device_gets_the_identity_after_the_code_is_confirmed_and_the_seal_is_deleted() {
        let cloud = FakeRendezvous::default();
        let (mut offer, mut joining) = joined(&cloud);
        assert_eq!(joining.code().len(), 6);
        assert!(!joining.poll(&cloud, NOW + 2000).unwrap());
        assert_eq!(offer.poll(&cloud, NOW + 2000).unwrap(), OfferStage::Confirm { device: mac("Studio") });
        let Step::Confirm { session, .. } = &offer.step else { panic!() };
        assert_eq!(session.code, joining.code(), "both screens show one code");
        let shown = format!("{} {}", &joining.code()[..3], &joining.code()[3..]);
        assert_eq!(
            offer.confirm(&cloud, &shown, identity, NOW + 3000).unwrap(),
            OfferStage::Sent { device: mac("Studio") }
        );
        assert!(joining.poll(&cloud, NOW + 4000).unwrap());
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(joining.identity().unwrap()).unwrap(),
            identity().unwrap()
        );
        assert!(cloud.get(&offer.names()[1]).unwrap().is_none(), "the sealed identity is gone once read");
        assert_eq!(offer.poll(&cloud, NOW + 5000).unwrap(), OfferStage::Done { device: mac("Studio") });
        // The hello holds the name until the code expires, then the member deletes it too.
        assert!(cloud.get(&offer.names()[0]).unwrap().is_some());
        assert_eq!(
            offer.poll(&cloud, NOW + LIFETIME_MS).unwrap(),
            OfferStage::Done { device: mac("Studio") }
        );
        assert!(cloud.records.borrow().is_empty(), "both rendezvous records are deleted at expiry");
    }

    #[test]
    fn a_wrong_code_ends_the_pairing_on_both_devices_and_shares_nothing() {
        let cloud = FakeRendezvous::default();
        let (mut offer, mut joining) = joined(&cloud);
        offer.poll(&cloud, NOW + 2000).unwrap();
        let wrong = format!("{:06}", (joining.code().parse::<u32>().unwrap() + 1) % 1_000_000);
        let mut asked = false;
        let result = offer.confirm(
            &cloud,
            &wrong,
            || {
                asked = true;
                identity()
            },
            NOW + 3000,
        );
        assert_eq!(result, Err(AppError::PairWrongCode));
        assert!(!asked, "the identity is never read for a wrong code");
        assert_eq!(joining.poll(&cloud, NOW + 4000), Err(AppError::PairRefused));
        assert_eq!(joining.identity(), None);
        // The right code no longer works on this pairing.
        let right = joining.code().to_owned();
        assert_eq!(offer.confirm(&cloud, &right, identity, NOW + 5000), Err(AppError::PairRefused));
        assert_eq!(offer.poll(&cloud, NOW + 5000), Err(AppError::PairRefused));
    }

    #[test]
    fn a_code_older_than_five_minutes_fails_on_both_devices_and_the_records_go() {
        let cloud = FakeRendezvous::default();
        let offer = Offer::new(NOW);
        let late = NOW + LIFETIME_MS;
        assert_eq!(
            Joining::start(&cloud, &offer.code_text(), &mac("Late"), late).err(),
            Some(AppError::PairExpired)
        );
        assert!(cloud.records.borrow().is_empty(), "nothing was written for an expired code");
        // Used in time, but confirmed too late.
        let (mut offer, mut joining) = joined(&cloud);
        offer.poll(&cloud, NOW + 2000).unwrap();
        let code = joining.code().to_owned();
        assert_eq!(offer.confirm(&cloud, &code, identity, late), Err(AppError::PairExpired));
        assert!(cloud.records.borrow().is_empty(), "the member deleted the hello at expiry");
        assert_eq!(joining.poll(&cloud, late), Err(AppError::PairExpired));
        // A member that only polls cleans up the same way.
        let (mut offer, _joining) = joined(&cloud);
        assert_eq!(offer.poll(&cloud, late), Err(AppError::PairExpired));
        assert!(cloud.records.borrow().is_empty());
    }

    #[test]
    fn a_second_use_of_the_same_code_fails() {
        let cloud = FakeRendezvous::default();
        let (mut offer, mut joining) = joined(&cloud);
        let text = offer.code_text();
        assert_eq!(Joining::start(&cloud, &text, &mac("Other"), NOW + 1500).err(), Some(AppError::PairUsed));
        offer.poll(&cloud, NOW + 2000).unwrap();
        let code = joining.code().to_owned();
        offer.confirm(&cloud, &code, identity, NOW + 3000).unwrap();
        assert!(joining.poll(&cloud, NOW + 4000).unwrap());
        // After it worked, the code is still taken until it expires.
        assert_eq!(Joining::start(&cloud, &text, &mac("Other"), NOW + 6000).err(), Some(AppError::PairUsed));
        assert_eq!(
            Joining::start(&cloud, &text, &mac("Other"), NOW + LIFETIME_MS).err(),
            Some(AppError::PairExpired)
        );
    }

    #[test]
    fn a_hello_or_seal_from_anyone_without_the_code_is_refused() {
        let cloud = FakeRendezvous::default();
        let mut offer = Offer::new(NOW);
        // Someone who knows the record name but not the secret can't write a hello that opens.
        let mut other = Ticket::parse(&offer.code_text()).unwrap();
        other.secret = Zeroizing::new([9; 32]);
        let fake = hello_bytes(&other, &[5; 32], &mac("Intruder")).unwrap();
        cloud.put(&offer.ticket.hello_name(), &fake).unwrap();
        assert_eq!(offer.poll(&cloud, NOW + 1000), Err(AppError::Damaged));
        // A changed seal doesn't open on the new device.
        let cloud = FakeRendezvous::default();
        let (mut offer, mut joining) = joined(&cloud);
        offer.poll(&cloud, NOW + 2000).unwrap();
        let code = joining.code().to_owned();
        offer.confirm(&cloud, &code, identity, NOW + 3000).unwrap();
        let name = offer.names()[1].clone();
        let mut bytes = cloud.get(&name).unwrap().unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        cloud.records.borrow_mut().insert(name, bytes);
        assert_eq!(joining.poll(&cloud, NOW + 4000), Err(AppError::Damaged));
    }

    #[test]
    fn an_ended_pairing_keeps_its_hello_until_the_code_expires_and_then_both_records_go() {
        let cloud = FakeRendezvous::default();
        let (mut offer, mut joining) = joined(&cloud);
        offer.poll(&cloud, NOW + 2000).unwrap();
        let code = joining.code().to_owned();
        offer.confirm(&cloud, &code, identity, NOW + 3000).unwrap();
        assert!(joining.poll(&cloud, NOW + 4000).unwrap());
        retire(&offer);
        let mine =
            |cloud: &FakeRendezvous| offer.names().iter().filter(|n| cloud.get(n).unwrap().is_some()).count();
        tidy(&cloud, NOW + 5000);
        assert_eq!(mine(&cloud), 1, "the hello still holds the name");
        assert!(tidy_due(NOW + LIFETIME_MS));
        tidy(&cloud, NOW + LIFETIME_MS);
        assert_eq!(mine(&cloud), 0);
        assert!(!left().iter().any(|(names, _)| names == &offer.names()));
    }

    #[test]
    fn the_code_text_round_trips_and_anything_else_is_refused() {
        let offer = Offer::new(NOW);
        let text = offer.code_text();
        assert!(text.starts_with(PREFIX) && text.len() == PREFIX.len() + 2 * TICKET);
        let spaced: String = text.to_lowercase().chars().flat_map(|c| [c, ' ']).collect();
        let back = Ticket::parse(&spaced).unwrap();
        assert_eq!(
            (back.id, *back.secret, back.member, back.created_ms),
            (offer.ticket.id, *offer.ticket.secret, offer.ticket.member, NOW)
        );
        for bad in [
            "",
            "NURA1",
            "hello",
            &text[..text.len() - 2],
            &format!("{}00", *text),
            &text.replace(PREFIX, "NURA2"),
        ] {
            assert_eq!(Ticket::parse(bad).err(), Some(AppError::PairInvalid), "{bad}");
        }
        let names = offer.names();
        assert!(names.iter().all(|n| super::super::folder::valid_name(n)) && names[0] != names[1]);
        assert!(super::super::folder::valid_name(&zone()));
    }

    #[test]
    fn the_qr_code_draws_every_dark_module_inside_a_quiet_zone() {
        let offer = Offer::new(NOW);
        let qr = qr(&offer.code_text()).unwrap();
        assert!(
            qr.size > 8 && qr.path.starts_with("M4 4h1v1h-1z"),
            "the finder pattern starts at the corner"
        );
        assert!(!qr.path.contains(&offer.code_text()[5..15]), "the path holds no part of the code");
    }
}
