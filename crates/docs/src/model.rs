//! View-models rendered by the docs pages.
//!
//! Pure owned data, built by [`crate::build`] from the generated `OpenAPI`
//! spec. Pages clone these into Topcoat views.

/// A single entry in the left navigation sidebar (and the landing-page grid).
#[derive(Clone)]
pub(crate) struct NavItem {
    /// Resource name as it appears in the spec / URL (e.g. `properties`).
    pub(crate) name: String,
    pub(crate) label: String,
    /// Link target, e.g. `/docs/properties`.
    pub(crate) href: String,
    /// Whether this is the active page (drives the nav highlight).
    pub(crate) active: bool,
}

/// One anchor in the right-hand "On this page" table of contents.
#[derive(Clone)]
pub(crate) struct TocItem {
    /// `id` of the target element (without the leading `#`).
    pub(crate) anchor: String,
    pub(crate) label: String,
    /// Nesting level (1 = section, 2 = sub-item) — drives indentation.
    pub(crate) level: u8,
}

/// Everything needed to render one `/docs/auth/{group}` page.
#[derive(Clone)]
pub(crate) struct AuthPageDoc {
    /// Human page title, e.g. `Users & Sessions`.
    pub(crate) label: String,
    pub(crate) intro: String,
    /// Operations on the page, in display order.
    pub(crate) operations: Vec<OperationDoc>,
}

/// Everything needed to render a single `/docs/{resource}` page.
#[derive(Clone)]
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
    pub(crate) operations: Vec<OperationDoc>,
}

/// A documented attribute of a resource.
#[derive(Clone)]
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

/// All filter operators for one field, grouped for a tidy disclosure.
#[derive(Clone)]
pub(crate) struct FilterGroup {
    pub(crate) field: String,
    pub(crate) params: Vec<FilterParam>,
}

/// A single `{field}__{op}` filter query parameter.
#[derive(Clone)]
pub(crate) struct FilterParam {
    /// Full parameter name, e.g. `title__ilike`.
    pub(crate) name: String,
    /// Operator suffix, e.g. `ilike`.
    pub(crate) op: String,
    /// Human description of the accepted value.
    pub(crate) value_kind: String,
    pub(crate) description: String,
}

/// A non-filter list query parameter (`_limit`, `_offset`, `_sort`, …).
#[derive(Clone)]
pub(crate) struct StructuralParam {
    pub(crate) name: String,
    pub(crate) description: String,
}

/// One operation card on a resource page.
#[derive(Clone)]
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
    /// Fields the try-it panel collects. The prepare procedure rebuilds the
    /// same list from the spec and ignores anything else, including a token.
    pub(crate) form: TryForm,
}

/// A pre-rendered example request or response body.
#[derive(Clone)]
pub(crate) struct ExampleDoc {
    /// Heading for the block, e.g. `Request`, `200 OK`.
    pub(crate) label: String,
    pub(crate) media_type: String,
    /// Pretty-printed body (JSON or a CSV sample).
    pub(crate) body: String,
}

/// A documented non-2xx response.
#[derive(Clone)]
pub(crate) struct ErrorResponse {
    pub(crate) status: String,
    pub(crate) description: String,
}

/// How the try-it panel collects a request body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BodyShape {
    /// The operation takes no body.
    None,
    /// JSON:API `{ data: { type, attributes } }`.
    JsonApi { type_name: String },
    /// A plain JSON object of the schema's properties.
    Json,
    /// A raw `text/csv` document.
    Csv,
}

/// Whether the browser should attach the tab's bearer token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthHint {
    /// Send the token when this tab has one.
    Optional,
    /// A protected call. The browser shows an alert and does not send without a token.
    Bearer,
    /// Session-cookie only. The panel does not offer a send button.
    Cookie,
}

/// The control a form field renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControlKind {
    Text,
    Email,
    Password,
    /// Shown as text with a date-time hint, so the value stays an ISO string.
    DateTime,
    /// Shown as text with a uuid hint.
    Uuid,
    Number,
    Boolean,
    Enum,
    TextArea,
}

/// One input in a try-it form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormField {
    /// Posted name, `path:{name}`, `query:{name}`, or `body:{name}`.
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) kind: ControlKind,
    pub(crate) required: bool,
    /// Sample from [`crate::example::scalar`], empty when the sample is structured.
    pub(crate) placeholder: String,
    pub(crate) hint: String,
    /// Enum options. Empty for every other kind.
    pub(crate) options: Vec<String>,
    /// Nested legend when this control belongs to a structured object, such as relations.
    pub(crate) group: Option<String>,
    /// Shows this control only while the field-type select equals this value.
    pub(crate) shown_for: Option<&'static str>,
}

/// The try-it form for one operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TryForm {
    pub(crate) method: String,
    /// Templated path, for example `/v1/properties/{id}`.
    pub(crate) path: String,
    pub(crate) path_fields: Vec<FormField>,
    pub(crate) query_fields: Vec<FormField>,
    pub(crate) body_fields: Vec<FormField>,
    pub(crate) body: BodyShape,
    pub(crate) auth: AuthHint,
}
