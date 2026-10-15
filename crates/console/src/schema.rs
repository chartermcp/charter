//! Operator editor for resource definitions and their fields.

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::{redirect, see_other};
use topcoat::router::request::headers;
use topcoat::router::{page, path_param};
use topcoat::view::{View, ViewExt, attributes, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::{ButtonVariant, button};
use crate::components::card::{card, card_content, card_header, card_title};
use crate::components::checkbox::checkbox;
use crate::components::input::input;
use crate::components::label::label;
use crate::components::select::select;
use crate::host::{
    ConsoleError, FieldFlags, FieldSettings, NewField, NewResource, ResourceSettings,
    SchemaResource,
};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;
use crate::ui::{explain, lift};

path_param!(name);

/// Field types the console can define. `relation` needs a target this form does not ask for.
const FIELD_TYPES: &[&str] = &[
    "string",
    "number",
    "boolean",
    "datetime",
    "timestamp",
    "json",
    "uuid",
    "text",
    "enum",
];

#[derive(Deserialize, Default)]
pub(crate) struct SchemaForm {
    #[serde(default)]
    intent: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    enabled: String,
    #[serde(default)]
    read_only: String,
    #[serde(default)]
    allow_anonymous: String,
    #[serde(default)]
    field: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    field_type: String,
    #[serde(default)]
    enum_values: String,
    #[serde(default)]
    required: String,
    #[serde(default)]
    sortable: String,
    #[serde(default)]
    searchable: String,
    #[serde(default)]
    unique: String,
}

struct Draft {
    name: String,
    description: String,
    enabled: bool,
    banner: Option<String>,
}

#[page("/console/registry/new")]
pub(crate) async fn new_page(cx: &Cx) -> Result<impl View> {
    render_new(
        cx,
        Draft {
            name: String::new(),
            description: String::new(),
            enabled: true,
            banner: None,
        },
    )
    .await
}

#[page(POST "/console/registry/new")]
pub(crate) async fn create_submit(cx: &Cx, Form(form): Form<SchemaForm>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let name = form.name.trim().to_owned();
    let draft = Draft {
        name: name.clone(),
        description: form.description.clone(),
        enabled: flagged(&form.enabled),
        banner: None,
    };
    match state
        .host
        .create_resource(
            headers(cx),
            NewResource {
                name,
                description: form.description,
                enabled: draft.enabled,
            },
        )
        .await
    {
        Ok(()) => Err(see_other(format!("/console/registry/{}", draft.name)).into()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(ConsoleError::Forbidden) => Ok(view! { cx => render_absent() }.boxed()),
        Err(err) => render_new(
            cx,
            Draft {
                banner: Some(explain(&err)),
                ..draft
            },
        )
        .await
        .map(ViewExt::boxed),
    }
}

#[page("/console/registry/{name}")]
pub(crate) async fn edit_page(cx: &Cx) -> Result<impl View> {
    load(cx, None).await
}

#[page(POST "/console/registry/{name}")]
pub(crate) async fn edit_submit(cx: &Cx, Form(form): Form<SchemaForm>) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let state: &ConsoleState = app_context(cx);
    let headers = headers(cx);
    let flags = flags_from(&form);
    let result = match form.intent.as_str() {
        "delete" => state.host.delete_resource(headers, &name).await,
        "add-field" => {
            state
                .host
                .add_field(
                    headers,
                    &name,
                    NewField {
                        name: form.name.trim().to_owned(),
                        label: form.label,
                        field_type: form.field_type,
                        enum_values: split_list(&form.enum_values),
                        flags,
                    },
                )
                .await
        }
        "detach-field" => state.host.detach_field(headers, &name, &form.field).await,
        "save-field" => {
            state
                .host
                .update_field(
                    headers,
                    &name,
                    &form.field,
                    FieldSettings {
                        label: form.label,
                        enum_values: split_list(&form.enum_values),
                        flags,
                    },
                )
                .await
        }
        _ => {
            state
                .host
                .update_resource(
                    headers,
                    &name,
                    ResourceSettings {
                        description: form.description,
                        enabled: flagged(&form.enabled),
                        read_only: flagged(&form.read_only),
                        allow_anonymous: flagged(&form.allow_anonymous),
                    },
                )
                .await
        }
    };
    match result {
        Ok(()) if form.intent == "delete" => Err(see_other("/console/resources").into()),
        Ok(()) => Err(see_other(format!("/console/registry/{name}")).into()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(ConsoleError::Forbidden) => Ok(view! { cx => render_absent() }.boxed()),
        Err(err) => load(cx, Some(explain(&err))).await.map(ViewExt::boxed),
    }
}

async fn render_new(cx: &Cx, draft: Draft) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match state.host.viewer(headers(cx)).await {
        Ok(Some(viewer)) if viewer.operator => {
            Ok(view! { cx => render_create(draft: draft) }.boxed())
        }
        Ok(Some(_)) => Ok(view! { cx => render_absent() }.boxed()),
        Ok(None) | Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => Err(lift(err)),
    }
}

async fn load(cx: &Cx, banner: Option<String>) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let state: &ConsoleState = app_context(cx);
    match state.host.schema(headers(cx), &name).await {
        Ok(resource) => Ok(view! { cx => render_edit(resource: resource, banner: banner) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(ConsoleError::Forbidden) => Ok(view! { cx => render_absent() }.boxed()),
        Err(err) => {
            let detail = explain(&err);
            Ok(view! { cx => render_problem(heading: name, detail: detail) }.boxed())
        }
    }
}

fn flagged(value: &str) -> bool {
    matches!(value, "on" | "true" | "1" | "yes")
}

fn flags_from(form: &SchemaForm) -> FieldFlags {
    FieldFlags {
        required: flagged(&form.required),
        sortable: flagged(&form.sortable),
        searchable: flagged(&form.searchable),
        unique: flagged(&form.unique),
    }
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

#[component]
async fn render_absent() -> Result<impl View> {
    Ok(view! {
        page_header(
            title: "Resource".to_owned(),
            subtitle: Some("This page isn't available.".to_owned()),
        )
    })
}

#[component]
async fn render_problem(heading: String, detail: String) -> Result<impl View> {
    Ok(view! {
        page_header(title: heading)
        alert(
            variant: AlertVariant::Destructive,
            alert_title("Unavailable")
            alert_description((detail))
        )
    })
}

#[component]
async fn render_create(draft: Draft) -> Result<impl View> {
    let name = draft.name;
    let description = draft.description;
    let enabled = draft.enabled;
    let banner = draft.banner;
    Ok(view! {
        page_header(
            title: "New resource".to_owned(),
            subtitle: Some("Name the entity. Add fields on the next page.".to_owned()),
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't save")
                alert_description((banner))
            )
        }
        card(
            card_header(card_title("Resource"))
            card_content(
                <form method="post" action="/console/registry/new" class="flex max-w-xl flex-col gap-4">
                    <div class="flex flex-col gap-2">
                        label("Name")
                        input(attrs: attributes! { name="name" type="text" value=(name.as_str()) })
                    </div>
                    <div class="flex flex-col gap-2">
                        label("Description")
                        input(attrs: attributes! {
                            name="description"
                            type="text"
                            value=(description.as_str())
                        })
                    </div>
                    check(name: "enabled", caption: "Enabled", checked: enabled)
                    button(attrs: attributes! { type="submit" }, "Create resource")
                </form>
            )
        )
    })
}

#[component]
async fn render_edit(resource: SchemaResource, banner: Option<String>) -> Result<impl View> {
    let action = format!("/console/registry/{}", resource.name);
    let records = format!("/console/resources/{}", resource.name);
    let name = resource.name;
    let description = resource.description;
    let enabled = resource.enabled;
    let read_only = resource.read_only;
    let allow_anonymous = resource.allow_anonymous;
    let fields = resource.fields;
    let empty = fields.is_empty();
    Ok(view! {
        page_header(
            title: name,
            subtitle: Some("Fields and the settings stored with this resource.".to_owned()),
            <a href=(records.as_str()) class="text-sm underline-offset-4 hover:underline">
                "View records"
            </a>
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't save")
                alert_description((banner))
            )
        }
        card(
            card_header(card_title("Settings"))
            card_content(
                <form method="post" action=(action.as_str()) class="flex max-w-xl flex-col gap-4">
                    <input type="hidden" name="intent" value="save">
                    <div class="flex flex-col gap-2">
                        label("Description")
                        input(attrs: attributes! {
                            name="description"
                            type="text"
                            value=(description.as_str())
                        })
                    </div>
                    <div class="flex flex-wrap gap-4">
                        check(name: "enabled", caption: "Enabled", checked: enabled)
                        check(name: "read_only", caption: "Read only", checked: read_only)
                        check(
                            name: "allow_anonymous",
                            caption: "Anonymous read",
                            checked: allow_anonymous,
                        )
                    </div>
                    <div class="flex gap-3">
                        button(attrs: attributes! { type="submit" }, "Save")
                    </div>
                </form>
            )
        )
        card(
            card_header(
                card_title("Add a field")
                <p class="text-sm text-muted-foreground">
                    "Enum values are comma-separated. Relation fields are left out."
                </p>
            )
            card_content(
                <form method="post" action=(action.as_str()) class="flex max-w-xl flex-col gap-4">
                    <input type="hidden" name="intent" value="add-field">
                    <div class="grid gap-3 sm:grid-cols-2">
                        <div class="flex flex-col gap-2">
                            label("Name")
                            input(attrs: attributes! { name="name" type="text" })
                        </div>
                        <div class="flex flex-col gap-2">
                            label("Label")
                            input(attrs: attributes! { name="label" type="text" })
                        </div>
                    </div>
                    <div class="grid gap-3 sm:grid-cols-2">
                        <div class="flex flex-col gap-2">
                            label("Type")
                            select(
                                attrs: attributes! { name="field_type" },
                                for kind in FIELD_TYPES {
                                    <option value=(kind)>(kind)</option>
                                }
                            )
                        </div>
                        <div class="flex flex-col gap-2">
                            label("Enum values")
                            input(attrs: attributes! { name="enum_values" type="text" placeholder="draft, published" })
                        </div>
                    </div>
                    <div class="flex flex-wrap gap-4">
                        check(name: "required", caption: "Required", checked: false)
                        check(name: "sortable", caption: "Sortable", checked: false)
                        check(name: "searchable", caption: "Searchable", checked: false)
                        check(name: "unique", caption: "Unique", checked: false)
                    </div>
                    button(attrs: attributes! { type="submit" }, "Add field")
                </form>
            )
        )
        card(
            attrs: attributes! { class="gap-0 overflow-hidden py-0" },
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No fields yet."</p>
            } else {
                <div class="flex flex-col divide-y divide-border">
                    for field in &fields {
                        field_form(action: action.as_str(), field: field)
                    }
                </div>
            }
        )
        <form method="post" action=(action.as_str())>
            <input type="hidden" name="intent" value="delete">
            button(
                variant: ButtonVariant::Destructive,
                attrs: attributes! { type="submit" },
                "Delete resource"
            )
        </form>
    })
}

#[component]
async fn field_form(action: &str, field: &crate::host::SchemaField) -> Result<impl View> {
    let show_enum = field.field_type == "enum";
    Ok(view! {
        <form method="post" action=(action) class="flex flex-col gap-3 px-4 py-4">
            <input type="hidden" name="field" value=(field.name.as_str())>
            <input type="hidden" name="field_type" value=(field.field_type.as_str())>
            <p class="text-sm font-medium">
                (field.name.as_str())
                <span class="ml-2 font-normal text-muted-foreground">(field.field_type.as_str())</span>
            </p>
            <div class="grid gap-3 sm:grid-cols-2">
                <div class="flex flex-col gap-2">
                    label("Label")
                    input(attrs: attributes! { name="label" type="text" value=(field.label.as_str()) })
                </div>
                if show_enum {
                    <div class="flex flex-col gap-2">
                        label("Enum values")
                        input(attrs: attributes! {
                            name="enum_values"
                            type="text"
                            value=(field.enum_values.as_str())
                        })
                    </div>
                }
            </div>
            <div class="flex flex-wrap gap-4">
                check(name: "required", caption: "Required", checked: field.flags.required)
                check(name: "sortable", caption: "Sortable", checked: field.flags.sortable)
                check(name: "searchable", caption: "Searchable", checked: field.flags.searchable)
                check(name: "unique", caption: "Unique", checked: field.flags.unique)
            </div>
            <div class="flex gap-3">
                button(
                    attrs: attributes! { type="submit" name="intent" value="save-field" },
                    "Save"
                )
                button(
                    variant: ButtonVariant::Outline,
                    attrs: attributes! { type="submit" name="intent" value="detach-field" },
                    "Detach"
                )
            </div>
        </form>
    })
}

#[component]
async fn check(name: &'static str, caption: &'static str, checked: bool) -> Result<impl View> {
    Ok(view! {
        <label class="flex items-center gap-2 text-sm">
            if checked {
                checkbox(attrs: attributes! { name=(name) checked="checked" })
            } else {
                checkbox(attrs: attributes! { name=(name) })
            }
            <span>(caption)</span>
        </label>
    })
}
