//! Turns a paid Stripe checkout into a license row on a Charter server.
//!
//! The customer binary never calls this crate. Stripe calls the signer.
//! The signer writes the PASETO onto a `licenses` record through Charter's API.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::str_to_string,
    )
)]

use std::time::Duration as StdDuration;

use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use license::Feature;
use license::IssueInput;
use license::LicenseError;
use license::Signer;
use license::issue;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

mod stripe;

pub use stripe::{CheckoutRequest, StripeError, checkout_form, verify_signature};

/// How long a new license stays inside `exp`.
const LICENSE_DAYS: i64 = 365;
/// Extra days after `exp` where the key still counts.
const GRACE_DAYS: i64 = 14;

/// A paid checkout the signer knows how to turn into a license.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    pub event_id: String,
    pub user_id: String,
    pub email: String,
    pub plan: String,
    pub org_id: Option<String>,
    pub stripe_customer_id: Option<String>,
}

/// A license row as Charter stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseRow {
    pub id: Option<String>,
    pub license_id: String,
    pub user_id: String,
    pub email: String,
    pub org_id: Option<String>,
    pub plan: String,
    pub features: Vec<String>,
    pub token: String,
    pub expires_at: String,
    pub grace_until: String,
    pub stripe_customer_id: Option<String>,
}

/// Where the signer writes customers and licenses.
pub trait LicenseDirectory {
    /// # Errors
    ///
    /// Returns an error when the Charter API cannot be reached or refuses the write.
    fn find_license(&self, user_id: &str) -> Result<Option<LicenseRow>, DirectoryError>;

    /// # Errors
    ///
    /// Returns an error when the Charter API refuses the write.
    fn upsert_license(&self, row: &LicenseRow) -> Result<(), DirectoryError>;

    /// # Errors
    ///
    /// Returns an error when the Charter API refuses the write.
    fn upsert_customer(&self, row: &LicenseRow) -> Result<(), DirectoryError>;
}

/// A failure talking to the Charter license server.
#[derive(Debug, thiserror::Error)]
pub enum DirectoryError {
    /// The HTTP call failed or returned an error status.
    #[error("charter license API: {0}")]
    Api(String),
}

/// Why a webhook was not turned into a license.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// Stripe's signature did not match.
    #[error(transparent)]
    Stripe(#[from] StripeError),
    /// The event is not a completed checkout.
    #[error("ignored stripe event")]
    Ignored,
    /// The checkout is missing the user, email, or plan.
    #[error("checkout is missing user, email, or plan")]
    Incomplete,
    /// The token could not be signed.
    #[error(transparent)]
    License(#[from] LicenseError),
    /// Charter did not store the row.
    #[error(transparent)]
    Directory(#[from] DirectoryError),
}

/// Read a `checkout.session.completed` event.
///
/// Other event types return [`ApplyError::Ignored`].
///
/// # Errors
///
/// Returns an error when the JSON is not an event or the checkout is incomplete.
pub fn parse_event(body: &str) -> Result<Payment, ApplyError> {
    let value: Value = serde_json::from_str(body).map_err(|_| ApplyError::Incomplete)?;
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    if kind != "checkout.session.completed" {
        return Err(ApplyError::Ignored);
    }
    let event_id = value
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let object = value
        .get("data")
        .and_then(|data| data.get("object"))
        .ok_or(ApplyError::Incomplete)?;
    let metadata = object.get("metadata").cloned().unwrap_or(Value::Null);
    let user_id = meta_str(&metadata, "user_id")
        .or_else(|| object.get("client_reference_id").and_then(Value::as_str))
        .ok_or(ApplyError::Incomplete)?
        .to_owned();
    let plan = meta_str(&metadata, "plan")
        .ok_or(ApplyError::Incomplete)?
        .to_owned();
    let email = meta_str(&metadata, "email")
        .or_else(|| {
            object
                .get("customer_details")
                .and_then(|details| details.get("email"))
                .and_then(Value::as_str)
        })
        .ok_or(ApplyError::Incomplete)?
        .to_owned();
    if user_id.is_empty() || plan.is_empty() || email.is_empty() || event_id.is_empty() {
        return Err(ApplyError::Incomplete);
    }
    Ok(Payment {
        event_id,
        user_id,
        email,
        plan,
        org_id: meta_str(&metadata, "org_id").map(str::to_owned),
        stripe_customer_id: object
            .get("customer")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Sign a license for `payment` and write the customer and license rows.
///
/// A second call for the same user updates the existing license and keeps
/// its `license_id`.
///
/// # Errors
///
/// Returns an error when signing or the Charter write fails.
pub fn apply_payment(
    payment: &Payment,
    signer: &Signer,
    directory: &impl LicenseDirectory,
    now: DateTime<Utc>,
) -> Result<LicenseRow, ApplyError> {
    let existing = directory.find_license(&payment.user_id)?;
    let license_id = existing
        .as_ref()
        .map_or_else(|| Uuid::new_v4().to_string(), |row| row.license_id.clone());
    let record_id = existing.as_ref().and_then(|row| row.id.clone());
    let exp = now + Duration::days(LICENSE_DAYS);
    let grace_until = exp + Duration::days(GRACE_DAYS);
    let features = features_for(&payment.plan);
    let token = issue(
        signer,
        &IssueInput {
            license_id: &license_id,
            user_id: &payment.user_id,
            email: &payment.email,
            org_id: payment.org_id.as_deref(),
            plan: &payment.plan,
            features: Some(&features),
            not_before: now,
            exp,
            grace_until,
        },
    )?;
    let row = LicenseRow {
        id: record_id,
        license_id,
        user_id: payment.user_id.clone(),
        email: payment.email.clone(),
        org_id: payment.org_id.clone(),
        plan: payment.plan.clone(),
        features: features
            .iter()
            .map(|feature| feature.as_str().to_owned())
            .collect(),
        token,
        expires_at: stamp(exp),
        grace_until: stamp(grace_until),
        stripe_customer_id: payment.stripe_customer_id.clone(),
    };
    directory.upsert_customer(&row)?;
    directory.upsert_license(&row)?;
    Ok(row)
}

/// JSON:API body for `POST` or `PATCH /v1/licenses`.
#[must_use]
pub fn license_document(row: &LicenseRow) -> Value {
    json!({
        "data": {
            "type": "licenses",
            "attributes": {
                "license_id": row.license_id,
                "user_id": row.user_id,
                "email": row.email,
                "org_id": row.org_id,
                "plan": row.plan,
                "features": row.features,
                "token": row.token,
                "expires_at": row.expires_at,
                "grace_until": row.grace_until,
                "stripe_customer_id": row.stripe_customer_id,
            }
        }
    })
}

/// JSON:API body for `POST` or `PATCH /v1/customers`.
#[must_use]
pub fn customer_document(row: &LicenseRow) -> Value {
    json!({
        "data": {
            "type": "customers",
            "attributes": {
                "user_id": row.user_id,
                "email": row.email,
                "plan": row.plan,
                "stripe_customer_id": row.stripe_customer_id,
            }
        }
    })
}

fn features_for(plan: &str) -> Vec<Feature> {
    match plan {
        "pro" | "enterprise" => vec![
            Feature::Console,
            Feature::Organizations,
            Feature::Invitations,
            Feature::Sso,
        ],
        _ => Vec::new(),
    }
}

fn meta_str<'a>(metadata: &'a Value, name: &str) -> Option<&'a str> {
    metadata.get(name).and_then(Value::as_str)
}

fn stamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn blocking_http_client() -> Result<reqwest::blocking::Client, DirectoryError> {
    reqwest::blocking::Client::builder()
        .timeout(StdDuration::from_secs(10))
        .connect_timeout(StdDuration::from_secs(3))
        .build()
        .map_err(|err| DirectoryError::Api(format!("http client: {err}")))
}

/// Charter HTTP API used by the signer binary.
pub struct CharterClient {
    base_url: String,
    api_key: String,
    http: reqwest::blocking::Client,
}

impl CharterClient {
    /// `base_url` is the Charter origin, without a trailing slash.
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Result<Self, DirectoryError> {
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            http: blocking_http_client()?,
        })
    }

    fn get(&self, path_and_query: &str) -> Result<Value, DirectoryError> {
        self.send(self.http.get(format!("{}{path_and_query}", self.base_url)))
    }

    fn send(&self, request: reqwest::blocking::RequestBuilder) -> Result<Value, DirectoryError> {
        let response = request
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send()
            .map_err(|err| DirectoryError::Api(err.to_string()))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        let body = response
            .text()
            .map_err(|err| DirectoryError::Api(err.to_string()))?;
        if !status.is_success() {
            return Err(DirectoryError::Api(format!("{status}: {body}")));
        }
        serde_json::from_str(&body).map_err(|err| DirectoryError::Api(err.to_string()))
    }
}

impl LicenseDirectory for CharterClient {
    fn find_license(&self, user_id: &str) -> Result<Option<LicenseRow>, DirectoryError> {
        let value = self.get(&format!(
            "/v1/licenses?user_id__eq={}&_limit=1",
            urlencoding_user(user_id)
        ))?;
        let Some(first) = value
            .get("data")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
        else {
            return Ok(None);
        };
        Ok(Some(row_from_resource(first)))
    }

    fn upsert_license(&self, row: &LicenseRow) -> Result<(), DirectoryError> {
        let body = license_document(row);
        if let Some(id) = &row.id {
            self.send(
                self.http
                    .patch(format!("{}/v1/licenses/{id}", self.base_url))
                    .json(&body),
            )?;
        } else {
            self.send(
                self.http
                    .post(format!("{}/v1/licenses", self.base_url))
                    .json(&body),
            )?;
        }
        Ok(())
    }

    fn upsert_customer(&self, row: &LicenseRow) -> Result<(), DirectoryError> {
        let existing = self.get(&format!(
            "/v1/customers?user_id__eq={}&_limit=1",
            urlencoding_user(&row.user_id)
        ))?;
        let body = customer_document(row);
        if let Some(id) = existing
            .get("data")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("id"))
            .and_then(Value::as_str)
        {
            self.send(
                self.http
                    .patch(format!("{}/v1/customers/{id}", self.base_url))
                    .json(&body),
            )?;
        } else {
            self.send(
                self.http
                    .post(format!("{}/v1/customers", self.base_url))
                    .json(&body),
            )?;
        }
        Ok(())
    }
}

fn urlencoding_user(user_id: &str) -> String {
    user_id.replace('/', "%2F")
}

fn row_from_resource(resource: &Value) -> LicenseRow {
    let attributes = resource.get("attributes").cloned().unwrap_or(Value::Null);
    let text = |name: &str| {
        attributes
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let features = attributes
        .get("features")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    LicenseRow {
        id: resource
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        license_id: text("license_id"),
        user_id: text("user_id"),
        email: text("email"),
        org_id: attributes
            .get("org_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        plan: text("plan"),
        features,
        token: text("token"),
        expires_at: text("expires_at"),
        grace_until: text("grace_until"),
        stripe_customer_id: attributes
            .get("stripe_customer_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use license::generate_signer;
    use std::sync::Mutex;

    struct Memory {
        licenses: Mutex<Vec<LicenseRow>>,
        customers: Mutex<Vec<LicenseRow>>,
    }

    impl LicenseDirectory for Memory {
        fn find_license(&self, user_id: &str) -> Result<Option<LicenseRow>, DirectoryError> {
            let rows = self
                .licenses
                .lock()
                .map_err(|_| DirectoryError::Api("lock poisoned".to_owned()))?;
            let found = rows.iter().find(|row| row.user_id == user_id).cloned();
            drop(rows);
            Ok(found)
        }

        fn upsert_license(&self, row: &LicenseRow) -> Result<(), DirectoryError> {
            let mut next = row.clone();
            let mut rows = self
                .licenses
                .lock()
                .map_err(|_| DirectoryError::Api("lock poisoned".to_owned()))?;
            if let Some(existing) = rows.iter_mut().find(|item| item.user_id == row.user_id) {
                next.id = existing.id.clone().or_else(|| Some("row-1".to_owned()));
                *existing = next;
            } else {
                next.id = Some("row-1".to_owned());
                rows.push(next);
            }
            drop(rows);
            Ok(())
        }

        fn upsert_customer(&self, row: &LicenseRow) -> Result<(), DirectoryError> {
            self.customers
                .lock()
                .map_err(|_| DirectoryError::Api("lock poisoned".to_owned()))?
                .push(row.clone());
            Ok(())
        }
    }

    fn payment() -> Payment {
        Payment {
            event_id: "evt_1".to_owned(),
            user_id: "11111111-1111-4111-8111-111111111111".to_owned(),
            email: "ada@example.com".to_owned(),
            plan: "pro".to_owned(),
            org_id: None,
            stripe_customer_id: Some("cus_1".to_owned()),
        }
    }

    #[test]
    fn a_replayed_payment_updates_the_same_license() {
        let signer = generate_signer("kid").unwrap();
        let directory = Memory {
            licenses: Mutex::new(Vec::new()),
            customers: Mutex::new(Vec::new()),
        };
        let now = Utc::now();
        let later = now + Duration::seconds(5);
        let first = apply_payment(&payment(), &signer, &directory, now).unwrap();
        let second = apply_payment(&payment(), &signer, &directory, later).unwrap();
        assert_eq!(first.license_id, second.license_id);
        assert_ne!(first.token, second.token);
        assert_eq!(directory.licenses.lock().expect("lock").len(), 1);
        let verified = license::verify(&second.token, &[signer.trusted_key()], later).unwrap();
        assert_eq!(verified.email, "ada@example.com");
        assert_eq!(verified.user_id, payment().user_id);
    }

    #[test]
    fn a_checkout_event_names_the_user() {
        let body = r#"{
            "id": "evt_1",
            "type": "checkout.session.completed",
            "data": {
                "object": {
                    "customer": "cus_1",
                    "customer_details": {"email": "ada@example.com"},
                    "metadata": {"user_id": "user-1", "plan": "pro"}
                }
            }
        }"#;
        let parsed = parse_event(body).unwrap();
        assert_eq!(parsed.user_id, "user-1");
        assert_eq!(parsed.email, "ada@example.com");
        assert_eq!(parsed.plan, "pro");
    }

    #[test]
    fn other_events_are_ignored() {
        let err = parse_event(r#"{"id":"evt_2","type":"charge.succeeded","data":{"object":{}}}"#)
            .unwrap_err();
        assert!(matches!(err, ApplyError::Ignored));
    }
}
