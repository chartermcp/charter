There are no organizations on a deployment. Charter keeps one flat user list.

## Console and account

The console at `/console` is for users with `CHARTER_ADMIN_ROLE`. Other signed-in users go to `/account`. Hide the console with `CHARTER_DISABLE_CONSOLE=true`. Assistant is at `/console/assistant`. See [Assistant](/docs/assistant).

Create users with `charter users:create`, the console, or sign-up when `CHARTER_ALLOW_SIGNUP=true`. Assign roles with `charter roles:assign`. The how-to is on [Adding users](/docs/invitations).

## Next steps

- [Assistant](/docs/assistant)
- [Adding users](/docs/invitations)
- [SSO](/docs/sso)
- [Roles and permissions](/docs/roles-and-permissions)
