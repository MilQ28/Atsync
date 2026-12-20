---
name: tauri-react-architecture
description: Design, implement, and review architecture for Tauri v2 applications with React/TypeScript frontends and Rust backends. Use when adding Tauri commands, events, plugins, capabilities, windows, background tasks, or Rust-TypeScript contracts; choosing between TanStack Query, Zustand, Context, and local React state; handling native errors and persistence; planning multi-window synchronization; or reviewing a Tauri feature for security, ownership, and testability.
---

# Tauri React Architecture

Build Tauri features around explicit ownership and narrow boundaries. Adapt to
the repository's structure and libraries; do not impose directory names.

This is the broad collection entry point. When installed, prefer a focused
sibling skill for concentrated work:

- `$tauri-architecture-patterns` for ownership, Rust structure, state, and
  errors;
- `$tauri-core-systems` for commands, actions, menus, shortcuts, plugins,
  events, and windows;
- `$tauri-ui-ux` for components, styling, i18n, notifications, and platform UX;
- `$tauri-data-storage` for files, databases, secrets, HTTP, caching, and
  offline behavior;
- `$tauri-quality-tooling` for tests, static analysis, CI, bundles, logging,
  and developer docs;
- `$tauri-release-distribution` for signing, installers, updater, and releases.

Do not require sibling skills to be installed. Continue with this skill's
general workflow when they are unavailable or the task spans several areas.

## Start With Evidence

Inspect before proposing changes:

1. Read Rust and frontend manifests.
2. Find Tauri config, capabilities, builder setup, managed state, commands, and
   event emitters.
3. Find frontend command wrappers, generated contracts, query client,
   providers, stores, and mocks.
4. Identify existing error, logging, test, and contract-generation patterns.
5. Preserve established patterns unless they violate ownership, security, or
   correctness.

Do not assume `src-tauri`, a monolithic Rust crate, `tauri-specta`, or any
state library exists.

## Establish Ownership

Assign one authoritative owner to every value:

- Rust: trusted domain state, persistence, hardware, networking, secrets, and
  long-running work.
- TanStack Query: asynchronous snapshots obtained from Rust or remote APIs.
- Zustand: global client-owned UI state and imperative UI actions.
- Context: scoped dependencies, provider instances, and cohesive subtree state.
- Local React state: presentation state tied to one component lifetime.

Read [state ownership](references/state-ownership.md) whenever a task adds,
moves, persists, or synchronizes state.

## Keep Boundary Thin

Use this default flow:

```text
React component
  -> query or mutation hook
  -> typed frontend handler
  -> Tauri invoke
  -> thin command adapter
  -> Rust use case/domain service
  -> database, hardware, OS, or remote API
```

Use commands for requests and bounded snapshots. Use events for Rust-initiated
changes. Feed event payloads into Query cache or invalidate queries instead of
creating another backend-state store.

Read [commands and contracts](references/commands-and-contracts.md) when adding
or reviewing commands, events, contracts, mocks, or error handling.

## Keep Rust Independent

Treat Tauri as an adapter and composition root:

- initialize long-lived resources once;
- expose them through managed state;
- keep commands limited to validation, service calls, and error mapping;
- place reusable business logic below the Tauri layer;
- keep background loops cancellable, bounded, observable, and testable without
  a webview;
- expose narrow domain operations instead of generic filesystem, SQL, HTTP, or
  shell access.

Read [Rust, security, and windows](references/rust-security-and-windows.md) for
Rust boundaries, capabilities, plugins, startup, multi-window, and testing.

## Implement a Feature

1. State user-visible behavior and failure/recovery behavior.
2. Choose canonical owner for data and lifecycle.
3. Implement and test domain behavior before transport wiring.
4. Define shared request, response, event, and error contracts only for values
   crossing the boundary.
5. Add a narrow command or event adapter.
6. Add a typed frontend handler and matching mock or fake.
7. Use Query for backend reads/writes; use Zustand, Context, or local state only
   for client-owned concerns.
8. Add least-privilege capabilities if frontend/plugin access changes.
9. Verify cleanup, cancellation, idempotency, retries, and multi-window impact.
10. Run repository-native format, lint, type, Rust, and test commands.

## Review a Feature

Report findings by severity. Check:

- duplicate or ambiguous state ownership;
- business logic inside commands or React components;
- direct `invoke` calls scattered through UI;
- backend snapshots copied into Zustand, Context, or local state;
- missing event unsubscription or async setup race;
- unbounded event streams, queues, or cache growth;
- unsafe automatic mutation retries;
- broad plugin capabilities or generic privileged commands;
- secrets or authoritative data in web storage;
- resources created per command instead of application lifetime;
- synchronous locks held across `.await`;
- generated contracts edited manually or drifted from serialization;
- window-local state incorrectly assumed shared across webviews;
- missing mocks and domain-level tests.

## Choose Practical Tradeoffs

- Prefer current repository conventions over theoretical purity.
- Add abstractions only when they clarify ownership, isolate I/O, or enable
  testing.
- Keep small applications simple; boundaries do not require many crates or
  folders.
- Scale tests with risk: domain logic first, adapters second, UI behavior last.
- Explain recommendations as principles and consequences, not mandatory folder
  layouts.

## Output

For architecture questions, provide:

1. ownership decision;
2. boundary and data flow;
3. minimal files or layers affected;
4. failure, security, and multi-window implications;
5. verification plan.

For implementation requests, inspect and edit the project using its existing
patterns. Do not stop at a generic architecture proposal.
