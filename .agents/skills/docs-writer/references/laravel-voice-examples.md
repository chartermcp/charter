# Laravel voice examples

Before/after rewrites that move dry or generic AI prose toward the voice of
[laravel/docs](https://github.com/laravel/docs). Patterns cite
`installation.md`, `routing.md`, `validation.md`, and related guides (see the
style inventory sampled from the `13.x` branch). Charter site docs use
`> [!INFO]` where Laravel uses `> [!NOTE]`, and keep `WARNING` / `DANGER` for
real risk.

Corpus cue: **`you may` dominates `you can`**; **`you should`** is for
recommendations and safety.

## AI-speak → Laravel-like (quick table)

| Generic AI docs-speak | Laravel-like rewrite |
| --- | --- |
| “This comprehensive guide will walk you through everything you need to know about routing.” | “The most basic Laravel routes accept a URI and a closure, providing a very simple and expressive method of defining routes…” |
| “It is recommended to leverage middleware for authentication purposes.” | “For example, Laravel includes a middleware that verifies the user of your application is authenticated.” |
| “Simply run the following command to get started.” | “To create a new middleware, use the `make:middleware` Artisan command:” |
| “Ensure that your environment is properly configured prior to proceeding.” | “Before getting started, be sure to configure a database connection in your application's `config/database.php` configuration file.” |
| “The validation subsystem offers a plethora of robust rules.” | “Laravel includes a wide variety of convenient validation rules that you may apply to data…” |
| “Failed jobs can occur; here is how to handle them.” | “Sometimes your queued jobs will fail. Don't worry, things don't always go as planned!” |
| “Developers should note the distinction between connections and queues.” | “Before getting started with Laravel queues, it is important to understand the distinction between "connections" and "queues".” |
| “Utilize the Auth facade to retrieve the current user entity.” | “you may access the authenticated user via the `Auth` facade's `user` method” |

Adapt the same moves to Charter: concrete paths (`charter.toml`, `.env`),
`you may` / `you should`, concept → sample, light reassurance—never corporate
filler.

## 1. `you may` / `you should` and progressive defaults (installation)

**Pattern:** Default teaching verb is `you may`; `you should` for advice;
defaults first. From `installation.md`: "You are free to get started
developing!" and "If you prefer to use another database driver…"

**Before (dry / AI)**

```md
It is recommended that the application be initialized prior to configuration
changes. Users should ensure that environment variables are set appropriately.
Alternative database backends are supported if required.
```

**After (Laravel-like)**

```md
Charter needs almost no extra configuration out of the box. You are free to
start developing. Of course, you may wish to review your `.env` values. If you
prefer PostgreSQL over SQLite, you should update `DATABASE_URL` before you rely
on the app in production.
```

## 2. Choice-friendly phrasing (routing)

**Pattern:** `you may`, `of course`, `you are free to`. From `routing.md`:
"Of course, you are free to omit the `auth:sanctum` middleware on routes that
should be publicly accessible."

**Before (dry / AI)**

```md
API authentication middleware can optionally be disabled for public endpoints.
This decision is left to the implementer based on requirements.
```

**After (Laravel-like)**

```md
Of course, you are free to omit the auth middleware on routes that should be
publicly accessible. You may also change the `/api` prefix in your app bootstrap
if the default does not fit.
```

## 3. Concept → code immediately (routing)

**Pattern:** One or two sentences of concept, then a concrete sample. From
`routing.md` "Basic Routing".

**Before (dry / AI)**

```md
## Routing overview

Routing is a critical component of the request lifecycle. Understanding how
requests are matched to handlers is essential for building maintainable
services. There are several considerations including middleware, prefixes, and
controller binding that will be discussed in subsequent sections after the
conceptual foundation has been established.
```

**After (Laravel-like)**

````md
## Basic routing

The most basic Charter routes accept a path and a handler, so you can define
behavior without a complicated routing setup:

```rust
// illustrative — match real Charter APIs in product docs
route.get("/greeting", || "Hello World");
```

For most applications, you will begin in your main route file. You may access
the following route by opening its URL in your browser.
````

## 4. Quickstart narrative without corporate filler (validation)

**Pattern:** “First / Next / Now we are ready…” plus a promised payoff. From
`validation.md` "Validation Quickstart" and `installation.md` warmth.

**Before (dry / AI)**

```md
It is important to note that in today's modern development landscape, selecting
an appropriate validation strategy is paramount. This document endeavors to
provide a comprehensive overview of the available approaches.
```

**After (Laravel-like)**

```md
Charter provides several ways to validate incoming data. It is most common to
start with the request `validate` helpers. To learn the features quickly, let's
look at a complete example — by reading this high-level overview, you will gain
a solid feel for the happy path and the error response.

First, assume these routes. Next, fill in the handler. Now we are ready to add
the validation rules.

We strongly recommend reading [Configuration](/docs/configuration/) next if you
have not yet.
```

## 5. Callout mapping: NOTE → INFO, WARNING stays WARNING (installation)

**Pattern:** Laravel tip asides use `> [!NOTE]`; sharp edges use
`> [!WARNING]`. On Charter site docs, map tips to `INFO`, keep `WARNING`, and
escalate irreversible harm to `DANGER`.

**Before (copied Laravel tip tag — wrong on Charter site)**

```md
> [!NOTE]
> For a guided local setup, check out the [Quickstart](/docs/quickstart/).
```

**After (Charter site)**

```md
> [!INFO]
> For a guided local setup, check out the [Quickstart](/docs/quickstart/).

> [!WARNING]
> Do not commit secrets in `.env` to source control — each machine may need
> different values, and a leaked file exposes credentials.

> [!DANGER]
> Deleting a production database volume cannot be undone. Confirm the project
> name before you run destructive Compose commands.
```
