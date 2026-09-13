# Charter

Charter is a CLI-first API runtime. One binary runs local development and production. You define your resources, their fields, and your validation rules, and Charter generates the REST API, an OpenAPI spec, human-readable docs, roles, and permissions from that one definition. There are no hand-written controllers and no endpoint boilerplate, so the schema and the docs can't drift apart. It works the same whether a person or an AI agent is driving it.

## Features

### Automatic API

- Define resources through the CLI or a config file
- REST endpoints with full CRUD as soon as a resource exists
- Field types: string, text, number, boolean, datetime, timestamp, json, uuid, enum, relation
- Schema validation enforced per role
- OpenAPI spec generation, JSON and YAML

### Security

- **RBAC**: role-based access control with per-action permissions
- **Field-level security**: control which fields each role can see
- **Row-level security**: filter rows by user context
- **Auto-injection**: populate fields like `owner_id` from the request context
- **API key management**: hashed keys with expiration, rate limits, and usage tracking

### Resource management

- Resource definitions live in a dynamic registry
- Fields are reusable across resources
- Soft delete for data retention
- Enable or disable a resource without losing its data
- Import and export config as YAML, GraphQL SDL (`.graphql`/`.gql`), or Excel/CSV
- Automatic database table creation

### Events and webhooks

- Lifecycle events: created, updated, deleted
- Change tracking with old/new state comparisons
- Session context on every event: `userId`, `role`, `ip`, `userAgent`
- Distributed tracing: `traceId`, `spanId`, `requestId`, `correlationId`
- Webhook subscriptions with wildcard pattern matching
- Automatic retry with exponential backoff, plus delivery status tracking

### Background jobs

- Event-driven job execution
- Pattern-based routing with glob matching
- Configurable retry policies with exponential backoff
- Execution locking so a job never runs twice at once
- Per-attempt invocation tracking
- Built-in processors for table creation and webhook delivery

## Working with AI agents

Charter ships with an MCP server. Connect Claude Desktop or ChatGPT desktop, describe the API you want in plain language, and the agent creates the resources and fields for you.

> You don't need an LLM to use Charter, though. Every operation the MCP server exposes (resources, fields, webhooks, users) is also available through the CLI.

## Documentation

Resource and field definitions generate an OpenAPI spec automatically, in JSON or YAML. Charter also serves human-readable docs at `/docs`. If you just want to understand one endpoint, that page is easier to read than the raw OpenAPI file.

## Observability

Charter has OpenTelemetry support built in. Endpoints, resources, errors, slow queries, and per-field validation failures are all reported without you adding any instrumentation.

## Deployment

Charter is written in Rust and ships as a single binary under 10 MB. Postgres is the only external dependency. Everything else is configured through environment variables or flags. It runs well in a container but doesn't require one, and an adapter lets you deploy it as an AWS Lambda function instead.
