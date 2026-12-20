# Commands, Events, Contracts, and Errors

Use this reference for the Rust-TypeScript transport boundary.

## Commands vs Events

Use a command when frontend requests work or a bounded snapshot. Use an event
when Rust initiates a change. Use both for live data: command loads history,
event appends new items.

Do not use events as an unbounded database. Do not poll a command at animation
frequency.

## Frontend Boundary

Prefer one typed handler module between components and Tauri:

```typescript
export const loadItems = (request: LoadItemsRequest) =>
  invokeCommand<LoadItemsResponse>('load_items', { request })
```

Components consume handlers through Query hooks or mutations. Benefits:

- one command name and argument envelope;
- centralized error normalization;
- simple browser mocks;
- less Tauri coupling in UI;
- easier command renames.

Direct plugin APIs may stay direct for trivial platform UI. Wrap them when
validation, error policy, mocking, or multiple implementations matter.

## Command Adapter

Keep command code limited to:

1. deserialize and validate transport input;
2. borrow managed state;
3. call one use case or domain service;
4. map internal errors;
5. return a serializable contract.

Move database algorithms, HTTP retries, hardware sessions, and business policy
below Tauri.

Prefer one request object for commands likely to evolve. Tauri argument keys
must match Rust parameter names.

## Contract Generation

Use the repository's existing generator: ts-rs, Specta, tauri-specta, or
another established tool. Do not switch generators as part of an unrelated
feature.

Generate only boundary data:

- requests and responses;
- event payloads;
- stable error codes;
- discriminated domain states needed by UI.

Keep internal domain and persistence types private when their shape differs.
Align serializer casing and optional/null semantics with generated TypeScript.
Never edit generated output manually.

Avoid `serde_json::Value` or `unknown` at stable boundaries when a concrete
type is available.

## Error Contract

Expose a small, stable error payload:

```text
code: machine-readable recovery category
message: safe fallback text
retryable: whether repeating the operation is safe
```

Keep rich internal error chains in Rust logs. Map them at command boundary.
Never expose credentials, raw SQL, secret values, or unnecessary local paths.

Frontend wrapper should convert Tauri rejections into one Error subclass.
Queries and mutations then use normal thrown-error behavior.

Add a new public error code only when frontend recovery changes. Do not mirror
every internal enum variant.

## Retry and Idempotency

- Reads may retry transient errors with a small bound.
- Writes default to no automatic retry.
- Retriable writes need an idempotency key or server-side duplicate handling.
- Event reconnect needs deduplication and resume semantics when loss matters.

## Events

Use namespaced event names and typed payloads. Listener code must:

- retain and call the unlisten function;
- handle async listener setup racing with unmount;
- bound queues/cache growth;
- deduplicate when delivery can repeat;
- update Query cache or invalidate snapshots;
- avoid storing sensitive payloads in browser logs.

For high-rate streams, consider channels, batching, sampling, or a dedicated
protocol instead of emitting every internal event.

## Mocks

Provide a mock or fake at the handler boundary, not inside components. Keep
real and mock exports type-compatible. Model important states:

- success and empty;
- loading latency when useful;
- recoverable and permanent errors;
- disconnected/native-unavailable mode;
- event subscription and cleanup.

Mocks enable browser-only UI development. They must never silently replace a
failed native backend in production.

## Adding a Boundary Operation

1. Define behavior and owner.
2. Add boundary contracts.
3. Generate TypeScript and inspect serializer output.
4. Implement/test Rust use case.
5. Add thin command and registration.
6. Add handler and mock.
7. Add query or mutation.
8. Map and test failures.
9. Verify capabilities if plugin/frontend authority changed.
