//! Pairing end to end: two Macs with real vault folders, a fake cloud for the data zone (with the stand-in
//! engine from `transport_tests`) and an in-memory rendezvous. Everything else runs as in the app: the
//! vault's join, `join_finish`, the worker's step, the keyring and the device check.

use rusqlite::Connection;

use super::{
    commands::join_finish,
    device::{self, Checked, tests::fake},
    fake_cloud::FakeCloud,
    folder::Folder,
    keyring::{self, Me},
    keys::FIRST_GENERATION,
    merge_tests::{add, edit, synced, value},
    pairing::{Hello, Joining, LIFETIME_MS, Offer, OfferStage, Rendezvous, tests::FakeRendezvous},
    transport_tests::Engine,
    worker::Link,
};
use crate::{
    error::AppError,
    records::{self, protected},
    row,
    vault::Vault,
};

const GOOD: &str = "orchard teacup sunday";
const NEXT: &str = "marble lantern tuesday";
const SSN: &str = "123-45-6789";
/// The SSN as the vault keeps it.
const SSN_KEPT: &str = "123456789";

fn studio() -> Me {
    Me { name: "Studio".into(), platform: "mac".into() }
}

fn laptop() -> Me {
    Me { name: "Laptop".into(), platform: "mac".into() }
}

/// One Mac with a vault folder.
struct Mac {
    vault: Vault,
    link: Link,
    engine: Option<Engine>,
    _dir: tempfile::TempDir,
}

impl Mac {
    fn empty() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().join("app")).unwrap();
        let link = Link::new(Folder::new(dir.path().join("app/sync")));
        Self { vault, link, engine: None, _dir: dir }
    }

    /// A Mac with a vault and sync on, as Settings > Sync > Turn on sync leaves it.
    fn member(cloud: &FakeCloud) -> Self {
        let mut mac = Self::empty();
        mac.vault.create(GOOD).unwrap();
        let keys = mac.vault.sync_keys(FIRST_GENERATION).unwrap();
        let account = mac.vault.device_account().unwrap();
        let db = mac.vault.require_open_mut().unwrap();
        mac.link.turn_on(db, &keys).unwrap();
        device::check(db, &account, studio).unwrap();
        keyring::enter(db, studio).unwrap();
        mac.engine = Some(Engine::new(cloud, &keys));
        mac
    }

    fn db(&mut self) -> &mut Connection {
        self.vault.require_open_mut().unwrap()
    }

    /// A worker pass, as `worker::run` does it, then a send and a fetch, then another pass.
    fn round(&mut self) -> usize {
        let mut adopted = 0;
        for _ in 0..2 {
            let keys = self.vault.sync_keys(FIRST_GENERATION).unwrap();
            let stepped = self.link.step(self.vault.require_open_mut().unwrap(), &keys, false).unwrap();
            if let Some(wrap) = stepped.wrap {
                adopted += usize::from(self.vault.adopt_wrap(&wrap.value).unwrap());
            }
            let engine = self.engine.as_mut().unwrap();
            engine.queue(&self.link);
            engine.send(&self.link);
            engine.pull(&self.link);
        }
        adopted
    }

    fn ssn(&self, customer: &str) -> String {
        let key = self.vault.field_from_passphrase(GOOD).unwrap();
        let db = self.vault.require_open().unwrap();
        protected::open(db, &self.vault.sealer().unwrap(), &key, customer, protected::Field::Ssn)
            .unwrap()
            .to_string()
    }
}

/// Pairs `new` to `member` through the rendezvous, as the two screens would, and returns the identity.
fn pair(member: &Mac, rendezvous: &FakeRendezvous, now: u64) -> String {
    let mut offer = Offer::new(now);
    let me = laptop();
    let mut joining = Joining::start(
        rendezvous,
        &offer.code_text(),
        &Hello { name: me.name, platform: me.platform },
        now + 1,
    )
    .unwrap();
    let OfferStage::Confirm { device } = offer.poll(rendezvous, now + 2).unwrap() else { panic!("no hello") };
    assert_eq!(device.name, "Laptop");
    let code = joining.code().to_owned();
    let stage = offer.confirm(rendezvous, &code, || member.vault.identity_for_pairing(), now + 3).unwrap();
    assert!(matches!(stage, OfferStage::Sent { .. }));
    assert!(joining.poll(rendezvous, now + 4).unwrap());
    assert!(matches!(offer.poll(rendezvous, now + 5).unwrap(), OfferStage::Done { .. }));
    offer.poll(rendezvous, now + LIFETIME_MS).unwrap();
    assert!(rendezvous.records.borrow().is_empty(), "the rendezvous records are gone");
    joining.identity().unwrap().to_owned()
}

fn now() -> u64 {
    super::hlc::wall_ms()
}

#[test]
fn a_paired_mac_gets_every_customer_and_opens_an_ssn() {
    let cloud = FakeCloud::new();
    let mut a = Mac::member(&cloud);
    let ann = add(a.db(), "customer", row! { "name" => "Ann Lee" });
    let sealer = a.vault.sealer().unwrap();
    protected::save(a.db(), &sealer, &ann, protected::Field::Ssn, Some(SSN)).unwrap();
    add(a.db(), "customer", row! { "name" => "Bo Park" });
    // An edit to a row every new vault starts with: the new Mac's own copy must not win over it.
    edit(a.db(), "activity_type", "at-call", row! { "name" => "Phone call" });
    a.round();

    let rendezvous = FakeRendezvous::default();
    let identity = pair(&a, &rendezvous, now());
    let identity_json: serde_json::Value = serde_json::from_str(&identity).unwrap();
    assert!(identity_json["touch"].is_null(), "Touch ID stays on the member");

    let mut b = Mac::empty();
    assert!(matches!(
        join_finish(&mut b.vault, &b.link, &identity, NEXT, laptop),
        Err(AppError::WrongPassphrase { .. })
    ));
    assert_eq!(b.vault.status().state, crate::vault::State::New, "a wrong passphrase makes no vault");
    let config = join_finish(&mut b.vault, &b.link, &identity, GOOD, laptop).unwrap();
    assert_eq!(Some(config), a.link.folder.config(), "the new Mac uses the member's zones");
    let keys = b.vault.sync_keys(FIRST_GENERATION).unwrap();
    b.engine = Some(Engine::new(&cloud, &keys));
    assert_eq!(
        records::count(b.db(), "SELECT count(*) FROM sync_row", []).unwrap(),
        0,
        "nothing new was stamped"
    );
    b.round();
    a.round();
    b.round();

    let names: Vec<String> = records::rows(b.db(), "SELECT name FROM customer ORDER BY name", [])
        .unwrap()
        .into_iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["Ann Lee", "Bo Park"]);
    assert_eq!(b.ssn(&ann), SSN_KEPT);
    assert_eq!(value(b.db(), "activity_type", "at-call", "name"), "Phone call");
    assert_eq!(synced(a.db()), synced(b.db()));
    assert_ne!(super::device_id(a.db()).unwrap(), super::device_id(b.db()).unwrap());
    for mac in [&mut a, &mut b] {
        let listed: Vec<(String, bool)> =
            keyring::list(mac.db()).unwrap().into_iter().map(|d| (d.name, d.this)).collect();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|(n, _)| n == "Studio") && listed.iter().any(|(n, _)| n == "Laptop"));
    }
    // A second Mac can't join over a vault it already has.
    assert_eq!(b.vault.join(&identity, GOOD), Err(AppError::AlreadyExists));
}

#[test]
fn a_passphrase_change_on_one_mac_unlocks_the_other_after_sync() {
    let cloud = FakeCloud::new();
    let mut a = Mac::member(&cloud);
    a.round();
    let identity = pair(&a, &FakeRendezvous::default(), now());
    let mut b = Mac::empty();
    join_finish(&mut b.vault, &b.link, &identity, GOOD, laptop).unwrap();
    b.engine = Some(Engine::new(&cloud, &b.vault.sync_keys(FIRST_GENERATION).unwrap()));
    b.round();
    a.round();
    assert_eq!(b.round(), 0, "no wrap moves before a passphrase change");

    a.vault.change_passphrase(GOOD, NEXT).unwrap();
    a.round();
    assert_eq!(b.round(), 1, "B took A's new wrap");
    b.vault.lock();
    assert!(matches!(b.vault.unlock_passphrase(GOOD), Err(AppError::WrongPassphrase { .. })));
    b.vault.unlock_passphrase(NEXT).unwrap();
    // The keys are the same, so B still reads everything, and A gets nothing back.
    b.round();
    assert_eq!(a.round(), 0);
    a.vault.lock();
    a.vault.unlock_passphrase(NEXT).unwrap();
}

#[test]
fn a_vault_folder_copied_to_another_mac_gets_a_new_device_id_on_first_unlock() {
    let cloud = FakeCloud::new();
    let mut a = Mac::member(&cloud);
    a.round();
    let id = super::device_id(a.db()).unwrap();
    a.vault.lock();
    let copy = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("cp")
        .arg("-R")
        .arg(a._dir.path().join("app"))
        .arg(copy.path().join("app"))
        .status()
        .unwrap();
    assert!(status.success());

    fake::on_machine("another mac");
    let mut b = Vault::new(copy.path().join("app")).unwrap();
    b.unlock_passphrase(GOOD).unwrap();
    let copied = super::device_id(b.require_open().unwrap()).unwrap();
    assert_ne!(copied, id, "the copy took its own id");
    let listed = keyring::list(b.require_open().unwrap()).unwrap();
    assert_eq!(listed.len(), 2, "the copy joined the keyring as a new member");
    b.lock();
    b.unlock_passphrase(GOOD).unwrap();
    assert_eq!(super::device_id(b.require_open().unwrap()).unwrap(), copied, "and keeps it");

    // A second folder of the same vault on the same Mac is a copy too.
    fake::on_machine("default");
    let beside = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("cp")
        .arg("-R")
        .arg(a._dir.path().join("app"))
        .arg(beside.path().join("app"))
        .status()
        .unwrap();
    assert!(status.success());
    let mut c = Vault::new(beside.path().join("app")).unwrap();
    c.unlock_passphrase(GOOD).unwrap();
    let third = super::device_id(c.require_open().unwrap()).unwrap();
    assert!(third != id && third != copied);
    drop(c);

    a.vault.unlock_passphrase(GOOD).unwrap();
    assert_eq!(super::device_id(a.db()).unwrap(), id, "the original keeps its id");
    let account = a.vault.device_account().unwrap();
    assert_eq!(device::check(a.db(), &account, studio).unwrap(), Checked::Same);
}

#[test]
fn a_member_with_sync_off_offers_nothing_and_a_mac_with_a_vault_joins_nothing() {
    let mut off = Mac::empty();
    off.vault.create(GOOD).unwrap();
    let rendezvous = FakeRendezvous::default();
    assert_eq!(
        super::commands::offer_start(&off.vault, &rendezvous, true, now()).err(),
        Some(AppError::Cloud { problem: "off" })
    );
    let offer = Offer::new(now());
    let hello = Hello { name: "x".into(), platform: "mac".into() };
    assert_eq!(
        super::commands::join_start(&off.vault, &rendezvous, &offer.code_text(), &hello, now()).err(),
        Some(AppError::AlreadyExists)
    );
    assert!(rendezvous.get(&offer.names()[0]).unwrap().is_none(), "no hello was written");
}
