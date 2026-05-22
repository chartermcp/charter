# `validation`

Strict JSON input validation for HTTP handlers.

Two guarantees:

1. **Drop unknown fields.** The request body is deserialized through `serde_json`,
   which silently drops any JSON key not declared on the target struct. Handlers
   only ever see the keys you opted into.
2. **Structured errors.** Failures (malformed JSON, missing required keys,
   business-rule violations) come back as a uniform JSON envelope with a stable
   machine-readable `error` code and a list of per-field problems.

## Wire format

Every error has the same top-level shape:

```json
{
  "error": "validation_failed",
  "message": "Request body failed validation",
  "errors": [
    { "field": "name", "code": "required", "message": "must not be empty" },
    { "field": "url",  "code": "invalid_url", "message": "must start with http:// or https://" }
  ]
}
```

| `error` code             | HTTP status | When                                   |
|--------------------------|-------------|----------------------------------------|
| `unsupported_media_type` | 415         | `Content-Type` is not `application/json` |
| `invalid_json`           | 400         | Body is empty or fails to parse        |
| `validation_failed`      | 422         | Body parsed but failed a `Validate` rule |

`errors` is populated only for `validation_failed`.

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
returns the error envelope directly. Your handler body only runs on success.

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
