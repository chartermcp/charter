//! Organizations list and detail (members, invites, SSO).

use serde::Deserialize;
use topcoat::Result;
use topcoat::context::{Cx, app_context};
use topcoat::router::content::Form;
use topcoat::router::error::{redirect, see_other};
use topcoat::router::request::headers;
use topcoat::router::{page, path_param};
use topcoat::view::{View, ViewExt, component, view};

use crate::components::alert::{AlertVariant, alert, alert_description, alert_title};
use crate::components::button::{ButtonVariant, button};
use crate::components::card::{card, card_content, card_header, card_title};
use crate::components::checkbox::checkbox;
use crate::components::input::input;
use crate::components::label::label;
use crate::components::select::select;
use crate::components::table::{
    table, table_body, table_cell, table_head, table_header, table_row,
};
use crate::host::{
    ConsoleError, OrgDetail, OrgInvitationItem, OrgItem, OrgMemberItem, OrgSsoDraft, OrgSsoItem,
};
use crate::page_chrome::{notice, page_header, unavailable};
use crate::state::ConsoleState;
use crate::ui::{Outcome, count_label, outcome};

path_param!(org_id);

#[derive(Deserialize, Default)]
pub(crate) struct OrgListForm {
    #[serde(default)]
    intent: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    slug: String,
}

#[derive(Deserialize, Default)]
pub(crate) struct OrgDetailForm {
    #[serde(default)]
    intent: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    invitation_id: String,
    #[serde(default)]
    issuer: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    domains: String,
    #[serde(default)]
    enabled: String,
}

#[page("/console/access/organizations")]
pub(crate) async fn organizations_page(cx: &Cx) -> Result<impl View> {
    load_list(cx, None).await
}

#[page(POST "/console/access/organizations")]
pub(crate) async fn organizations_submit(
    cx: &Cx,
    Form(form): Form<OrgListForm>,
) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if !state.org_features.organizations || form.intent != "create" {
        return load_list(cx, None).await;
    }
    let slug = form.slug.trim();
    let slug = if slug.is_empty() { None } else { Some(slug) };
    match state
        .host
        .create_organization(headers(cx), form.name.trim(), slug)
        .await
    {
        Ok(org) => Err(see_other(format!("/console/access/organizations/{}", org.id)).into()),
        Err(ConsoleError::Unauthenticated) => Err(redirect("/console/sign-in").into()),
        Err(err) => load_list(cx, Some(err.to_string())).await,
    }
}

#[page("/console/access/organizations/{org_id}")]
pub(crate) async fn organization_page(cx: &Cx) -> Result<impl View> {
    load_detail(cx, None).await
}

#[page(POST "/console/access/organizations/{org_id}")]
pub(crate) async fn organization_submit(
    cx: &Cx,
    Form(form): Form<OrgDetailForm>,
) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    let org_id = path_param::<OrgId>(cx).to_owned();
    let banner = if state.org_features.organizations {
        let result = match form.intent.as_str() {
            "invite" => {
                state
                    .host
                    .invite_to_organization(
                        headers(cx),
                        &org_id,
                        form.email.trim(),
                        form.role.trim(),
                    )
                    .await
            }
            "resend" => {
                state
                    .host
                    .resend_invitation(headers(cx), &org_id, form.invitation_id.trim())
                    .await
            }
            "revoke" => {
                state
                    .host
                    .revoke_invitation(headers(cx), &org_id, form.invitation_id.trim())
                    .await
            }
            "save_sso" => {
                state
                    .host
                    .save_organization_sso(
                        headers(cx),
                        &org_id,
                        OrgSsoDraft {
                            issuer: form.issuer.trim().to_owned(),
                            client_id: form.client_id.trim().to_owned(),
                            client_secret: form.client_secret.trim().to_owned(),
                            domains: form.domains.trim().to_owned(),
                            enabled: flagged(&form.enabled),
                        },
                    )
                    .await
            }
            "delete_sso" => {
                state
                    .host
                    .delete_organization_sso(headers(cx), &org_id)
                    .await
            }
            _ => Err(ConsoleError::Invalid("Unknown action.".to_owned())),
        };
        match result {
            Ok(()) => {
                return Err(see_other(format!("/console/access/organizations/{org_id}")).into());
            }
            Err(ConsoleError::Unauthenticated) => {
                return Err(redirect("/console/sign-in").into());
            }
            Err(err) => Some(err.to_string()),
        }
    } else {
        None
    };
    load_detail(cx, banner).await
}

async fn load_list(cx: &Cx, banner: Option<String>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if !state.org_features.organizations {
        return Ok(view! { cx => unavailable(title: "Organizations".to_owned()) }.boxed());
    }
    let can_create = match state.host.viewer(headers(cx)).await {
        Ok(Some(viewer)) => viewer.operator,
        Ok(None) | Err(ConsoleError::Unauthenticated) => {
            return Err(redirect("/console/sign-in").into());
        }
        Err(_) => false,
    };
    match outcome(state.host.organizations(headers(cx)).await) {
        Outcome::Ready(orgs) => Ok(view! {
            cx => render_list(orgs: orgs, can_create: can_create, banner: banner)
        }
        .boxed()),
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => {
            Ok(view! { cx => unavailable(title: "Organizations".to_owned()) }.boxed())
        }
        Outcome::Failed(detail) => Ok(view! {
            cx => notice(title: "Organizations".to_owned(), detail: detail)
        }
        .boxed()),
    }
}

async fn load_detail(cx: &Cx, banner: Option<String>) -> Result<impl View> {
    let state: &ConsoleState = app_context(cx);
    if !state.org_features.organizations {
        return Ok(view! { cx => unavailable(title: "Organization".to_owned()) }.boxed());
    }
    let org_id = path_param::<OrgId>(cx).to_owned();
    match outcome(state.host.organization(headers(cx), &org_id).await) {
        Outcome::Ready(detail) => {
            Ok(view! { cx => render_detail(detail: detail, banner: banner) }.boxed())
        }
        Outcome::SignIn => Err(redirect("/console/sign-in").into()),
        Outcome::Unavailable => {
            Ok(view! { cx => unavailable(title: "Organization".to_owned()) }.boxed())
        }
        Outcome::Failed(detail) => {
            Ok(view! { cx => notice(title: "Organization".to_owned(), detail: detail) }.boxed())
        }
    }
}

fn flagged(value: &str) -> bool {
    matches!(value, "on" | "true" | "1" | "yes")
}

#[component]
async fn render_list(
    orgs: Vec<OrgItem>,
    can_create: bool,
    banner: Option<String>,
) -> Result<impl View> {
    let empty = orgs.is_empty();
    let count = count_label(orgs.len(), "organization", "organizations");
    Ok(view! {
        page_header(
            title: "Organizations".to_owned(),
            subtitle: Some("Teams that share access and sign-in settings.".to_owned()),
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't update organizations")
                alert_description((banner))
            )
        }
        if can_create {
            card(
                card_header(card_title("Create organization"))
                card_content(
                    <form method="post" action="/console/access/organizations" class="flex max-w-xl flex-col gap-3">
                        <input type="hidden" name="intent" value="create">
                        <div class="flex flex-col gap-2">
                            label(attrs: topcoat::view::attributes! { for="org-name" }, "Name")
                            input(attrs: topcoat::view::attributes! {
                                id="org-name"
                                name="name"
                                type="text"
                                required="required"
                            })
                        </div>
                        <div class="flex flex-col gap-2">
                            label(attrs: topcoat::view::attributes! { for="org-slug" }, "Slug")
                            input(attrs: topcoat::view::attributes! {
                                id="org-slug"
                                name="slug"
                                type="text"
                                placeholder="optional"
                            })
                        </div>
                        button(attrs: topcoat::view::attributes! { type="submit" }, "Create")
                    </form>
                )
            )
        }
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm text-muted-foreground">(count)</p>
            </div>
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No organizations yet."</p>
            } else {
                table(
                    table_header(
                        table_row(
                            table_head("Name")
                            table_head("Slug")
                        )
                    )
                    table_body(
                        for org in &orgs {
                            table_row(
                                table_cell(
                                    <a
                                        href=(format!("/console/access/organizations/{}", org.id))
                                        class="font-medium text-foreground underline-offset-4 hover:underline"
                                    >
                                        (org.name.as_str())
                                    </a>
                                )
                                table_cell(<span class="font-mono text-xs">(org.slug.as_str())</span>)
                            )
                        }
                    )
                )
            }
        )
    })
}

#[component]
async fn render_detail(detail: OrgDetail, banner: Option<String>) -> Result<impl View> {
    let org = detail.org;
    let action = format!("/console/access/organizations/{}", org.id);
    let subtitle = format!("Slug · {}", org.slug);
    let can_invite = detail.can_invite;
    let can_sso = detail.can_sso;
    Ok(view! {
        page_header(
            title: org.name.clone(),
            subtitle: Some(subtitle),
        )
        if let Some(banner) = banner {
            alert(
                variant: AlertVariant::Destructive,
                alert_title("Couldn't update organization")
                alert_description((banner))
            )
        }
        members_card(members: detail.members)
        if can_invite {
            invite_forms(action: action.clone(), invitations: detail.invitations)
        }
        if can_sso {
            sso_card(action: action, sso: detail.sso)
        }
    })
}

#[component]
async fn members_card(members: Vec<OrgMemberItem>) -> Result<impl View> {
    let empty = members.is_empty();
    let count = count_label(members.len(), "member", "members");
    Ok(view! {
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm font-medium">"Members"</p>
                <p class="text-sm text-muted-foreground">(count)</p>
            </div>
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No members."</p>
            } else {
                table(
                    table_header(
                        table_row(
                            table_head("Name")
                            table_head("Email")
                            table_head("Role")
                        )
                    )
                    table_body(
                        for member in &members {
                            table_row(
                                table_cell(<span class="font-medium">(member.name.as_str())</span>)
                                table_cell((member.email.as_str()))
                                table_cell((member.role.as_str()))
                            )
                        }
                    )
                )
            }
        )
    })
}

#[component]
async fn invite_forms(action: String, invitations: Vec<OrgInvitationItem>) -> Result<impl View> {
    let empty = invitations.is_empty();
    let count = count_label(invitations.len(), "invitation", "invitations");
    Ok(view! {
        card(
            card_header(card_title("Invite someone"))
            card_content(
                <form method="post" action=(action.as_str()) class="flex max-w-xl flex-col gap-3">
                    <input type="hidden" name="intent" value="invite">
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="invite-email" }, "Email")
                        input(attrs: topcoat::view::attributes! {
                            id="invite-email"
                            name="email"
                            type="email"
                            required="required"
                        })
                    </div>
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="invite-role" }, "Role")
                        select(
                            attrs: topcoat::view::attributes! { id="invite-role" name="role" },
                            <option value="member" selected="selected">"Member"</option>
                            <option value="admin">"Admin"</option>
                        )
                    </div>
                    button(attrs: topcoat::view::attributes! { type="submit" }, "Send invite")
                </form>
            )
        )
        card(
            attrs: topcoat::view::attributes! { class="gap-0 overflow-hidden py-0" },
            <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3">
                <p class="text-sm font-medium">"Pending invitations"</p>
                <p class="text-sm text-muted-foreground">(count)</p>
            </div>
            if empty {
                <p class="px-4 py-8 text-sm text-muted-foreground">"No pending invitations."</p>
            } else {
                table(
                    table_header(
                        table_row(
                            table_head("Email")
                            table_head("Role")
                            table_head("Expires")
                            table_head("")
                        )
                    )
                    table_body(
                        for invite in &invitations {
                            table_row(
                                table_cell((invite.email.as_str()))
                                table_cell((invite.role.as_str()))
                                table_cell((invite.expires.as_str()))
                                table_cell(
                                    <div class="flex justify-end gap-2">
                                        <form method="post" action=(action.as_str())>
                                            <input type="hidden" name="intent" value="resend">
                                            <input type="hidden" name="invitation_id" value=(invite.id.as_str())>
                                            button(
                                                variant: ButtonVariant::Outline,
                                                attrs: topcoat::view::attributes! { type="submit" },
                                                "Resend"
                                            )
                                        </form>
                                        <form method="post" action=(action.as_str())>
                                            <input type="hidden" name="intent" value="revoke">
                                            <input type="hidden" name="invitation_id" value=(invite.id.as_str())>
                                            button(
                                                variant: ButtonVariant::Outline,
                                                attrs: topcoat::view::attributes! { type="submit" },
                                                "Revoke"
                                            )
                                        </form>
                                    </div>
                                )
                            )
                        }
                    )
                )
            }
        )
    })
}

#[component]
async fn sso_card(action: String, sso: Option<OrgSsoItem>) -> Result<impl View> {
    let issuer = sso
        .as_ref()
        .map(|row| row.issuer.clone())
        .unwrap_or_default();
    let client_id = sso
        .as_ref()
        .map(|row| row.client_id.clone())
        .unwrap_or_default();
    let domains = sso
        .as_ref()
        .map(|row| row.domains.clone())
        .unwrap_or_default();
    let enabled = sso.as_ref().is_some_and(|row| row.enabled);
    let has_sso = sso.is_some();
    Ok(view! {
        card(
            card_header(card_title("Single sign-on"))
            card_content(
                <form method="post" action=(action.as_str()) class="flex max-w-xl flex-col gap-3">
                    <input type="hidden" name="intent" value="save_sso">
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="sso-issuer" }, "Issuer URL")
                        input(attrs: topcoat::view::attributes! {
                            id="sso-issuer"
                            name="issuer"
                            type="url"
                            value=(issuer.as_str())
                            required="required"
                        })
                    </div>
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="sso-client-id" }, "Client ID")
                        input(attrs: topcoat::view::attributes! {
                            id="sso-client-id"
                            name="client_id"
                            type="text"
                            value=(client_id.as_str())
                            required="required"
                        })
                    </div>
                    <div class="flex flex-col gap-2">
                        label(
                            attrs: topcoat::view::attributes! { for="sso-client-secret" },
                            "Client secret"
                        )
                        input(attrs: topcoat::view::attributes! {
                            id="sso-client-secret"
                            name="client_secret"
                            type="password"
                            autocomplete="off"
                            required="required"
                        })
                    </div>
                    <div class="flex flex-col gap-2">
                        label(attrs: topcoat::view::attributes! { for="sso-domains" }, "Email domains")
                        input(attrs: topcoat::view::attributes! {
                            id="sso-domains"
                            name="domains"
                            type="text"
                            placeholder="example.com, acme.io"
                            value=(domains.as_str())
                        })
                    </div>
                    <div class="flex items-center gap-2">
                        if enabled {
                            checkbox(attrs: topcoat::view::attributes! {
                                id="sso-enabled"
                                name="enabled"
                                checked="checked"
                            })
                        } else {
                            checkbox(attrs: topcoat::view::attributes! {
                                id="sso-enabled"
                                name="enabled"
                            })
                        }
                        label(attrs: topcoat::view::attributes! { for="sso-enabled" }, "Enabled")
                    </div>
                    button(attrs: topcoat::view::attributes! { type="submit" }, "Save SSO")
                </form>
                if has_sso {
                    <form method="post" action=(action.as_str()) class="mt-4">
                        <input type="hidden" name="intent" value="delete_sso">
                        button(
                            variant: ButtonVariant::Outline,
                            attrs: topcoat::view::attributes! { type="submit" },
                            "Remove SSO"
                        )
                    </form>
                }
            )
        )
    })
}
