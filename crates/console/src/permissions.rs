//! Operator editor for permission rows.

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::redirect;
use topcoat::router::page;
use topcoat::router::request::headers;
use topcoat::view::{View, ViewExt, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::{ButtonVariant, button};
use crate::components::card::{card, card_content, card_header, card_title};
use crate::components::input::input;
use crate::components::label::label;
use crate::components::select::select;
use crate::host::{ConsoleError, PermissionDraft, PermissionItem, PermissionsPage};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;

const ACTIONS: &[&str] = &["read", "create", "update", "delete"];

#[derive(Deserialize, Default)]
pub(crate) struct PermissionForm {
    #[serde(default)]
    id: String,
    #[serde(default)]
    resource_id: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    action: String,
    #[serde(default)]
    fields: String,
    #[serde(default)]
    intent: String,
}

#[page("/console/access/permissions")]
pub(crate) async fn permissions_page(cx: &Cx) -> Result<impl View> {
    load(cx, None).await
}

#[page(POST "/console/access/permissions")]
pub(crate) async fn permissions_submit(
    cx: &Cx,
    Form(form): Form<PermissionForm>,
) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let result = if form.intent == "delete" {
        state.host.delete_permission(headers(cx), &form.id).await
    } else {
        state
            .host
            .save_permission(
                headers(cx),
                PermissionDraft {
                    id: if form.id.is_empty() {
                        None
                    } else {
                        Some(form.id)
                    },
                    resource_id: form.resource_id,
                    role: form.role,
                    action: form.action,
                    fields: form.fields,
                },
            )
            .await
    };
    match result {
        Ok(()) => load(cx, None).await,
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => load(cx, Some(err.to_string())).await,
    }
}

async fn load(cx: &Cx, banner: Option<String>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    match state.host.permissions(headers(cx)).await {
        Ok(page) => Ok(view! { cx => render_page(page: page, banner: banner) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(ConsoleError::Forbidden) => Ok(view! { cx => render_absent() }.boxed()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { cx => render_message(detail: detail) }.boxed())
        }
    }
}

#[component]
async fn render_absent() -> Result<impl View> {
    Ok(view! {
        page_header(
            title: "Permissions".to_owned(),
            subtitle: Some("This page isn't available.".to_owned()),
        )
    })
}

#[component]
async fn render_message(detail: String) -> Result<impl View> {
    Ok(view! {
        page_header(title: "Permissions".to_owned())
        <p class="text-sm text-muted-foreground">(detail)</p>
    })
}

#[component]
async fn render_page(page: PermissionsPage, banner: Option<String>) -> Result<impl View> {
    let rows = page.rows;
    let resources = page.resources;
    let empty = rows.is_empty();
    let toolbar = if rows.len() == 1 {
        "1 permission".to_owned()
    } else {
        format!("{} permissions", rows.len())
    };
    Ok(view! {
        page_header(
            title: "Permissions".to_owned(),
            subtitle: Some(
                "Which role can do what on a resource. Field names are separated by commas. This does not assign a role to a person."
                    .to_owned(),
            ),
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't save")
                alert_description((banner))
            )
        }
        card(
            card_header(card_title("Save permission"))
            card_content(
                <form method="post" action="/console/access/permissions" class="flex max-w-xl flex-col gap-4">
                    <input type="hidden" name="intent" value="save">
                    <div class="flex flex-col gap-2">
                        label("Resource")
                        select(
                            attrs: topcoat::view::attributes! { name="resource_id" },
                            <option value="">"Choose"</option>
                            for resource in &resources {
                                <option value=(resource.id.as_str())>(resource.name.as_str())</option>
                            }
                        )
                    </div>
                    <div class="flex flex-col gap-2">
                        label("Role")
                        input(attrs: topcoat::view::attributes! { name="role" type="text" })
                    </div>
                    <div class="flex flex-col gap-2">
                        label("Action")
                        select(
                            attrs: topcoat::view::attributes! { name="action" },
                            for action in ACTIONS {
                                <option value=(action)>(action)</option>
                            }
                        )
                    </div>
                    <div class="flex flex-col gap-2">
                        label("Fields")
                        input(attrs: topcoat::view::attributes! { name="fields" type="text" placeholder="title, price" })
                    </div>
                    button(attrs: topcoat::view::attributes! { type="submit" }, "Save permission")
                </form>
            )
        )
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm text-muted-foreground">(toolbar)</p>
            </div>
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No permission rows."</p>
            } else {
                <div class="flex flex-col divide-y divide-border">
                    for row in &rows {
                        permission_row(row: row)
                    }
                </div>
            }
        )
    })
}

#[component]
async fn permission_row(row: &PermissionItem) -> Result<impl View> {
    let extra = !ACTIONS.contains(&row.action.as_str());
    Ok(view! {
        <form method="post" action="/console/access/permissions" class="flex flex-col gap-3 px-4 py-4">
            <input type="hidden" name="id" value=(row.id.as_str())>
            <p class="text-sm font-medium">(row.resource_name.as_str())</p>
            <div class="grid gap-3 sm:grid-cols-3">
                input(attrs: topcoat::view::attributes! { name="role" type="text" value=(row.role.as_str()) })
                select(
                    attrs: topcoat::view::attributes! { name="action" },
                    for action in ACTIONS {
                        if *action == row.action {
                            <option value=(action) selected="selected">(action)</option>
                        } else {
                            <option value=(action)>(action)</option>
                        }
                    }
                    if extra {
                        <option value=(row.action.as_str()) selected="selected">(row.action.as_str())</option>
                    }
                )
                input(attrs: topcoat::view::attributes! { name="fields" type="text" value=(row.fields.as_str()) })
            </div>
            <div class="flex gap-3">
                button(
                    attrs: topcoat::view::attributes! { type="submit" name="intent" value="save" },
                    "Save"
                )
                button(
                    variant: ButtonVariant::Outline,
                    attrs: topcoat::view::attributes! { type="submit" name="intent" value="delete" },
                    "Delete"
                )
            </div>
        </form>
    })
}
