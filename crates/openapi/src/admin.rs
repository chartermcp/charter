//! `/api/admin/*` — the control plane's own surface.
//!
//! Only `whoami` is documented. `POST /api/admin/dev-token` is mounted only
//! under `charter dev` and doesn't exist on a deployed server, so publishing
//! it would advertise a login that isn't real; `charter dev` prints its URL
//! in the startup banner instead.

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
        "description": "Resolve the caller's control-plane bearer token to the \
            `admins` row it is bound to, along with the issuer and subject that \
            identified them.\n\n\
            This is the **control plane**, which is separate from `/api/auth`: \
            it accepts only a JWT from the configured OIDC issuer, never a \
            session cookie or an API key. Operators are provisioned out of band \
            with `charter admin create`; a successful sign-in never creates one.",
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
                                        "email": { "type": "string", "format": "email" },
                                        "issuer": {
                                            "type": "string",
                                            "description": "The token's `iss` claim"
                                        },
                                        "subject": {
                                            "type": "string",
                                            "description": "The token's `sub` claim"
                                        }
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
                            "email": "jane@example.com",
                            "issuer": "https://idp.example.com/realms/charter",
                            "subject": "f:1c9e:jane"
                        }
                    }
                }),
            ),
            "401": {
                "description": "No usable control-plane credential.\n\n\
                    Every failure renders identically — missing token, bad \
                    signature, wrong audience, unknown operator, and disabled \
                    operator alike — so this endpoint cannot be used to discover \
                    which addresses are operators."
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

    /// The dev-only login must never be advertised: it does not exist on a
    /// deployed server, and no configuration can bring it back.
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
            "the control plane is bearer-only: {security}"
        );
    }
}
