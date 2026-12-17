use std::collections::BTreeSet;
use std::time::Duration;

use laravel::console::{Choice, Console, command};
use laravel::db::{self, col};
use laravel::time::Dates;

use super::follow::{self, Follow};
use super::{exact_time, short_id};
use crate::actions::ledger::{self, Filters, Page};
use crate::models::{LedgerEntry, Resource, Role};

use crate::console::error;

/// List ledger entries, newest first. Narrow them with the filters below.
#[command("ledger:list")]
pub async fn list_ledger(
    /// Action to match; repeat for several. `*` is a wildcard, as in `role.*` or `*.deleted`.
    #[arg(long)]
    action: Vec<String>,
    /// Who acted: a user id, an email, or `system` for actions with no user (the console).
    #[arg(long)]
    actor: Option<String>,
    /// Only actors who held this role when they acted.
    #[arg(long)]
    actor_role: Option<String>,
    /// The affected user, by id or email.
    #[arg(long)]
    user: Option<String>,
    /// The record acted on: `role`, or `role:editor`.
    #[arg(long)]
    object: Option<String>,
    /// Entries involving this role, by name or id.
    #[arg(long)]
    role: Option<String>,
    /// Entries involving this resource, by name or id.
    #[arg(long)]
    resource: Option<String>,
    /// Where the action came from: `cli`, `api` or `mcp`.
    #[arg(long)]
    source: Option<String>,
    /// Only entries since `30m`, `2h`, `7d`, `2w`, a date or a timestamp.
    #[arg(long)]
    since: Option<String>,
    /// Only entries before that time.
    #[arg(long)]
    until: Option<String>,
    /// Text to find in the action, actor, record name or recorded data.
    #[arg(long)]
    search: Option<String>,
    /// How many entries to show.
    #[arg(long, default_value_t = 50)]
    limit: u64,
    /// Show the oldest entries first.
    #[arg(long)]
    oldest: bool,
    /// Print entries as JSON instead of a table. With --follow, one object per line.
    #[arg(long)]
    json: bool,
    /// Keep running and print new entries as they are written, like `tail -f`.
    #[arg(short, long)]
    follow: bool,
    #[arg(long, default_value_t = 1000, hide = true)] poll_ms: u64,
    #[arg(long, hide = true)] polls: Option<u64>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let options = ListOptions {
            action,
            actor,
            actor_role,
            user,
            object,
            role,
            resource,
            source,
            since,
            until,
            search,
            limit,
            oldest,
            json,
            follow,
            poll_ms,
            polls,
        };

        show(options, console).await
    }
    .await;
    error::exit(console, json, result)
}

pub struct ListOptions {
    action: Vec<String>,
    actor: Option<String>,
    actor_role: Option<String>,
    user: Option<String>,
    object: Option<String>,
    role: Option<String>,
    resource: Option<String>,
    source: Option<String>,
    since: Option<String>,
    until: Option<String>,
    search: Option<String>,
    limit: u64,
    oldest: bool,
    json: bool,
    follow: bool,
    poll_ms: u64,
    polls: Option<u64>,
}

impl Default for ListOptions {
    fn default() -> Self {
        Self {
            action: Vec::new(),
            actor: None,
            actor_role: None,
            user: None,
            object: None,
            role: None,
            resource: None,
            source: None,
            since: None,
            until: None,
            search: None,
            limit: 50,
            oldest: false,
            json: false,
            follow: false,
            poll_ms: 1000,
            polls: None,
        }
    }
}

impl ListOptions {
    fn filters(&self) -> Filters {
        Filters {
            action: self.action.clone(),
            actor: self.actor.clone(),
            actor_role: self.actor_role.clone(),
            user: self.user.clone(),
            object: self.object.clone(),
            role: self.role.clone(),
            resource: self.resource.clone(),
            source: self.source.clone(),
            since: self.since.clone(),
            until: self.until.clone(),
            search: self.search.clone(),
        }
    }

    /// The filters in play, as `key=value` pairs for the line above the table.
    fn describe(&self) -> String {
        let mut parts = self
            .action
            .iter()
            .map(|action| format!("action={action}"))
            .collect::<Vec<_>>();

        let named = [
            ("actor", &self.actor),
            ("actor-role", &self.actor_role),
            ("user", &self.user),
            ("object", &self.object),
            ("role", &self.role),
            ("resource", &self.resource),
            ("source", &self.source),
            ("since", &self.since),
            ("until", &self.until),
            ("search", &self.search),
        ];

        parts.extend(
            named
                .into_iter()
                .filter_map(|(name, value)| value.as_ref().map(|value| format!("{name}={value}"))),
        );

        parts.join(", ")
    }
}

pub(super) async fn show(mut options: ListOptions, console: &mut Console) -> laravel::Result<()> {
    if options.filters().is_empty() && console.is_interactive() {
        ask_for_filters(&mut options, console).await?;
    }

    let filter = options.filters().resolve().await?;
    let condition = filter.condition();

    if options.follow {
        let follow = Follow {
            backlog: options.limit,
            json: options.json,
            poll: Duration::from_millis(options.poll_ms),
            polls: options.polls,
        };

        return follow::follow(console, condition, follow).await;
    }

    let Page { total, entries } = ledger::list(condition, options.limit, options.oldest).await?;

    if total == 0 {
        console.info(if filter.is_empty() {
            "The ledger is empty."
        } else {
            "No ledger entries match these filters."
        });
        return Ok(());
    }

    if options.json {
        console.line(serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }

    let described = options.describe();
    let scope = if described.is_empty() {
        String::new()
    } else {
        format!(" matching {described}")
    };
    console.info(format!("Showing {} of {total} entries{scope}.", entries.len()));

    print_entries(console, &entries);

    if u64::try_from(entries.len()).is_ok_and(|shown| shown < total) {
        console.line("More entries match: narrow with --since, --action, --actor or --search, or raise --limit.");
    }

    Ok(())
}

pub(super) fn print_entries(console: &mut Console, entries: &[LedgerEntry]) {
    let exact = console.is_verbose();

    console.table(
        ["When", "Actor", "Action", "Object", "Summary", "ID"],
        entries.iter().map(|entry| {
            [
                if exact {
                    exact_time(&entry.occurred_at)
                } else {
                    entry.occurred_at.compact_for_humans()
                },
                entry.actor_label(),
                entry.action.clone(),
                entry.object_label(),
                entry.summary(),
                short_id(entry),
            ]
        }),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Show,
    Action,
    Actor,
    ActorRole,
    Object,
    Role,
    Resource,
    Since,
    Search,
}

async fn ask_for_filters(options: &mut ListOptions, console: &mut Console) -> laravel::Result<()> {
    loop {
        let step = console
            .choice(
                "Filter ledger entries by",
                [
                    Choice::new(Step::Show, "Show entries"),
                    Choice::new(Step::Action, "Action"),
                    Choice::new(Step::Actor, "Who did it"),
                    Choice::new(Step::ActorRole, "Role of who did it"),
                    Choice::new(Step::Object, "Record acted on"),
                    Choice::new(Step::Role, "Role involved"),
                    Choice::new(Step::Resource, "Resource involved"),
                    Choice::new(Step::Since, "Time range"),
                    Choice::new(Step::Search, "Search text"),
                ],
            )
            .default(Step::Show)
            .await?;

        match step {
            Step::Show => return Ok(()),
            Step::Action => {
                let suggestions = distinct_actions().await?;
                let answer = ask(console, "Action (`*` is a wildcard, e.g. role.*)", suggestions).await?;
                options.action.extend(answer);
            }
            Step::Actor => {
                let mut suggestions = vec![String::from("system")];
                suggestions.extend(distinct_actors().await?);
                options.actor = ask(console, "Actor (email, id or `system`)", suggestions).await?;
            }
            Step::ActorRole => {
                options.actor_role = ask(console, "Role the actor held", role_names().await?).await?;
            }
            Step::Object => {
                options.object = ask(console, "Record (`role` or `role:editor`)", Vec::new()).await?;
            }
            Step::Role => {
                options.role = ask(console, "Role", role_names().await?).await?;
            }
            Step::Resource => {
                let suggestions = Resource::all_live()
                    .await?
                    .into_iter()
                    .map(|resource| resource.name)
                    .collect();
                options.resource = ask(console, "Resource", suggestions).await?;
            }
            Step::Since => {
                options.since = ask(console, "Since (30m, 2h, 7d, 2w or a date)", Vec::new()).await?;
            }
            Step::Search => {
                options.search = ask(console, "Search text", Vec::new()).await?;
            }
        }
    }
}

async fn role_names() -> laravel::Result<Vec<String>> {
    Ok(Role::all_live().await?.into_iter().map(|role| role.name).collect())
}

/// Ask for optional text, suggesting `suggestions` as the user types. An empty answer is `None`.
async fn ask(console: &mut Console, question: &str, suggestions: Vec<String>) -> laravel::Result<Option<String>> {
    let answer = console
        .ask(question)
        .required(false)
        .autocomplete(move |input: &str| {
            let input = input.to_lowercase();

            suggestions
                .iter()
                .filter(|suggestion| suggestion.to_lowercase().contains(&input))
                .cloned()
                .collect()
        })
        .await?;

    let answer = answer.trim();

    Ok((!answer.is_empty()).then(|| answer.to_string()))
}

pub(super) async fn distinct_actions() -> laravel::Result<Vec<String>> {
    let actions: Vec<String> = db::table("_ledger_entries")
        .select(["action"])
        .distinct()
        .order_by("action")
        .pluck("action")
        .await?;

    Ok(actions)
}

async fn distinct_actors() -> laravel::Result<Vec<String>> {
    let actors: Vec<Option<String>> = db::table("_ledger_entries")
        .filter(col("subject").is_not_null())
        .select([db::raw!("subject->>'email'").alias("email")])
        .distinct()
        .pluck("email")
        .await?;

    Ok(actors
        .into_iter()
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
