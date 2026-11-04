---
eyebrow: Manage
title: Organizations
lead: Group people on a Pro deployment with owners, admins, and members.
description: Platform organizations on charter-pro, membership roles, and how to turn the feature off.
next_href: /docs/invitations/
next_title: Invitations
---

Organizations are a Pro feature. They live on one Charter deployment (not as `/v1` app data). Free installs keep a flat user list.

## Turn it on or off

Organizations are on by default in `charter-pro`. To leave `/api/orgs` unmounted:

```sh
CHARTER_DISABLE_ORGANIZATIONS=1 charter serve
# or
charter serve --no-organizations
```

When organizations are off, invitations and organization SSO are forced off too.

## Roles

Membership roles are separate from `/v1` permission role strings:

| Role | What they can do |
| --- | --- |
| `owner` | Manage members, invitations, and SSO; full org control |
| `admin` | Same management as owner for day-to-day work |
| `member` | Belong to the org without managing it |

Instance operators (`admin_since`) can always manage every organization.

## HTTP API

Routes mount under `/api/orgs` when the feature is on. Authenticate with the same session cookie, API key, or access token as the rest of Charter.

Common calls:

- `GET /api/orgs` / `POST /api/orgs` — list or create (operators)
- `GET|PATCH|DELETE /api/orgs/{id}` — read, update, delete
- `GET|POST /api/orgs/{id}/members` — list or add an existing user by email
- `PATCH|DELETE /api/orgs/{id}/members/{userId}` — change role or remove

See also [Invitations](/docs/invitations/) and [SSO](/docs/sso/).
