---
name: tauri-quality-tooling
description: Establish and improve quality tooling for Tauri v2 Rust and React repositories, including tests, Tauri API mocks, static analysis, ESLint, Prettier, Clippy, rustfmt, ast-grep rules, dead-code and duplication analysis, bundle inspection, logging, CI quality gates, and maintainable developer documentation. Use when adding tests or mocks, fixing or designing CI checks, writing structural lint rules, investigating bundle size, defining logging policy, or documenting project conventions.
---

# Tauri Quality Tooling

Build quality gates around behavioral risk and architectural invariants. Use
the target repository's package manager, test runner, compiler, and CI style.

## Establish a Quality Ladder

Run cheap deterministic checks first:

1. formatting;
2. frontend lint and type checking;
3. Rust format and Clippy;
4. focused unit tests;
5. broader integration tests;
6. structural, dead-code, duplication, and bundle analysis when relevant.

Keep one documented aggregate command for local and CI use. Pin tool versions
when output affects merges.

## Test by Boundary

- Test pure Rust domain behavior without Tauri.
- Test persistence and native adapters with temporary resources or fakes.
- Test command validation and public error mapping separately.
- Mock the typed frontend handler or generated command boundary in UI tests.
- Create provider wrappers for Query, theme, i18n, and scoped stores.
- Reset stores, Query clients, listeners, timers, and mocks between tests.
- Keep real hardware, network, keychain, and webview requirements out of normal
  test suites.

## Encode Architecture Carefully

Use ESLint and Clippy for language semantics. Use ast-grep for structural rules
such as forbidden direct invokes, store subscription patterns, or layer
imports. Every custom rule needs positive and negative fixtures plus a clear
remediation message.

Run expensive tools such as dead-code, duplicate-code, and bundle analyzers on
a schedule or relevant changes when running them on every commit is noisy.

## Optimize with Measurements

Measure frontend assets, Rust binary, installer, startup, and runtime memory
separately. Remove unused plugins and capabilities before adding complex chunk
strategies. For bundled desktop apps, code splitting can still improve parse and
startup cost, but network-oriented chunking assumptions may not apply.

## Log for Operations

Use structured, leveled logs with stable fields. Separate user-facing messages
from diagnostics. Redact secrets and sensitive payloads. Configure production
rotation and retention. Include operation or correlation identifiers across the
React-command-Rust path when debugging requires it.

## Keep Documentation Agent-Usable

Document decisions, constraints, workflows, failure modes, examples, and
verification commands. Avoid inventories that code search can answer. Update
docs in the same change as the pattern they describe.

## Read References Selectively

- [Static analysis](references/static-analysis.md): frontend and Rust checks,
  CI gates, and periodic analyzers.
- [Writing ast-grep rules](references/writing-ast-grep-rules.md): structural
  rule design, fixtures, and debugging.
- [Testing](references/testing.md): frontend mocks, providers, stores, Rust
  tests, and command additions.
- [Bundle optimization](references/bundle-optimization.md): measurement, tree
  shaking, chunks, plugins, capabilities, and binary size.
- [Logging](references/logging.md): Rust and TypeScript levels, outputs, and
  production concerns.
- [Writing docs](references/writing-docs.md): concise developer documentation
  and maintenance.

References include example scripts and tool choices. Detect the repository's
actual commands and dependencies before applying them.

## Verify

Run the changed checks locally, prove custom rules with passing and failing
fixtures, ensure mocks match production contracts, inspect CI path filters, and
report tests not run.
