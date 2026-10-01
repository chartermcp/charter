//! Try-it panel and the header sign-in control.
//!
//! The browser calls `POST /docs/prepare` for the request shape, then
//! `fetch`es the API itself. The token is read from `sessionStorage` in
//! `assets/try.js` and is never an argument of the procedure.

use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{Event, Signal, signal};
use topcoat::view::{View, attributes, component, view};

use crate::build;
use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::badge::{BadgeVariant, badge};
use crate::components::button::{ButtonSize, ButtonVariant, button};
use crate::components::card::{card, card_content, card_header};
use crate::components::code::code;
use crate::components::conditional_field_set::conditional_field_set;
use crate::components::dialog::{
    dialog, dialog_content, dialog_description, dialog_footer, dialog_header, dialog_title,
};
use crate::components::field::{field, field_description, field_label, field_set};
use crate::components::field_row::field_row;
use crate::components::form_section::{labeled_fields, section_field_set};
use crate::components::input::input;
use crate::components::pair_tabs::pair_tabs;
use crate::components::select::select;
use crate::components::spinner::spinner;
use crate::components::switch::switch;
use crate::components::textarea::textarea;
use crate::model::{AuthHint, ControlKind, ExampleDoc, FormField, OperationDoc, TryForm};

/// Colored method label. Colors live in `styles.css` under `.docs-method`.
#[component]
pub(crate) async fn method_badge(method: &str) -> Result<impl View> {
    Ok(view! {
        badge(
            variant: BadgeVariant::Outline,
            attrs: attributes! { class="docs-method" data-method=(method) },
            (method)
        )
    })
}

/// A preformatted example on the docs code surface.
#[component]
pub(crate) async fn code_block(label: &str, media_type: &str, body: &str) -> Result<impl View> {
    Ok(view! {
        <div class="flex flex-col gap-1">
            <p class="text-xs text-muted-foreground">(label) " · " (media_type)</p>
            code((body))
        </div>
    })
}

/// One documented operation, including its try-it form.
#[component]
pub(crate) async fn operation_card(op: &OperationDoc) -> Result<impl View> {
    let anchor = format!("op-{}", op.id);
    let form_id = format!("try-{}", op.id);
    Ok(view! {
        <article id=(anchor) class="flex flex-col gap-3">
            card(
                card_header(
                    <h3 class="text-lg font-semibold">(op.summary.as_str())</h3>
                    <div class="mt-2 flex flex-wrap items-center gap-2">
                        method_badge(method: op.method.as_str())
                        <code class="text-sm">(op.path.as_str())</code>
                    </div>
                )
                card_content(
                    <div class="flex flex-col gap-4">
                        if let Some(description) = op.description.as_deref() {
                            <p class="text-sm text-muted-foreground">(description)</p>
                        }
                        example_tabs(request: op.request.as_ref(), responses: &op.responses)
                        if !op.errors.is_empty() {
                            <div class="flex flex-col gap-1">
                                <p class="text-sm font-medium">"Errors"</p>
                                <ul class="text-sm text-muted-foreground">
                                    for error in &op.errors {
                                        <li><code>(error.status.as_str())</code> " " (error.description.as_str())</li>
                                    }
                                </ul>
                            </div>
                        }
                        try_panel(form: &op.form, form_id: form_id.as_str())
                    </div>
                )
            )
        </article>
    })
}

/// Header control: sign in against `/api/auth/token`, or forget the tab token.
#[component]
pub(crate) async fn sign_in_controls(cx: &Cx) -> Result<impl View> {
    let open = signal(cx, || false);
    Ok(view! {
        button(
            variant: ButtonVariant::Outline,
            size: ButtonSize::Sm,
            attrs: attributes! {
                type="button"
                class="docs-sign-in"
                @click=$(|_event: Event| open.set(true))
            },
            "Sign in"
        )
        <span class="docs-signed-in text-sm text-muted-foreground">"Token stored in this tab"</span>
        button(
            variant: ButtonVariant::Ghost,
            size: ButtonSize::Sm,
            attrs: attributes! {
                type="button"
                class="docs-signed-in"
                data-docs-forget=""
            },
            "Forget token"
        )
        dialog(
            open: $(open.get()),
            attrs: attributes! { aria-labelledby="docs-sign-in-title" },
            dialog_content(
                dialog_header(
                    dialog_title(
                        attrs: attributes! { id="docs-sign-in-title" },
                        "Sign in"
                    )
                    dialog_description(
                        "The API key is stored in this tab only. It is not sent to the docs server."
                    )
                )
                field(
                    field_label(attrs: attributes! { for="docs-email" }, "Email")
                    input(attrs: attributes! {
                        id="docs-email"
                        type="email"
                        autocomplete="username"
                    })
                )
                field(
                    field_label(attrs: attributes! { for="docs-password" }, "Password")
                    input(attrs: attributes! {
                        id="docs-password"
                        type="password"
                        autocomplete="current-password"
                    })
                )
                <div id="docs-login-error" hidden="">
                    alert(
                        variant: AlertVariant::Destructive,
                        alert_title("Sign-in failed")
                        alert_description("Check the email and password, then try again.")
                    )
                </div>
                dialog_footer(
                    button(
                        variant: ButtonVariant::Ghost,
                        attrs: attributes! {
                            type="button"
                            @click=$(|_event: Event| open.set(false))
                        },
                        "Cancel"
                    )
                    button(
                        attrs: attributes! {
                            type="button"
                            hidden=""
                            id="docs-close-signin"
                            @click=$(|_event: Event| open.set(false))
                        },
                        "Close"
                    )
                    button(
                        attrs: attributes! {
                            type="button"
                            data-docs-signin=""
                        },
                        "Sign in"
                    )
                )
            )
        )
    })
}

#[component]
async fn try_panel(form: &TryForm, form_id: &str) -> Result<impl View> {
    let auth = match form.auth {
        AuthHint::Bearer => "bearer",
        AuthHint::Optional => "optional",
        AuthHint::Cookie => "cookie",
    };
    Ok(view! {
        if form.auth == AuthHint::Cookie {
            alert(
                alert_title("Session cookie")
                alert_description(
                    "Change password uses the browser session cookie. The docs token is an API key and is not sent."
                )
            )
        } else {
            <form
                id=(form_id)
                class="flex flex-col gap-4"
                data-docs-try=""
                data-method=(form.method.as_str())
                data-path=(form.path.as_str())
                data-auth=(auth)
            >
                if !form.path_fields.is_empty() {
                    field_section(legend: "Path", fields: &form.path_fields)
                }
                if !form.query_fields.is_empty() {
                    query_fields(fields: &form.query_fields)
                }
                if !form.body_fields.is_empty() {
                    field_section(legend: "Body", fields: &form.body_fields)
                }
                <div class="flex items-center gap-2">
                    button(
                        attrs: attributes! {
                            type="button"
                            data-docs-send=""
                        },
                        <span data-docs-busy="" hidden="">
                            spinner(label: "Sending".to_owned())
                        </span>
                        "Send"
                    )
                </div>
                <div data-docs-error="" hidden="">
                    alert(
                        variant: AlertVariant::Destructive,
                        attrs: attributes! { role="alert" },
                        alert_title("Not sent")
                        alert_description(<span data-docs-error-text=""></span>)
                    )
                </div>
                <div data-docs-result="" hidden="" class="flex flex-col gap-1">
                    <p class="text-xs text-muted-foreground">
                        "Response "
                        <span data-docs-status=""></span>
                    </p>
                    code(attrs: attributes! { data-docs-body="" })
                </div>
            </form>
        }
    })
}

/// Request example first, then the response examples, on one tab pair.
#[component]
async fn example_tabs(request: Option<&ExampleDoc>, responses: &[ExampleDoc]) -> Result<impl View> {
    Ok(view! {
        if let Some(request) = request {
            if responses.is_empty() {
                code_block(
                    label: request.label.as_str(),
                    media_type: request.media_type.as_str(),
                    body: request.body.as_str(),
                )
            } else {
                pair_tabs(
                    first_label: "Request",
                    second_label: "Response",
                    first: view! {
                        code_block(
                            label: request.label.as_str(),
                            media_type: request.media_type.as_str(),
                            body: request.body.as_str(),
                        )
                    },
                    second: view! {
                        <div class="flex flex-col gap-3">
                            for response in responses {
                                code_block(
                                    label: response.label.as_str(),
                                    media_type: response.media_type.as_str(),
                                    body: response.body.as_str(),
                                )
                            }
                        </div>
                    },
                )
            }
        } else {
            <div class="flex flex-col gap-3">
                for response in responses {
                    code_block(
                        label: response.label.as_str(),
                        media_type: response.media_type.as_str(),
                        body: response.body.as_str(),
                    )
                }
            </div>
        }
    })
}

/// Path, body, or query controls, including groups that wait on the type select.
#[component]
async fn field_section(cx: &Cx, legend: &str, fields: &[FormField]) -> Result<impl View> {
    let rows = cluster_fields(fields);
    let selected_type = signal(cx, || default_selected_type(fields));
    Ok(view! {
        section_field_set(
            legend: legend,
            for row in &rows {
                if let Some(group_legend) = row.legend.as_deref() {
                    if let Some(gate) = shared_gate(&row.fields) {
                        conditional_field_set(
                            hidden: $(selected_type.get() != gate),
                            attrs: attributes! { class="docs-field-group" },
                            group_controls(
                                legend: group_legend,
                                fields: &row.fields,
                                selected_type: &selected_type,
                            )
                        )
                    } else {
                        field_set(
                            attrs: attributes! { class="docs-field-group" },
                            group_controls(
                                legend: group_legend,
                                fields: &row.fields,
                                selected_type: &selected_type,
                            )
                        )
                    }
                } else {
                    <div class="flex flex-col gap-4">
                        for form_field in &row.fields {
                            if let Some(gate) = form_field.shown_for {
                                conditional_field_set(
                                    hidden: $(selected_type.get() != gate),
                                    attrs: attributes! { class="docs-conditional" },
                                    form_control(
                                        form_field: form_field,
                                        selected_type: &selected_type,
                                    )
                                )
                            } else {
                                form_control(
                                    form_field: form_field,
                                    selected_type: &selected_type,
                                )
                            }
                        }
                    </div>
                }
            }
        )
    })
}

/// One nested group's controls under its legend.
#[component]
async fn group_controls(
    legend: &str,
    fields: &[FormField],
    selected_type: &Signal<String>,
) -> Result<impl View> {
    Ok(view! {
        labeled_fields(
            legend: legend,
            for form_field in fields {
                form_control(form_field: form_field, selected_type: selected_type)
            }
        )
    })
}

struct FieldRow {
    legend: Option<String>,
    fields: Vec<FormField>,
}

/// Consecutive controls that share a `group` render under one legend.
fn cluster_fields(fields: &[FormField]) -> Vec<FieldRow> {
    let mut rows: Vec<FieldRow> = Vec::new();
    for form_field in fields {
        let legend = form_field.group.clone();
        if let Some(row) = rows.last_mut()
            && row.legend == legend
        {
            row.fields.push(form_field.clone());
            continue;
        }
        rows.push(FieldRow {
            legend,
            fields: vec![form_field.clone()],
        });
    }
    rows
}

/// The value every control in the row waits on, when they all agree.
///
/// try.js reads `form.elements`. `hidden` leaves a control in that collection,
/// so the fieldset is also `disabled` and those keys are not posted.
fn shared_gate(fields: &[FormField]) -> Option<&'static str> {
    let mut gate = None;
    for form_field in fields {
        let value = form_field.shown_for?;
        if let Some(existing) = gate {
            if existing != value {
                return None;
            }
        } else {
            gate = Some(value);
        }
    }
    gate
}

/// Selected value of a field-type `<select>` before the user changes it.
///
/// A required select shows its first option. An optional one shows the blank option.
fn default_selected_type(fields: &[FormField]) -> String {
    let Some(driver) = fields.iter().find(|form_field| is_type_driver(form_field)) else {
        return String::new();
    };
    if driver.required {
        driver.options.first().cloned().unwrap_or_default()
    } else {
        String::new()
    }
}

fn is_type_driver(form_field: &FormField) -> bool {
    control_leaf(&form_field.name) == "type"
        && form_field.options.iter().any(|option| option == "enum")
        && form_field.options.iter().any(|option| option == "relation")
}

fn control_leaf(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, leaf)| leaf)
}

/// Structural list parameters, then one legend per filtered field.
#[component]
async fn query_fields(cx: &Cx, fields: &[FormField]) -> Result<impl View> {
    let (structural, filters) = query_groups(fields);
    let selected_type = signal(cx, String::new);
    Ok(view! {
        <div class="flex flex-col gap-4">
            if !structural.is_empty() {
                field_section(legend: "Query parameters", fields: &structural)
            }
            if !filters.is_empty() {
                section_field_set(
                    legend: "Filters",
                    for group in &filters {
                        field_set(
                            group_controls(
                                legend: group.legend.as_str(),
                                fields: &group.fields,
                                selected_type: &selected_type,
                            )
                        )
                    }
                )
            }
        </div>
    })
}

struct FieldGroup {
    legend: String,
    fields: Vec<FormField>,
}

/// Split `query:` fields into list options and `{field}__{op}` groups.
fn query_groups(fields: &[FormField]) -> (Vec<FormField>, Vec<FieldGroup>) {
    let mut structural = Vec::new();
    let mut filters: Vec<FieldGroup> = Vec::new();
    for form_field in fields {
        let leaf = form_field
            .name
            .split_once(':')
            .map_or(form_field.name.as_str(), |(_, leaf)| leaf);
        if let Some((name, op)) = leaf.split_once("__") {
            let mut shown = form_field.clone();
            shown.label = build::humanize(op);
            if let Some(group) = filters.iter_mut().find(|group| group.legend == name) {
                group.fields.push(shown);
            } else {
                filters.push(FieldGroup {
                    legend: name.to_owned(),
                    fields: vec![shown],
                });
            }
        } else {
            structural.push(form_field.clone());
        }
    }
    for group in &mut filters {
        group.legend = build::humanize(&group.legend);
    }
    (structural, filters)
}

#[component]
async fn form_control(form_field: &FormField, selected_type: &Signal<String>) -> Result<impl View> {
    let id = format!("f-{}", form_field.name.replace(':', "-"));
    Ok(view! {
        field_row(
            field_label(
                attrs: attributes! { for=(id.clone()) },
                (form_field.label.as_str())
                if form_field.required {
                    <span class="text-destructive">" *"</span>
                }
            )
            control_input(
                form_field: form_field,
                id: id.as_str(),
                selected_type: selected_type,
            )
            if !form_field.hint.is_empty() {
                field_description((form_field.hint.as_str()))
            }
        )
    })
}

#[component]
async fn control_input(
    form_field: &FormField,
    id: &str,
    selected_type: &Signal<String>,
) -> Result<impl View> {
    let name = form_field.name.clone();
    let placeholder = form_field.placeholder.clone();
    let required = form_field.required;
    let drives_type = is_type_driver(form_field);
    let input_type = match form_field.kind {
        ControlKind::Email => "email",
        ControlKind::Password => "password",
        ControlKind::Number => "number",
        ControlKind::Text
        | ControlKind::DateTime
        | ControlKind::Uuid
        | ControlKind::Boolean
        | ControlKind::Enum
        | ControlKind::TextArea => "text",
    };
    let number = form_field.kind == ControlKind::Number;
    Ok(view! {
        if form_field.kind == ControlKind::Boolean {
            switch(attrs: attributes! {
                id=(id)
                name=(name)
            })
        } else if form_field.kind == ControlKind::Enum {
            select(
                attrs: attributes! {
                    id=(id)
                    name=(name)
                    if required { required="" }
                    if drives_type {
                        @change=$(|event: Event| {
                            selected_type.set(event.target.value);
                        })
                    }
                },
                if !required {
                    <option value="">"—"</option>
                }
                for option in &form_field.options {
                    <option value=(option.clone())>(option.as_str())</option>
                }
            )
        } else if form_field.kind == ControlKind::TextArea {
            textarea(attrs: attributes! {
                id=(id)
                name=(name)
                placeholder=(placeholder)
                if required { required="" }
            })
        } else {
            input(attrs: attributes! {
                id=(id)
                name=(name)
                type=(input_type)
                placeholder=(placeholder)
                if number { step="any" }
                if required { required="" }
            })
        }
    })
}

/// Boot script: mirror `sessionStorage` into a dataset the stylesheet can read.
///
/// Runs before the runtime so the header does not flash the signed-out control
/// when this tab already holds a token. The token itself is not written into the page.
pub(crate) const fn token_boot_script() -> &'static str {
    "document.documentElement.dataset.docsToken = sessionStorage.getItem(\"charter.docs.token\") ? \"1\" : \"\";"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> FormField {
        FormField {
            name: name.to_owned(),
            label: name.to_owned(),
            kind: ControlKind::Text,
            required: false,
            placeholder: String::new(),
            hint: String::new(),
            options: Vec::new(),
            group: None,
            shown_for: None,
        }
    }

    #[test]
    fn query_groups_keep_list_options_and_split_filters_by_field() {
        let (structural, filters) = query_groups(&[
            sample("query:_limit"),
            sample("query:title__ilike"),
            sample("query:title__eq"),
            sample("query:price__gte"),
        ]);
        assert_eq!(
            structural
                .iter()
                .map(|form_field| form_field.name.as_str())
                .collect::<Vec<_>>(),
            vec!["query:_limit"]
        );
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0].legend, "Title");
        assert_eq!(filters[0].fields[0].label, "Ilike");
        assert_eq!(filters[0].fields[1].label, "Eq");
        assert_eq!(filters[1].legend, "Price");
        assert_eq!(filters[1].fields[0].label, "Gte");
    }

    fn type_field(required: bool, options: &[&str]) -> FormField {
        FormField {
            name: "body:type".to_owned(),
            label: "Type".to_owned(),
            kind: ControlKind::Enum,
            required,
            placeholder: String::new(),
            hint: String::new(),
            options: options.iter().map(|option| (*option).to_owned()).collect(),
            group: None,
            shown_for: None,
        }
    }

    #[test]
    fn default_selected_type_uses_the_first_option_when_type_is_required() {
        let fields = [type_field(true, &["string", "enum", "relation"])];
        assert_eq!(default_selected_type(&fields), "string");
    }

    #[test]
    fn default_selected_type_stays_empty_when_type_is_optional() {
        let fields = [type_field(false, &["string", "enum", "relation"])];
        assert_eq!(default_selected_type(&fields), "");
    }

    #[test]
    fn relation_cardinality_is_not_the_type_driver() {
        let mut cardinality = sample("body:relations.type");
        cardinality.kind = ControlKind::Enum;
        cardinality.options = vec!["many-to-one".to_owned()];
        assert!(!is_type_driver(&cardinality));
        assert!(is_type_driver(&type_field(
            true,
            &["string", "enum", "relation"]
        )));
    }

    #[test]
    fn shared_gate_requires_every_control_in_the_row_to_agree() {
        let mut enum_values = sample("body:enum_values");
        enum_values.shown_for = Some("enum");
        let mut resource = sample("body:relations.resource");
        resource.shown_for = Some("relation");
        let mut target = sample("body:relations.field");
        target.shown_for = Some("relation");
        assert_eq!(
            shared_gate(std::slice::from_ref(&enum_values)),
            Some("enum")
        );
        assert_eq!(shared_gate(&[resource, target]), Some("relation"));
        let name = sample("body:name");
        assert_eq!(shared_gate(&[enum_values, name]), None);
    }
}
