use fastrand::Rng;
use laravel::db::seeder;
use serde_json::{Value, json};

use super::bindings::enum_values;
use crate::models::{Field, Resource, Role};
use crate::support::authz::{ALL_FIELDS, Action};

const READ: &[Action] = &[Action::Read];
const READ_WRITE: &[Action] = &[Action::Create, Action::Read, Action::Update];
const ALL: &[Action] = &[Action::Create, Action::Read, Action::Update, Action::Delete];

const GRANTS: [(&str, &[Action]); 4] = [("admin", ALL), ("editor", READ_WRITE), ("user", READ), ("viewer", READ)];

/// Grant each seeded role its actions on every resource. Read-only resources only ever grant `read`.
///
/// Admins and editors see every field. Every other role gets random read filters, editors also get random
/// write checks, and `viewer` can't see a couple of randomly chosen fields. The `user` role, which the
/// seeded test user holds, reads every resource but only some fields on every other resource, so the
/// resources alternate between full and partial access.
#[seeder]
pub async fn permissions() -> laravel::Result<()> {
    super::roles().await?;
    super::resources().await?;

    let mut rng = Rng::new();
    let mut resources = Resource::all_live().await?;
    resources.sort_by(|a, b| a.name.cmp(&b.name));

    for (role_name, actions) in GRANTS {
        let role = Role::find_live_by_name(role_name)
            .await?
            .ok_or_else(|| laravel::Error::msg(format!("role `{role_name}` was not seeded")))?;

        for (position, resource) in resources.iter().enumerate() {
            let mut fields = resource.fields().query().get().await?;
            fields.sort_by(|a, b| a.name.cmp(&b.name));

            for &action in actions {
                if resource.read_only && action != Action::Read {
                    continue;
                }

                if role.has_permission_to(resource.id, action).await? {
                    continue;
                }

                let visible = visible_fields(role_name, position, &fields, &mut rng);
                let (filters, checks) = restrictions(role_name, action, &fields, &mut rng);

                role.give_permission_to(resource, action, visible, filters, checks, None)
                    .await?;
            }
        }
    }

    Ok(())
}

fn visible_fields(role: &str, position: usize, fields: &[Field], rng: &mut Rng) -> Vec<String> {
    let hidden = match role {
        "user" if position % 2 == 1 => rng.usize(1..=3),
        "viewer" => rng.usize(0..=2),
        _ => 0,
    };
    let mut names = fields.iter().map(|field| field.name.clone()).collect::<Vec<_>>();

    for _ in 0..hidden {
        if names.len() > 3 {
            names.remove(rng.usize(..names.len()));
        }
    }

    if names.len() == fields.len() {
        return vec![ALL_FIELDS.to_string()];
    }

    names.insert(0, String::from("id"));
    names.extend([String::from("created_at"), String::from("updated_at")]);
    names
}

fn restrictions(role: &str, action: Action, fields: &[Field], rng: &mut Rng) -> (Option<Value>, Option<Value>) {
    let filtered = match (role, action) {
        ("editor", Action::Read) => rng.bool(),
        ("editor", Action::Update) | ("user" | "viewer", _) => true,
        _ => false,
    };
    let checked = role == "editor" && matches!(action, Action::Create | Action::Update);

    let filters = filtered.then(|| filters(fields, role == "user", rng)).flatten();
    let checks = checked.then(|| checks(fields, action, rng)).flatten();

    (filters, checks)
}

/// One to three filters on distinct fields, sometimes with the last two joined by `_or`.
fn filters(fields: &[Field], owned_by_caller: bool, rng: &mut Rng) -> Option<Value> {
    let mut candidates = fields.iter().filter(|field| !field.sensitive).collect::<Vec<_>>();
    rng.shuffle(&mut candidates);

    let wanted = rng.usize(1..=3);
    let mut filters = candidates
        .into_iter()
        .filter_map(|field| filter(field, owned_by_caller, rng))
        .take(wanted)
        .collect::<Vec<_>>();

    if filters.len() >= 2 && rng.u8(..4) == 0 {
        let pair = filters.split_off(filters.len() - 2);
        filters.push(json!({ "operator": "_or", "filters": pair }));
    }

    (!filters.is_empty()).then(|| Value::Array(filters))
}

fn filter(field: &Field, owned_by_caller: bool, rng: &mut Rng) -> Option<Value> {
    let name = field.name.as_str();

    Some(match field.field_type.as_str() {
        "enum" => {
            let mut values = enum_values(field);
            rng.shuffle(&mut values);
            values.truncate(rng.usize(1..=values.len().max(1)));
            let operator = if rng.bool() { "in" } else { "nin" };

            json!({ "field": name, "operator": operator, "values": values })
        }
        "boolean" => json!({ "field": name, "operator": "eq", "value": rng.bool() }),
        "number" => json!({ "field": name, "operator": "gte", "value": 0 }),
        "relation" if owned_by_caller && is_user_relation(field) => {
            json!({ "field": name, "operator": "eq", "claim": "id" })
        }
        _ => json!({ "field": name, "operator": "is_not_null" }),
    })
}

/// One or two checks on distinct fields that make sense to constrain on a write.
fn checks(fields: &[Field], action: Action, rng: &mut Rng) -> Option<Value> {
    let mut candidates = fields.iter().filter(|field| !field.sensitive).collect::<Vec<_>>();
    rng.shuffle(&mut candidates);

    let wanted = rng.usize(1..=2);
    let checks = candidates
        .into_iter()
        .filter_map(|field| check(field, action, rng))
        .take(wanted)
        .collect::<Vec<_>>();

    (!checks.is_empty()).then(|| Value::Array(checks))
}

fn check(field: &Field, action: Action, rng: &mut Rng) -> Option<Value> {
    let name = field.name.as_str();

    match field.field_type.as_str() {
        "enum" => {
            let mut values = enum_values(field);
            rng.shuffle(&mut values);
            values.truncate(rng.usize(1..=values.len().max(1)));

            Some(json!({ "field": name, "operator": "in", "values": values }))
        }
        "boolean" => Some(json!({ "field": name, "operator": "in", "values": [rng.bool()] })),
        "relation" if action == Action::Create && is_user_relation(field) => {
            Some(json!({ "field": name, "operator": "eq", "claim": "id" }))
        }
        _ => None,
    }
}

fn is_user_relation(field: &Field) -> bool {
    field
        .relations
        .as_ref()
        .and_then(|relations| relations.get("resource"))
        .and_then(Value::as_str)
        .is_some_and(|resource| resource == "auth_users")
}
