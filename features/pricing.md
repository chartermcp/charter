# Pricing (commercial)

| Metadata | Value |
| --- | --- |
| Status | Decided |
| Audience | Internal — do not link from charterapp.dev nav, docs, or SEO |
| Updated | 2026-11-26 |

Commercial packaging for Charter plans. Feature membership lives in this directory’s numbered feature files; this file locks **list prices** and quote floors.

## Model

- **Unit:** one license per **organization**, not per seat.
- **Term:** annual subscription (`license_days` = 365, `grace_days` = 14).
- **Delivery:** signed PASETO key; same binary; paid routes mount when the key allows them.
- **Billing:** Stripe Cashier on `www/` — recurring renewal Price plus optional first-year uplift on the first invoice.

Display strings and Stripe price ids are configured in [`www/config/licensing.php`](../www/config/licensing.php) and [`www/.env.example`](../www/.env.example). Operator setup (Stripe Prices, webhook, signing key) is in [`www/docs/stripe-and-licensing.md`](../www/docs/stripe-and-licensing.md).

## Confirmed list prices

| Plan | Public list | Notes |
| --- | --- | --- |
| **Free (Charter)** | $0 | Full API runtime, terminal console, OpenTelemetry. |
| **Pro** | **$499** first year, then **$299**/year | Self-serve. Unlocks Web Console, organizations, invitations, multi-user collaboration, OIDC SSO. |
| **Enterprise** | Custom | Not on the public `/pricing/` page yet. See floor below. |

**Decision (2026-11-26):** keep Pro at **$499 / $299 renews**. Do not change the public list price before unhiding `/pricing/` unless a later commercial review revisits this file.

First-year uplift ($200 above renewal) covers onboarding and issuance; the lower renewal reduces churn once the console and org SSO are in daily use.

## Enterprise quote floor

When Enterprise ships on a sales motion (identity federation beyond org OIDC, governance/compliance reporting, air-gapped posture, support/SLAs — features [007](007-identity-federation.md)–[010](010-support-slas.md)):

- Quote **custom**, never self-serve card checkout at Pro rates.
- Use a rough **floor of about $5,000/year** per organization so Pro stays the SMB self-serve tier and Enterprise stays above Directus-class Team spend for buyers who need governance and contracted support.
- Raise the floor when control plane, managed hosting, or multi-deployment ops land as paid Enterprise value.

## Why these Pro numbers (evidence)

Charter Pro sells **team ops** (console + orgs + invitations + SSO) while the **data-plane API stays free**. Comparable published prices (checked late 2026):

| Anchor | Published offer | Approx. annual | Source |
| --- | --- | --- | --- |
| Directus Team | SSO team license; FAQ cites **$499/mo** annual commitment (~$5,988/yr); Cloud Team often shown with hosting bundled | ~$6k+ | [directus.com/pricing](https://directus.com/pricing) |
| Strapi Growth | $45/mo for 3 users; **SSO add-on $150/mo** (+$50/user) | ~$540 base; ~$2.3k+ with SSO | [strapi.io/pricing-cms](https://strapi.io/pricing-cms) |
| Xano Essential / Pro | Hosted API backend | ~$1,020 / ~$2,688 | [xano.com/pricing](https://www.xano.com/pricing/) |
| Supabase Team | Dashboard SSO and team controls | from **$599/mo** (~$7,188) | [supabase.com/pricing](https://supabase.com/pricing) |
| Appsmith Business / Enterprise | Collab vs SAML/OIDC SSO | ~$15/user/mo; Enterprise from **$2,500/mo** for 100 users | [appsmith.com/pricing](https://www.appsmith.com/pricing) |

**$499 / $299** sits far below Directus Team and Supabase Team, undercuts Strapi Growth+SSO for a small team, and stays below hosted Xano Essential while customers bring their own Postgres. That fits an alpha/open-core API runtime with a generous free data plane and org-priced (not seat-priced) Pro.

Revisit upward after GA if control plane ([005](005-control-plane.md)) ships on Pro or if conversion stays strong at this list price.

## Public surface

- List price display and checkout live on the Laravel site (`www/`): hidden `/pricing/` (noindex, not in nav) shows Free + Pro only.
- Enterprise stays in this directory until a sales page exists.
- Do not change Topcoat `sites/charterapp.dev/` for commercial pricing; that site is legacy until Laravel Cloud cutover.
