use app::actions::ledger;
use app::models::{LedgerEntry, LedgerFilter};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::Value;

async fn entry(action: &str, subject: Option<Value>, object: Option<Value>, age: i64) -> laravel::Result<()> {
    let action = action.to_string();
    let start: Timestamp = "2026-06-01T00:00:00Z".parse().expect("timestamp");
    let at = start.minus(age.minutes());

    LedgerEntry::factory()
        .state(move |entry, _| {
            entry
                .action(action.clone())
                .subject(subject.clone())
                .object(object.clone())
                .occurred_at(at)
        })
        .create()
        .await?;

    Ok(())
}

async fn matching(filter: LedgerFilter) -> laravel::Result<Vec<String>> {
    Ok(ledger::recent(filter.condition(), 10)
        .await?
        .into_iter()
        .map(|entry| entry.action)
        .collect())
}

fn some(value: &str) -> Option<String> {
    Some(value.to_string())
}

#[laravel::test]
async fn actor_role_and_object_filters_match_exact_values(_app: Application) -> laravel::Result<()> {
    entry(
        "a",
        Some(json!({ "id": "u1", "email": "ada@example.com", "roles": ["admin", "editor"] })),
        Some(json!({ "type": "role", "id": "r1", "label": "editor" })),
        0,
    )
    .await?;
    entry(
        "b",
        Some(json!({ "id": "u2", "email": "bob@example.com", "roles": ["editor"] })),
        Some(json!({ "type": "user", "id": "r2", "label": "editor" })),
        1,
    )
    .await?;
    entry("c", Some(json!({ "id": "u3" })), None, 2).await?;
    entry("d", None, Some(json!({ "type": "role", "id": "r3" })), 3).await?;

    let base = LedgerFilter::default;
    for (filter, expected) in [
        (
            LedgerFilter {
                actor: some("u1"),
                ..base()
            },
            vec!["a"],
        ),
        (
            LedgerFilter {
                actor: some("ADA@example.com"),
                ..base()
            },
            vec!["a"],
        ),
        (
            LedgerFilter {
                actor: some("U1"),
                ..base()
            },
            vec![],
        ),
        (
            LedgerFilter {
                actor: some("system"),
                ..base()
            },
            vec!["d"],
        ),
        (
            LedgerFilter {
                actor_role: some("admin"),
                ..base()
            },
            vec!["a"],
        ),
        (
            LedgerFilter {
                actor_role: some("editor"),
                ..base()
            },
            vec!["a", "b"],
        ),
        (
            LedgerFilter {
                actor_role: some("edit"),
                ..base()
            },
            vec![],
        ),
        (
            LedgerFilter {
                object_type: some("role"),
                ..base()
            },
            vec!["a", "d"],
        ),
        (
            LedgerFilter {
                object: some("r3"),
                ..base()
            },
            vec!["d"],
        ),
        (
            LedgerFilter {
                object: some("editor"),
                ..base()
            },
            vec!["a", "b"],
        ),
        (
            LedgerFilter {
                object_type: some("user"),
                object: some("editor"),
                ..base()
            },
            vec!["b"],
        ),
    ] {
        let described = format!("{filter:?}");
        assert_eq!(matching(filter).await?, expected, "{described}");
    }

    Ok(())
}

#[laravel::test]
async fn recent_returns_the_same_newest_entries_as_list(_app: Application) -> laravel::Result<()> {
    for (age, action) in [(2, "old"), (0, "new"), (1, "middle")] {
        entry(action, Some(json!({ "id": "u1" })), None, age).await?;
    }
    let filter = LedgerFilter {
        actor: some("u1"),
        ..LedgerFilter::default()
    };

    let recent = ledger::recent(filter.condition(), 2).await?;
    let page = ledger::list(filter.condition(), 2, false).await?;

    assert_eq!(
        recent.iter().map(|entry| entry.action.as_str()).collect::<Vec<_>>(),
        ["new", "middle"]
    );
    assert_eq!(page.total, 3);
    assert_eq!(
        recent.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        page.entries.iter().map(|entry| entry.id).collect::<Vec<_>>()
    );

    Ok(())
}
