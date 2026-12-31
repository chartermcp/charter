//! Reading and validating the JSON:API document of a create, replace or update.

use laravel::db::{self, col};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Map, Value};

use super::error::{ApiError, ApiErrors};
use crate::actions::fields::AUTH_USERS;
use crate::models::User;
use crate::support::authz::{ApplyChecksError, Check, Claims, apply_checks};
use crate::support::field_validations;
use crate::support::registry::{FieldDef, FieldKind, ResourceDef};
use crate::support::sensitive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Create,
    Replace,
    Patch,
}

/// Everything a write checks against, so the parser takes one argument for the caller's side.
pub struct Writer<'a> {
    pub resource: &'a ResourceDef,
    pub writable: &'a [String],
    /// The fields a replace resets when the document leaves them out.
    pub replaced: &'a [String],
    pub checks: &'a [Check],
    pub claims: &'a Claims,
}

/// A write that could not be completed: a client-facing API refusal, or a server failure.
#[derive(Debug)]
pub enum WriteFailure {
    /// The request is refused with an API error document.
    Api(ApiErrors),
    /// The write could not be checked or encrypted because of a server failure.
    Server(laravel::Error),
}

impl From<ApiError> for WriteFailure {
    fn from(error: ApiError) -> Self {
        Self::Api(error.into())
    }
}

impl From<ApiErrors> for WriteFailure {
    fn from(errors: ApiErrors) -> Self {
        Self::Api(errors)
    }
}

impl From<laravel::Error> for WriteFailure {
    fn from(error: laravel::Error) -> Self {
        Self::Server(error)
    }
}

impl Writer<'_> {
    /// The attributes to store, with permission checks applied and defaults filled in.
    pub async fn parse(
        &self,
        mode: Mode,
        path_id: Option<Uuid>,
        body: Option<&[u8]>,
    ) -> Result<Map<String, Value>, WriteFailure> {
        let data = document(self.resource, path_id, body)?;
        let mut errors = Vec::new();
        let mut attributes = Map::new();

        for (name, value) in data {
            if self.resource.field(&name).is_none() {
                errors.push(ApiError::validation(
                    "unknown_field",
                    &name,
                    format!("`{name}` is not a field of {}", self.resource.name),
                ));
            } else if !self.writable.contains(&name) {
                errors.push(
                    ApiError::forbidden(format!(
                        "writing field `{name}` is not allowed for your role; writable fields: {}",
                        list(self.writable)
                    ))
                    .pointer(format!("/data/attributes/{name}")),
                );
            } else {
                attributes.insert(name, value);
            }
        }

        ApiErrors::check(std::mem::take(&mut errors))?;

        let written = attributes.keys().cloned().collect::<Vec<_>>();

        if let Err(error) = apply_checks(&mut attributes, self.checks, self.claims, Some(&written)) {
            return Err(forbidden_check(&error).into());
        }

        attributes.retain(|name, _| self.resource.field(name).is_some());

        if mode != Mode::Patch {
            for field in &self.resource.fields {
                let settable = mode == Mode::Create || self.replaced.contains(&field.name);

                if settable
                    && !attributes.contains_key(&field.name)
                    && let Some(default) = &field.default_value
                {
                    attributes.insert(field.name.clone(), default.clone());
                }
            }
        }

        for field in &self.resource.fields {
            match attributes.get(&field.name) {
                Some(Value::Null) if field.required => errors.push(required(field, true)),
                Some(Value::Null) => {}
                Some(value) => {
                    if field.sensitive && sensitive::is_mask(value) {
                        errors.push(ApiError::validation(
                            "invalid_value",
                            &field.name,
                            format!("`{}` cannot be written as the masked placeholder", field.name),
                        ));
                    } else {
                        match check_value(field, value).await {
                            Ok(()) => {}
                            Err(CheckError::Invalid(error)) => errors.push(error),
                            Err(CheckError::Server(error)) => {
                                return Err(WriteFailure::Server(error));
                            }
                        }
                    }
                }
                None if field.required
                    && (mode == Mode::Create || (mode == Mode::Replace && self.replaced.contains(&field.name))) =>
                {
                    errors.push(required(field, self.writable.contains(&field.name)));
                }
                None => {}
            }
        }

        ApiErrors::check(errors)?;

        if attributes.is_empty() && mode == Mode::Patch {
            return Err(ApiError::bad_request("no attributes to update")
                .pointer("/data/attributes")
                .into());
        }

        Ok(attributes)
    }
}

fn document(
    resource: &ResourceDef,
    path_id: Option<Uuid>,
    body: Option<&[u8]>,
) -> Result<Map<String, Value>, ApiErrors> {
    let Some(body) = body.filter(|body| !body.is_empty()) else {
        return Err(
            ApiError::bad_request("a JSON:API document with a `data` object is required")
                .pointer("/data")
                .into(),
        );
    };

    let mut document: Value = serde_json::from_slice(body)
        .map_err(|error| ApiError::invalid_json(format!("body is not valid JSON: {error}")))?;

    let Some(Value::Object(mut data)) = document.get_mut("data").map(Value::take) else {
        return Err(
            ApiError::bad_request("body must be a JSON:API document with a `data` object")
                .pointer("/data")
                .into(),
        );
    };

    match data.get("type").and_then(Value::as_str) {
        Some(kind) if kind == resource.name => {}
        Some(kind) => {
            return Err(ApiError::type_mismatch(format!(
                "`data.type` is `{kind}` but this endpoint is `{}`",
                resource.name
            ))
            .pointer("/data/type")
            .into());
        }
        None => {
            return Err(ApiError::bad_request("`data.type` is required")
                .pointer("/data/type")
                .into());
        }
    }

    if let (Some(path_id), Some(body_id)) = (path_id, data.get("id"))
        // INTENTIONAL: a body id that is not a UUID cannot match the path id.
        && body_id.as_str().and_then(|id| id.parse::<Uuid>().ok()) != Some(path_id)
    {
        return Err(ApiError::conflict("`data.id` does not match the id in the URL")
            .pointer("/data/id")
            .into());
    }

    match data.remove("attributes") {
        Some(Value::Object(attributes)) => Ok(attributes),
        None => Ok(Map::new()),
        Some(_) => Err(ApiError::bad_request("`data.attributes` must be an object")
            .pointer("/data/attributes")
            .into()),
    }
}

fn list(names: &[String]) -> String {
    if names.is_empty() {
        String::from("none")
    } else {
        names.join(", ")
    }
}

/// A required field the caller cannot write is reported as such, so the fix is a role change
/// rather than a different request body.
fn required(field: &FieldDef, writable: bool) -> ApiError {
    let detail = if writable {
        format!("`{}` is required", field.name)
    } else {
        format!(
            "`{}` is required but your role cannot write it, so your role cannot create this record",
            field.name
        )
    };

    ApiError::validation("required", &field.name, detail)
}

fn forbidden_check(error: &ApplyChecksError) -> ApiError {
    match error {
        ApplyChecksError::ForbiddenValue { field } => {
            ApiError::forbidden(format!("the value of `{field}` is not allowed for your role"))
                .pointer(format!("/data/attributes/{field}"))
        }
        ApplyChecksError::UnresolvedClaim(claim) => ApiError::forbidden(format!(
            "this permission needs the `{claim}` claim, which your credential does not carry"
        )),
    }
}

enum CheckError {
    Invalid(ApiError),
    Server(laravel::Error),
}

async fn check_value(field: &FieldDef, value: &Value) -> Result<(), CheckError> {
    let invalid = |detail: String| CheckError::Invalid(ApiError::validation("invalid_type", &field.name, detail));

    check_type(field, value).map_err(invalid)?;

    if !field.validations.is_empty() {
        field_validations::validate_value(&field.name, value, &field.validations)
            .await
            .map_err(|detail| CheckError::Invalid(ApiError::validation("invalid_value", &field.name, detail)))?;
    }

    if field.kind == FieldKind::Relation {
        check_relation(field, value).await?;
    }

    Ok(())
}

async fn check_relation(field: &FieldDef, value: &Value) -> Result<(), CheckError> {
    let Some(relation) = &field.relation else {
        return Ok(());
    };

    let ids = if field.to_many {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
    } else {
        value.as_str().into_iter().collect::<Vec<_>>()
    };

    if !all_related_live(&relation.resource, &ids)
        .await
        .map_err(CheckError::Server)?
    {
        return Err(CheckError::Invalid(ApiError::validation(
            "invalid_value",
            &field.name,
            format!("`{}` must be the id of a live {} record", field.name, relation.resource),
        )));
    }

    Ok(())
}

async fn all_related_live(target: &str, ids: &[&str]) -> laravel::Result<bool> {
    if ids.is_empty() {
        return Ok(true);
    }

    // INTENTIONAL: a relation id that is not a UUID is not a live related record.
    let Ok(mut uuids) = ids.iter().map(|id| id.parse::<Uuid>()).collect::<Result<Vec<_>, _>>() else {
        return Ok(false);
    };
    uuids.sort_unstable();
    uuids.dedup();
    let expected = u64::try_from(uuids.len())?;

    if target == AUTH_USERS {
        let found = User::query().filter(User::id.is_in(&uuids)).count().await?;
        return Ok(found == expected);
    }

    if !target
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Ok(false);
    }

    let connection = db::default_connection()?;
    if !connection.schema().has_table(target).await? {
        return Ok(false);
    }

    let found = db::table(target)
        .filter(col("id").is_in(&uuids) & col("deleted_at").is_null())
        .count()
        .await?;

    Ok(found == expected)
}

fn check_type(field: &FieldDef, value: &Value) -> Result<(), String> {
    let name = &field.name;
    let expected = |kind: &str| Err(format!("`{name}` must be {kind}"));

    if field.to_many {
        let valid = value.as_array().is_some_and(|ids| {
            ids.iter()
                .all(|id| id.as_str().is_some_and(|id| id.parse::<Uuid>().is_ok()))
        });

        return if valid { Ok(()) } else { expected("an array of UUIDs") };
    }

    match field.kind {
        FieldKind::String | FieldKind::Text if value.is_string() => Ok(()),
        FieldKind::String | FieldKind::Text => expected("a string"),
        FieldKind::Number | FieldKind::Timestamp if value.is_number() => Ok(()),
        FieldKind::Number | FieldKind::Timestamp => expected("a number"),
        FieldKind::Boolean if value.is_boolean() => Ok(()),
        FieldKind::Boolean => expected("true or false"),
        FieldKind::Datetime if value.as_str().is_some_and(|text| text.parse::<Timestamp>().is_ok()) => Ok(()),
        FieldKind::Datetime => expected("an RFC 3339 timestamp such as 2026-01-15T10:30:00Z"),
        FieldKind::Uuid | FieldKind::Relation if value.as_str().is_some_and(|text| text.parse::<Uuid>().is_ok()) => {
            Ok(())
        }
        FieldKind::Uuid | FieldKind::Relation => expected("a UUID"),
        FieldKind::Enum
            if value
                .as_str()
                .is_some_and(|text| field.enum_values.iter().any(|allowed| allowed == text)) =>
        {
            Ok(())
        }
        FieldKind::Enum => Err(format!("`{name}` must be one of: {}", field.enum_values.join(", "))),
        FieldKind::Json | FieldKind::Other => Ok(()),
    }
}
