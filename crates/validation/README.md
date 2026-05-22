# `validation`

Strict JSON input validation for HTTP handlers. Errors are emitted in
[JSON:API 1.1](https://jsonapi.org/format/) error format with
`Content-Type: application/vnd.api+json`.

Two guarantees:

1. **Drop unknown fields.** The request body is deserialized through `serde_json`,
   which silently drops any JSON key not declared on the target struct. Handlers
   only ever see the keys you opted into.
2. **Structured errors.** Failures (malformed JSON, missing required keys,
   business-rule violations) come back as a JSON:API error document with one
   error object per problem and a `source.pointer` indicating the offending
   attribute.

## Wire format

Every error response is a JSON:API error document:

```json
HTTP/1.1 422 Unprocessable Entity
Content-Type: application/vnd.api+json

{
  "errors": [
    {
      "status": "422",
      "code": "required",
      "title": "Validation Error",
      "detail": "must not be empty",
      "source": { "pointer": "/data/attributes/name" }
    },
    {
      "status": "422",
      "code": "invalid_url",
      "title": "Validation Error",
      "detail": "must start with http:// or https://",
      "source": { "pointer": "/data/attributes/url" }
    }
  ]
}
```

| `code` value             | HTTP status | When                                     |
|--------------------------|-------------|------------------------------------------|
| `unsupported_media_type` | 415         | `Content-Type` is neither `application/json` nor `application/vnd.api+json` |
| `invalid_json`           | 400         | Body is empty or fails to parse          |
| `<rule code>`            | 422         | Body parsed but failed a `Validate` rule |

For `invalid_json` and `unsupported_media_type`, exactly one error object is
returned and `source` is omitted. For `validation_failed` (422), every failing
rule contributes one error object and `source.pointer` always points at
`/data/attributes/<field path>`.

### Field paths → JSON Pointers

Field names use dotted/bracketed notation in handler code (`name`,
`relations.resource`, `enum_values[0]`) and are translated to RFC 6901 JSON
Pointers in the wire format:

| Field path              | JSON Pointer                                |
|-------------------------|---------------------------------------------|
| `name`                  | `/data/attributes/name`                     |
| `relations.resource`    | `/data/attributes/relations/resource`       |
| `enum_values[0]`        | `/data/attributes/enum_values/0`            |
| `validations[2].rule`   | `/data/attributes/validations/2/rule`       |

## Usage

### 1. Declare your input type

Use `serde` derive as normal. Unknown keys are dropped automatically — no
`#[serde(deny_unknown_fields)]`.

```rust
use serde::Deserialize;
use validation::{Validate, ValidationErrors, Validator};
use validation::rules::{identifier, max_length, required_str};

#[derive(Deserialize)]
pub struct CreateResource {
    pub name: String,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

impl Validate for CreateResource {
    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check("name", &self.name.as_str(), |s| required_str(s))
            .check("name", &self.name.as_str(), |s| max_length(s, 63))
            .check("name", &self.name.as_str(), |s| identifier(s));
        if let Some(d) = &self.description {
            v.check("description", &d.as_str(), |s| max_length(s, 4096));
        }
        v.finish()
    }
}
```

### 2. Use the `Valid<T>` extractor in your handler

```rust
use axum::Json;
use validation::Valid;

async fn create(Valid(body): Valid<CreateResource>) -> Json<CreateResource> {
    // body has been deserialized AND validated — guaranteed by the extractor.
    Json(body)
}
```

If parsing or validation fails, the extractor short-circuits the handler and
returns the JSON:API error document directly. Your handler body only runs on
success.

The extractor accepts both `application/json` and `application/vnd.api+json`
as the request `Content-Type`.

## Validator builder

`Validator` accumulates every failure before returning so the client gets a
complete report instead of one error at a time:

```rust
let mut v = Validator::new();
v.check("name", &name.as_str(), |s| required_str(s));
v.check("url", &url.as_str(), |s| http_url(s));
if some_other_condition {
    v.push("field_x", "invalid_combination", "field_x cannot be used with field_y");
}
v.finish()  // -> Result<(), ValidationErrors>
```

## Built-in rules (`validation::rules`)

| Function          | Code               | What it checks                                        |
|-------------------|--------------------|-------------------------------------------------------|
| `required_str`    | `required`         | Non-empty after trimming whitespace                   |
| `min_length(n)`   | `min_length`       | At least `n` characters                               |
| `max_length(n)`   | `max_length`       | At most `n` characters                                |
| `identifier`      | `invalid_identifier` | Postgres-safe identifier (`[A-Za-z_][A-Za-z0-9_]*`) |
| `http_url`        | `invalid_url`      | Starts with `http://` or `https://`, has a host       |
| `one_of(allowed)` | `invalid_value`    | Matches one of the strings in `allowed`               |

Add your own by writing a `fn(&T) -> Result<(), (&'static str, String)>` and
passing it to `Validator::check`.

## Exports

Other crates that want to emit JSON:API errors directly can reuse:

- `ErrorDocument` — `{"errors": [...]}` envelope with `into_response_with(status)`.
- `ErrorDocument::single(status, code, title, detail)` — one-error shortcut.
- `JsonApiError`, `ErrorSource` — raw types for hand-built errors.
- `JSONAPI_CONTENT_TYPE` — the `application/vnd.api+json` constant.
