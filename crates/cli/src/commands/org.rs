//! `charter org` — manage platform organizations (Pro).

use kernel::db::{CreateOrganization, Organizations};
use serde::Serialize;
use uuid::Uuid;

use crate::ctx::Ctx;

const EXAMPLES: &str = "\
Examples:
  charter org ls
  charter org create --name Acme --slug acme
  charter org view acme";

/// Manage organizations
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct OrgArgs {
    #[command(subcommand)]
    command: OrgCommand,
}

#[derive(clap::Subcommand, Debug)]
enum OrgCommand {
    /// List organizations
    #[command(name = "ls", alias = "list")]
    List {
        #[arg(long, default_value_t = 100)]
        limit: i64,
        #[arg(long, default_value_t = 0)]
        offset: i64,
    },
    /// Create an organization
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        slug: Option<String>,
    },
    /// Show one organization by id or slug
    #[command(alias = "show")]
    View { id_or_slug: String },
}

#[derive(Serialize)]
struct OrgOut<'a> {
    id: Uuid,
    name: &'a str,
    slug: &'a str,
}

impl OrgArgs {
    pub(crate) fn run(&self, ctx: &Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(self.dispatch(ctx, database_url))
    }

    async fn dispatch(&self, ctx: &Ctx, database_url: String) -> crate::Result<()> {
        let options = kernel::db::ConnectOptions::new(database_url);
        let pool = kernel::db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
        let db = kernel::db::database_for_pool(&pool, otel::noop());
        let orgs = Organizations::new(db);
        match &self.command {
            OrgCommand::List { limit, offset } => {
                let rows = orgs
                    .list(*limit, *offset)
                    .await
                    .map_err(crate::CliError::from)?;
                if ctx.json {
                    let items: Vec<_> = rows
                        .iter()
                        .map(|o| OrgOut {
                            id: o.id,
                            name: &o.name,
                            slug: &o.slug,
                        })
                        .collect();
                    crate::json::print(&items)?;
                } else {
                    let table_rows: Vec<Vec<String>> = rows
                        .iter()
                        .map(|o| vec![o.id.to_string(), o.slug.clone(), o.name.clone()])
                        .collect();
                    crate::table::render(&["ID", "SLUG", "NAME"], &table_rows)?;
                }
            }
            OrgCommand::Create { name, slug } => {
                let slug = slug.clone().unwrap_or_else(|| slugify(name));
                let org = orgs
                    .create(CreateOrganization {
                        name: name.clone(),
                        slug,
                    })
                    .await
                    .map_err(crate::CliError::from)?;
                if ctx.json {
                    crate::json::print(&OrgOut {
                        id: org.id,
                        name: &org.name,
                        slug: &org.slug,
                    })?;
                } else {
                    crate::output::result(format_args!("created {} ({})", org.slug, org.id))?;
                }
            }
            OrgCommand::View { id_or_slug } => {
                let org = if let Ok(id) = Uuid::parse_str(id_or_slug) {
                    orgs.get(id).await.map_err(crate::CliError::from)?
                } else {
                    orgs.find_by_slug(id_or_slug)
                        .await
                        .map_err(crate::CliError::from)?
                };
                let Some(org) = org else {
                    return Err(crate::CliError::not_found(
                        format!("organization {id_or_slug} not found"),
                        "charter org ls",
                    ));
                };
                if ctx.json {
                    crate::json::print(&OrgOut {
                        id: org.id,
                        name: &org.name,
                        slug: &org.slug,
                    })?;
                } else {
                    crate::table::key_values(&[
                        ("ID", org.id.to_string()),
                        ("SLUG", org.slug),
                        ("NAME", org.name),
                    ])?;
                }
            }
        }
        Ok(())
    }
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "org".to_owned()
    } else {
        out
    }
}
