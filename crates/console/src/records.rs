//! Record list, create, and edit.

use std::collections::HashMap;

use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::{redirect, see_other};
use topcoat::router::request::headers;
use topcoat::router::{page, path_param, query_params};
use topcoat::view::{View, ViewExt, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::{ButtonSize, ButtonVariant, button, button_variants};
use crate::components::card::card;
use crate::components::input::input;
use crate::components::label::label;
use crate::components::select::select;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::components::textarea::textarea;
use crate::host::{ConsoleError, FormField, InputKind, RecordForm, RecordList};
use crate::page_chrome::page_header;
use crate::state::ConsoleState;
use crate::ui::unmatched_issues;

path_param!(name);
path_param!(id);

#[query_params]
struct OffsetQuery {
    offset: Option<i64>,
}

#[page("/console/resources/{name}")]
pub(crate) async fn list_page(cx: &Cx) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let offset = query_params::<OffsetQuery>(cx)
        .map_or(0, |query| query.offset.unwrap_or(0))
        .max(0);
    let state: &ConsoleState = app_context(cx);
    match state.host.record_list(headers(cx), &name, offset).await {
        Ok(list) => Ok(view! { render_list(list: list) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { render_problem(heading: name, detail: detail) }.boxed())
        }
    }
}

#[page("/console/resources/{name}/new")]
pub(crate) async fn new_page(cx: &Cx) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let state: &ConsoleState = app_context(cx);
    match state.host.record_form(headers(cx), &name, None).await {
        Ok(form) => Ok(view! { render_form(form: form, banner: None) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { render_problem(heading: name, detail: detail) }.boxed())
        }
    }
}

#[page("/console/resources/{name}/{id}")]
pub(crate) async fn edit_page(cx: &Cx) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let id = path_param::<Id>(cx).to_owned();
    let state: &ConsoleState = app_context(cx);
    match state.host.record_form(headers(cx), &name, Some(&id)).await {
        Ok(form) => Ok(view! { render_form(form: form, banner: None) }.boxed()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { render_problem(heading: name, detail: detail) }.boxed())
        }
    }
}

#[page(POST "/console/resources/{name}/new")]
pub(crate) async fn create_submit(
    cx: &Cx,
    Form(fields): Form<HashMap<String, String>>,
) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    save(cx, name, None, fields).await
}

#[page(POST "/console/resources/{name}/{id}")]
pub(crate) async fn save_submit(
    cx: &Cx,
    Form(fields): Form<HashMap<String, String>>,
) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let id = path_param::<Id>(cx).to_owned();
    save(cx, name, Some(id), fields).await
}

#[page(POST "/console/resources/{name}/{id}/delete")]
pub(crate) async fn delete_submit(cx: &Cx) -> Result<impl View> {
    let name = path_param::<Name>(cx).to_owned();
    let id = path_param::<Id>(cx).to_owned();
    let state: &ConsoleState = app_context(cx);
    match state.host.delete_record(headers(cx), &name, &id).await {
        Ok(()) => Err(see_other(format!("/console/resources/{name}")).into()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let detail = err.to_string();
            Ok(view! { render_problem(heading: name, detail: detail) }.boxed())
        }
    }
}

async fn save(
    cx: &Cx,
    name: String,
    id: Option<String>,
    fields: HashMap<String, String>,
) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let posted: Vec<(String, String)> = fields.into_iter().collect();
    match state
        .host
        .save_record(headers(cx), &name, id.as_deref(), posted)
        .await
    {
        Ok(saved) => Err(see_other(format!("/console/resources/{name}/{saved}")).into()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => {
            let mut form = match state
                .host
                .record_form(headers(cx), &name, id.as_deref())
                .await
            {
                Ok(form) => form,
                Err(ConsoleError::Unauthenticated) => {
                    return Err(redirect("/console/sign-in").into());
                }
                Err(load_err) => {
                    let detail = load_err.to_string();
                    return Ok(
                        view! { cx => render_problem(heading: name, detail: detail) }.boxed(),
                    );
                }
            };
            let banner = match &err {
                ConsoleError::Fields(issues) => {
                    let known: Vec<String> =
                        form.fields.iter().map(|field| field.name.clone()).collect();
                    for issue in issues {
                        if let Some(field) = form
                            .fields
                            .iter_mut()
                            .find(|field| field.name == issue.field)
                        {
                            field.error = Some(issue.message.clone());
                        }
                    }
                    unmatched_issues(issues, &known)
                }
                ConsoleError::Invalid(text) => Some(text.clone()),
                ConsoleError::Unauthenticated
                | ConsoleError::Forbidden
                | ConsoleError::NotFound
                | ConsoleError::Unavailable => Some(err.to_string()),
            };
            Ok(view! { cx => render_form(form: form, banner: banner) }.boxed())
        }
    }
}

struct ListedRow {
    href: String,
    id: String,
    cells: Vec<String>,
}

#[component]
async fn render_list(list: RecordList) -> Result<impl View> {
    let from = if list.total == 0 { 0 } else { list.offset + 1 };
    let to = list.offset + i64::try_from(list.rows.len()).unwrap_or(list.total);
    let prev = (list.offset - list.limit).max(0);
    let next = list.offset + list.limit;
    let name = list.resource.clone();
    let prev_href = format!("/console/resources/{name}?offset={prev}");
    let next_href = format!("/console/resources/{name}?offset={next}");
    let new_href = format!("/console/resources/{name}/new");
    let summary = format!("Showing {from}–{to} of {}.", list.total);
    let can_create = list.can_create;
    let offset = list.offset;
    let total = list.total;
    let empty = list.rows.is_empty();
    let listed: Vec<ListedRow> = list
        .rows
        .iter()
        .map(|row| ListedRow {
            href: format!("/console/resources/{}/{}", list.resource, row.id),
            id: row.id.clone(),
            cells: row.cells.clone(),
        })
        .collect();
    let columns = list.columns;
    let subtitle = if can_create {
        "Records you are allowed to read.".to_owned()
    } else {
        "Records you are allowed to read. You can't create records here.".to_owned()
    };

    Ok(view! {
        page_header(
            title: name,
            subtitle: Some(subtitle),
            if can_create {
                <a
                    href=(new_href.as_str())
                    class=(button_variants(ButtonVariant::Primary, ButtonSize::Md))
                >
                    "New record"
                </a>
            }
        )
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm text-muted-foreground">(summary.as_str())</p>
            </div>
            if empty {
                <div class="flex flex-col items-start gap-3 px-4 py-8">
                    <p class="text-sm text-muted-foreground">"No records."</p>
                    if can_create {
                        <a
                            href=(new_href.as_str())
                            class=(button_variants(ButtonVariant::Primary, ButtonSize::Sm))
                        >
                            "New record"
                        </a>
                    }
                </div>
            } else {
                table(
                    table_header(
                        table_row(
                            table_head("id")
                            for column in &columns {
                                table_head((column.label.as_str()))
                            }
                        )
                    )
                    table_body(
                        for row in &listed {
                            table_row(
                                table_cell(
                                    <a href=(row.href.as_str()) class="font-medium underline-offset-4 hover:underline">
                                        (row.id.as_str())
                                    </a>
                                )
                                for cell in &row.cells {
                                    table_cell((cell.as_str()))
                                }
                            )
                        }
                    )
                )
            }
            <div class="flex items-center justify-between gap-3 border-t border-border px-4 py-3 text-sm">
                <span class="text-muted-foreground">(summary.as_str())</span>
                <div class="flex gap-3">
                    if offset > 0 {
                        <a
                            href=(prev_href.as_str())
                            class=(button_variants(ButtonVariant::Outline, ButtonSize::Sm))
                        >
                            "Previous"
                        </a>
                    }
                    if next < total {
                        <a
                            href=(next_href.as_str())
                            class=(button_variants(ButtonVariant::Outline, ButtonSize::Sm))
                        >
                            "Next"
                        </a>
                    }
                </div>
            </div>
        )
    })
}

#[component]
async fn render_form(form: RecordForm, banner: Option<String>) -> Result<impl View> {
    let title = match &form.id {
        Some(_) => format!("Edit {}", form.resource),
        None => format!("New {}", form.resource),
    };
    let id_label = form.id.clone();
    let action = match &form.id {
        Some(id) => format!("/console/resources/{}/{id}", form.resource),
        None => format!("/console/resources/{}/new", form.resource),
    };
    let back = format!("/console/resources/{}", form.resource);
    let resource = form.resource.clone();
    let delete_action = form
        .id
        .as_ref()
        .map(|id| format!("/console/resources/{}/{id}/delete", form.resource));
    let can_save = form.can_save;
    let can_delete = form.can_delete;
    let fields = form.fields;

    let subtitle = id_label
        .as_ref()
        .map(|id| format!("Record {id}"))
        .or_else(|| Some(format!("Create a new {resource} record")));

    Ok(view! {
        page_header(
            title: title,
            subtitle: subtitle,
            <a
                href=(back.as_str())
                class=(button_variants(ButtonVariant::Outline, ButtonSize::Sm))
            >
                "Back"
            </a>
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't save")
                alert_description((banner))
            )
        }
        if !can_save {
            <p class="text-sm text-muted-foreground">
                "You can read this record. Saving changes is not allowed for your role."
            </p>
        }
        <form method="post" action=(action.as_str()) class="flex max-w-xl flex-col gap-5">
            for field in &fields {
                field_control(field: field, can_save: can_save)
            }
            if can_save {
                button(attrs: topcoat::view::attributes! { type="submit" }, "Save")
            }
        </form>
        if can_delete {
            if let Some(delete_action) = delete_action.as_deref() {
                <form method="post" action=(delete_action) class="max-w-xl">
                    button(
                        variant: ButtonVariant::Destructive,
                        attrs: topcoat::view::attributes! { type="submit" },
                        "Delete"
                    )
                </form>
            }
        }
    })
}

#[component]
async fn field_control(field: &FormField, can_save: bool) -> Result<impl View> {
    let editable = can_save && field.kind != InputKind::ReadOnly;
    let required = if field.required {
        "Required"
    } else {
        "Optional"
    };
    let shown = if field.value.is_empty() {
        "—".to_owned()
    } else {
        field.value.clone()
    };
    let paragraph = field.kind == InputKind::Paragraph;
    let choice = field.kind == InputKind::Choice;
    Ok(view! {
        <div class="flex flex-col gap-2">
            label((field.label.as_str()))
            <p class="text-xs text-muted-foreground">(required)</p>
            if let Some(error) = field.error.as_deref() {
                <p class="text-sm text-destructive">(error)</p>
            }
            if !editable {
                <p class="text-sm leading-6">(shown)</p>
            } else if paragraph {
                textarea(
                    attrs: topcoat::view::attributes! { name=(field.name.as_str()) },
                    (field.value.as_str())
                )
            } else if choice {
                select(
                    attrs: topcoat::view::attributes! { name=(field.name.as_str()) },
                    <option value="">"Choose"</option>
                    for option in &field.options {
                        if option.value == field.value {
                            <option value=(option.value.as_str()) selected="selected">(option.label.as_str())</option>
                        } else {
                            <option value=(option.value.as_str())>(option.label.as_str())</option>
                        }
                    }
                )
            } else {
                input(attrs: topcoat::view::attributes! {
                    name=(field.name.as_str())
                    value=(field.value.as_str())
                    type="text"
                })
            }
        </div>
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
