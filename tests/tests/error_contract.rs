//! The wire error contract: the `(status, errors[0].code)` pair each entry in
//! [`kernel::validation::codes::ALL`] produces over HTTP, and the rule that a database
//! constraint failure names the column it was raised on but never the value.
//!
//! Four scenarios, one Postgres testcontainer each: the data plane over the
//! `homes` registry, the data plane over purpose-built constrained resources,
//! the `/api/auth` surface, and the admin `/registry` surface.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::fmt::Write as _;

use integration_tests::{
    Roles, ScopedResource, TestApp, assert_json_api_error, signup_homes_roles, step, unique_email,
};
use kernel::validation::codes;
use serde_json::{Value, json};
use uuid::Uuid;

const PASSWORD: &str = "correct-horse-battery-staple";

/// Codes in the vocabulary this file asserts at least one request produces.
const COVERED: &[&str] = &[
    codes::NOT_FOUND,
    codes::METHOD_NOT_ALLOWED,
    codes::FORBIDDEN,
    codes::UNAUTHENTICATED,
    codes::TYPE_MISMATCH,
    codes::CONFLICT,
    codes::BOUND,
    codes::FOREIGN_KEY_VIOLATION,
    codes::MISSING_FIELD,
    codes::RESERVED_PREFIX,
    codes::SCOPE_VIOLATION,
    codes::CLIENT_GENERATED_ID_UNSUPPORTED,
    codes::BAD_REQUEST,
    codes::INVALID_JSON,
    codes::INVALID_CREDENTIALS,
    codes::SESSION_EXPIRED,
    codes::RATE_LIMITED,
    codes::INVALID_ACTION,
    codes::MISSING_FILE,
    codes::INVALID_CSV,
    codes::EMPTY_CSV,
    codes::TOO_MANY_ROWS,
    codes::INVALID_INCLUDE,
    codes::INVALID_QUERY_PARAM,
    codes::INVALID_QUERY_PARAMETER,
    codes::INVALID_VALUE,
    codes::LIMIT_OUT_OF_RANGE,
    codes::OFFSET_OUT_OF_RANGE,
    codes::UNKNOWN_FIELD,
    codes::FIELD_NOT_SORTABLE,
    codes::FIELD_NOT_SEARCHABLE,
    codes::UNKNOWN_OPERATOR,
    codes::UNKNOWN_FIELD_TYPE,
];

/// Codes no request can reach on a healthy server, with the reason. Listed so
/// `every_code_is_covered_or_documented_unreachable` stays honest as the
/// vocabulary grows.
const UNREACHABLE: &[(&str, &str)] = &[
    (
        codes::INTERNAL_ERROR,
        "needs a server-side failure; the panic route covers it in startup_policy.rs",
    ),
    (
        codes::VALIDATION_ERROR,
        "rule failures render as a multi-error envelope, so the body carries the \
         per-field code instead; this one only ever tags the span",
    ),
    (
        codes::CHECK_VIOLATION,
        "no Charter table declares a CHECK constraint, and resource tables carry \
         only the standard columns",
    ),
];

#[test]
fn every_code_is_covered_or_documented_unreachable() {
    for code in codes::ALL {
        let covered = COVERED.contains(code);
        let unreachable = UNREACHABLE.iter().any(|(c, _)| c == code);
        assert!(
            covered || unreachable,
            "`{code}` is in the vocabulary but this file neither exercises it nor \
             lists it in UNREACHABLE"
        );
        assert!(
            !(covered && unreachable),
            "`{code}` is listed as both covered and unreachable"
        );
    }
}

/// `(status, errors[0].code)` for `response`, after checking it is a
/// spec-shaped JSON:API error document.
async fn error_code(response: reqwest::Response, expected_status: u16) -> String {
    let body = assert_json_api_error(response, expected_status).await;
    body["errors"][0]["code"]
        .as_str()
        .expect("errors[0].code is a string")
        .to_owned()
}

async fn assert_error(response: reqwest::Response, expected_status: u16, expected_code: &str) {
    let code = error_code(response, expected_status).await;
    assert_eq!(code, expected_code);
}

// ---------------------------------------------------------------- data plane

#[tokio::test]
async fn data_plane_error_contract() {
    let app = TestApp::spawn_with_homes_registry().await;
    let roles = signup_homes_roles(&app).await;

    step_missing_record_is_404_not_found(&app, &roles).await;
    step_unknown_resource_is_404_not_found(&app, &roles).await;
    step_read_only_resource_is_403_forbidden(&app, &roles).await;
    step_anonymous_request_is_401_unauthenticated(&app, &roles).await;
    step_head_on_a_resource_is_405_with_no_body(&app).await;
    step_unsupported_verb_is_405_method_not_allowed(&app).await;
    step_wrong_data_type_is_409_type_mismatch(&app, &roles).await;
    step_client_generated_id_is_403(&app, &roles).await;
    step_absent_data_member_is_422_missing_field(&app, &roles).await;
    step_unreadable_include_target_is_400_invalid_include(&app).await;
    step_import_error_codes(&app, &roles).await;
    step_query_parameter_error_codes(&app, &roles).await;
    step_pattern_operator_on_a_number_field_is_400(&app, &roles).await;
}

async fn step_missing_record_is_404_not_found(app: &TestApp, roles: &Roles) {
    step("missing_record_is_404_not_found");
    let response = roles
        .agent
        .get(app.url(&format!("/v1/properties/{}", Uuid::new_v4())))
        .send()
        .await
        .expect("get missing property");
    assert_error(response, 404, codes::NOT_FOUND).await;
}

async fn step_unknown_resource_is_404_not_found(app: &TestApp, roles: &Roles) {
    step("unknown_resource_is_404_not_found");
    let response = roles
        .agent
        .get(app.url("/v1/ghosts"))
        .send()
        .await
        .expect("list unknown resource");
    assert_error(response, 404, codes::NOT_FOUND).await;
}

async fn step_read_only_resource_is_403_forbidden(app: &TestApp, roles: &Roles) {
    step("read_only_resource_is_403_forbidden");
    let response = roles
        .agent
        .post(app.url("/v1/users"))
        .json(&json!({ "data": { "attributes": { "name": "Nope" } } }))
        .send()
        .await
        .expect("write to a read-only resource");
    assert_error(response, 403, codes::FORBIDDEN).await;
}

async fn step_anonymous_request_is_401_unauthenticated(app: &TestApp, roles: &Roles) {
    step("anonymous_request_is_401_unauthenticated");
    let response = roles
        .public
        .get(app.url("/v1/properties"))
        .send()
        .await
        .expect("anonymous list");
    assert_error(response, 401, codes::UNAUTHENTICATED).await;
}

/// `HEAD` is the one verb axum routes into the `/v1` handlers that maps to no
/// action, so it is the only way into `resource_context`'s own 405 — and a
/// `HEAD` reply has no body, which is why the code is asserted nowhere.
async fn step_head_on_a_resource_is_405_with_no_body(app: &TestApp) {
    step("head_on_a_resource_is_405_with_no_body");
    let response = reqwest::Client::new()
        .head(app.url("/v1/properties"))
        .send()
        .await
        .expect("HEAD /v1/properties");
    assert_eq!(response.status(), 405);
    assert!(
        response.bytes().await.expect("body").is_empty(),
        "a HEAD reply carries no body"
    );
}

/// The counterpart to the `HEAD` case: `TRACE` maps to no action either, but
/// its reply does carry a body, so the code is readable here.
async fn step_unsupported_verb_is_405_method_not_allowed(app: &TestApp) {
    step("unsupported_verb_is_405_method_not_allowed");
    let response = reqwest::Client::new()
        .request(reqwest::Method::TRACE, app.url("/v1/properties"))
        .send()
        .await
        .expect("TRACE /v1/properties");
    assert_error(response, 405, codes::METHOD_NOT_ALLOWED).await;
}

async fn step_wrong_data_type_is_409_type_mismatch(app: &TestApp, roles: &Roles) {
    step("wrong_data_type_is_409_type_mismatch");
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "type": "widgets", "attributes": {} } }))
        .send()
        .await
        .expect("create with mismatched type");
    assert_error(response, 409, codes::TYPE_MISMATCH).await;
}

async fn step_client_generated_id_is_403(app: &TestApp, roles: &Roles) {
    step("client_generated_id_is_403");

    for member in ["id", "lid"] {
        let mut data = json!({ "type": "properties", "attributes": {} });
        data[member] = json!(Uuid::new_v4().to_string());
        let response = roles
            .agent
            .post(app.url("/v1/properties"))
            .json(&json!({ "data": data }))
            .send()
            .await
            .expect("create with a client-generated id");
        let body = assert_json_api_error(response, 403).await;
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some(codes::CLIENT_GENERATED_ID_UNSUPPORTED)
        );
        assert_eq!(
            body["errors"][0]["source"]["pointer"].as_str(),
            Some(format!("/data/{member}").as_str())
        );
    }

    // An explicit `null` is not a client-generated id, so the write proceeds
    // and fails on the usual required-attribute rules instead.
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({ "data": { "type": "properties", "id": null, "attributes": {} } }))
        .send()
        .await
        .expect("create with a null id");
    assert_eq!(
        response.status(),
        422,
        "a null `data.id` must not trip the client-generated-id gate"
    );
}

async fn step_absent_data_member_is_422_missing_field(app: &TestApp, roles: &Roles) {
    step("absent_data_member_is_422_missing_field");
    let response = roles
        .agent
        .post(app.url("/v1/properties"))
        .json(&json!({}))
        .send()
        .await
        .expect("create with no data member");
    let body = assert_json_api_error(response, 422).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::MISSING_FIELD)
    );
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data")
    );
}

/// `listed_by` is a readable relation for this role, so the include parses;
/// the sideloader then finds the caller has no read permission on `users`.
async fn step_unreadable_include_target_is_400_invalid_include(app: &TestApp) {
    step("unreadable_include_target_is_400_invalid_include");

    let properties = kernel::db::Resources::new(app.db())
        .find("properties")
        .await
        .expect("find properties")
        .expect("properties exists");

    // Over HTTP, not straight into the table: only the registry handlers evict
    // the resource cache, and `properties` is already cached by this point.
    let admin = app.admin_client().await;
    let granted = admin
        .post(app.url("/registry/permissions"))
        .json(&json!({
            "resource_id": properties.resource.id,
            "role": "limited",
            "action": "read",
            "fields": ["title", "listed_by"],
        }))
        .send()
        .await
        .expect("grant limited read on properties");
    assert_eq!(granted.status(), 201);

    let (limited, _) = app
        .signup_with_role(
            "Limited User",
            &unique_email("limited"),
            PASSWORD,
            Some("limited"),
        )
        .await;

    let response = limited
        .get(app.url("/v1/properties?include=listed_by"))
        .send()
        .await
        .expect("list with an unreadable include target");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::INVALID_INCLUDE)
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("include")
    );

    // A name that is no relation at all is refused by the parser rather than
    // the sideloader, and must land on the same code.
    let response = limited
        .get(app.url("/v1/properties?include=ghost"))
        .send()
        .await
        .expect("list with an unknown include");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::INVALID_INCLUDE)
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("include")
    );
}

async fn step_import_error_codes(app: &TestApp, roles: &Roles) {
    step("import_error_codes");
    let url = app.url("/v1/properties/import");

    let no_action = roles
        .agent
        .post(&url)
        .body("title\n")
        .send()
        .await
        .expect("import with no action");
    assert_error(no_action, 400, codes::INVALID_ACTION).await;

    let no_body = roles
        .agent
        .post(format!("{url}?action=import"))
        .body("")
        .send()
        .await
        .expect("import with no body");
    assert_error(no_body, 400, codes::MISSING_FILE).await;

    let unparseable = roles
        .agent
        .post(format!("{url}?action=import"))
        .body("\n")
        .send()
        .await
        .expect("import with a blank header line");
    assert_error(unparseable, 400, codes::INVALID_CSV).await;

    let header_only = roles
        .agent
        .post(format!("{url}?action=import"))
        .body("title,price,bedrooms,bathrooms,property_type,status,address,city,state,zip_code\n")
        .send()
        .await
        .expect("import with no data rows");
    assert_error(header_only, 400, codes::EMPTY_CSV).await;
}

async fn step_query_parameter_error_codes(app: &TestApp, roles: &Roles) {
    step("query_parameter_error_codes");

    // `image_url` is neither sortable nor searchable in `examples/homes.yaml`.
    let cases = [
        ("?bogus=1", codes::INVALID_QUERY_PARAM),
        ("?_limit=0", codes::LIMIT_OUT_OF_RANGE),
        ("?_limit=abc", codes::INVALID_VALUE),
        ("?_offset=100001", codes::OFFSET_OUT_OF_RANGE),
        ("?_sort=image_url", codes::FIELD_NOT_SORTABLE),
        ("?image_url__like=x", codes::FIELD_NOT_SEARCHABLE),
        ("?ghost__eq=1", codes::UNKNOWN_FIELD),
        ("?title__frobnicate=1", codes::UNKNOWN_OPERATOR),
    ];

    for (query, expected) in cases {
        let response = roles
            .agent
            .get(app.url(&format!("/v1/properties{query}")))
            .send()
            .await
            .unwrap_or_else(|_| panic!("list properties{query}"));
        let body = assert_json_api_error(response, 400).await;
        assert_eq!(
            body["errors"][0]["code"].as_str(),
            Some(expected),
            "unexpected code for {query}: {body}"
        );
        assert!(
            body["errors"][0]["source"]["parameter"].is_string(),
            "a query-parameter error names the parameter: {body}"
        );
    }
}

/// A pattern operator compiles to `ILIKE`, which Postgres cannot apply to the
/// numeric cast a `number` field is compared through — so `searchable: true` on
/// such a field must not be enough to let one through. Runs last: it marks
/// `price` searchable, which the steps above read as it ships.
async fn step_pattern_operator_on_a_number_field_is_400(app: &TestApp, roles: &Roles) {
    step("pattern_operator_on_a_number_field_is_400");
    let admin = app.admin_client().await;
    let searchable = admin
        .patch(app.url("/registry/resources/properties/fields/price"))
        .json(&json!({ "searchable": true }))
        .send()
        .await
        .expect("mark price searchable");
    assert_eq!(searchable.status(), 200, "price should become searchable");

    let response = roles
        .agent
        .get(app.url("/v1/properties?price__contains=50"))
        .send()
        .await
        .expect("filter a number field with a pattern operator");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::INVALID_QUERY_PARAM)
    );
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("detail is a string");
    assert!(
        detail.contains("contains") && detail.contains("number"),
        "detail names the operator and the field type: {detail}"
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("price__contains")
    );
}

// --------------------------------------------------- data-plane constraints

/// Resources built for this scenario: a unique index, a row-scoped permission,
/// a field whose declared type this build doesn't know, and a bulk-import
/// target.
#[tokio::test]
async fn data_plane_constraint_error_contract() {
    let app = TestApp::spawn().await;
    let (member, member_id) = app
        .signup_with_role("Member", &unique_email("member"), PASSWORD, Some("member"))
        .await;

    step_unique_violation_is_409_naming_the_column_not_the_value(&app, &member).await;
    step_out_of_scope_write_is_422_scope_violation(&app, &member, member_id).await;
    step_unknown_field_type_is_400(&app, &member).await;
    step_oversized_import_is_413_too_many_rows(&app, &member).await;
}

/// B3: the Postgres `DETAIL` behind a unique violation spells out the
/// conflicting value, and a caller whose row filters hide the other row must
/// not be able to read it back out of the error.
async fn step_unique_violation_is_409_naming_the_column_not_the_value(
    app: &TestApp,
    member: &reqwest::Client,
) {
    step("unique_violation_is_409_naming_the_column_not_the_value");

    app.register_scoped_resource(ScopedResource {
        name: "contacts",
        role: "member",
        actions: &["create", "read"],
        fields: &[("contact_email", "string")],
        filters: None,
        checks: None,
    })
    .await;
    sqlx::query(sqlx::AssertSqlSafe(
        r#"CREATE UNIQUE INDEX contacts_email_uniq ON "contacts" ((data->>'contact_email'))"#
            .to_owned(),
    ))
    .execute(app.pg())
    .await
    .expect("create unique index");

    let secret = "victim@example.com";
    let body = json!({ "data": { "attributes": { "contact_email": secret } } });

    let first = member
        .post(app.url("/v1/contacts"))
        .json(&body)
        .send()
        .await
        .expect("first create");
    assert_eq!(first.status(), 201);

    let second = member
        .post(app.url("/v1/contacts"))
        .json(&body)
        .send()
        .await
        .expect("duplicate create");
    let body = assert_json_api_error(second, 409).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some(codes::CONFLICT));

    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("detail is a string");
    assert!(
        detail.contains("contact_email"),
        "detail names the column: {detail}"
    );
    assert!(
        !body.to_string().contains(secret),
        "the conflicting value must never reach the caller: {body}"
    );
    assert!(
        !body.to_string().contains("contacts_email_uniq"),
        "the index name must not leak either: {body}"
    );
    assert_eq!(
        body["errors"][0]["source"]["pointer"].as_str(),
        Some("/data/attributes/contact_email")
    );
}

async fn step_out_of_scope_write_is_422_scope_violation(
    app: &TestApp,
    member: &reqwest::Client,
    member_id: Uuid,
) {
    step("out_of_scope_write_is_422_scope_violation");

    app.register_scoped_resource(ScopedResource {
        name: "notes",
        role: "member",
        actions: &["create", "read"],
        fields: &[("note_owner", "string")],
        filters: Some(json!([{ "field": "note_owner", "operator": "eq", "claim": "id" }])),
        checks: None,
    })
    .await;

    let mine = member
        .post(app.url("/v1/notes"))
        .json(&json!({ "data": { "attributes": { "note_owner": member_id.to_string() } } }))
        .send()
        .await
        .expect("create in scope");
    assert_eq!(mine.status(), 201, "a row inside the scope is accepted");

    let theirs = member
        .post(app.url("/v1/notes"))
        .json(&json!({ "data": { "attributes": { "note_owner": Uuid::new_v4().to_string() } } }))
        .send()
        .await
        .expect("create out of scope");
    assert_error(theirs, 422, codes::SCOPE_VIOLATION).await;
}

/// A field whose declared type is outside the registry vocabulary has no safe
/// SQL comparison, so filtering on it is refused rather than guessed at.
async fn step_unknown_field_type_is_400(app: &TestApp, member: &reqwest::Client) {
    step("unknown_field_type_is_400");

    app.register_scoped_resource(ScopedResource {
        name: "oddities",
        role: "member",
        actions: &["read"],
        fields: &[("odd_value", "spaceship")],
        filters: None,
        checks: None,
    })
    .await;

    let response = member
        .get(app.url("/v1/oddities?odd_value__eq=x"))
        .send()
        .await
        .expect("filter on an unknown field type");
    assert_error(response, 400, codes::UNKNOWN_FIELD_TYPE).await;
}

async fn step_oversized_import_is_413_too_many_rows(app: &TestApp, member: &reqwest::Client) {
    step("oversized_import_is_413_too_many_rows");

    app.register_scoped_resource(ScopedResource {
        name: "bulk_codes",
        role: "member",
        actions: &["import", "read"],
        fields: &[("bulk_code", "string")],
        filters: None,
        checks: None,
    })
    .await;

    let rows = server::jobs::MAX_IMPORT_ROWS + 1;
    let mut csv = String::with_capacity(rows * 8);
    csv.push_str("bulk_code\n");
    for i in 0..rows {
        writeln!(csv, "c{i}").expect("write to a String never fails");
    }

    let response = member
        .post(app.url("/v1/bulk_codes/import?action=import"))
        .body(csv)
        .send()
        .await
        .expect("oversized import");
    assert_error(response, 413, codes::TOO_MANY_ROWS).await;
}

// ---------------------------------------------------------------- auth plane

#[tokio::test]
async fn auth_plane_error_contract() {
    let app = TestApp::spawn().await;

    step_wrong_password_is_401_invalid_credentials(&app).await;
    step_malformed_body_is_400_invalid_json(&app).await;
    step_blank_token_request_is_400_bad_request(&app).await;
    step_no_credential_is_401_unauthenticated(&app).await;
    step_expired_session_is_401_session_expired(&app).await;
    step_banned_user_is_403_forbidden(&app).await;
    step_repeated_failures_are_429_rate_limited(&app).await;
}

async fn step_wrong_password_is_401_invalid_credentials(app: &TestApp) {
    step("wrong_password_is_401_invalid_credentials");
    let response = app
        .client
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": "nobody@example.com", "password": "wrong" }))
        .send()
        .await
        .expect("sign in");
    assert_error(response, 401, codes::INVALID_CREDENTIALS).await;
}

async fn step_malformed_body_is_400_invalid_json(app: &TestApp) {
    step("malformed_body_is_400_invalid_json");
    let response = app
        .client
        .post(app.url("/api/auth/sign-in/email"))
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .expect("sign in with a malformed body");
    assert_error(response, 400, codes::INVALID_JSON).await;
}

async fn step_blank_token_request_is_400_bad_request(app: &TestApp) {
    step("blank_token_request_is_400_bad_request");
    let response = app
        .client
        .post(app.url("/api/auth/token"))
        .json(&json!({ "email": "", "password": "" }))
        .send()
        .await
        .expect("token exchange with blank credentials");
    assert_error(response, 400, codes::BAD_REQUEST).await;
}

async fn step_no_credential_is_401_unauthenticated(app: &TestApp) {
    step("no_credential_is_401_unauthenticated");
    let response = reqwest::Client::new()
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("whoami with no credential");
    assert_error(response, 401, codes::UNAUTHENTICATED).await;
}

async fn step_expired_session_is_401_session_expired(app: &TestApp) {
    step("expired_session_is_401_session_expired");
    let client = TestApp::cookie_client();
    let user_id = app
        .signup(&client, "Expiring User", &unique_email("expire"), PASSWORD)
        .await;
    sqlx::query(
        "UPDATE metadata_sessions SET expires_at = now() - interval '1 hour' WHERE user_id = $1",
    )
    .bind(user_id)
    .execute(app.pg())
    .await
    .expect("expire the session");

    let response = client
        .get(app.url("/api/auth/whoami"))
        .send()
        .await
        .expect("whoami with an expired session");
    assert_error(response, 401, codes::SESSION_EXPIRED).await;
}

async fn step_banned_user_is_403_forbidden(app: &TestApp) {
    step("banned_user_is_403_forbidden");
    let email = unique_email("banned");
    let user_id = app
        .signup(&TestApp::cookie_client(), "Banned User", &email, PASSWORD)
        .await;
    app.set_user_banned(user_id, true).await;

    let response = TestApp::cookie_client()
        .post(app.url("/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("banned sign in");
    assert_error(response, 403, codes::FORBIDDEN).await;
}

async fn step_repeated_failures_are_429_rate_limited(app: &TestApp) {
    step("repeated_failures_are_429_rate_limited");
    let email = unique_email("throttled");
    app.signup(&TestApp::cookie_client(), "Throttled", &email, PASSWORD)
        .await;

    let anon = TestApp::cookie_client();
    let wrong = json!({ "email": email, "password": "wrong" });
    for _ in 0..5 {
        let response = anon
            .post(app.url("/api/auth/sign-in/email"))
            .header("x-forwarded-for", "203.0.113.42")
            .json(&wrong)
            .send()
            .await
            .expect("failing sign in");
        assert_eq!(response.status(), 401);
    }

    let response = anon
        .post(app.url("/api/auth/sign-in/email"))
        .header("x-forwarded-for", "203.0.113.42")
        .json(&json!({ "email": email, "password": PASSWORD }))
        .send()
        .await
        .expect("throttled sign in");
    assert_error(response, 429, codes::RATE_LIMITED).await;
}

// ------------------------------------------------------------ registry plane

#[tokio::test]
async fn registry_plane_error_contract() {
    let app = TestApp::spawn().await;
    let admin = app.admin_client().await;

    step_missing_registry_row_is_404_not_found(&app, &admin).await;
    step_no_operator_credential_is_401_unauthenticated(&app).await;
    step_duplicate_resource_name_is_409_conflict(&app, &admin).await;
    step_bound_field_delete_is_409_bound(&app, &admin).await;
    step_orphan_permission_is_422_foreign_key_violation(&app, &admin).await;
    step_reserved_resource_name_is_422_reserved_prefix(&app, &admin).await;
    step_malformed_query_value_is_400_invalid_query_parameter(&app, &admin).await;
}

fn unique_name(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

async fn create_resource(app: &TestApp, admin: &reqwest::Client, name: &str) -> Uuid {
    let response = admin
        .post(app.url("/registry/resources"))
        .json(&json!({ "name": name }))
        .send()
        .await
        .expect("create resource");
    assert_eq!(response.status(), 201);
    let body: Value = response.json().await.expect("create json");
    body["data"]["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("resource id in response")
}

async fn step_missing_registry_row_is_404_not_found(app: &TestApp, admin: &reqwest::Client) {
    step("missing_registry_row_is_404_not_found");
    let response = admin
        .get(app.url(&format!("/registry/resources/{}", Uuid::new_v4())))
        .send()
        .await
        .expect("get missing resource");
    assert_error(response, 404, codes::NOT_FOUND).await;
}

async fn step_no_operator_credential_is_401_unauthenticated(app: &TestApp) {
    step("no_operator_credential_is_401_unauthenticated");
    let response = reqwest::Client::new()
        .get(app.url("/registry/resources"))
        .send()
        .await
        .expect("list resources with no credential");
    assert_error(response, 401, codes::UNAUTHENTICATED).await;
}

async fn step_duplicate_resource_name_is_409_conflict(app: &TestApp, admin: &reqwest::Client) {
    step("duplicate_resource_name_is_409_conflict");
    let name = unique_name("dupe");
    let _ = create_resource(app, admin, &name).await;

    let response = admin
        .post(app.url("/registry/resources"))
        .json(&json!({ "name": name }))
        .send()
        .await
        .expect("create duplicate");
    let body = assert_json_api_error(response, 409).await;
    assert_eq!(body["errors"][0]["code"].as_str(), Some(codes::CONFLICT));
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("detail is a string");
    assert!(
        detail.contains("name") && !detail.contains(&name),
        "the column is named but the conflicting value is not: {detail}"
    );
}

async fn step_bound_field_delete_is_409_bound(app: &TestApp, admin: &reqwest::Client) {
    step("bound_field_delete_is_409_bound");
    let resource = unique_name("catalog");
    let _ = create_resource(app, admin, &resource).await;

    let field_name = unique_name("headline");
    let create = admin
        .post(app.url("/registry/fields"))
        .json(&json!({ "name": field_name, "type": "string" }))
        .send()
        .await
        .expect("create field");
    assert_eq!(create.status(), 201);
    let body: Value = create.json().await.expect("field json");
    let field_id = body["data"]["id"].as_str().expect("field id").to_owned();

    let attach = admin
        .post(app.url(&format!("/registry/resources/{resource}/fields")))
        .json(&json!({ "field": field_id }))
        .send()
        .await
        .expect("attach field");
    assert_eq!(attach.status(), 201);

    let response = admin
        .delete(app.url(&format!("/registry/fields/{field_id}")))
        .send()
        .await
        .expect("delete bound field");
    assert_error(response, 409, codes::BOUND).await;
}

/// C3's registry-plane half: a referenced row that doesn't exist is the
/// caller's mistake to fix, so it is `422`.
async fn step_orphan_permission_is_422_foreign_key_violation(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("orphan_permission_is_422_foreign_key_violation");
    let response = admin
        .post(app.url("/registry/permissions"))
        .json(&json!({
            "resource_id": Uuid::new_v4(),
            "role": "viewer",
            "action": "read",
        }))
        .send()
        .await
        .expect("create orphan permission");
    let body = assert_json_api_error(response, 422).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::FOREIGN_KEY_VIOLATION)
    );
    let detail = body["errors"][0]["detail"]
        .as_str()
        .expect("detail is a string");
    assert!(
        detail.contains("resource_id"),
        "detail names the column: {detail}"
    );
}

async fn step_reserved_resource_name_is_422_reserved_prefix(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("reserved_resource_name_is_422_reserved_prefix");
    let response = admin
        .post(app.url("/registry/resources"))
        .json(&json!({ "name": "metadata_users" }))
        .send()
        .await
        .expect("create a reserved-name resource");
    assert_error(response, 422, codes::RESERVED_PREFIX).await;
}

async fn step_malformed_query_value_is_400_invalid_query_parameter(
    app: &TestApp,
    admin: &reqwest::Client,
) {
    step("malformed_query_value_is_400_invalid_query_parameter");
    let response = admin
        .get(app.url("/registry/permissions?resource_id=not-a-uuid"))
        .send()
        .await
        .expect("list permissions with a malformed filter");
    let body = assert_json_api_error(response, 400).await;
    assert_eq!(
        body["errors"][0]["code"].as_str(),
        Some(codes::INVALID_QUERY_PARAMETER)
    );
    assert_eq!(
        body["errors"][0]["source"]["parameter"].as_str(),
        Some("resource_id")
    );
}
