//! View-models rendered by the askama templates.
//!
//! Pure owned data — no `serde`/`askama` derives and no DB or HTTP types. The
//! askama `#[derive(Template)]` wrappers in [`crate::views`] borrow these.
//! Built by [`crate::build`] from the generated `OpenAPI` spec; unit-testable
//! without a database.

/// A single entry in the left navigation sidebar (and the landing-page grid).
pub(crate) struct NavItem {
    /// Resource name as it appears in the spec / URL (e.g. `properties`).
    pub(crate) name: String,
    /// Human label for display (Title Cased name).
    pub(crate) label: String,
    /// Link target, e.g. `/docs/properties`.
    pub(crate) href: String,
    /// Whether this is the active page (drives the nav highlight).
    pub(crate) active: bool,
}

/// One anchor in the right-hand "On this page" table of contents.
pub(crate) struct TocItem {
    /// `id` of the target element (without the leading `#`).
    pub(crate) anchor: String,
    /// Visible label.
    pub(crate) label: String,
    /// Nesting level (1 = section, 2 = sub-item) — drives indentation.
    pub(crate) level: u8,
}

/// Everything needed to render one `/docs/auth/{group}` page.
pub(crate) struct AuthPageDoc {
    /// Human page title, e.g. `Users & Sessions`.
    pub(crate) label: String,
    /// Static lede paragraph for the page.
    pub(crate) intro: String,
    /// Operations on the page, in display order.
    pub(crate) operations: Vec<OperationDoc>,
}

/// Everything needed to render a single `/docs/{resource}` page.
pub(crate) struct ResourceDoc {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) description: Option<String>,
    /// User-defined attributes, in declared order.
    pub(crate) properties: Vec<PropertyDoc>,
    /// Server-managed attributes (`created_at`, `updated_at`), shown separately.
    pub(crate) system_properties: Vec<PropertyDoc>,
    /// Per-field filter operators available on the list endpoint.
    pub(crate) filter_groups: Vec<FilterGroup>,
    /// Structural list query parameters (`_limit`, `_sort`, …).
    pub(crate) structural_params: Vec<StructuralParam>,
    /// Operations available for this resource (list/create/show/…).
    pub(crate) operations: Vec<OperationDoc>,
}

/// A documented attribute of a resource.
pub(crate) struct PropertyDoc {
    pub(crate) name: String,
    pub(crate) label: String,
    /// Human type label, e.g. `string`, `uuid`, `date-time`, `enum`.
    pub(crate) type_label: String,
    pub(crate) required: bool,
    /// Pre-rendered default value, when the field declares one.
    pub(crate) default: Option<String>,
    /// Extra constraints, pre-rendered (e.g. `max length 255`, `≥ 0`).
    pub(crate) constraints: Vec<String>,
    /// Allowed values for `enum` fields, pre-rendered.
    pub(crate) enum_values: Vec<String>,
    pub(crate) description: Option<String>,
}

/// All filter operators for one field, grouped for a tidy `<details>` block.
pub(crate) struct FilterGroup {
    pub(crate) field: String,
    pub(crate) params: Vec<FilterParam>,
}

/// A single `{field}__{op}` filter query parameter.
pub(crate) struct FilterParam {
    /// Full parameter name, e.g. `title__ilike`.
    pub(crate) name: String,
    /// Operator suffix, e.g. `ilike`.
    pub(crate) op: String,
    /// Human description of the accepted value.
    pub(crate) value_kind: String,
    pub(crate) description: String,
}

/// A non-filter list query parameter (`_limit`, `_offset`, `_sort`, `fields`,
/// `include`).
pub(crate) struct StructuralParam {
    pub(crate) name: String,
    pub(crate) description: String,
}

/// One operation card on a resource page.
pub(crate) struct OperationDoc {
    /// Anchor / TOC id, e.g. `list`, `create`, `show`.
    pub(crate) id: String,
    /// Human label, e.g. `List`, `Create`.
    pub(crate) label: String,
    /// HTTP method, upper-cased (`GET`, `POST`, …).
    pub(crate) method: String,
    /// Templated path, e.g. `/v1/properties/{id}`.
    pub(crate) path: String,
    pub(crate) summary: String,
    pub(crate) description: Option<String>,
    /// Example request body, when the operation takes one.
    pub(crate) request: Option<ExampleDoc>,
    /// Example success response body(ies).
    pub(crate) responses: Vec<ExampleDoc>,
    /// Documented error responses (status + description).
    pub(crate) errors: Vec<ErrorResponse>,
}

/// A pre-rendered example request or response body.
pub(crate) struct ExampleDoc {
    /// Heading for the block, e.g. `Request`, `200 OK`.
    pub(crate) label: String,
    pub(crate) media_type: String,
    /// Pretty-printed body (JSON or a CSV sample).
    pub(crate) body: String,
}

/// A documented non-2xx response.
pub(crate) struct ErrorResponse {
    pub(crate) status: String,
    pub(crate) description: String,
}
