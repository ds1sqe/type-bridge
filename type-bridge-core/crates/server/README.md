# type-bridge-server

TypeDB staged transactions with composable host policy hooks.

The default build serves `/v3/staged`, `/v3/capabilities`, and `/health`.
Construct a `pipeline::PipelineBuilder::new()` with the host interceptors,
then pass the built pipeline and a `transport::staged_state::StagedQueryState`
to `transport::staged::create_router`.

The staged server replaces literal values and IIDs in provider TRACE
statements with positional placeholders, including requests from older
clients. Inspection fingerprints omit bound values. Request authentication,
replay protection and reply verification still use the exact request.
An older server can include literal values in its logs even when the
client displays a placeholder.

#### Embedding the staged executor

`StagedExecutor::execute_staged_request` runs `/v3/staged` in-process,
without axum. The host admits the caller through its pipeline and passes
the signed request bytes; the executor returns the signed reply with the
commit outcome.

This sketch is ignored because it needs a configured pipeline, query state,
and signed request from the host.

```rust,ignore
use type_bridge_server::transport::staged::{StagedExecutor, StagedOutcomeKind};

let executor = Arc::new(StagedExecutor::new(pipeline, query_state));
let outcome = executor.execute_staged_request(ctx, body, deadline).await;
match outcome.kind {
    StagedOutcomeKind::Committed => {}  // outcome.reply holds the answers
    StagedOutcomeKind::Failed => {}     // nothing applied; outcome.code says why
    StagedOutcomeKind::Unknown => {}    // a write may have applied: reconcile
}
```

Hooks run in a fixed order: transport admission, `on_write_authority`
for a write, `on_plan` per plan before anything is reserved, nonce
reservation, staging and one commit, `on_commit` (observe-only) once the
outcome is known, then signing and the response policies. `on_commit`
therefore runs before the reply bytes exist; the test
`library_entry_runs_the_hooks_in_order_and_commits` pins this order.


TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

## Generate staged authority

The server is a generic executor, not a schema compiler. Author only Split YAML
and its `typebridge.yaml` workspace, then configure generation:

```yaml
bindings:
  python:
    output: generated/python/app_models
  typescript:
    output: generated/typescript
  rust:
    output: generated/rust

artifacts:
  schema-authority:
    output: generated/schema-authority.json
```

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
```

One captured workspace produces all configured packages and the server
artifact. Every generated package embeds the authority its proxy connection
uses (`connect_proxy` in Python, `connectProxy` in TypeScript,
`ProxyConnectionPolicy` in Rust, `type_bridge_proxy_connection_open_v1` in C);
none reads the standalone artifact or constructs a low-level
`QueryAuthority`. Mount `generated/schema-authority.json` for this generic
server.

The artifact uses the versioned `typebridge.schema-authority/v1` canonical JSON
codec. JSON is bounded, deterministic, source-free deployment evidence—not a
user-maintained schema input. Never edit it or generate it independently from
the packages.

## Configuration

The server reads a TOML config file:

```toml
[server]
host = "0.0.0.0"     # default
port = 8080           # default

# Optional HTTPS listener identity. Relative paths resolve from this file.
[server.tls]
cert-path = "certs/server.pem"
key-path = "certs/server.key"

[typedb]
address = "localhost:1729"
database = "my_database"
username = "admin"
password = "password"
http_port = 8000              # default; used for connect-time version probing
server_version = "3.16.0-rc1" # optional exact version for gRPC-only TypeDB
tls = true
tls-root-ca = "certs/root.pem" # optional; omit for native trust roots

[interceptors]
enabled = ["audit-log"]

[interceptors.audit-log]
output = "file"                 # "stdout" or "file"
file_path = "/var/log/audit.jsonl"

[logging]
level = "info"        # default
format = "json"       # default; "text" is also supported

# Additive prepared staged routes; the default build includes the staged transport.
[staged]
# provider_bytes = 67108864  # Combined provider traffic per hydration call
enabled = true
schema_authority_file = "schema-authority.json"
authority_mode = "managed" # default; or the explicit "query_only"
```

The complete example above is kept as a runtime-parser fixture at
[`tests/fixtures/runtime-server.toml`](tests/fixtures/runtime-server.toml).
Set `typedb.tls = true` without `tls-root-ca` to use native trust roots. The
server validates configured trust and identity files before constructing a
TypeDB client or binding its listener. The configuration itself must be a
regular-file target no larger than 1 MiB; special targets and oversized input
are rejected before parsing.

The staged surface fails startup unless `schema_authority_file` is canonical and
constructor-verified and its embedded semantic profile matches the connected
server. `managed` also requires the free migration-control row for the
embedded scope (the imported legacy row while a journal import is pending).
`query_only` does not read migration control; it is not an automatic
fallback. Scope and profile are intentionally absent from server
configuration because the generated artifact already binds them.

The server trusts its configured authority. It does not export, parse, or
compare the live TypeDB schema, at startup or per request; each request
checks only, in memory, that the connected server's semantic profile
matches the authority, and validates its plans against the authority's
schema (no authority fingerprint is compared). If the
schema is changed out of band, queries fail at TypeDB (`stale_schema` when
TypeDB names an unknown type, role, attribute or function) or return
different types or values, as they would over a direct connection. Restart
or redeploy the server after every schema migration so that it serves the
matching authority.

A relative `schema_authority_file` is resolved against the configuration-file
directory. Every path component and the final target must be free of symbolic
links; the target must be a non-empty regular file within the canonical
schema-authority size ceiling. The configuration loader reads and compares the
file twice, retains the verified bytes as an immutable snapshot, and does not
reopen it while serving requests. After replacing the file, reload the complete
configuration; changing the public path field on a loaded value is rejected.

Staged plan execution runs in an ordinary TypeDB transaction of the
request's kind; nothing reads the schema first. The default execution
deadline is 60 seconds. A nonpositive configured
`timeout_milliseconds` disables that deadline; positive values are not
capped at five minutes. The finite admission window remains independent.


## HTTP API

`POST /v3/staged` accepts canonical staged requests. Every plan runs inside
one transaction; writes commit once. The signed reply carries each plan's
answer or a typed failure. `commit_outcome_unknown` means a write may have
applied and requires reconciliation before retrying.

`GET /v3/capabilities` returns the staged advertisement after transport
policy admission. Clients must obtain it over authenticated TLS for the
intended server or pin its bytes or fingerprint out of band. Plain HTTP
discovery does not authenticate that trust input.

`GET /v3/authority/fingerprint` returns `{"fingerprint":"<64 hex>"}`, the
authority fingerprint embedded in the canonical schema-authority bytes the
executor runs under (the domain-separated `typebridge.fingerprint/v1` digest
of the authority content, not a hash of the bytes), and `GET /v3/authority`
returns those exact bytes. Both admit the caller through the same transport
policy as `/v3/capabilities`. `[staged].publish_authority = false` stops
publishing (default true); both routes then answer a signed
`query_remote_authority_unpublished` refusal, as does an embedded executor
built without `StagedQueryState::with_published_authority`. They serve
clients that ask "is my copy current?" or fetch the authority at runtime;
no query path calls them. Verify downloaded bytes against the fingerprint
before use (every SDK's from-bytes entry does). Bytes and a fingerprint from
the same proxy prove integrity, not authenticity: pin the fingerprint out of
band or fetch both over authenticated TLS.

`GET /health` returns
`{"status":"ok","version":"3.0.0-rc0","typedb_connected":true}` for an open
connection; `version` is the server package version.

The removed `/query`, `/query/raw`, `/query/validate`, `/schema`, and `/v2/*`
routes return HTTP 404 with `{"error":"route_removed","use":"/v3/staged"}`.

### Hydration from selected rows

The `query.stage.hydration-v1` capability admits a document-fetch entry with
a `hydration` dependency. Its zero-based `source_plan` and `source_column`
identify a thing column in an earlier row selection in the same transaction.
Each partition hydrates its concrete types. Repeated IIDs produce one lookup
per partition, in first-selected order. A relation can contribute several
consecutive documents for its role-player combinations. An empty partition
runs zero provider statements and returns an empty document array. The executor splits IIDs by
the structural and byte limits and charges every dispatched read. Each
successful entry contributes one aggregate document answer to the signed
transaction reply. A failed chunk fails the transaction.

### Staged byte ceilings

| Field | Bytes counted | Who sets it |
| --- | --- | --- |
| `QueryLimits.remote_request_bytes` | Incoming canonical request envelope | Server, subject to the transport maximum |
| `StagedLimits.max_bytes` | Complete signed successful reply | Client, subject to server limits |
| `hydration.provider_bytes` | Rendered provider requests and provider replies, summed across hydration chunks for one selection | Client supplies the effective native call budget. The server caps it at its configured provider ceiling. Omission uses the server ceiling. |

## Testing

Run `cargo test -p type-bridge-server` from the Rust workspace. Live staged
tests additionally need the TypeDB address, HTTP port, and credentials.

## Raw TypeQL escape hatch

`[staged].raw_enabled = true` enables `POST /v3/raw` (default false).
It requires an enabled staged executor and its configured database. The
advertisement includes `query.remote.raw` only when enabled. With the route
off, requests return HTTP 403 `{"error":"raw_disabled"}`.

Send JSON with `query`, `kind` (`read`, `write`, or `schema`), a unique
16–128 character ASCII alphanumeric/hyphen/underscore `nonce`, and finite
`expires_at_unix_ms`. The default host admission window is 60 seconds;
embedded hosts configure it with `StagedQueryState::with_admission_window`.
Raw requests accept the same 60-second positive clock-skew allowance as staged
requests. Clients cap their delivery window at the advertised server window.
Authentication uses the same transport headers and host policy chain as
staged requests. Nonces share the executor's atomic replay store.

Raw, unchecked TypeQL: the escape hatch. Sends the TypeQL text to TypeDB
as written and returns the driver's answer unchanged. TypeBridge does not
parse, validate, rewrite or hydrate it, and makes no promise about
it: it can run any query in any transaction kind, including schema changes
that break your generated models. Use a typed call or a staged plan for
anything TypeBridge should check. Proxy hosts still control admission:
`on_transport` authenticates, `on_raw` receives the exact text and
transaction kind before dispatch. Write and schema requests also need
`on_write_authority` vouching, unless the host explicitly sets
`allow_unauthenticated_staged_writes`. `on_commit` observes committed and
uncertain write/schema outcomes. `AuditLogInterceptor` records raw text and
every refusal; transport policies see `query_format = "raw-typeql"`.
Raw policies all run even after a refusal so auditing is preserved; the
first refusal decides the response.

Responses use [TypeDB's HTTP query-answer JSON](https://typedb.com/docs/reference/typedb-http-api/),
with query structure disabled, preserving query type, column bindings and
concept encoding. The same typedb-runtime serializer serves direct raw
queries. Write and schema transactions commit once; read transactions close.
Host `InterceptError::Refused { code }` decisions return HTTP 403 with that
code. Malformed/admission-expired requests return HTTP 400. Provider errors
return `{"error":"typedb_error","typedb":{"code":...,"message":...}}`.
The server execution deadline covers transaction opening and query work;
pre-commit timeout closes without committing. A commit already sent is
awaited without cancellation. Answers have no item-count bound, but their
complete JSON must fit the 32 MiB remote-envelope byte ceiling. Oversized
answers refuse as `response_byte_limit` before commit, without truncation.
A lost commit reply or a committed write whose response policy withholds its
answer reports `commit_outcome_unknown`; reconcile before retrying.

Raw byte-limit errors expose optional `details` with snake_case keys. `scope` identifies `http_request` or `raw_reply`, `actual` counts observed bytes, `maximum` reports the byte budget, and `actual_is_lower_bound` indicates that collection stopped early.

Embedded raw providers receive these bounds in `RawExecutionOptions` through
`RawQueryExecutor::execute`. The direct runtime's `execute_raw` remains
unbounded; hosts use `execute_raw_with_options` to apply explicit bounds.
