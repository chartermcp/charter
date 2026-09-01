//! Database-level tests for the `admins` and `admin_identities` tables:
//! email lookups, identity linking, and cascading deletes.
//!
//! Admins aren't reachable over HTTP yet; the control-plane gate still runs
//! on `metadata_users.role`. Nothing here makes an HTTP request, so this suite skips
//! `TestApp::spawn()`'s axum server and `DevIssuer` and drives `db::auth`
//! directly against a bare Postgres testcontainer — the same lighter
//! `DbHarness` pattern as `permissions_registry.rs`. Scenarios chain `step_*`
//! calls against one shared harness so a single container covers many
//! assertions.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::sync::Arc;

use db::auth::{AdminIdentities, Admins, CreateAdmin, LinkAdminIdentity};
use db::{Database, Pool};
use integration_tests::{raw_postgres, step};
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;

const ISSUER: &str = "https://idp.example.test/realms/charter";

struct DbHarness {
    pool: Pool,
    _container: ContainerAsync<Postgres>,
}

impl DbHarness {
    /// A fresh `Arc<dyn Database>` handle over this harness's pool. Cheap:
    /// `PgPool` clones share the underlying connection pool.
    fn db(&self) -> Arc<dyn Database> {
        Arc::new(db::Postgres::new(self.pool.clone()))
    }
}

/// `raw_postgres` with no extra modules — the `admins`/`admin_identities`
/// tables are created unconditionally by the base schema, same as
/// `permissions_registry.rs`'s `resources`/`permissions`.
async fn fresh_db() -> DbHarness {
    let (pool, container) = raw_postgres(&[]).await;
    DbHarness {
        pool,
        _container: container,
    }
}

async fn seed_admin(harness: &DbHarness, email: &str) -> uuid::Uuid {
    Admins::new(harness.db())
        .create(CreateAdmin {
            name: "Jane Doe".to_owned(),
            email: email.to_owned(),
            password_hash: None,
        })
        .await
        .expect("create admin")
        .id
}

/// `any_exist` drives `charter dev`'s first-run seeding, which must not fire
/// against a database that already has operators. Must run before any other
/// step seeds an admin, so the "fresh database" assertion is meaningful.
async fn step_any_exist_reports_whether_the_control_plane_is_bootstrapped(harness: &DbHarness) {
    step("any_exist_reports_whether_the_control_plane_is_bootstrapped");
    let admins = Admins::new(harness.db());

    assert!(
        !admins.any_exist().await.expect("check"),
        "a fresh database has no admins"
    );

    seed_admin(harness, "bootstrap@example.test").await;

    assert!(admins.any_exist().await.expect("check"));
}

/// An operator typing a differently-cased address must reach the same row.
/// If lookup were case-sensitive, linking would silently miss and the admin
/// could never sign in.
async fn step_admins_are_found_case_insensitively_by_email(harness: &DbHarness) {
    step("admins_are_found_case_insensitively_by_email");
    let id = seed_admin(harness, "Jane.Doe@Example.Test").await;

    let found = Admins::new(harness.db())
        .find_by_email("jane.doe@example.test")
        .await
        .expect("lookup")
        .expect("admin exists");

    assert_eq!(found.id, id);
}

/// The same guarantee at the storage layer: two admins can't differ by case
/// alone, or an operator could shadow an existing one.
async fn step_two_admins_cannot_share_an_email_differing_only_in_case(harness: &DbHarness) {
    step("two_admins_cannot_share_an_email_differing_only_in_case");
    seed_admin(harness, "dup@example.test").await;

    let second = Admins::new(harness.db())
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

/// `(issuer, subject)` is globally unique, so a login can never move an
/// identity from one admin to another — the second bind fails loudly.
async fn step_an_identity_cannot_be_bound_to_two_admins(harness: &DbHarness) {
    step("an_identity_cannot_be_bound_to_two_admins");
    let first = seed_admin(harness, "first@example.test").await;
    let second = seed_admin(harness, "second@example.test").await;
    let identities = AdminIdentities::new(harness.db());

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
async fn step_the_same_subject_at_another_issuer_is_a_distinct_identity(harness: &DbHarness) {
    step("the_same_subject_at_another_issuer_is_a_distinct_identity");
    let admin = seed_admin(harness, "multi@example.test").await;
    let identities = AdminIdentities::new(harness.db());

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
async fn step_a_fresh_admin_holds_no_identities(harness: &DbHarness) {
    step("a_fresh_admin_holds_no_identities");
    let admin = seed_admin(harness, "unclaimed@example.test").await;

    let identities = AdminIdentities::new(harness.db());
    assert_eq!(
        identities.count_for_admin(admin).await.expect("count"),
        0,
        "this admin's own identity count must be unaffected by earlier steps"
    );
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
async fn step_deleting_an_admin_cascades_to_its_identities(harness: &DbHarness) {
    step("deleting_an_admin_cascades_to_its_identities");
    let admin = seed_admin(harness, "doomed@example.test").await;
    let identities = AdminIdentities::new(harness.db());

    identities
        .link(LinkAdminIdentity {
            admin_id: admin,
            issuer: ISSUER.to_owned(),
            subject: "doomed-subject".to_owned(),
            email: "doomed@example.test".to_owned(),
        })
        .await
        .expect("link");
    assert_eq!(
        identities.count_for_admin(admin).await.expect("count"),
        1,
        "this admin's identity was linked before the delete"
    );

    Admins::new(harness.db())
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
    assert_eq!(
        identities.count_for_admin(admin).await.expect("count"),
        0,
        "no identity should remain scoped to the deleted admin's id"
    );
}

/// Disabling is reversible and is what revokes an operator without destroying
/// the audit trail a delete would take with it.
async fn step_an_admin_can_be_disabled_and_re_enabled(harness: &DbHarness) {
    step("an_admin_can_be_disabled_and_re_enabled");
    let admin = seed_admin(harness, "toggle@example.test").await;
    let admins = Admins::new(harness.db());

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

#[tokio::test]
async fn admin_schema_contract() {
    let harness = fresh_db().await;

    step_any_exist_reports_whether_the_control_plane_is_bootstrapped(&harness).await;
    step_admins_are_found_case_insensitively_by_email(&harness).await;
    step_two_admins_cannot_share_an_email_differing_only_in_case(&harness).await;
    step_an_identity_cannot_be_bound_to_two_admins(&harness).await;
    step_the_same_subject_at_another_issuer_is_a_distinct_identity(&harness).await;
    step_a_fresh_admin_holds_no_identities(&harness).await;
    step_deleting_an_admin_cascades_to_its_identities(&harness).await;
    step_an_admin_can_be_disabled_and_re_enabled(&harness).await;
}
