//! `/api/admin/*` — the control plane's own surface.
//!
//! Only `whoami` lives here. The dev-token login this endpoint once sat beside
//! is gone; [`tests::the_dev_login_is_never_documented`] keeps it from coming
//! back into the spec.

use serde_json::{Map, Value, json};

use crate::schemas::jsonapi_response;

/// Tag grouping these operations in the rendered docs.
const TAG: &str = "Admin";

const EXAMPLE_ID: &str = "0f5c2a1e-3b6d-4c8a-9f21-7d5e4b3a2c10";

/// Register the control-plane operations onto `paths`.
pub(crate) fn add_admin_paths(paths: &mut Map<String, Value>) {
    paths.insert(
        "/api/admin/whoami".to_owned(),
        json!({ "get": whoami_operation() }),
    );
}

fn whoami_operation() -> Value {
    json!({
        "summary": "Fetch the authenticated operator",
        "description": "Resolve the caller's credential to the operator record \
            behind it.\n\n\
            This is the **control plane**. It takes the same session cookie or \
            API key `/api/auth` issues, but only from a user marked as an \
            operator. That mark is set out of band with `charter admin`; no \
            HTTP route grants it, and a user's `role` has no bearing on it.",
        "tags": [TAG],
        "security": [{ "BearerAuth": [] }],
        "responses": {
            "200": jsonapi_response(
                "The authenticated operator",
                json!({
                    "type": "object",
                    "required": ["data"],
                    "properties": {
                        "data": {
                            "type": "object",
                            "required": ["type", "id", "attributes"],
                            "properties": {
                                "type": { "type": "string", "const": "admin" },
                                "id": { "type": "string", "format": "uuid" },
                                "attributes": {
                                    "type": "object",
                                    "properties": {
                                        "name": { "type": "string" },
                                        "email": { "type": "string", "format": "email" }
                                    }
                                }
                            }
                        }
                    }
                }),
                json!({
                    "data": {
                        "type": "admin",
                        "id": EXAMPLE_ID,
                        "attributes": {
                            "name": "Jane Doe",
                            "email": "jane@example.com"
                        }
                    }
                }),
            ),
            "401": {
                "description": "No usable control-plane credential.\n\n\
                    Every failure renders identically — no credential, an \
                    unknown one, an expired one, and a valid one belonging to a \
                    non-operator alike — so this endpoint cannot be used to \
                    discover which addresses are operators."
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use crate::build_spec;

    #[test]
    fn whoami_is_always_documented() {
        let spec = build_spec(&[], &[], &[], false);
        assert!(
            spec["paths"]["/api/admin/whoami"]["get"].is_object(),
            "the control-plane whoami must appear in the spec"
        );
    }

    /// The dev-only login is gone, and must never be advertised again: no
    /// configuration can bring it back.
    #[test]
    fn the_dev_login_is_never_documented() {
        for include_registry in [false, true] {
            let spec = build_spec(&[], &[], &[], include_registry);
            assert!(
                spec["paths"]["/api/admin/dev-token"].is_null(),
                "dev-token must not appear in the spec (include_registry={include_registry})"
            );
        }
    }

    #[test]
    fn whoami_advertises_bearer_auth() {
        let spec = build_spec(&[], &[], &[], false);
        let security = &spec["paths"]["/api/admin/whoami"]["get"]["security"];
        assert!(
            security
                .as_array()
                .expect("security array")
                .iter()
                .any(|req| req.get("BearerAuth").is_some()),
            "the control plane must advertise a bearer credential: {security}"
        );
    }
}
