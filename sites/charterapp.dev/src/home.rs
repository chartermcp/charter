use crate::assets::{MARK_ON_DARK, MARK_ON_LIGHT};
use crate::site::DOWNLOAD_HREF;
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

// MCP, the config file, the database and the single binary are shown as
// pillars above, so they are not repeated here.
const FEATURES: &[Feature] = &[
    Feature {
        num: "01",
        title: "REST and OpenAPI",
        body: "Every resource gets REST endpoints and an OpenAPI document built from the same definition, so the spec matches the API.",
    },
    Feature {
        num: "02",
        title: "API docs",
        body: "Reference docs are served at /docs and change when the schema changes.",
    },
    Feature {
        num: "03",
        title: "Admin console",
        body: "Browse and edit records, manage roles and issue keys from a web console.",
    },
    Feature {
        num: "04",
        title: "Roles and permissions",
        body: "Set who can read or write each resource. Charter enforces it on every request, through every interface.",
    },
    Feature {
        num: "05",
        title: "Validation",
        body: "charter resources validate catches broken relations, duplicate fields and permission conflicts before you serve. Each error has a code you can look up.",
    },
    Feature {
        num: "06",
        title: "Reviewed changes",
        body: "Export a definition, review the plan, then import. A dry run lists additions, changes and conflicts before anything is written.",
    },
    Feature {
        num: "07",
        title: "Data import",
        body: "Load records from CSV or Excel files.",
    },
];

#[page("/")]
pub async fn page() -> Result<impl View> {
    Ok(view! {
        <main>
            <section class="wrap hero">
                <h1>"An API runtime built for MCP"</h1>
                <p class="lead">"One config file, one binary, every interface your API needs."</p>
                <div class="actions">
                    <a href=(DOWNLOAD_HREF) class="btn btn-primary">"Download"</a>
                    <a href="/docs/" class="btn btn-ghost">"Read the docs"</a>
                </div>
            </section>

            terminal_demo()

            pillars()

            <section id="features" class="wrap features" aria-labelledby="features-title">
                <div class="section-head">
                    <h2 id="features-title">"Also included"</h2>
                    <span class="count">"7 features"<span class="count-arrow" aria-hidden="true">" →"</span></span>
                </div>
                <ul class="rail" tabindex="0" aria-label="Also included">
                    for feature in FEATURES {
                        <li class="card">
                            <span class="num">(feature.num)</span>
                            <h3>(feature.title)</h3>
                            <p>(feature.body)</p>
                        </li>
                    }
                </ul>
            </section>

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
                <p>"Install once. Serve every interface."</p>
                <div class="actions">
                    <a href=(DOWNLOAD_HREF) class="btn btn-primary">"Download"</a>
                </div>
                <p class="then">"then run "<code>"charter dev"</code></p>
            </section>
        </main>
    })
}

#[component]
async fn terminal_demo() -> Result<impl View> {
    // MCP line uses bright URL (mockup: style color #FAFAFA / t-bright).
    Ok(view! {
        <section class="wrap terminal-section" aria-label="Example: charter dev">
            <div class="terminal">
                <div class="terminal-bar">
                    <span class="terminal-dot"></span>
                    <span class="terminal-path">"~/acme-api"</span>
                </div>
                <pre tabindex="0">
                    <span class="t-prompt">"$"</span>" charter dev\n\n"
                    <span class="t-bright">"Charter v1.0.0"</span>" "<span class="t-dim">"(dev)"</span>"\n\n"
                    <span class="t-ok">"✓"</span>" charter.toml loaded  "<span class="t-dim">"3 resources"</span>"\n"
                    <span class="t-ok">"✓"</span>" MCP     "<span class="t-bright">"http://localhost:8080/mcp"</span>"\n"
                    <span class="t-ok">"✓"</span>" REST    "<span class="t-muted">"http://localhost:8080/api"</span>"\n"
                    <span class="t-ok">"✓"</span>" OpenAPI "<span class="t-muted">"http://localhost:8080/openapi.json"</span>"\n"
                    <span class="t-ok">"✓"</span>" Docs    "<span class="t-muted">"http://localhost:8080/docs"</span>"\n"
                    <span class="t-ok">"✓"</span>" Console "<span class="t-muted">"http://localhost:8080/console"</span>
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
                    <h2>"MCP first, not bolted on."</h2>
                    <p>
                        "Charter was designed for agents and humans alike. MCP, REST and the CLI act on the same resources under the same roles, so the record an agent reads over MCP is the record your API returns."
                    </p>
                </div>
                // DRAFT: example output written for the site, not captured from a
                // real run. Needs sign-off (tool name, id format, response shape)
                // before deploy.
                <div class="proof">
                    <div class="proof-bar">"One record, two interfaces"</div>
                    <pre tabindex="0">
                        <span class="t-dim">"# MCP  tools/call"</span>"\n"
                        "{ \"name\": \"properties.get\", \"arguments\": { \"id\": \"3f9c2a71\" } }\n\n"
                        <span class="t-dim">"# REST"</span>"\n"
                        "GET /api/properties/3f9c2a71\n\n"
                        <span class="t-dim">"# Both return"</span>"\n"
                        "{\n"
                        "  \"data\": {\n"
                        "    \"type\": "<span class="t-bright">"\"properties\""</span>",\n"
                        "    \"id\": "<span class="t-bright">"\"3f9c2a71\""</span>",\n"
                        "    \"attributes\": {\n"
                        "      \"title\": "<span class="t-muted">"\"Craftsman bungalow\""</span>",\n"
                        "      \"price\": "<span class="t-muted">"485000"</span>",\n"
                        "      \"city\": "<span class="t-muted">"\"Austin\""</span>",\n"
                        "      \"status\": "<span class="t-muted">"\"active\""</span>"\n"
                        "    }\n"
                        "  }\n"
                        "}"
                    </pre>
                </div>
            </article>

            <article class="pillar">
                <div class="pillar-copy">
                    <h2>"One file. Nothing generated."</h2>
                    <p>
                        "Resources, fields, validation and permissions live in "<code>"charter.toml"</code>". Charter reads it and serves the API. There are no models or controllers to keep in step."
                    </p>
                </div>
                // DRAFT: excerpt translated from the YAML config to the planned TOML
                // format. Needs sign-off on the TOML shape before deploy.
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
                    <h2>"Deploy the runtime. Apply the config."</h2>
                    <p>
                        "Charter starts on an embedded SQLite database. Set "<code>"DATABASE_URL"</code>" to use your own. Deploy the same binary to a container host — Kubernetes or otherwise — then apply your config. You do not wrap your schema into an image."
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
