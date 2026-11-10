//! Stripe Checkout and webhook signature checks.

use std::fmt::Write;

use hmac::Mac;
use sha2::Sha256;

/// A Checkout Session the website asks Stripe to open.
#[derive(Debug, Clone)]
pub struct CheckoutRequest<'a> {
    pub user_id: &'a str,
    pub email: &'a str,
    pub plan: &'a str,
    pub org_id: Option<&'a str>,
    pub price_id: &'a str,
    pub success_url: &'a str,
    pub cancel_url: &'a str,
}

/// Why a Stripe webhook was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StripeError {
    /// The `Stripe-Signature` header is missing a timestamp or `v1` signature.
    #[error("stripe signature header is incomplete")]
    Malformed,
    /// The signature does not match the webhook secret.
    #[error("stripe signature does not match")]
    Invalid,
    /// The timestamp is outside the allowed window.
    #[error("stripe signature timestamp is outside the window")]
    Stale,
}

/// Form body for `POST /v1/checkout/sessions`.
#[must_use]
pub fn checkout_form(request: &CheckoutRequest<'_>) -> String {
    let mut pairs = vec![
        ("mode", "payment".to_owned()),
        ("success_url", request.success_url.to_owned()),
        ("cancel_url", request.cancel_url.to_owned()),
        ("client_reference_id", request.user_id.to_owned()),
        ("customer_email", request.email.to_owned()),
        ("metadata[user_id]", request.user_id.to_owned()),
        ("metadata[plan]", request.plan.to_owned()),
        ("metadata[email]", request.email.to_owned()),
        ("line_items[0][price]", request.price_id.to_owned()),
        ("line_items[0][quantity]", "1".to_owned()),
    ];
    if let Some(org_id) = request.org_id {
        pairs.push(("metadata[org_id]", org_id.to_owned()));
    }
    pairs
        .into_iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(&value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Check `Stripe-Signature` over the raw body.
///
/// `now` and `tolerance` are unix seconds. Stripe's own window is 300 seconds.
///
/// # Errors
///
/// Returns an error when the header is missing, stale, or the HMAC does not match.
pub fn verify_signature(
    secret: &str,
    header: &str,
    body: &[u8],
    now: i64,
    tolerance: i64,
) -> Result<(), StripeError> {
    let mut timestamp: Option<i64> = None;
    let mut signatures: Vec<Vec<u8>> = Vec::new();
    for part in header.split(',') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        if name == "t" {
            timestamp = value.parse().ok();
        } else if name == "v1" {
            if let Ok(bytes) = decode_hex(value) {
                signatures.push(bytes);
            }
        }
    }
    let Some(timestamp) = timestamp else {
        return Err(StripeError::Malformed);
    };
    if signatures.is_empty() {
        return Err(StripeError::Malformed);
    }
    if (now - timestamp).abs() > tolerance {
        return Err(StripeError::Stale);
    }
    let signed = format!("{timestamp}.");
    let mut matched = false;
    for signature in &signatures {
        let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret.as_bytes())
            .map_err(|_| StripeError::Invalid)?;
        mac.update(signed.as_bytes());
        mac.update(body);
        if mac.verify_slice(signature).is_ok() {
            matched = true;
        }
    }
    if matched {
        Ok(())
    } else {
        Err(StripeError::Invalid)
    }
}

fn encode(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn decode_hex(raw: &str) -> Result<Vec<u8>, StripeError> {
    if raw.len() % 2 != 0 {
        return Err(StripeError::Malformed);
    }
    let mut bytes = Vec::with_capacity(raw.len() / 2);
    let chars: Vec<u8> = raw.bytes().collect();
    for pair in chars.chunks(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        bytes.push((hi << 4) | lo);
    }
    Ok(bytes)
}

const fn hex_nibble(byte: u8) -> Result<u8, StripeError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(StripeError::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;

    fn hex_digest(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    #[test]
    fn checkout_form_carries_the_user_and_plan() {
        let body = checkout_form(&CheckoutRequest {
            user_id: "user-1",
            email: "ada@example.com",
            plan: "pro",
            org_id: None,
            price_id: "price_pro",
            success_url: "https://charter.example/done",
            cancel_url: "https://charter.example/cancel",
        });
        assert!(body.contains("metadata%5Buser_id%5D=user-1"));
        assert!(body.contains("metadata%5Bplan%5D=pro"));
        assert!(body.contains("client_reference_id=user-1"));
        assert!(body.contains("line_items%5B0%5D%5Bprice%5D=price_pro"));
    }

    #[test]
    fn a_matching_signature_is_accepted() {
        let secret = "whsec_test";
        let body = br#"{"id":"evt_1"}"#;
        let timestamp = 1_700_000_000_i64;
        let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        let digest = mac.finalize().into_bytes();
        let hex = hex_digest(&digest);
        let header = format!("t={timestamp},v1={hex}");
        verify_signature(secret, &header, body, timestamp, 300).unwrap();
    }

    #[test]
    fn a_bad_signature_is_rejected() {
        let err = verify_signature(
            "whsec_test",
            "t=1700000000,v1=abcd",
            br"{}",
            1_700_000_000,
            300,
        )
        .unwrap_err();
        assert_eq!(err, StripeError::Invalid);
    }

    #[test]
    fn a_stale_timestamp_is_rejected() {
        let secret = "whsec_test";
        let body = br"{}";
        let timestamp = 1_700_000_000_i64;
        let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        let digest = mac.finalize().into_bytes();
        let hex = hex_digest(&digest);
        let header = format!("t={timestamp},v1={hex}");
        let err = verify_signature(secret, &header, body, timestamp + 10_000, 300).unwrap_err();
        assert_eq!(err, StripeError::Stale);
    }
}
