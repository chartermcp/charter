use crate::assets::{MARK_ON_DARK, MARK_ON_LIGHT};
use crate::docs::article::inline_view;
use crate::docs::md::inlines;
use crate::site::{CHARTER_RELEASE, INSTALL_HREF};
use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, component, view},
};

struct Feature {
    title: &'static str,
    body: &'static str,
}

// Pillars cover MCP, an optional config file, and permissions.
// Each row here names one further capability.
const FEATURES: &[Feature] = &[
    Feature {
        title: "Docs and OpenAPI",
        body: "Define a resource and `/docs`, OpenAPI, and `/llms.txt` update with it.",
    },
    Feature {
        title: "CLI",
        body: "Manage the schema, callers, database, and queues from one `charter` binary. Errors print a stable code.",
    },
    Feature {
        title: "Database",
        body: "Create a resource and Charter creates its table. Migrations apply on `charter migrate` and on startup.",
    },
    Feature {
        title: "Queues",
        body: "Jobs run on named queues in-process or via `charter work`. Exhausted retries leave a failed job.",
    },
    Feature {
        title: "Disable a resource",
        body: "Disable a resource and its routes go offline. The definition and rows stay.",
    },
    Feature {
        title: "One SQL lookup",
        body: "Reading a resource, with no included relations, runs as one SQL query.",
    },
    Feature {
        title: "Webhooks",
        body: "A record change queues delivery. Subscribe with wildcards; set retries, headers, and which fields ship.",
    },
    Feature {
        title: "Realtime",
        body: "The same resource GET paths stream Server-Sent Events when `Accept` prefers `text/event-stream`: a JSON:API snapshot, then lifecycle events.",
    },
    Feature {
        title: "OpenTelemetry",
        body: "Set `OTEL_EXPORTER_OTLP_ENDPOINT` and Charter exports traces, metrics, and logs for HTTP and database work. [Set up export](/docs/opentelemetry/).",
    },
    Feature {
        title: "Config check",
        body: "Import checks the whole file first. Bad bindings and permissions are reported by name.",
    },
    Feature {
        title: "Reviewed changes",
        body: "Export writes the live config. An import without `--apply` shows the plan first.",
    },
    Feature {
        title: "Data import",
        body: "CSV or Excel import can infer the schema and load rows. Large files batch on the imports queue.",
    },
];

#[page("/")]
pub async fn page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <main>
            <section class="wrap hero">
                <a href="/changelog/" class="release-pill">
                    <span class="release-pill-stage">"Alpha"</span>
                    (format!("v{CHARTER_RELEASE}"))
                </a>
                <h1>"The API runtime built for MCP"</h1>
                <div class="callout">
                    <h2>"Deploy. Configure. Ship."</h2>
                </div>
                <p class="lead">"Shape the API once. MCP, REST, docs, OpenAPI, and OpenTelemetry come with it."</p>
                <div class="actions">
                    <a href=(INSTALL_HREF) class="btn btn-primary">"Install"</a>
                    <a href="/docs/" class="btn btn-ghost">"Read the docs"</a>
                </div>
            </section>

            terminal_demo()

            pillars()

            <section id="features" class="wrap features" aria-labelledby="features-title">
                <div class="section-head">
                    <h2 id="features-title">"Once the runtime is up"</h2>
                </div>
                <ul class="feature-list" aria-label="Once the runtime is up">
                    for feature in FEATURES {
                        <li class="feature">
                            <h3>(feature.title)</h3>
                            <p>inline_view(runs: inlines(feature.body))</p>
                        </li>
                    }
                </ul>
            </section>

            closing_cta()
        </main>
    })
}

/// Closing band shared by the home page and `/pricing/`.
#[component]
pub async fn closing_cta(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <section class="wrap cta">
            <picture>
                <source media="(prefers-color-scheme: light)" srcset=(MARK_ON_LIGHT)>
                <img
                    class="brand-mark"
                    src=(MARK_ON_DARK)
                    width="56"
                    height="56"
                    alt=""
                    aria-hidden="true"
                >
            </picture>
            <h2>"Deploy the runtime. Shape the API."</h2>
            <p>"Configure over MCP, the CLI, or HTTP. Put the definition in "<code>"charter.toml"</code>" when you want it in version control. The same binary runs "<code>"charter dev"</code>" locally and "<code>"charter serve"</code>" in production."</p>
            <div class="actions">
                <a href=(INSTALL_HREF) class="btn btn-primary">"Install"</a>
            </div>
            <p class="then">"then run "<code>"charter dev"</code></p>
        </section>
    })
}

#[component]
async fn terminal_demo(cx: &Cx) -> Result<impl View> {
    // Shape matches `crates/cli/src/commands/dev.rs` surface_banner +
    // credentials_block. Secrets are fake placeholders, not live values.
    // Version tracks CHARTER_RELEASE (same as the hero Alpha pill).
    Ok(view! {
        <section class="wrap terminal-section" aria-label="Example: charter dev">
            <div class="terminal">
                <div class="terminal-bar">
                    <span class="terminal-dot"></span>
                    <span class="terminal-path">"~/acme-api"</span>
                </div>
                <pre tabindex="0">
                    <span class="t-prompt">"$"</span>" charter dev\n\n"
                    <span class="t-bright">(format!("Charter v{CHARTER_RELEASE}"))</span>" "<span class="t-dim">"(dev)"</span>"\n"
                    <span class="t-ok">"✓"</span>" REST      "<span class="t-muted">"http://localhost:3000/v1"</span>"\n"
                    <span class="t-ok">"✓"</span>" OpenAPI   "<span class="t-muted">"http://localhost:3000/openapi.json"</span>"\n"
                    <span class="t-ok">"✓"</span>" Docs      "<span class="t-muted">"http://localhost:3000/docs"</span>"\n"
                    <span class="t-ok">"✓"</span>" LLMs      "<span class="t-muted">"http://localhost:3000/llms.txt"</span>"\n"
                    <span class="t-ok">"✓"</span>" MCP       "<span class="t-bright">"http://localhost:3000/mcp"</span>"\n"
                    <span class="t-ok">"✓"</span>" MCP API   "<span class="t-bright">"http://localhost:3000/v1/mcp"</span>"\n"
                    <span class="t-ok">"✓"</span>" Worker    "<span class="t-dim">"queues: default, imports, webhooks"</span>"\n\n"
                    "Seeded a control-plane admin (shown once):\n"
                    "  email     "<span class="t-muted">"dev@local.host"</span>"\n"
                    "  password  "<span class="t-dim">"xXxExamplePass01"</span>"\n"
                    "  api key   "<span class="t-dim">"crt_example"</span>"\n\n"
                    "curl \\\n"
                    "  -H \"authorization: Bearer crt_example\" \\\n"
                    "  "<span class="t-muted">"http://localhost:3000/registry/resources"</span>"\n\n"
                    <span class="t-dim">"listening on http://127.0.0.1:3000"</span>"\n"
                    <span class="t-dim">"starting embedded queue worker"</span>"\n"
                    <span class="t-dim">"queue.worker: started"</span>
                </pre>
            </div>
        </section>
    })
}

#[component]
async fn pillars(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <section class="wrap pillars" aria-label="Why Charter">
            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"MCP to build, MCP to serve."</h2>
                    <p>
                        "Shape the schema over Admin MCP. Agents then call those resources over Resource MCP, under the same roles as REST."
                    </p>
                </div>
                <div class="proof">
                    <div class="proof-bar">"Admin MCP, then Resource MCP"</div>
                    <pre tabindex="0">
                        <span class="t-dim">"# Admin MCP  tools/call create_resource"</span>"\n"
                        "{ \"name\": "<span class="t-bright">"\"properties\""</span>", \"description\": "<span class="t-muted">"\"Real estate property listings\""</span>" }\n\n"
                        <span class="t-dim">"# Resource MCP  tools/call get_record"</span>"\n"
                        "{ \"table\": "<span class="t-bright">"\"properties\""</span>", \"id\": "<span class="t-muted">"\"a712dcba-…\""</span>" }"
                    </pre>
                </div>
            </article>

            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"Keep the definition in git when you want."</h2>
                    <p>
                        "Export to "<code>"charter.toml"</code>" for portability and GitOps. Apply it when the file should become the live API. Skip it when MCP, the CLI, or HTTP is enough."
                    </p>
                </div>
                <div class="proof">
                    <div class="proof-bar">"charter.toml"</div>
                    <pre tabindex="0">
                        <span class="t-muted">"[[resources]]"</span>"\n"
                        "name = "<span class="t-bright">"\"properties\""</span>"\n"
                        "description = "<span class="t-bright">"\"Real estate property listings\""</span>"\n\n"
                        <span class="t-muted">"[[resources.fields]]"</span>"\n"
                        "field = "<span class="t-bright">"\"title\""</span>"\n"
                        "required = true\n"
                        "searchable = true\n"
                        "validations = [{ rule = "<span class="t-bright">"\"minLength\""</span>", value = 3 }]\n\n"
                        <span class="t-muted">"[[resources.fields]]"</span>"\n"
                        "field = "<span class="t-bright">"\"price\""</span>"\n"
                        "required = true\n"
                        "sortable = true\n\n"
                        <span class="t-dim">"# \u{2026} more fields and resources"</span>"\n\n"
                        <span class="t-muted">"[[permissions]]"</span>"\n"
                        "resourceName = "<span class="t-bright">"\"properties\""</span>"\n"
                        "role = "<span class="t-bright">"\"agent\""</span>"\n"
                        "action = "<span class="t-bright">"\"update\""</span>"\n"
                        "fields = ["<span class="t-bright">"\"title\", \"price\", \"status\""</span>"]\n"
                        "filters = [{ field = "<span class="t-bright">"\"listed_by\""</span>", operator = "<span class="t-bright">"\"eq\""</span>", claim = "<span class="t-bright">"\"id\""</span>" }]"
                    </pre>
                </div>
            </article>

            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"Roles and permissions."</h2>
                    <p>
                        "Give a role one action on one resource, with field and row limits. REST and MCP enforce it on every request."
                    </p>
                </div>
                <div class="proof">
                    <div class="proof-bar">"charter.toml"</div>
                    <pre tabindex="0">
                        <span class="t-muted">"[[permissions]]"</span>"\n"
                        "resourceName = "<span class="t-bright">"\"properties\""</span>"\n"
                        "role = "<span class="t-bright">"\"agent\""</span>"\n"
                        "action = "<span class="t-bright">"\"update\""</span>"\n"
                        "fields = ["<span class="t-bright">"\"title\", \"price\", \"status\""</span>"]\n"
                        "filters = [{ field = "<span class="t-bright">"\"listed_by\""</span>", operator = "<span class="t-bright">"\"eq\""</span>", claim = "<span class="t-bright">"\"id\""</span>" }]"
                    </pre>
                </div>
            </article>
        </section>
    })
}
