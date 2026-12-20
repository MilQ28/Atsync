# Rust, Security, and Windows

Use this reference for native architecture, lifecycle, plugins, capabilities,
multi-window behavior, and testing.

## Rust Boundary

Treat Tauri as adapter and composition root. Reusable domain behavior should
compile and test without Tauri.

Small applications may use modules; large applications may use crates. Enforce
dependency direction, not a fixed folder layout:

```text
Tauri adapter -> use cases/runtime -> domain and ports
              -> database, HTTP, hardware, OS adapters
```

Commands translate transport input/output. They are not services.

## Managed Resources

Initialize long-lived resources once during setup:

- database pools;
- HTTP clients;
- runtime controls and task handles;
- status services;
- hardware/session managers;
- secret-store implementations.

Expose them through managed state. Do not reconnect or reconstruct expensive
resources per command.

Use synchronization by semantics:

- immutable shared service: `Arc<T>`;
- async mutable state: Tokio synchronization;
- short synchronous section: standard mutex;
- lifecycle: cancellation token/control plus retained task handle.

Never hold a synchronous lock across `.await`.

## Background Tasks

Long-running tasks need:

- explicit start and shutdown;
- cancellation propagation;
- bounded channels/queues;
- backoff with jitter for transient failures;
- observable health, metrics, and logs;
- retained handles when join/shutdown matters;
- no dependency on a live webview.

Emit compact UI events at adapter edge. Persist history separately when users
must query it later.

## Security

Frontend is untrusted input even when assets are bundled.

- Validate paths, identifiers, ranges, URLs, and payload sizes in Rust.
- Keep secrets in OS keychain or a Rust-side secret store.
- Prefer narrow domain commands over generic filesystem, SQL, HTTP, or shell
  access.
- Keep remote content outside privileged webviews.
- Avoid returning internal paths, SQL, credentials, or vendor diagnostics.
- Configure CSP and capabilities deliberately.

Type generation prevents accidental shape drift; it does not validate hostile
runtime input.

## Plugins and Capabilities

Before adding a plugin:

1. Check whether Tauri core already provides the feature.
2. Decide whether frontend needs direct access or a narrow Rust wrapper.
3. Verify supported targets and Tauri version.
4. Add only required permissions to specific windows.
5. Plan browser mocks and native tests.

Treat capability changes as security changes. Avoid wildcard windows unless
every present and future matching window should receive that authority.

Remove registration, dependencies, permissions, wrappers, and mocks together
when removing a plugin.

## Multi-Window

Each webview has its own React root and JavaScript memory. Share canonical data
through Rust or durable storage; broadcast compact changes or invalidations.

For each state value, label it:

- application-global and Rust-owned;
- synchronized durable preference;
- intentionally window-local UI.

Each window should create/receive its own QueryClient, Context tree, and scoped
Zustand stores unless a module singleton is intentionally window-local.

When detaching a panel into a new window:

- pass stable identifiers, not large live objects;
- let new window load its snapshot;
- synchronize subsequent changes through events;
- define close/reopen ownership;
- grant only capabilities needed by that window.

## Startup and Shutdown

Keep startup phases explicit:

1. create application directories and logging;
2. open/migrate storage;
3. build managed services;
4. start cancellable runtime tasks;
5. manage state;
6. reveal windows when frontend is ready if avoiding startup flash.

On shutdown, signal tasks before dropping resources. Hardware sessions may need
stable ownership across checks; avoid repeatedly opening/dropping them without
understanding device semantics.

## Testing

Test in descending volume:

1. pure domain/unit tests;
2. repository and adapter tests with temporary resources;
3. runtime tests with fake ports/transports and controlled time;
4. command error-mapping tests;
5. frontend handler/query tests with mocks;
6. small Tauri smoke tests for wiring and capabilities.

Ordinary tests should not require real hardware, external network, production
credentials, OS keychain, or a webview.

Review changes with native format/lint/tests plus frontend type/lint/tests.
