---
name: tauri-architecture-patterns
description: Design and review architecture, state ownership, Rust module boundaries, typed errors, security boundaries, lifecycle, and multi-window data flow for Tauri v2 applications with React and Rust. Use when planning a new Tauri application or feature, restructuring crates or modules, deciding between TanStack Query, Zustand, Context, local React state, and Rust state, defining error propagation, or reviewing architectural coupling and ownership.
---

# Tauri Architecture Patterns

Design from ownership and runtime boundaries. Inspect the target repository
before recommending structure or dependencies.

## Establish the Baseline

1. Read Rust and frontend manifests, Tauri configuration, capabilities, and
   application setup.
2. Locate commands, events, managed state, background tasks, generated types,
   Query configuration, stores, Context providers, and persistence adapters.
3. Identify which values are authoritative, cached, derived, transient, or
   window-local.
4. Preserve sound repository conventions. Change a pattern only when its
   ownership, security, lifecycle, or testability cost is concrete.

Do not assume a `src-tauri` layout, one Rust crate, `tauri-specta`, Zustand,
TanStack Query, shadcn/ui, or React Compiler is present.

## Assign One Owner

Use this default ownership model:

- Rust owns trusted domain state, native resources, persistence, secrets,
  hardware, networking, and long-running work.
- TanStack Query owns asynchronous snapshots and mutations loaded from Rust or
  remote services.
- Zustand owns cross-component, client-only UI state and imperative UI actions.
- Context owns scoped dependencies and cohesive subtree state.
- Local React state owns presentation state tied to one component lifetime.

Do not duplicate backend snapshots into a frontend store. Feed Rust events into
the Query cache or invalidate affected queries.

## Shape Rust Boundaries

Treat Tauri as adapter and composition root:

```text
React -> typed handler -> invoke/event -> Tauri adapter
      -> use case/domain service -> persistence/native/remote adapter
```

Keep commands limited to transport validation, managed-state access, one use
case call, and public error mapping. Keep domain behavior testable without a
webview.

## Design Failure Behavior

For every operation define:

- stable public error category;
- user recovery action;
- retry and idempotency policy;
- internal diagnostic logging;
- degraded or unavailable behavior;
- rollback or reconciliation when multiple systems change.

Do not leak credentials, SQL, private paths, or vendor diagnostics through
command errors.

## Account for Multiple Windows

Every webview has separate JavaScript memory, Query cache, Context tree, and
store instances. Share canonical state through Rust or durable storage and
broadcast compact events or invalidations. Pass identifiers to new windows,
then load snapshots there.

## Read References Selectively

- Read [architecture guide](references/architecture-guide.md) for mental
  models, system decomposition, security, and feature planning.
- Read [Rust architecture](references/rust-architecture.md) for command modules,
  shared types, validation, platform code, and crate/module growth.
- Read [state management](references/state-management.md) for Query, Zustand,
  Context, local state, selectors, and render behavior.
- Read [error handling](references/error-handling.md) for Rust-TypeScript error
  flow, retries, user feedback, degradation, and rollback.

The references originated from a concrete application guide. Treat exact paths,
package choices, command names, and installed features as examples. Adapt their
principles to evidence found in the target repository.

## Deliver

For design tasks, report ownership, dependency direction, boundary contracts,
failure behavior, security implications, multi-window impact, migration steps,
and verification. For implementation tasks, make the change and run the
repository's native checks.
