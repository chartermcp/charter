//! Hidden `/pricing/` — reachable by URL, omitted from nav, noindex.

use crate::home::closing_cta;
use crate::site::INSTALL_HREF;
use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, component, view},
};

/// Placeholder until a public sales contact is published on the site.
const CONTACT_HREF: &str = "mailto:hello@snaapi.co";

struct Plan {
    name: &'static str,
    price: &'static str,
    audience: &'static str,
    cta_label: &'static str,
    cta_href: &'static str,
    cta_class: &'static str,
    card_class: &'static str,
    features: &'static [Feature],
    extra: &'static [Feature],
}

struct Feature {
    name: &'static str,
    blurb: &'static str,
}

const FREE_FEATURES: &[Feature] = &[
    Feature {
        name: "API runtime",
        blurb: "Admin MCP for operators and Resource MCP for end-user agents, plus REST, reference docs, OpenAPI, users, and permissions.",
    },
    Feature {
        name: "Terminal console",
        blurb: "Operate the runtime from the CLI. Included in the free binary.",
    },
    Feature {
        name: "OpenTelemetry",
        blurb: "Traces and metrics for requests and database queries, on every plan.",
    },
];

const PRO_ONLY: &[Feature] = &[
    Feature {
        name: "Web Console",
        blurb: "Browser admin UI. Mounted when a license key allows it.",
    },
    Feature {
        name: "Organizations",
        blurb: "Group people on one deployment with org roles for owners, admins, and members.",
    },
    Feature {
        name: "Invitations",
        blurb: "Invite teammates by email; Charter delivers the accept link over SMTP.",
    },
    Feature {
        name: "Multi-user collaboration",
        blurb: "Shared access with org membership and roles on the same deployment.",
    },
    Feature {
        name: "SSO",
        blurb: "OIDC single sign-on for the console, scoped to an organization.",
    },
];

const NO_EXTRA: &[Feature] = &[];

const PLANS: &[Plan] = &[
    Plan {
        name: "Free",
        price: "Free",
        audience: "Individuals and personal projects.",
        cta_label: "Install",
        cta_href: INSTALL_HREF,
        cta_class: "btn btn-ghost",
        card_class: "pricing-plan",
        features: FREE_FEATURES,
        extra: NO_EXTRA,
    },
    Plan {
        name: "Pro",
        price: "Contact",
        audience: "Teams that need the Web Console, organizations, invitations, and SSO.",
        cta_label: "Contact",
        cta_href: CONTACT_HREF,
        cta_class: "btn btn-primary",
        card_class: "pricing-plan pricing-plan-featured",
        features: FREE_FEATURES,
        extra: PRO_ONLY,
    },
];

#[page("/pricing/")]
pub async fn page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <main>
            <div class="wrap pricing-page">
                <header class="pricing-hero">
                    <h1>"Pricing"</h1>
                    <p class="lead">
                        "Plans are sized by organization, not by seat count."
                    </p>
                </header>

                <section class="pricing-plans" aria-label="Plans">
                    for plan in PLANS {
                        <article class=(plan.card_class)>
                            <h2>(plan.name)</h2>
                            <p class="pricing-price">(plan.price)</p>
                            <p class="pricing-audience">(plan.audience)</p>
                            <a href=(plan.cta_href) class=(plan.cta_class)>(plan.cta_label)</a>
                            <ul class="pricing-features">
                                for feature in plan.features {
                                    feature_item(feature: feature)
                                }
                                for feature in plan.extra {
                                    feature_item(feature: feature)
                                }
                            </ul>
                        </article>
                    }
                </section>
            </div>

            closing_cta()
        </main>
    })
}

#[component]
async fn feature_item(cx: &Cx, feature: &Feature) -> Result<impl View> {
    Ok(view! {
        <li class="pricing-feature">
            <svg class="pricing-check" viewBox="0 0 20 20" aria-hidden="true">
                <circle cx="10" cy="10" r="8.25"></circle>
                <path d="M6.2 10.2l2.3 2.3 5.2-5.4"></path>
            </svg>
            <p>
                <span class="pricing-feature-name">(feature.name)</span>
                ". "
                (feature.blurb)
            </p>
        </li>
    })
}
