# OpenRouter docs research for the Nura AI agent spec (snapshot 2026-12-05)

Method: I downloaded the docs index at https://openrouter.ai/docs/llms.txt and read the pages below as markdown. Appending `.md` to any docs URL returns its markdown source. I did not read Nura code, so there are no file:line references. The model data comes from live public API calls made today and holds no customer data.

## Findings that matter most for the spec
1. **The `:online` suffix and `plugins:[{id:"web"}]` are deprecated.** Use the `openrouter:web_search` server tool instead. https://openrouter.ai/docs/guides/routing/model-variants/online and https://openrouter.ai/docs/guides/features/server-tools/web-search
2. **`usage:{include:true}` is deprecated and does nothing.** Usage and cost now come back on every response automatically. https://openrouter.ai/docs/cookbook/administration/usage-accounting
3. **"Provisioning keys" are now "Management API keys".** The `/api/v1/key` response still has an `is_provisioning_key` field. https://openrouter.ai/docs/guides/overview/auth/management-api-keys
4. **ZDR enforcement does not cover web search or other tool backends.** Exa, Parallel, Perplexity and provider-native search keep data under their own retention policies. Firecrawl is the only engine OpenRouter rejects when ZDR is enforced. Web search queries must therefore never contain customer data. https://openrouter.ai/docs/guides/features/zdr and https://openrouter.ai/docs/guides/features/server-tools
5. **ZDR has a CSAM exception.** OpenRouter screens all traffic, ZDR included, and may keep flagged content (planned for 2026-10-27; the docs still say "planned"). https://openrouter.ai/docs/guides/features/zdr
6. **"Safety Retention" is a separate tier.** Providers in this tier may keep any prompt for abuse prevention but do not train on it. Self-serve accounts allow it under ZDR unless the account is set to **ZDR only**. `provider.zdr:true` follows that account choice. https://openrouter.ai/docs/guides/features/zdr

## Chat Completions
- **Endpoint:** `POST https://openrouter.ai/api/v1/chat/completions`. A Responses API also exists at `POST /api/v1/responses`, and the docs show it first. Optional headers: `HTTP-Referer`, `X-OpenRouter-Title` (`X-Title` also accepted), `X-OpenRouter-Categories`. https://openrouter.ai/docs/api_reference/overview
- **Request fields:** `messages`, `model`, `models` (fallbacks), `response_format`, `tools`, `tool_choice`, `stream`, `max_tokens`, `temperature`, `seed`, `provider`, `plugins`, `user`, and `debug.echo_upstream_body` (streaming only). `user` is "included in the upstream identity on endpoints that require one", so if the spec sends it, it should be an opaque hash. That hashing advice is my inference. https://openrouter.ai/docs/api_reference/overview
- **Finish reasons** are normalized to `tool_calls`, `stop`, `length`, `content_filter` and `error`. The provider's raw value is in `native_finish_reason`. https://openrouter.ai/docs/api_reference/overview

**Streaming (SSE)** (https://openrouter.ai/docs/api_reference/streaming)
- Set `stream:true`.
- OpenRouter sends keep-alive comment lines like `: OPENROUTER PROCESSING`. Skip lines that start with `:` before parsing JSON.
- The stream ends with `data: [DONE]`.
- On Chat Completions, a final usage chunk arrives just before `[DONE]`. Unlike OpenAI, it carries one choice with an empty delta that repeats `finish_reason`, so the finish reason appears twice.
- The `X-Generation-Id` response header carries the generation ID.
- Closing the connection cancels the stream and stops billing, but only on some providers. Supported include OpenAI, Azure, Anthropic, DeepInfra and Together. Not supported include Bedrock, Google/Vertex, Groq and Mistral.
- Errors after streaming starts arrive as an SSE event with a top-level `error` (`error.metadata.error_type`) and `choices[].finish_reason:"error"`. The HTTP status stays 200.

**Tool calling** (https://openrouter.ai/docs/guides/features/tool-calling and https://openrouter.ai/docs/api_reference/parameters)
- Tools use the OpenAI format: `tools:[{type:"function",function:{name,description,parameters:<JSONSchema>}}]`.
- The model answers with `message.tool_calls[{id,type:"function",function:{name,arguments:<JSON string>}}]`.
- Send each result back as `{role:"tool",tool_call_id,content}`.
- **`tools` must be included on every request in the loop.**
- `tool_choice` takes `none`, `auto`, `required` or `{type:"function",function:{name}}`.
- `parallel_tool_calls` defaults to true.
- Models that support tools: `?supported_parameters=tools`.
- When a request includes `tools`, routing makes a best effort to send it to providers that support tool use. https://openrouter.ai/docs/guides/routing/provider-selection

**Structured outputs** (https://openrouter.ai/docs/guides/features/structured-outputs)
- Use `response_format:{type:"json_schema",json_schema:{name,strict:true,schema}}`. `{type:"json_object"}` also works.
- Support varies per endpoint, so pair it with `provider.require_parameters:true`.
- `strict` is not guaranteed on every provider.
- Streaming returns partial JSON.
- The `response-healing` plugin repairs bad JSON, but only on non-streaming requests.

## The `provider` routing object
Source: https://openrouter.ai/docs/guides/routing/provider-selection

| Field | Type / default | Behavior |
|---|---|---|
| `order` | string[] | Providers tried first, in this order. Turns off default routing and sticky cache routing. |
| `allow_fallbacks` | bool, `true` | When false, only the providers in `order` are used (your private endpoints stay eligible). |
| `require_parameters` | bool, `false` | Only route to providers that support every parameter in the request. Even when false, `tools`, `response_format` and `verbosity` act as a soft preference. |
| `data_collection` | `"allow"`\|`"deny"`, `"allow"` | `deny` means "use only providers which do not collect user data". |
| `zdr` | bool | Only ZDR endpoints, plus Safety Retention endpoints if the account allows them. Combined with account and guardrail settings by OR, so a request can turn ZDR on but never off. |
| `only` / `ignore` | string[] | Account-level allowed providers are the outer limit. If `only` leaves no provider, the request fails with 404. `ignore` adds to the account-level ignore list. |
| `sort` | `"price"`\|`"throughput"`\|`"latency"` or `{by, partition:"model"\|"none"}` | Turns off default routing. `:floor` and `:nitro` are shortcuts that also let flex or priority tier endpoints compete. |
| `max_price` | `{prompt, completion, request, image}` in $/M tokens | A hard filter: the request fails if no provider is under the price. |
| `preferred_min_throughput` / `preferred_max_latency` | number or `{p50,p75,p90,p99}` | Soft preference only. |
| `quantizations`, `enforce_distillable_text` | | |

- Provider slugs look like `provider[/variant][/region][/tier]`. A base slug matches every variant of that provider.
- Model-level fallback uses `models:[...]` and is billed at the model that actually served the request. https://openrouter.ai/docs/guides/routing/model-fallbacks

## Account privacy and retention
- **OpenRouter's own retention:** prompts and responses are not stored unless the account opts in or content is flagged as possible CSAM. Per-request metadata (token counts, latency) is always stored. "Anonymous Input Categorization" samples a few prompts and categorizes them with a ZDR model. If the account has not opted in, the result is stored with no link to the account. https://openrouter.ai/docs/guides/privacy/data-collection
- **Two opt-ins, both off by default:**
  - **Input & Output Logging**, under Observability. When on, prompts are kept for at least 3 months and possibly longer at OpenRouter's discretion. It does not apply on the `eu`/`us` regional hosts. https://openrouter.ai/docs/guides/features/input-output-logging
  - **OpenRouter use of inputs/outputs**, under Privacy, in exchange for a 1% discount.
  - The spec should require both to stay off.
- **Training toggles:** separate settings for paid and free models. With training off, OpenRouter will not route to providers that train or whose policy is unclear. If requested providers do not meet the account setting, the request errors. https://openrouter.ai/docs/guides/privacy/provider-logging and https://openrouter.ai/docs/faq
  - The exact toggle labels ("Enable paid/free endpoints that may train on inputs") are **unverified**. They come from a third-party post, not OpenRouter's docs.
- **ZDR enforcement scopes:**
  - Account-wide, or per model group: Anthropic, OpenAI, Google, SpaceXSI, and "All other". https://openrouter.ai/docs/guides/features/zdr
  - Per guardrail: `enforce_zdr_*`, `allow_safety_retention_google`, `allow_safety_retention_other`.
  - Per request: `provider.zdr`.
  - Implicit in-memory prompt caching is not counted as retention.
  - Google via Vertex uses Safety Retention from 2026-10-18 (flagged prompts kept up to 90 days). Under **ZDR only**, most Google models become unavailable.
- **ZDR endpoint list:** `GET https://openrouter.ai/api/v1/endpoints/zdr`, which includes a `safety_retention` flag per endpoint. Catalog filter: `GET /api/v1/models?zdr=true` filters the list only; it does not restrict routing. https://openrouter.ai/docs/api_reference/models
- **Response caching** is opt-in via the `X-OpenRouter-Cache` header and stores responses at the edge for up to the TTL. It is turned off when account-level ZDR is enforced. https://openrouter.ai/docs/guides/features/response-caching
- **Sensitive Info Guardrail** (optional): redacts or blocks emails, phones, SSNs, cards and names, the last via Presidio NLP. It runs on OpenRouter's servers, so the data has already left the device. It is defense-in-depth only and cannot replace filtering on the device (my inference). https://openrouter.ai/docs/guides/features/guardrails/sensitive-info
- **In-region routing** (Business/Enterprise only) at `https://us.openrouter.ai` and `https://eu.openrouter.ai`. https://openrouter.ai/docs/guides/privacy/provider-logging

## Web search
**Preferred: the server tool** (beta). https://openrouter.ai/docs/guides/features/server-tools/web-search
- Add `tools:[{type:"openrouter:web_search", parameters:{...}}]`. It works on Chat Completions and Responses. The model decides when to search, from 0 to N times.
- Parameters:
  - `engine`: `auto` (default), `native`, `exa`, `firecrawl`, `parallel` or `perplexity`.
  - `mode`, `max_results` (default 5, range 1–25), `max_uses`, `max_total_results`, `search_context_size`, `max_characters`, `user_location`, `allowed_domains`, `excluded_domains`.
- `auto` uses native search for OpenAI, Anthropic, SpaceXSI and Perplexity. Gemini uses Exa unless `native` is set.
- The request-level `max_tool_calls` defaults to 30, which is also the maximum. https://openrouter.ai/docs/guides/features/server-tools
- Usage is reported in `usage.server_tool_use_details.web_search_requests`.

**Pricing**, on top of token costs:

| Engine | Price |
|---|---|
| Exa instant/fast/auto | $0.007 per request |
| Exa deep-lite/deep | $0.012 per request |
| Exa deep-reasoning | $0.015 per request |
| Exa, beyond 10 results | +$0.001 per result |
| Parallel turbo/fast | $0.001 per request |
| Parallel basic/advanced | $0.005 per request |
| Perplexity | $0.005 per request |
| Firecrawl | $0.005 per search + $0.0125 per result |
| Native | Passed through from the provider |

**Legacy plugin** (deprecated): `plugins:[{id:"web",engine,max_results(default 5),search_prompt,include_domains,exclude_domains}]`. It searches once per request. `:online` is exactly equivalent to this plugin. https://openrouter.ai/docs/guides/features/plugins/web-search

**Citation format:**
```json
"annotations":[{"type":"url_citation","url_citation":{"url":"…","title":"…","content":"…","start_index":100,"end_index":200}}]
```
https://openrouter.ai/docs/guides/features/plugins/web-search

**Fit for CMS and Medicare news:** use `allowed_domains`, e.g. cms.gov and medicare.gov. Exa, Parallel, Perplexity and Firecrawl support it. Native support varies: OpenAI supports include only, Anthropic supports include or exclude but not both, and Google native returns 400 with domain filters.

## Usage, cost and limits
- **Usage block** (always returned): `usage.cost`, `is_byok`, `cost_details.{upstream_inference_cost, upstream_inference_prompt_cost, upstream_inference_completions_cost, server_tool_cost}`, `prompt_tokens_details.{cached_tokens, cache_write_tokens}`, `completion_tokens_details.reasoning_tokens`. https://openrouter.ai/docs/api_reference/overview
- **`GET /api/v1/generation?id=gen-…`** returns per-generation metadata: `total_cost`, `provider_name`, `native_tokens_*`, `cache_discount`, `num_search_results`, `web_search_engine`, `latency`, `data_region`. Over this route, `upstream_inference_cost` is only filled in for BYOK requests. https://openrouter.ai/docs/api/api-reference/generations/get-request-&-usage-metadata-for-a-generation
- **`GET /api/v1/key`** (works with the inference key itself) returns `limit`, `limit_remaining`, `limit_reset`, `usage`/`usage_daily`/`usage_weekly`/`usage_monthly`, `budgets[]`, `effective_budget`, `free_model_daily_requests`, `expires_at`, `is_management_key`. The `rate_limit` field is deprecated. https://openrouter.ai/docs/api/api-reference/api-keys/get-current-api-key and https://openrouter.ai/docs/api_reference/limits
- **`GET /api/v1/credits`** returns `total_credits` and `total_usage`, and **requires a management key**. https://openrouter.ai/docs/api/api-reference/credits/get-remaining-credits
- **Per-key limits.** Created with `POST /api/v1/keys`, which needs a management key. Fields: `limit` (USD, under 1,000,000), `limit_reset` (`daily`, `weekly`, `monthly` or null; resets at midnight UTC), `include_byok_in_limit`, `expires_at`. Management keys cannot call inference endpoints and are scoped to the org or a workspace. Key create/update/delete is capped at 10,000 requests per day. https://openrouter.ai/docs/api/api-reference/api-keys/create-a-new-api-key and https://openrouter.ai/docs/guides/overview/auth/management-api-keys
- **Rate limits.** Paid models have no platform cap on requests; extra accounts or keys do not raise limits. Free variants (`:free`): 20 requests/min, plus 50 requests/day with under $10 of credits purchased or 1000/day with $10 or more. `/key` and `/credits` have per-IP burst limits. Successful responses carry no `X-RateLimit-*` headers. https://openrouter.ai/docs/api_reference/limits
- **402 in-flight budget.** Small or new prepaid accounts can get a 402 when too many costly requests run at once. It is retryable when `metadata.limit_source = openrouter_in_flight_budget` (honor `Retry-After`). It is not retryable when `reason = weight_exceeds_budget`. https://openrouter.ai/docs/api_reference/limits

## Errors and retries
Source: https://openrouter.ai/docs/api_reference/errors-and-debugging

**Error body:** `{error:{code,message,metadata}}`.

| Status | Meaning |
|---|---|
| 400 | Bad request |
| 401 | Bad or expired key |
| 402 | Insufficient credits / key limit |
| 403 | Guardrail, moderation or budget block (`limit_source`, `resets_at`, no `Retry-After`) |
| 408 | Timeout |
| 429 | Rate limited |
| 502 | Model down / invalid upstream response (`provider_unavailable`) |
| 503 | No provider meets your routing requirements, or provider overloaded (`provider_overloaded`) |

**Retry policy:**
- `Retry-After` may appear on 429, 503 and in-flight-budget 402s.
- Retry 429/502/503 with exponential backoff, honoring `Retry-After`. Never auto-retry a 402 unless it is the in-flight-budget case. Do not retry a 403 budget block before `resets_at`.
- A 200 response can still carry an `error` body with no `choices`, so check for it.
- Switch on `error.metadata.error_type`: `rate_limit_exceeded`, `context_length_exceeded`, `payment_required`, `content_policy_violation`, `refusal`, and others.
- A 429 from an upstream provider is retried across other providers automatically before it reaches you.
- A 503 under strict `zdr`/`only` settings usually means the routing filters left no eligible provider. This is my inference.

## Models API
Source: https://openrouter.ai/docs/api_reference/models
- `GET /api/v1/models?supported_parameters=tools,structured_outputs&zdr=true&sort=pricing-low-to-high&max_price=…&context=…`
- `GET /api/v1/models/user` (auth required) applies the account's privacy settings and guardrails.
- `GET /api/v1/models/{author}/{slug}/endpoints` lists the providers serving one model.
- The default list returns text models only.

## Presets
Source: https://openrouter.ai/docs/guides/features/presets
- Reference a preset with `model:"@preset/slug"`, `preset:"@preset/slug"`, or `model:"x/y@preset/slug"`.
- A preset stores model and fallbacks, `provider` preferences, system prompt, parameters and `tools`, including server tools. Request fields override preset fields; tools are merged by identity.
- Create or version a preset with `POST /api/v1/presets/{slug}/chat/completions` (management key). The latest version is always used.
- **Privacy risk (my inference):** anyone editing the preset in the dashboard can change routing or ZDR without a code change. The client should still send `provider.zdr:true` itself, since it can only make the setting stricter.

## OAuth PKCE (users bring their own key)
Source: https://openrouter.ai/docs/guides/overview/auth/oauth
1. Send the user to `https://openrouter.ai/auth?callback_url=…&code_challenge=…&code_challenge_method=S256`. PKCE is mandatory. Optional parameters: `key_label`, `limit` (USD), `expiration` (`1-hour` … `never`), `workspace_id`/`required_workspace_id`, `state`.
2. Exchange the code with `POST https://openrouter.ai/api/v1/auth/keys` and body `{code, code_verifier, code_challenge_method:"S256"}`, which returns `{key}`. The code is single-use and expires in 10 minutes.
- Localhost callbacks work on any port, which suits a Tauri loopback. Leaving out `callback_url` shows the code on screen for the user to paste.
- Store the key in the OS keychain, never in browser storage, URLs or logs.
- Custom-scheme callbacks are mentioned only as a code-leak risk. **Unverified** whether `nura://` schemes are officially supported.

## Prompt caching
Source: https://openrouter.ai/docs/guides/best-practices/prompt-caching
- Most providers cache automatically.
- Anthropic needs `cache_control`, either at the top level (automatic) or per block (up to 4 breakpoints). TTL is 5 min or `"ttl":"1h"`. Writes cost 1.25x (5 min) or 2x (1h); reads cost 0.1x.
- OpenAI caches automatically above 1024 tokens. GPT-5.6+ charges 1.25x for cache writes and accepts `prompt_cache_breakpoint`/`prompt_cache_options`.
- Sticky routing keeps a conversation on one provider for 60 minutes of inactivity. Pass `session_id` (body) or `x-session-id` (header), max 256 characters, to pin it. It is ignored when `provider.order` is set.
- Implicit caching is still allowed under ZDR. https://openrouter.ai/docs/guides/features/zdr

## Recommended default models
These are live snapshots from `GET https://openrouter.ai/api/v1/endpoints/zdr` and `/api/v1/models?supported_parameters=tools,structured_outputs&zdr=true`, taken 2026-12-05. Prices are per million tokens at the standard tier; flex tiers only apply with `:floor` or `service_tier`. Prices change, so treat them as of today. I have **not** verified tool-calling quality with benchmarks; the picks below are based on ZDR availability, price and tool support.

1. **`anthropic/claude-haiku-5.5`**: $0.10 in / $0.50 out. ZDR endpoints on `google-vertex/global` (supports structured outputs) and `amazon-bedrock`, both without Safety Retention. 1M context.
2. **`openai/gpt-6-luna`**: $0.10 / $0.50. The first-party `openai` endpoint is Safety Retention, so pin `provider.only:["azure"]` for strict ZDR (Azure is not Safety Retention). Structured outputs supported. 1.05M context.
3. **`deepseek/deepseek-v4.1-flash`** (open weights): 29 ZDR endpoints, which gives good failover. For example `wafer/us` at $0.05/$0.48 and `inference-net` at $0.103/$0.60. Most support structured outputs.

Alternate: `z-ai/glm-5.3-flash`, with 32 ZDR endpoints at roughly $0.04–0.08 in.

Avoid Google Gemini under **ZDR only**: every ZDR-listed Gemini Flash endpoint is Safety Retention.

**Suggested request block** (my inference):
```json
"provider":{"zdr":true,"data_collection":"deny","require_parameters":true,"allow_fallbacks":true}
```
Combine it with account-level **ZDR only** (no Safety Retention), training toggles off, both logging opt-ins off, and a per-key `limit` with `expires_at`.

## Not done
- I did not check the Nura repo. The task asked only for OpenRouter docs, so there are no file:line references.
- OCR code review skipped: no code changed.

Raw downloads (for reference) are in `/private/tmp/claude-501/-Users-chase--t3-worktrees-nura-nura-ai-spec-a1e923a0580aa7ea/aef675b0-fb65-4d1d-8235-b025c7774754/scratchpad/or/`: `p/*.md` (docs pages), `zdr.json` and `models_zdr.json`.

Sources from web search: [itch.io post on toggle labels](https://itch.io/post/15710575), [OpenRouter ZDR blog](https://openrouter.ai/blog/insights/zero-data-retention/), [Safety Retention announcement](https://www.openrouter.ai/blog/announcements/introducing-safety-retention/).