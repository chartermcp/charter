use crate::assets::{MARK_ON_DARK, MARK_ON_LIGHT};
use crate::docs::article::inline_view;
use crate::docs::md::inlines;
use crate::site::{CHARTER_RELEASE, DOWNLOAD_HREF};
use topcoat::{
    Result,
    router::page,
    view::{View, component, view},
};

struct Feature {
    title: &'static str,
    body: &'static str,
}

// Pillars above cover MCP, the config file, and permissions.
// Each row here names one further capability.
const FEATURES: &[Feature] = &[
    Feature {
        title: "Docs and OpenAPI",
        body: "Defining a resource adds it to the reference at `/docs`, including the try-it panel, and to one OpenAPI 3.1 document at `/openapi.json` and `/openapi.yaml`. `/llms.txt` and `/llms-full.txt` are that same reference for agents. They update when resources or fields change.",
    },
    Feature {
        title: "CLI",
        body: "`charter resources` and `charter fields` manage the schema. `charter export` writes `charter.toml`. `charter import config` reads it back. `charter users`, service accounts, and API keys manage callers. `charter migrate`, `charter health`, and `charter work` manage the database, readiness, and queues. Every CLI error prints a stable code.",
    },
    Feature {
        title: "Database",
        body: "Creating a resource creates its table, with `id`, timestamps, `deleted_at`, and a JSON `data` column for field values. `charter migrate` applies Charter's schema migrations. `charter dev` and `charter serve` apply them on startup.",
    },
    Feature {
        title: "Queues",
        body: "Charter has queues named `default`, `imports`, and `webhooks`. `charter dev` and `charter serve` run the worker in the same process. `charter work` runs it alone, and several workers can share a queue. Retries use exponential backoff. A job that runs out of attempts stays as a failed job.",
    },
    Feature {
        title: "Disable a resource",
        body: "`charter resources disable`, or `enabled = false` in config, takes that resource's routes offline. The definition and the rows stay. `readOnly` blocks writes and leaves reads up.",
    },
    Feature {
        title: "One SQL lookup",
        body: "Reading a resource, with no included relations, runs as one SQL query.",
    },
    Feature {
        title: "Webhooks",
        body: "A record change emits `{resource}.created`, `.updated`, `.replaced`, or `.deleted`. Subscriptions take wildcards such as `*`, `posts.*`, and `*.created`. Delivery is a queued job, with per-webhook retry settings, custom headers, and an optional field list.",
    },
    Feature {
        title: "Config check",
        body: "`charter import config` checks the whole file before it writes. A binding to an undeclared field, or a permission on a missing resource, is reported by name.",
    },
    Feature {
        title: "Reviewed changes",
        body: "`charter export` writes the live config. An import without `--apply` lists what would be created, updated, or left unchanged.",
    },
    Feature {
        title: "Data import",
        body: "`charter import csv` and `charter import excel` infer resources and fields from headers or sheets. `--data` loads the rows. `POST /v1/{resource}/import` accepts a CSV. A large file loads as batches on the imports queue.",
    },
];

#[page("/")]
pub async fn page() -> Result<impl View> {
    Ok(view! {
        <main>
            <section class="wrap hero">
                <a href="/changelog/" class="release-pill">
                    <span class="release-pill-stage">"Alpha"</span>
                    (format!("v{CHARTER_RELEASE}"))
                </a>
                <h1>"The API runtime built for MCP"</h1>
                <div class="callout">
                    <h2>"One runtime."</h2>
                </div>
                <p class="lead">"Apply "<code>"charter.toml"</code>". MCP, REST, docs, and OpenAPI come with it."</p>
                <div class="actions">
                    <a href=(DOWNLOAD_HREF) class="btn btn-primary">"Download"</a>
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
pub async fn closing_cta() -> Result<impl View> {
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
            <h2>"Deploy the runtime. Apply the file."</h2>
            <p>"Describe resources and fields in "<code>"charter.toml"</code>". "<code>"charter export"</code>" writes the live definition. "<code>"charter import config"</code>" applies it."</p>
            <p>"The same "<code>"charter"</code>" binary, and the container image, run "<code>"charter dev"</code>" for local development and "<code>"charter serve"</code>" in production."</p>
            <div class="actions">
                <a href=(DOWNLOAD_HREF) class="btn btn-primary">"Download"</a>
            </div>
            <p class="then">"then run "<code>"charter dev"</code></p>
        </section>
    })
}

#[component]
async fn terminal_demo() -> Result<impl View> {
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
async fn pillars() -> Result<impl View> {
    Ok(view! {
        <section class="wrap pillars" aria-label="Why Charter">
            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"MCP to build, MCP to serve."</h2>
                    <p>
                        "Operators use Admin MCP ("<code>"charter mcp"</code>" and "<code>"/mcp"</code>") to create resources, fields, permissions, and webhooks, and to list users. End-user agents use Resource MCP ("<code>"charter mcp api"</code>" and "<code>"/v1/mcp"</code>") to read and write records, under the same roles as REST."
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
                    <h2>"Apply a config file to change the API."</h2>
                    <p>
                        "Resources, fields, and permissions can live in one "<code>"charter.toml"</code>". "<code>"charter export"</code>" writes the live definition. "<code>"charter import config"</code>" reads it, and an import without "<code>"--apply"</code>" lists what would change. While "<code>"charter dev"</code>" is running, saving the file applies it. The same definition fills "<code>"/docs"</code>", "<code>"/openapi.json"</code>", "<code>"/openapi.yaml"</code>", and "<code>"/llms.txt"</code>"."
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
                        "A permission gives one role one action on one resource. It can limit which fields that role may read or write, and which rows match the caller. REST and MCP both enforce those rules on every request."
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
