//! Phase 2 lifecycle through the public `Core` API (AC-P2-D03…D07).
//! Criteria: docs/plans/p2-test-matrix.md (rows C1–C14).

use std::sync::Arc;
use std::time::{Duration, Instant};

use inim_core::core::{InitOutcome, PlatformKind};
use inim_core::info::IdentitySection;
use inim_core::keystore::{self, KdfParams, SoftwareKeystore};
use inim_core::{
    Core, CoreConfig, CoreError, InitRequest, InitUnlock, LockReason, ProfilePaths, SecretString,
    StateName, UnlockSecret,
};

fn cfg() -> CoreConfig {
    CoreConfig {
        platform: PlatformKind::Headless,
        platform_keystore: None,
        kdf_override: Some(KdfParams::insecure_for_tests()),
    }
}

fn pw(s: &str) -> SecretString {
    SecretString::new(s.to_owned())
}

fn init_passphrase(dir: &std::path::Path, pass: &str) -> (Core, InitOutcome) {
    let mut core = Core::open(ProfilePaths::new(dir), cfg()).expect("open");
    let out = core
        .initialize(InitRequest {
            unlock: InitUnlock::Passphrase(pw(pass)),
            lock_timeout_s: None,
        })
        .expect("init");
    (core, out)
}

/// C1, C2, C3: initialize, identity, restart keeps the npub; locked info
/// reveals no identity.
#[test]
fn c1_c3_passphrase_profile_survives_restart() {
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    let (mut core, out) = init_passphrase(&dir, "correct horse");
    assert_eq!(out.unlock_mode, "passphrase");
    assert_eq!(out.lock_timeout_s, 900);
    assert_eq!(core.state(), StateName::Unlocked);
    let id = core.generate_identity().expect("gen").identity;
    drop(core); // Drop locks (shutdown).

    let mut core = Core::open(ProfilePaths::new(&dir), cfg()).expect("reopen");
    assert_eq!(core.state(), StateName::Locked);
    let info = core.info();
    assert!(matches!(info.identity, IdentitySection::Locked));
    let json = serde_json::to_string(&info).expect("json");
    assert!(
        !json.contains(&id.npub),
        "locked info must not show the npub"
    );
    assert!(json.contains("\"mode\":\"passphrase\""));
    assert!(matches!(core.own_identity(), Err(CoreError::Locked)));

    let u = core
        .unlock(UnlockSecret::Passphrase(pw("correct horse")))
        .expect("unlock");
    assert!(u.changed);
    assert_eq!(core.own_identity().expect("id"), Some(id.clone()));
    // Idempotent unlock.
    assert!(
        !core
            .unlock(UnlockSecret::Passphrase(pw("x")))
            .expect("again")
            .changed
    );
}

/// C4: wrong passphrase fails closed, is throttled, and counted at the next
/// successful unlock (audit).
#[test]
fn c4_wrong_passphrase_throttled_and_audited() {
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    let (mut core, _) = init_passphrase(&dir, "right");
    core.lock(LockReason::Explicit).expect("lock");
    for _ in 0..3 {
        assert!(matches!(
            core.unlock(UnlockSecret::Passphrase(pw("wrong"))),
            Err(CoreError::BadSecret)
        ));
    }
    // Third failure arms the delay: even the right passphrase waits.
    assert!(matches!(
        core.unlock(UnlockSecret::Passphrase(pw("right"))),
        Err(CoreError::RateLimited { .. })
    ));
    // (that says nothing about the profile: GF4)
    assert!(core.not_opened().is_none());
    std::thread::sleep(Duration::from_millis(1100));
    let u = core
        .unlock(UnlockSecret::Passphrase(pw("right")))
        .expect("unlock after delay");
    assert_eq!(u.failed_attempts_before, 3);
    let log = core.audit_recent(10).expect("audit");
    let unlock = log
        .iter()
        .find(|e| e.action == "profile.unlock")
        .expect("unlock audited");
    assert!(
        unlock
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("\"failed_attempts_before\":3")
    );
    // No secret in any audit row.
    assert!(
        log.iter()
            .all(|e| !e.detail.as_deref().unwrap_or_default().contains("right"))
    );
}

/// C5: wrong unlock method is refused without touching the throttle.
#[test]
fn c5_wrong_method_refused() {
    let d = tempfile::tempdir().expect("tmp");
    let (mut core, _) = init_passphrase(&d.path().join("p"), "pw");
    core.lock(LockReason::Explicit).expect("lock");
    assert!(matches!(
        core.unlock(UnlockSecret::KeyFileFromHeader),
        Err(CoreError::WrongUnlockMethod { .. })
    ));
}

/// C6: keyfile mode unlocks unattended from the header path; an unsafe key
/// file is refused.
#[test]
fn c6_keyfile_mode() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    let kf = d.path().join("inim.kek");
    let mut core = Core::open(ProfilePaths::new(&dir), cfg()).expect("open");
    let out = core
        .initialize(InitRequest {
            unlock: InitUnlock::KeyFile(kf.clone()),
            lock_timeout_s: None,
        })
        .expect("init");
    assert_eq!(out.unlock_mode, "keyfile");
    assert_eq!(
        out.lock_timeout_s, 0,
        "unattended modes do not auto-lock by default"
    );
    core.generate_identity().expect("gen");
    core.lock(LockReason::Explicit).expect("lock");
    core.unlock(UnlockSecret::KeyFileFromHeader)
        .expect("unattended unlock");
    core.lock(LockReason::Explicit).expect("lock");
    std::fs::set_permissions(&kf, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert!(matches!(
        core.unlock(UnlockSecret::KeyFileFromHeader),
        Err(CoreError::KeyFileInsecure { .. })
    ));
    // The same content handed over directly (as from an fd) still works.
    std::fs::set_permissions(&kf, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    let kek = keystore::read_kek_file(&kf).expect("read");
    core.unlock(UnlockSecret::Kek(kek)).expect("kek unlock");
}

/// C7: fd mode: key material only from outside; the header stores no path.
#[test]
fn c7_fd_mode() {
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    let kf = d.path().join("handover.kek");
    let mut core = Core::open(ProfilePaths::new(&dir), cfg()).expect("open");
    core.initialize(InitRequest {
        unlock: InitUnlock::Fd(kf.clone()),
        lock_timeout_s: None,
    })
    .expect("init");
    core.lock(LockReason::Explicit).expect("lock");
    assert!(
        core.info()
            .unlock
            .expect("unlock section")
            .keyfile
            .is_none()
    );
    assert!(matches!(
        core.unlock(UnlockSecret::KeyFileFromHeader),
        Err(CoreError::WrongUnlockMethod { .. })
    ));
    let fd = std::os::fd::OwnedFd::from(std::fs::File::open(&kf).expect("open"));
    let kek = keystore::read_kek_fd(fd).expect("fd");
    core.unlock(UnlockSecret::Kek(kek)).expect("unlock");
    // Wrong key material: bad_secret.
    core.lock(LockReason::Explicit).expect("lock");
    let other = inim_core::Key32::random().expect("rng");
    assert!(matches!(
        core.unlock(UnlockSecret::Kek(other)),
        Err(CoreError::BadSecret)
    ));
}

/// C8: platform mode through the PlatformKeystore seam (Android Keystore stand-in).
#[test]
fn c8_platform_mode() {
    let d = tempfile::tempdir().expect("tmp");
    let ks = Arc::new(SoftwareKeystore::new());
    let mut c = cfg();
    c.platform = PlatformKind::Android;
    c.platform_keystore = Some(ks.clone());
    let mut core = Core::open(ProfilePaths::new(d.path().join("p")), c.clone()).expect("open");
    core.initialize(InitRequest {
        unlock: InitUnlock::Platform("inim.db.default".into()),
        lock_timeout_s: Some(300),
    })
    .expect("init");
    let info = core.info();
    assert_eq!(
        info.unlock.as_ref().expect("u").platform_keystore,
        Some("software-test")
    );
    assert!(!info.transit.enabled, "Android default: transit off (§7.7)");
    core.lock(LockReason::Explicit).expect("lock");
    core.unlock(UnlockSecret::Platform).expect("unlock");
    drop(core);
    // A different platform key (e.g. Keystore invalidated) fails closed.
    let mut c2 = c;
    c2.platform_keystore = Some(Arc::new(SoftwareKeystore::new()));
    let mut core = Core::open(ProfilePaths::new(d.path().join("p")), c2).expect("open");
    assert!(core.unlock(UnlockSecret::Platform).is_err());
    assert_eq!(core.state(), StateName::Locked);
}

/// C9: export needs explicit confirmation; refusal and success are audited;
/// import is refused on a profile that has an identity.
#[test]
fn c9_export_confirmation_and_import_rules() {
    let d = tempfile::tempdir().expect("tmp");
    let (mut core, _) = init_passphrase(&d.path().join("p"), "pw");
    assert!(matches!(
        core.export_identity(true),
        Err(CoreError::NoIdentity)
    ));
    let nsec = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
    let out = core.import_identity(pw(nsec)).expect("import");
    assert!(
        out.warning.is_some(),
        "import warns about npub linkability (§5.1)"
    );
    assert!(matches!(
        core.export_identity(false),
        Err(CoreError::ConfirmationRequired)
    ));
    assert_eq!(core.export_identity(true).expect("export").expose(), nsec);
    assert!(matches!(
        core.generate_identity(),
        Err(CoreError::IdentityExists)
    ));
    let actions: Vec<(String, String)> = core
        .audit_recent(20)
        .expect("audit")
        .into_iter()
        .map(|e| (e.action, e.outcome))
        .collect();
    assert!(actions.contains(&("identity.export".into(), "refused".into())));
    assert!(actions.contains(&("identity.export".into(), "ok".into())));
    assert!(actions.contains(&("identity.import".into(), "ok".into())));
}

/// C10: idle auto-lock.
#[test]
fn c10_idle_lock() {
    let d = tempfile::tempdir().expect("tmp");
    let mut core = Core::open(ProfilePaths::new(d.path().join("p")), cfg()).expect("open");
    core.initialize(InitRequest {
        unlock: InitUnlock::Passphrase(pw("pw")),
        lock_timeout_s: Some(1),
    })
    .expect("init");
    assert!(core.lock_if_idle(Instant::now()).expect("check").is_none());
    let later = Instant::now() + Duration::from_secs(2);
    let out = core.lock_if_idle(later).expect("check").expect("locked");
    assert_eq!(out.reason, LockReason::Idle);
    assert_eq!(core.state(), StateName::Locked);
}

/// C11: initialize twice is refused; a database without a header is moved
/// aside, never opened or deleted.
#[test]
fn c11_init_rules_and_orphan_quarantine() {
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    let (mut core, _) = init_passphrase(&dir, "pw");
    assert!(matches!(
        core.initialize(InitRequest {
            unlock: InitUnlock::Passphrase(pw("other")),
            lock_timeout_s: None
        }),
        Err(CoreError::AlreadyInitialized)
    ));
    drop(core);
    std::fs::remove_file(dir.join("profile.cbor")).expect("simulate crash before header");
    let (core, _) = init_passphrase(&dir, "new");
    drop(core);
    let orphans: Vec<_> = std::fs::read_dir(&dir)
        .expect("ls")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".orphan-"))
        .collect();
    assert!(!orphans.is_empty(), "old database kept aside");
}

/// C12: a header that does not belong to the database fails closed.
#[test]
fn c12_header_db_mismatch() {
    let d = tempfile::tempdir().expect("tmp");
    let (a, _) = init_passphrase(&d.path().join("a"), "pw");
    let (b, _) = init_passphrase(&d.path().join("b"), "pw");
    drop((a, b));
    std::fs::copy(
        d.path().join("a/profile.cbor"),
        d.path().join("b/profile.cbor"),
    )
    .expect("swap");
    let mut core = Core::open(ProfilePaths::new(d.path().join("b")), cfg()).expect("open");
    assert!(matches!(
        core.unlock(UnlockSecret::Passphrase(pw("pw"))),
        Err(CoreError::Integrity(_))
    ));
}

/// C13: an insecure profile directory is refused.
#[test]
fn c13_profile_dir_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().expect("tmp");
    let dir = d.path().join("p");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert!(Core::open(ProfilePaths::new(&dir), cfg()).is_err());
}

/// C14: info sections are explicit before Phase 3/4 (transport, groups).
#[test]
fn c14_info_sections() {
    let d = tempfile::tempdir().expect("tmp");
    let core = Core::open(ProfilePaths::new(d.path().join("p")), cfg()).expect("open");
    let v = serde_json::to_value(core.info()).expect("json");
    assert_eq!(v["state"], "uninitialized");
    assert_eq!(v["transport"]["status"], "not_configured");
    assert_eq!(v["transit"]["enabled"], true);
    assert_eq!(v["transit"]["share_percent"], 50);
    assert!(v["groups"]["count"].is_null());
    assert_eq!(v["identity"]["status"], "none");
}
