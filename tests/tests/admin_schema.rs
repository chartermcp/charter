//! Database-level tests for the `admins` and `admin_identities` tables:
//! email lookups, identity linking, and cascading deletes.
//!
//! Admins aren't reachable over HTTP yet; the control-plane gate still runs
//! on `users.role`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use db::auth::{AdminIdentities, Admins, CreateAdmin, LinkAdminIdentity};
use integration_tests::TestApp;

const ISSUER: &str = "https://idp.example.test/realms/charter";

async fn seed_admin(app: &TestApp, email: &str) -> uuid::Uuid {
    Admins::new(app.db())
        .create(CreateAdmin {
            name: "Jane Doe".to_owned(),
            email: email.to_owned(),
            password_hash: None,
        })
        .await
        .expect("create admin")
        .id
}

/// An operator typing a differently-cased address must reach the same row.
/// If lookup were case-sensitive, linking would silently miss and the admin
/// could never sign in.
#[tokio::test]
async fn admins_are_found_case_insensitively_by_email() {
    let app = TestApp::spawn().await;
    let id = seed_admin(&app, "Jane.Doe@Example.Test").await;

    let found = Admins::new(app.db())
        .find_by_email("jane.doe@example.test")
        .await
        .expect("lookup")
        .expect("admin exists");

    assert_eq!(found.id, id);
}

/// The same guarantee at the storage layer: two admins can't differ by case
/// alone, or an operator could shadow an existing one.
#[tokio::test]
async fn two_admins_cannot_share_an_email_differing_only_in_case() {
    let app = TestApp::spawn().await;
    seed_admin(&app, "dup@example.test").await;

    let second = Admins::new(app.db())
        .create(CreateAdmin {
            name: "Impostor".to_owned(),
            email: "DUP@EXAMPLE.TEST".to_owned(),
            password_hash: None,
        })
        .await;

    assert!(
        second.is_err(),
        "a case-variant duplicate must be rejected by idx_admins_email"
    );
}

/// A password hash is a credential; it must never ride out in a serialized row.
#[tokio::test]
async fn the_password_hash_is_never_serialized() {
    let app = TestApp::spawn().await;
    Admins::new(app.db())
        .create(CreateAdmin {
            name: "Dev".to_owned(),
            email: "dev@local.host".to_owned(),
            password_hash: Some("$argon2id$v=19$m=19456,t=2,p=1$abc$def".to_owned()),
        })
        .await
        .expect("create admin");

    let row = Admins::new(app.db())
        .find_by_email("dev@local.host")
        .await
        .expect("lookup")
        .expect("admin exists");

    assert!(row.password_hash.is_some(), "the hash is readable in Rust");

    let encoded = serde_json::to_value(&row).expect("serialize");
    assert!(
        encoded.get("passwordHash").is_none(),
        "the hash must not appear in a serialized admin, got: {encoded}"
    );
}

/// `(issuer, subject)` is globally unique, so a login can never move an
/// identity from one admin to another — the second bind fails loudly.
#[tokio::test]
async fn an_identity_cannot_be_bound_to_two_admins() {
    let app = TestApp::spawn().await;
    let first = seed_admin(&app, "first@example.test").await;
    let second = seed_admin(&app, "second@example.test").await;
    let identities = AdminIdentities::new(app.db());

    identities
        .link(LinkAdminIdentity {
            admin_id: first,
            issuer: ISSUER.to_owned(),
            subject: "shared-subject".to_owned(),
            email: "first@example.test".to_owned(),
        })
        .await
        .expect("first link succeeds");

    let stolen = identities
        .link(LinkAdminIdentity {
            admin_id: second,
            issuer: ISSUER.to_owned(),
            subject: "shared-subject".to_owned(),
            email: "second@example.test".to_owned(),
        })
        .await;

    assert!(
        stolen.is_err(),
        "an already-claimed (issuer, subject) must not rebind"
    );

    let resolved = identities
        .find(ISSUER, "shared-subject")
        .await
        .expect("lookup")
        .expect("identity exists");
    assert_eq!(resolved.admin_id, first, "the original binding stands");
}

/// The same subject at a different issuer is a different identity — issuers are
/// independent namespaces, so `sub` alone must never be the key.
#[tokio::test]
async fn the_same_subject_at_another_issuer_is_a_distinct_identity() {
    let app = TestApp::spawn().await;
    let admin = seed_admin(&app, "multi@example.test").await;
    let identities = AdminIdentities::new(app.db());

    for issuer in [ISSUER, "https://other.example.test/realms/charter"] {
        identities
            .link(LinkAdminIdentity {
                admin_id: admin,
                issuer: issuer.to_owned(),
                subject: "same-subject".to_owned(),
                email: "multi@example.test".to_owned(),
            })
            .await
            .expect("link succeeds at each issuer");
    }

    assert_eq!(
        identities.count_for_admin(admin).await.expect("count"),
        2,
        "one admin may hold an identity at each of two issuers"
    );
}

/// `count_for_admin` is what gates automatic linking: zero means the row is an
/// unclaimed invitation, non-zero means only an explicit CLI link may add more.
#[tokio::test]
async fn a_fresh_admin_holds_no_identities() {
    let app = TestApp::spawn().await;
    let admin = seed_admin(&app, "unclaimed@example.test").await;

    let identities = AdminIdentities::new(app.db());
    assert_eq!(identities.count_for_admin(admin).await.expect("count"), 0);
    assert!(
        identities
            .find(ISSUER, "nobody")
            .await
            .expect("lookup")
            .is_none()
    );
}

/// Deleting an admin takes its bindings with it, so a stale identity can't
/// resolve to a row that no longer exists.
#[tokio::test]
async fn deleting_an_admin_cascades_to_its_identities() {
    let app = TestApp::spawn().await;
    let admin = seed_admin(&app, "doomed@example.test").await;
    let identities = AdminIdentities::new(app.db());

    identities
        .link(LinkAdminIdentity {
            admin_id: admin,
            issuer: ISSUER.to_owned(),
            subject: "doomed-subject".to_owned(),
            email: "doomed@example.test".to_owned(),
        })
        .await
        .expect("link");

    Admins::new(app.db())
        .delete(admin)
        .await
        .expect("delete admin");

    assert!(
        identities
            .find(ISSUER, "doomed-subject")
            .await
            .expect("lookup")
            .is_none(),
        "the binding must not outlive its admin"
    );
}

/// `any_exist` drives `charter dev`'s first-run seeding, which must not fire
/// against a database that already has operators.
#[tokio::test]
async fn any_exist_reports_whether_the_control_plane_is_bootstrapped() {
    let app = TestApp::spawn().await;
    let admins = Admins::new(app.db());

    assert!(
        !admins.any_exist().await.expect("check"),
        "a fresh database has no admins"
    );

    seed_admin(&app, "first@example.test").await;

    assert!(admins.any_exist().await.expect("check"));
}

/// Disabling is reversible and is what revokes an operator without destroying
/// the audit trail a delete would take with it.
#[tokio::test]
async fn an_admin_can_be_disabled_and_re_enabled() {
    let app = TestApp::spawn().await;
    let admin = seed_admin(&app, "toggle@example.test").await;
    let admins = Admins::new(app.db());

    admins.set_disabled(admin, true).await.expect("disable");
    assert!(
        admins
            .get(admin)
            .await
            .expect("get")
            .expect("exists")
            .disabled
    );

    admins.set_disabled(admin, false).await.expect("enable");
    assert!(
        !admins
            .get(admin)
            .await
            .expect("get")
            .expect("exists")
            .disabled
    );
}
