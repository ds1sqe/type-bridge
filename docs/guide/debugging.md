# Debugging plans

A built plan's `explain()` shows the TypeQL statements execution sends, in
execution order, without opening a database transaction. It uses the execution
lowerer and renderer, so unsupported programs and resource limits produce the
same diagnostics as staging. Plans with declared inputs must have bound rows.

Caller values travel as `given` rows and are never shown. Embedded plan
constants are part of the plan and are shown, just as they appear in canonical
plan bytes. Keep sensitive values in input rows rather than embedded literals.
TypeDB requires literal regexes for `starts_with`, `ends_with` and `like`.
Explain and TRACE replace input-derived regexes and their correlation guards
with `<input:column>` placeholders; explicit plan constants remain visible.
The explanation includes only the row count and canonical byte count of the
transported rows, including internal snapshot inputs.

## Inspect the purchase program

After building the purchase plan from generated model tokens:

=== "Python"

    ```python
    import json
    from dataclasses import asdict

    explanation = plan.explain()
    print(json.dumps(asdict(explanation), sort_keys=True, separators=(",", ":")))
    print(explanation.statements[0])
    ```

=== "TypeScript"

    ```typescript
    const explanation = plan.explain();
    console.log(explanation);
    console.log(explanation.statements[0]);
    ```

=== "Rust"

    ```rust
    let explanation = plan.explain()?;
    println!("{}", String::from_utf8(explanation.canonical_bytes()?)?);
    println!("{}", explanation.statements[0]);
    ```

=== "C"

    ```c
    type_bridge_canonical_bytes_t *json = NULL;
    type_bridge_execution_diagnostics_t *diagnostics = NULL;
    type_bridge_byte_view_t view = {NULL, 0};
    if (type_bridge_plan_explain(plan, &json, &diagnostics) == TYPE_BRIDGE_STATUS_OK) {
      if (type_bridge_canonical_bytes_view(json, &view) == TYPE_BRIDGE_STATUS_OK)
        fwrite(view.data, 1, view.length, stdout);
      type_bridge_canonical_bytes_close(&json);
    }
    if (diagnostics != NULL)
      type_bridge_execution_diagnostics_close(&diagnostics);
    ```

C explain requires ABI 3.0. The four purchase conformance programs emit the
same explanation through these APIs. Their conformance report is compared
exactly against a fixture for the suite's semantic profile. The core fixture
uses a separate purchase plan with its own binding and input names.

`statements` contains complete pipelines, rather than individual match patterns
or write stages. A normal read or write executes one statement. An opt-in
delete snapshot executes a capture read followed by the delete, in one
transaction. `read_statements` and `write_statements` count those provider
statements; compare them with the staged request's statement budgets.

The fingerprint identifies the canonical plan shape with `given_rows` omitted,
under the separate `typebridge.query.plan-shape` domain. Plans differing only
in caller values have the same explanation fingerprint. The real plan
fingerprint still includes those values and is used only for invocation identity
and verification; it is not logged. Bindings list each variable's schema-derived
possible types, including admitted subtypes; scalar bindings have an empty
list. `required_capabilities` lists what the receiving executor must advertise.
See the [complete explanation shape](../reference/query-plan.md#explaining-a-plan).

## Typed queries and managers

Typed queries, grouped queries, managers and filters have an `explain` view
whose methods mirror their terminals: same names, same arguments, same
applicability. A view method returns the `ExecutionProgramExplanation` of the
ordered statements that terminal would send on the object's own target, and
does no provider I/O. It runs no lifecycle hook, and a staged query returns its
explanation immediately. Refusals carry the terminal's codes.

=== "Python"

    ```python
    program = session.select(person).sort(person.name.asc()).explain.rows(limit=100)
    people.explain.insert(ada)
    people.where().explain.delete()
    ```

=== "TypeScript"

    ```typescript
    const program = session.select(person).sort(person.name.asc()).explain.rows({ limit: 100 });
    people.explain.insert(ada);
    people.where().explain.delete();
    ```

=== "Rust"

    ```rust
    let program = query.sort(person.name().asc()).explain().rows(100)?;
    people.explain().insert(ada)?;
    people.filter()?.explain().delete()?;
    ```

=== "C"

    ```c
    /* Same arguments as the execute call; the result is canonical JSON. */
    status = tb_sdk_database_query_explain_rows(database, terminal, NULL, NULL,
                                                &json, &diagnostics);
    status = tb_sdk_person_manager_database_explain_insert(
        database, manager, create, NULL, NULL, &json, &diagnostics);
    ```

`Plan.explain()` keeps its single-plan shape and still refuses split bulks and
model-row plans with `plan_batch_split`. `Plan.explain_program()`
(`explainProgram()` in TypeScript, `type_bridge_plan_explain_program` in C)
returns the program explanation for every plan, including those.

The program explanation (`typebridge.execution-program-explanation/v1`) lists
steps in execution order. A `bound` step carries a plan explanation as above,
with `statement_kinds` and the `inlined_inputs` whose values are redacted from
the statement text. Steps that depend on earlier answers (`result_template`,
`deferred_program`, `guard`, `conditional`) describe the template, not runtime
values. `read_statements` and `write_statements` are `{min, max}` ranges over
the possible branches. On a proxy whose server policy has not been fetched yet,
`provisional` lists the assumed limits. Direct and borrowed targets use their
captured provider capabilities; provider capability checks themselves need an
open transaction and run only on execution.

## Inspect committed documents

For a staged plan that returns documents, `pending.documents()` exposes the
raw documents from that execution in Python, TypeScript, and Rust. Call it
after a successful commit, alongside `pending.result()` for the hydrated
result. It performs no additional query or model hydration. A pending plan
reports a lifecycle error before commit and the recorded execution failure
if commit fails. After commit, a non-document answer (such as a count)
reports `plan_result_shape`. Python and TypeScript also reject typed-query
pendings with `plan_result_shape`, without resolving them; Rust exposes
this method only on plan pendings.

Python returns a list of dictionaries, TypeScript a readonly array of JSON
objects, and Rust a borrowed `&[serde_json::Value]`. Python and TypeScript
convert the retained native answer to host JSON; changing that JSON does not
change the pending result. Rust borrows the retained answer. C exposes the
same documents through `type_bridge_pending_document_count` and
`type_bridge_pending_document`.

## Send traces to the host logger

Python forwards native debug records to `logging` under `type_bridge.plan`
and `type_bridge.io`:

```python
import logging

logging.basicConfig(level=logging.DEBUG)
```

Node forwards records to a listener:

```typescript
import { setDebugListener } from "@type-bridge/node";

setDebugListener((event) => console.debug(event.name, event.fields));
// Clear when finished.
setDebugListener(null);
```

Node events are queued while JavaScript is busy, so memory grows with event
volume only while a listener is attached. Python delivers logging asynchronously
through a bounded queue; a slow logger can lose debug records when it fills.
Logging never blocks a transaction. Queued records may arrive after an operation
returns or a Node listener is cleared; [flush](#wait-for-queued-records) to wait
for them.

Rust applications keep ownership of their `tracing` subscriber. Enable the
`type_bridge` targets through the host's filter. An existing subscriber keeps
ownership when a binding initializes.

C installs a listener on one database handle:

```c
static void TYPE_BRIDGE_CALL debug_event(type_bridge_byte_view_t json, void *context) {
  FILE *stream = context;
  fwrite(json.data, 1, json.length, stream);
  fputc('\n', stream);
}

/* Keep stderr (the context) alive until cleared or the database is closed. */
type_bridge_debug_listener_set(database, debug_event, stderr);
/* ... stage and commit ... */
type_bridge_debug_listener_set(database, NULL, NULL);
```

A C callback receives only that database's stage, commit, provider and answer
events. The JSON bytes are borrowed until it returns. It must not retain their
pointer, unwind, or reenter TypeBridge. Schema-only build events have no
database identity and use the tracing subscriber or `RUST_LOG` fallback.

When no host listener is registered, bindings can install a stderr subscriber:

```bash
RUST_LOG=type_bridge=debug your-application
```

The server uses its existing tracing subscriber. Set the same filter in the
server environment to observe its IO events. To include the exact canonical
TypeQL statement text, select `RUST_LOG=type_bridge=trace`. Transported `given`
values remain absent at every level; embedded plan constants remain visible.
Python forwards Rust TRACE at numeric logging level 5; enable level 5 on the
host logger as well when you want statement text there. Private `perf-stages`
Python builds keep subscriber ownership with their stage recorder.

## Wait for queued records

In Python and Node a record can arrive after the operation that emitted it
returns, so wait before reading records. When Python's `type_bridge.debug.flush()`
returns, or Node's `debug.flush()` resolves, every record emitted before the
call has reached the logger or listener, in emission order. That includes every
record of an operation whose result you already hold. With nothing queued, or no
Node listener, the flush returns at once.

With `RUST_LOG=type_bridge=trace` set, this collects the statements of one read:

=== "Python"

    ```python
    import json
    import logging

    from type_bridge import debug

    statements: list[str] = []


    class Statements(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            event = json.loads(record.getMessage())  # name, target, level, fields
            if event["name"] == "type_bridge.io.provider.statement":
                statements.append(event["fields"]["statement"])


    io = logging.getLogger("type_bridge.io")
    io.setLevel(5)  # Rust TRACE
    io.addHandler(Statements(level=5))

    rows = await query.rows(limit=100)
    debug.flush()
    assert statements  # every statement of the read
    ```

=== "TypeScript"

    ```typescript
    import { debug, setDebugListener } from "@type-bridge/node";

    const statements: string[] = [];
    setDebugListener((event) => {
      if (event.name === "type_bridge.io.provider.statement") statements.push(String(event.fields.statement));
    });

    const rows = await query.rows({ limit: 100n });
    await debug.flush(); // every statement of the read
    setDebugListener(null);
    ```

Flush before you assert on or print an operation's records, before you replace
or clear a Node listener, and before a short Node script ends: queued records do
not keep Node running, but a pending flush does. A Node flush waits only for the
current listener's records.

Python's flush blocks and releases the GIL while it waits, so it works the same
in synchronous code and in coroutines; Ctrl-C interrupts the wait. Handlers run
on TypeBridge's logging thread and must not wait on the thread that is flushing,
for example with `asyncio.run_coroutine_threadsafe(...).result()` onto a loop
blocked in `flush()`. The flush raises `RuntimeError` when called from a handler
that is receiving a TypeBridge record, because that wait could never finish. It
cannot recover records that a full queue dropped, and under sustained overload
it can wait a long time for room in that queue. A forked child starts its own
logging thread; records still queued in the parent at the fork stay there. Node's
flush is asynchronous only: listeners run when the event loop turns.

Rust and C have no flush. A Rust subscriber's layers and a C database callback
run before the call that emitted the record returns.

## Follow an execution

| Name | Useful metadata |
| --- | --- |
| `type_bridge.plan.build` | Origin (`builder`), plan-shape fingerprint, stage count, write flag |
| `type_bridge.plan.lower` | Plan-shape fingerprint, stage count, write flag |
| `type_bridge.plan.program` | The whole call's program explanation (TRACE), or its refusal code |
| `type_bridge.plan.execute` | Transport (`direct`, `borrowed`, `proxy_server`) of one typed-query execution |
| `type_bridge.plan.phase` | Phase name, offset from the anchor, statement index, failing phase |
| `type_bridge.plan.stage` | Plan-shape fingerprint and execution context |
| `type_bridge.plan.commit` | Plan count, outcome, duration; proxy request nonce |
| `type_bridge.plan.answer` | Plan-shape fingerprint, item and byte metering, outcome |
| `type_bridge.plan.hydrate` | Concrete type label, generated model name, counts, refusal code |
| `type_bridge.io.request` | Bytes in, decode outcome, nonce, kind, plan count, remaining deadline |
| `type_bridge.io.provider` | Statement index, write flag, bytes sent, items and bytes received, duration |
| `type_bridge.io.provider.statement` | Canonical statement text (TRACE), emitted before each send |
| `type_bridge.io.reply` | Bytes out, outcome, signing key identity, duration |

Use the plan-shape fingerprint to connect construction, staging and answer events.
On the server, the nonce identifies the enclosing staged stack; child
plan/provider events carry its context. Request payload digests are not logged.
A commit can contain several plans, so its plan count is separate from each
plan's stage count.

Proxy answer events report canonical `wire_bytes`; provider answer events
report semantic `bytes` from their per-item meter. These measure different
representations.

Hydration logs schema labels and generated model names, not attributes or object
contents. Refusal logs carry stable codes. Provider profiling is separate from
this surface: explain does not execute a query or return a TypeDB optimizer
cost estimate.
