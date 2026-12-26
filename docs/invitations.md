Charter does not send invitation email. An operator creates the account, or sign-up is turned on.

## CLI and console

`charter users:create` asks for a password and roles. Name and email are optional arguments:

```sh
charter users:create 'Ada Lovelace' ada@example.com
```

The console at `/console/users` can do the same for holders of `CHARTER_ADMIN_ROLE`. There is no `users:delete` command. See [CLI](/docs/cli).

## Sign-up

Sign-up is off by default. Set `CHARTER_ALLOW_SIGNUP=true` to allow `/register` and `POST /api/users` in password mode. `CHARTER_DEFAULT_ROLE` names the role given to those new users.

> [!WARNING]
> If `CHARTER_DEFAULT_ROLE` names a role that does not exist, sign-up and SSO first-login create fail until the role exists or the variable is unset.

## SSO

In `CHARTER_AUTH_MODE=sso`, a first social login can create an account when sign-up is allowed. Password `/register` and `POST /api/users` stay closed. See [SSO](/docs/sso).

## Next steps

- [Users](/docs/organizations)
- [Roles and permissions](/docs/roles-and-permissions)
- [SSO](/docs/sso)
- [Mail](/docs/mail)
