Assistant is a read-only chat. It answers questions about resources, fields, and records.

## Console

Open `/console/assistant`. Settings are at `/console/assistant/settings`. Metrics are at `/console/assistant/metrics`. These routes need a signed-in user with `CHARTER_ADMIN_ROLE` (default `admin`). Other signed-in users go to `/account`.

`CHARTER_DISABLE_CONSOLE=true` hides the console. `charter assistant` keeps working in that case.

Assistant streams each reply as it writes it. Charter saves your conversations, and you can delete them. Open an answer to see the reasoning, tool calls, and results. You can stop a run and continue later. A run ends after 8 tool steps or 2 minutes.

The key picker lists Automatic, your personal keys, system keys, and providers from the environment. Leave Automatic selected and Charter picks the key. The order is under [Automatic](/docs/assistant#automatic).

> [!WARNING]
> Assistant sends your questions, and the record data it needs to answer them, to the selected AI provider.

## Settings

Anyone with console access can save a personal key and manage the system keys. Charter encrypts stored keys. Settings shows a short prefix of each secret.

Check **Default for this provider** on a key you want Automatic to use first. Each provider can have one personal default and one system default.

The settings switch turns Assistant off for every user. `CHARTER_DISABLE_AI=true` does that from the environment and locks the switch. The chat page opens and reports that Assistant is off. Saved conversations stay readable, and you can delete them.

## Terminal

Run `charter assistant` for the same chat in a terminal. The command needs an interactive terminal, so `--json` and `--no-interaction` fail.

```sh
charter assistant
charter assistant --conversation <id>
charter assistant -v
```

| Flag | What it does |
| --- | --- |
| `--conversation ID` | Continue a terminal conversation |
| `-v` | Print each step's arguments and results as it finishes |

`charter assistant` uses a system key or a key from the environment. Personal keys belong to the signed-in console user. The command reads records that `CHARTER_ADMIN_ROLE` can read. The process has no user id, so a filter that compares a row with the caller's id matches no rows. Terminal conversations are stored apart from console conversations.

| Command | What it does |
| --- | --- |
| `/help` | List prompt commands |
| `/steps` | Show the arguments and results of the last run |
| `/history` | Continue another conversation |
| `/new` | Start a new conversation |
| `/key` | Choose another credential |
| `/exit` | Leave |

Ctrl-C at the prompt leaves. Ctrl-C during a run stops the run.

If Assistant is off, or no provider has a usable key, the command exits with `assistant.unavailable`. See [Errors](/docs/errors).

## Tools

Assistant looks up schema and records with four read-only tools.

| Tool | What it does |
| --- | --- |
| `list_resources` | Resources the caller can read. Operators also see every enabled resource, plus `users`, `roles`, `permissions`, and `configuration` |
| `describe_resource` | Fields on a resource. Operators can describe any enabled resource, and those management schemas |
| `list_records` | Filters, sort, and paging. Default limit 100, max 1000 |
| `show_record` | One record by id |

Record tools follow the same read permissions as `/v1` and MCP. Charter applies permission filters and returns fields on the role's read list. Sensitive fields stay masked as `"••••••••"`. Assistant never reveals plaintext, even when `CHARTER_REVEAL_SECRETS=true`. `CHARTER_ADMIN_ROLE` opens the console. Record access comes from permission rows on that role. See [Roles and permissions](/docs/roles-and-permissions).

## Providers and keys

Assistant uses the Laravel AI SDK. Charter offers `anthropic`, `openai`, `gemini`, `xai`, and `ollama` after each one is configured. Custom and OpenAI-compatible providers from the SDK config also appear.

Set `AI_PROVIDER` to choose the default text provider. Leave it unset and Assistant uses any provider that has a key.

| Variable | Default | Effect |
| --- | --- | --- |
| `AI_PROVIDER` | unset | Default text provider. When unset, Assistant uses any provider that has a key |
| `ANTHROPIC_API_KEY` | unset | Anthropic environment key |
| `OPENAI_API_KEY` | unset | OpenAI environment key |
| `GEMINI_API_KEY` | unset | Gemini environment key |
| `XAI_API_KEY` | unset | xAI environment key |
| `OLLAMA_API_KEY` | unset | Ollama environment key |
| `OLLAMA_URL` | unset | Ollama base URL. Setting it also offers Ollama |
| `CHARTER_DISABLE_AI` | `false` | Turn Assistant off for everyone and lock the settings toggle |
| `CHARTER_AI_KEY_OVERRIDE` | `false` | Ignore saved keys and use the environment |
| `CHARTER_AI_DISABLED_PROVIDERS` | unset | Comma-separated providers to leave out |

Charter offers Ollama after you set `OLLAMA_URL`, `OLLAMA_API_KEY`, or `AI_PROVIDER=ollama`, or after you save an Ollama key.

A saved key replaces that provider's API key. Base URLs, model tiers, and organization settings from the environment stay in effect.

The rest of the runtime settings are on [Environment variables](/docs/environment-variables).

## Automatic

Leave the picker on Automatic and Charter chooses the key. A new console chat starts on Automatic. Choose a named key, or a provider under Deployment credentials, to use that key for the next message. A deployment provider uses the environment key.

On a new conversation, Charter chooses a provider in this order:

1. The `AI_PROVIDER` provider, when Assistant offers it and that provider has a personal default key, a system default key, or a usable environment credential. If `AI_PROVIDER` is set to a provider Assistant leaves out, Charter skips to the next step
2. An offered provider that has a personal default key
3. An offered provider that has a system default key
4. An offered provider with a usable environment credential
5. Any remaining usable stored key. Charter picks a personal key first, then a system key

Then Charter chooses the key for that provider:

1. Your personal default key for the provider
2. The system default key for the provider
3. The environment credential, when that provider has one
4. Any other usable stored key for the provider. Charter picks yours first

`CHARTER_AI_KEY_OVERRIDE=true` ignores stored keys. The picker labels the empty choice **Default provider**, and Charter uses keys from the environment.

Open a saved conversation and the picker shows the key or provider from the last run, when that key is available. Switch back to Automatic and Charter reuses the last key if it works. If that stored key is gone, Charter runs the provider and key order above.

`charter assistant` asks which key to use and defaults to the Automatic choice. `/key` asks again.

## Telemetry

Charter records metrics for every question you ask in the console or in `charter assistant`. It stores them in the `_assistant_runs` and `_assistant_tool_calls` tables and keeps them after you delete the conversation.

Open `/console/assistant/metrics` to review those totals. The page covers console and terminal runs, including conversations that were deleted.

Metrics hold IDs, counts, timings, and fixed categories. Charter leaves out prompts, answers, conversation titles, tool arguments and results, error text, and key names.

Each question runs in an `assistant.run` span with these attributes:

| Attribute | Value |
| --- | --- |
| `assistant.run.id` | Run ID |
| `gen_ai.conversation.id` | Conversation ID |
| `user.id` | Signed-in user, console only |
| `gen_ai.provider.name` | Provider |
| `gen_ai.request.model` | Model |
| `gen_ai.usage.input_tokens` | Input tokens across all model calls |
| `gen_ai.usage.output_tokens` | Output tokens across all model calls |
| `assistant.cache_read_tokens`, `assistant.cache_write_tokens` | Input tokens read from or written to the prompt cache, when reported |
| `assistant.reasoning_tokens` | Output tokens spent on reasoning, when reported |
| `assistant.status` | `completed`, `failed`, `stopped`, or `disconnected` |
| `assistant.stopped_by` | Why the run ended, such as `model` or `max_steps` |
| `assistant.finish_reason` | Why the last model call ended, such as `stop` or `length` |
| `assistant.model_calls` | Number of model calls |
| `assistant.tool_calls` | Number of tool calls the model asked for |
| `assistant.prompt_chars`, `assistant.output_chars` | Characters in the question and in the generated text |
| `assistant.duration_ms` | Total time in milliseconds |
| `assistant.time_to_first_token_ms` | Milliseconds until the first text, reasoning, or tool call |
| `error.type` | `rejected_key`, `no_credit`, `rate_limited`, `overloaded`, `timed_out`, `unreachable`, or `other`. Failed runs only |
| `assistant.failure_status` | HTTP status from the provider, when known |

Each tool call that runs has its own `assistant.tool` child span:

| Attribute | Value |
| --- | --- |
| `gen_ai.tool.name` | Tool name |
| `assistant.tool.status` | `completed`, `failed`, or `abandoned` |
| `assistant.duration_ms` | Milliseconds the tool took |

Token counts leave out a model call that was cut off partway. If a stop request arrives after the run's span has closed, the span keeps `disconnected` and Charter records `stopped` in the database.

Set `OTEL_EXPORTER_OTLP_ENDPOINT` and Charter exports these spans with the rest of its traces. See [OpenTelemetry](/docs/opentelemetry).

## Next steps

- [CLI](/docs/cli)
- [Users](/docs/organizations)
- [Roles and permissions](/docs/roles-and-permissions)
- [Environment variables](/docs/environment-variables)
- [MCP](/docs/mcp)
