---
eyebrow: Reference
title: Mail
lead: Send invitation email through SMTP, or log messages while you develop.
description: Laravel-shaped MAIL_* settings for Charter outbound email.
next_href: /docs/environment-variables/
next_title: Environment variables
---

Charter sends outbound email for organization invitations. Configuration mirrors Laravel’s mail environment variables.

## Choose a mailer

| `MAIL_MAILER` | Behavior |
| --- | --- |
| `log` (default) | Writes the message to tracing; nothing leaves the process |
| `smtp` | Sends through SMTP (including an Amazon Simple Email Service SMTP endpoint) |

Set a global From for SMTP:

```sh
MAIL_MAILER=smtp
MAIL_FROM_ADDRESS=noreply@example.com
MAIL_FROM_NAME=Charter
MAIL_HOST=smtp.example.com
MAIL_PORT=587
MAIL_USERNAME=…
MAIL_PASSWORD=…
```

You can also pass `MAIL_URL=smtp://user:pass@host:587` (or `smtps://` for implicit TLS). See [Environment variables](/docs/environment-variables/) for the full list.

Delivery runs on the `mail` background queue. Keep the embedded worker on, or run `charter work`.
