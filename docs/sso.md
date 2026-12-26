Password login is hidden. People sign in with Google, GitHub, or Microsoft.

## Turn on SSO

Set `CHARTER_AUTH_MODE=sso` to hide password login and `POST /api/auth/token`. Microsoft, Google, and GitHub sign-in turn on when the matching client id and secret are set. These providers are deployment-level, not per organization.

| Variable | Purpose |
| --- | --- |
| `CHARTER_AUTH_MODE` | `password` (default) or `sso` |
| `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET` | Google sign-in |
| `GITHUB_CLIENT_ID` / `GITHUB_CLIENT_SECRET` | GitHub sign-in |
| `MICROSOFT_CLIENT_ID` / `MICROSOFT_CLIENT_SECRET` | Microsoft sign-in |
| `MICROSOFT_TENANT` | Microsoft tenant, default `common` |

## Login and tokens

Social login starts at `/auth/{provider}/redirect` and returns to `/auth/{provider}/callback`. After social login, `POST /api/auth/token/session` issues a Bearer token for API and MCP clients. A signed-in user can also create a token from `/account`.

## First-login accounts

A first social login can create an account when `CHARTER_ALLOW_SIGNUP=true`. Existing accounts can still sign in. See [Adding users](/docs/invitations).

## Next steps

- [Adding users](/docs/invitations)
- [Environment variables](/docs/environment-variables)
- [Roles and permissions](/docs/roles-and-permissions)
