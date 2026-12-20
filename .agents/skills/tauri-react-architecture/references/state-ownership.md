# State Ownership

Use this reference when choosing where frontend or native state belongs.

## Decision Matrix

| State kind | Default owner |
| --- | --- |
| Trusted domain state, secrets, hardware, persistence | Rust |
| Async command/API result | TanStack Query |
| Global transient UI state | Zustand |
| Scoped dependency or coordinated subtree state | Context |
| Component presentation | Local React state |

Persistence does not decide the frontend tool. Data persisted by Rust remains
Query data when React reads it.

## TanStack Query

Use for promise-based snapshots and mutations:

- loading, error, and success lifecycle;
- cache, deduplication, polling, and invalidation;
- command and remote API results;
- event-fed snapshots.

Include every result-changing input in the query key. Keep keys in a shared
factory. Invalidate or update affected keys after mutations.

Do not copy Query results into Zustand, Context, or effects. That creates two
caches and unclear invalidation.

For Rust events, update matching active queries with `setQueryData` or
invalidate them. Bound live collections, deduplicate items, unsubscribe on
cleanup, and handle listener registration resolving after unmount.

Avoid automatic retries for non-idempotent mutations. Retry reads only when the
error is transient and the repository's UX supports it.

## Zustand

Use for client-owned state needed across unrelated components:

- dialogs and overlays;
- layout and view modes;
- transient workflows;
- imperative UI actions;
- drag/drop and detached-window presentation.

Subscribe through narrow selectors. Read `getState()` from imperative
callbacks only when no render should track that value.

Use vanilla store instances passed through Context when stores need explicit
scope, independent tests, separate windows, or multiple instances. Avoid a
module singleton by default in those cases.

Persist only low-frequency state that should survive restart. Do not persist
logs, metrics, Query cache, secrets, or hardware state through Zustand.

## Context

Use Context for lifetime and dependency scope:

- QueryClient and service instances;
- theme and localization;
- provider-owned Zustand store instances;
- cohesive controls such as a timeline or editor session.

Context is useful when consumers need the nearest provider. Split high-churn
values or use a selector-based store when broad provider updates rerender
unrelated consumers.

Provider order is part of application architecture. Compose providers in one
place and keep dependencies visible.

## Local React State

Use for values tied to component lifetime: expanded state, draft input,
selection inside one widget, and animation state.

Derive values during render when possible. Effects synchronize external
systems; they should not maintain copies of props, Query data, or store state.

## Multi-Window

Every webview owns separate JavaScript memory, Query cache, Context tree, and
Zustand instances.

Choose one:

- canonical shared state in Rust, broadcast changes/events;
- durable low-frequency state in storage, notify windows to reload;
- intentionally window-local UI state.

Do not claim two windows share state merely because both use the same frontend
store definition. Persistence plugins can synchronize selected values, but do
not provide a transactional shared Query cache.

## Smells

- Same backend response stored in Query and Zustand.
- Context containing unrelated application state.
- Global store for a component-local toggle.
- Rust-authoritative state overwritten optimistically without reconciliation.
- Event listener writing to hidden or inactive caches forever.
- Persisted high-frequency streams.
