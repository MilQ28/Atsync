---
name: tauri-data-storage
description: Design and implement persistence and external API integration for Tauri v2 applications using Rust-owned files, preferences, SQLite or another database, OS secret storage, HTTP clients, typed commands, TanStack Query, caching, offline behavior, and migrations. Use when storing application data, adding settings, choosing a database, integrating a remote service, handling credentials, or designing cache and synchronization behavior.
---

# Tauri Data and Storage

Keep durable and trusted data behind Rust. Expose narrow typed operations to the
frontend and use Query for asynchronous snapshots.

## Classify Data First

For each value identify:

- authority: Rust, remote service, or frontend;
- lifetime: component, window, session, or durable;
- sensitivity: public, private, credential, or secret;
- access shape: key/value, document, relational, stream, or blob;
- consistency and recovery requirements;
- expected size and write frequency.

Choose storage from these requirements, not convenience.

## Select Persistence

- Use local React state or Zustand only for transient UI state.
- Use a Rust-owned settings file for small durable preferences.
- Use atomic replace for important file writes.
- Use SQLite or another database for relational queries, migrations,
  transactions, indexing, or larger collections.
- Use OS credential storage for tokens and keys.
- Use TanStack Query as frontend cache, not as durable authority.

Validate identifiers, filenames, paths, payload sizes, and serialized versions
in Rust. Keep migrations ordered, transactional where possible, and tested from
every supported old version.

## Integrate External APIs

Prefer Rust HTTP when requests use secrets, need shared policy, require native
TLS/proxy behavior, must work independently of a webview, or need controlled
offline persistence. Frontend fetch may be suitable for public, low-risk APIs
when CSP and CORS permit it.

Reuse one configured HTTP client. Define timeouts, cancellation, bounded retry,
backoff, pagination, rate-limit handling, and safe logging. Never retry
non-idempotent writes without an idempotency strategy.

## Expose Data to React

Use one typed handler per operation. Include every result-changing input in
Query keys. Invalidate or update affected cache entries after mutations. Use
events for backend-initiated changes and reconcile them into Query rather than
copying snapshots into another store.

## Read References Selectively

- [Data persistence](references/data-persistence.md): storage selection, app
  data directories, atomic files, preferences, recovery, SQLite, and migration
  patterns.
- [External APIs](references/external-apis.md): Rust versus frontend HTTP,
  authentication, Query integration, errors, caching, and offline behavior.

References contain concrete crates, paths, and generated-binding examples.
Use the repository's existing database, HTTP, contract-generation, secret-store,
and Query choices unless migration is part of the task.

## Verify

Test corruption and partial writes, migration from old data, concurrent access,
permission denial, missing credentials, timeout, cancellation, offline startup,
duplicate submission, retry safety, redacted logs, and cache invalidation.
