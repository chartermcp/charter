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
    num: &'static str,
    title: &'static str,
    body: &'static str,
}

// The config file, the database and the single binary are shown as pillars
// above. MCP is called out here as two surfaces: build vs use.
const FEATURES: &[Feature] = &[
    Feature {
        num: "01",
        title: "MCP to build, MCP to use",
        body: "Admin MCP (`charter mcp` / `/mcp`) shapes resources, fields and permissions. Resource MCP (`charter mcp api` / `/v1/mcp`) lets end-user agents create and update records as that user, under the same roles as REST.",
    },
    Feature {
        num: "02",
        title: "REST and OpenAPI",
        body: "Every resource gets REST endpoints and an OpenAPI document built from the same definition, so the spec matches the API.",
    },
    Feature {
        num: "03",
        title: "API docs",
        body: "Reference docs are served at `/docs` and change when the schema changes.",
    },
    Feature {
        num: "04",
        title: "Webhooks",
        body: "Send record events to your own endpoints, with wildcard subscriptions, retries and exponential backoff.",
    },
    Feature {
        num: "05",
        title: "Roles and permissions",
        body: "Set who can read or write each resource. Charter enforces it on every request, through every interface.",
    },
    Feature {
        num: "06",
        title: "Validation",
        body: "`charter import config` checks the whole file before anything is written. A binding to an undeclared field or a permission on a missing resource is reported by name, and every CLI error has a code you can look up.",
    },
    Feature {
        num: "07",
        title: "Reviewed changes",
        body: "Export the live config, edit it, then import. Without `--apply`, an import is a dry run that lists what would be created, updated or left unchanged.",
    },
    Feature {
        num: "08",
        title: "Data import",
        body: "Load records from CSV or Excel files.",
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
                <h1>"An API runtime built for MCP"</h1>
                <p class="lead">"One config file, one binary. Agents and people call the same API, over MCP or REST, with OpenAPI, docs and llms.txt generated for you."</p>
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
                    <span class="count">"8 features"<span class="count-arrow" aria-hidden="true">" →"</span></span>
                </div>
                <ul class="rail" tabindex="0" aria-label="Once the runtime is up">
                    for feature in FEATURES {
                        <li class="card">
                            <span class="num">(feature.num)</span>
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
            <h2>"Bring your own schema."</h2>
            <p>"One binary serves REST, OpenAPI, docs, llms.txt and MCP from it."</p>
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
                    <h2>"MCP comes first."</h2>
                    <p>
                        "Charter was designed for agents and people from the start. MCP, REST and the CLI act on the same resources and the same permission rules, so the record an agent reads over MCP is the record your API returns."
                    </p>
                </div>
                <div class="proof">
                    <div class="proof-bar">"One record, two interfaces"</div>
                    <pre tabindex="0">
                        <span class="t-dim">"# MCP  tools/call get_record"</span>"\n"
                        "{ \"table\": \"properties\", \"id\": \"a712dcba-…\" }\n"
                        <span class="t-dim">"→"</span>" {\n"
                        "    \"found\": true,\n"
                        "    \"record\": {\n"
                        "      \"id\": "<span class="t-bright">"\"a712dcba-…\""</span>",\n"
                        "      \"data\": { \"title\": "<span class="t-muted">"\"Craftsman bungalow\""</span>", \"price\": "<span class="t-muted">"485000"</span>", \"status\": "<span class="t-muted">"\"active\""</span>" }\n"
                        "    }\n"
                        "  }\n\n"
                        <span class="t-dim">"# REST"</span>"\n"
                        "GET /v1/properties/a712dcba-…\n"
                        <span class="t-dim">"→"</span>" {\n"
                        "    \"data\": {\n"
                        "      \"type\": "<span class="t-bright">"\"properties\""</span>",\n"
                        "      \"id\": "<span class="t-bright">"\"a712dcba-…\""</span>",\n"
                        "      \"attributes\": { \"title\": "<span class="t-muted">"\"Craftsman bungalow\""</span>", \"price\": "<span class="t-muted">"485000"</span>", \"status\": "<span class="t-muted">"\"active\""</span>" }\n"
                        "    }\n"
                        "  }"
                    </pre>
                </div>
            </article>

            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"One file is the whole API."</h2>
                    <p>
                        "Resources, fields, validation and permissions live in "<code>"charter.toml"</code>". Charter reads it and serves the API. There are no models or controllers to keep in step."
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
                    <h2>"Deploy the runtime. Apply the schema."</h2>
                    <p>
                        "Charter starts on an embedded SQLite database. Set "<code>"DATABASE_URL"</code>" to use your own. Deploy the same binary to any container host, Kubernetes included, then apply your config. Your schema is never baked into an image."
                    </p>
                </div>
                <div class="envs">
                    <div class="env">
                        <h3>"On your laptop"</h3>
                        <dl>
                            <dt>"binary"</dt><dd>"charter"</dd>
                            <dt>"config"</dt><dd>"charter.toml"</dd>
                            <dt>"database"</dt><dd class="differs">"embedded SQLite"</dd>
                        </dl>
                    </div>
                    <div class="env">
                        <h3>"In production"</h3>
                        <dl>
                            <dt>"binary"</dt><dd>"charter"</dd>
                            <dt>"config"</dt><dd class="differs">"applied"</dd>
                            <dt>"database"</dt><dd class="differs">"DATABASE_URL"</dd>
                        </dl>
                    </div>
                </div>
            </article>
        </section>
    })
}
