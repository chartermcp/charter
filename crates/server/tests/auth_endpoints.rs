//! End-to-end coverage of the `/api/auth/*` surface served by `server`
//! (US-003): sign-up / sign-in / sign-out, get-session, whoami,
//! change-password, the api-key lifecycle (create / list / revoke), and token
//! issuance + throttle. Drives the real `server::router` against a Postgres
//! testcontainer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::disallowed_macros,
    clippy::str_to_string,
    clippy::too_many_lines
)]

mod common;

use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use common::{COOKIE_KEY, SESSION_COOKIE_NAME, start_db};

/// Boot the real server router (with the test cookie key so signed cookies
/// verify) and return its base URL.
async fn spawn_server(pool: &sqlx::PgPool) -> String {
    let state = server::AppState::with_cookie_key(pool.clone(), COOKIE_KEY);
    let app = server::router(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("axum::serve");
    });
    format!("http://{address}")
}

/// Pull the `charter_auth_session_token=<value>` pair out of a response's
/// `Set-Cookie` header, ready to send back as a `Cookie` header.
fn session_cookie(resp: &reqwest::Response) -> Option<String> {
    resp.headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|c| c.starts_with(SESSION_COOKIE_NAME))
        .map(|c| c.split(';').next().unwrap_or(c).to_owned())
}

#[tokio::test]
async fn auth_surface_full_lifecycle() {
    drop(tracing_subscriber::fmt().with_test_writer().try_init());

    let test_db = start_db().await;
    let pool = &test_db.pool;
    let base_url = spawn_server(pool).await;
    let client = reqwest::Client::new();

    let email = format!("user-{}@example.com", uuid::Uuid::new_v4());
    let password = "Sup3rSecret!";

    // ---- 1. Sign-up -------------------------------------------------------
    let resp = client
        .post(format!("{base_url}/api/auth/sign-up/email"))
        .json(&json!({ "name": "Ada Lovelace", "email": email, "password": password }))
        .send()
        .await
        .expect("sign-up completes");
    assert_eq!(resp.status(), StatusCode::OK, "sign-up should succeed");
    let signup_cookie = session_cookie(&resp).expect("sign-up sets a session cookie");
    let body: Value = resp.json().await.expect("sign-up json");
    let api_key = body["meta"]["apiKey"]
        .as_str()
        .expect("sign-up mints an api key")
        .to_owned();
    let user_id = body["data"]["id"].as_str().expect("user id").to_owned();
    assert!(!api_key.is_empty());

    // A duplicate sign-up funnels into the generic 422 email error.
    let resp = client
        .post(format!("{base_url}/api/auth/sign-up/email"))
        .json(&json!({ "name": "Someone Else", "email": email, "password": password }))
        .send()
        .await
        .expect("duplicate sign-up completes");
    assert_eq!(
        resp.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "a duplicate email must be rejected with 422"
    );

    // ---- 2. whoami with the freshly minted bearer key ---------------------
    let resp = client
        .get(format!("{base_url}/api/auth/whoami"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .expect("whoami completes");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("whoami json");
    assert_eq!(body["data"]["id"].as_str(), Some(user_id.as_str()));
    assert_eq!(
        body["data"]["attributes"]["email"].as_str(),
        Some(email.as_str())
    );

    // whoami without credentials → 401.
    let resp = client
        .get(format!("{base_url}/api/auth/whoami"))
        .send()
        .await
        .expect("anon whoami completes");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // ---- 3. get-session with the sign-up cookie ---------------------------
    let resp = client
        .get(format!("{base_url}/api/auth/get-session"))
        .header("Cookie", &signup_cookie)
        .send()
        .await
        .expect("get-session completes");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("get-session json");
    assert!(
        !body["data"].is_null(),
        "an active session should be returned"
    );

    // get-session with no cookie → `{ data: null }`.
    let resp = client
        .get(format!("{base_url}/api/auth/get-session"))
        .send()
        .await
        .expect("anon get-session completes");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("anon get-session json");
    assert!(body["data"].is_null());

    // ---- 4. Sign-in -------------------------------------------------------
    let resp = client
        .post(format!("{base_url}/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("sign-in completes");
    assert_eq!(resp.status(), StatusCode::OK, "sign-in should succeed");
    let signin_cookie = session_cookie(&resp).expect("sign-in sets a session cookie");

    // Wrong password → 401 INVALID_CREDENTIALS.
    let resp = client
        .post(format!("{base_url}/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": "wrong-password" }))
        .send()
        .await
        .expect("bad sign-in completes");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // ---- 5. Change-password ----------------------------------------------
    let new_password = "EvenM0reSecret!";
    let resp = client
        .post(format!("{base_url}/api/auth/change-password"))
        .header("Cookie", &signin_cookie)
        .json(&json!({ "currentPassword": password, "newPassword": new_password }))
        .send()
        .await
        .expect("change-password completes");
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "change-password should succeed"
    );

    // A weak new password is rejected by the policy (422) — even before auth.
    let resp = client
        .post(format!("{base_url}/api/auth/change-password"))
        .header("Cookie", &signin_cookie)
        .json(&json!({ "currentPassword": new_password, "newPassword": "short" }))
        .send()
        .await
        .expect("weak change-password completes");
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Old password no longer signs in; the new one does.
    let resp = client
        .post(format!("{base_url}/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": password }))
        .send()
        .await
        .expect("old-password sign-in completes");
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let resp = client
        .post(format!("{base_url}/api/auth/sign-in/email"))
        .json(&json!({ "email": email, "password": new_password }))
        .send()
        .await
        .expect("new-password sign-in completes");
    assert_eq!(resp.status(), StatusCode::OK);

    // ---- 6. API-key lifecycle (create / list / revoke) --------------------
    let resp = client
        .post(format!("{base_url}/api/auth/api-key"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({ "name": "CI key" }))
        .send()
        .await
        .expect("api-key create completes");
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body: Value = resp.json().await.expect("api-key create json");
    let new_key_id = body["data"]["id"].as_str().expect("new key id").to_owned();
    assert!(
        body["meta"]["key"].as_str().is_some_and(|k| !k.is_empty()),
        "the plaintext key is returned once in meta"
    );

    let resp = client
        .get(format!("{base_url}/api/auth/api-key"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .expect("api-key list completes");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("api-key list json");
    let listed = body["data"]
        .as_array()
        .expect("list is an array")
        .iter()
        .any(|k| k["id"].as_str() == Some(new_key_id.as_str()));
    assert!(listed, "the created key should appear in the list");

    let resp = client
        .delete(format!("{base_url}/api/auth/api-key/{new_key_id}"))
        .header("Authorization", format!("Bearer {api_key}"))
        .send()
        .await
        .expect("api-key revoke completes");
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("api-key revoke json");
    assert_eq!(body["meta"]["success"].as_bool(), Some(true));

    // ---- 7. Sign-out invalidates the session -----------------------------
    let resp = client
        .post(format!("{base_url}/api/auth/sign-out"))
        .header("Cookie", &signin_cookie)
        .send()
        .await
        .expect("sign-out completes");
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = client
        .get(format!("{base_url}/api/auth/get-session"))
        .header("Cookie", &signin_cookie)
        .send()
        .await
        .expect("post-signout get-session completes");
    let body: Value = resp.json().await.expect("post-signout json");
    assert!(
        body["data"].is_null(),
        "the session must be gone after sign-out"
    );

    // ---- 8. Token issuance + throttle ------------------------------------
    let resp = client
        .post(format!("{base_url}/api/auth/token"))
        .json(&json!({ "email": email, "password": new_password }))
        .send()
        .await
        .expect("token issuance completes");
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "token issuance should succeed"
    );
    let body: Value = resp.json().await.expect("token json");
    assert!(
        body["meta"]["token"]
            .as_str()
            .is_some_and(|t| !t.is_empty()),
        "a fresh api-key token is returned"
    );

    // Hammer with a wrong password until the brute-force throttle trips (429
    // with a `Retry-After` header). Five failures fill the window; the sixth
    // pre-check rejects.
    let throttle_email = format!("throttle-{}@example.com", uuid::Uuid::new_v4());
    let mut throttled = false;
    for _ in 0..8 {
        let resp = client
            .post(format!("{base_url}/api/auth/token"))
            .json(&json!({ "email": throttle_email, "password": "definitely-wrong" }))
            .send()
            .await
            .expect("throttle attempt completes");
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            assert!(
                resp.headers().contains_key("retry-after"),
                "a throttled response must carry Retry-After"
            );
            throttled = true;
            break;
        }
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "a pre-throttle failure is a 401"
        );
    }
    assert!(throttled, "repeated failures must eventually be throttled");
}
