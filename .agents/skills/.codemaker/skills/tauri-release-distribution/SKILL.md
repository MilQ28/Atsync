---
name: tauri-release-distribution
description: Design, implement, and review secure release and distribution workflows for Tauri v2 applications, including version synchronization, GitHub Actions, code signing, updater signing, release channels, cross-platform artifacts, update checks, rollback planning, and secret handling. Use when preparing Tauri releases, configuring auto-update, adding signing credentials, building installers for macOS, Windows, or Linux, or troubleshooting release artifacts and CI.
---

# Tauri Release and Distribution

Treat release automation and signing as security-sensitive production code.
Inspect existing Tauri config, manifests, CI, updater configuration, branch
policy, artifact naming, and target platforms before editing.

## Define Release Invariants

- One release version is synchronized across frontend, Rust, and Tauri
  manifests.
- Every supported target produces an expected, identifiable artifact.
- Signing keys remain outside source control and logs.
- Updater metadata and signatures match uploaded artifacts.
- A failed platform build cannot silently produce a partial public release.
- Release reruns are idempotent or explicitly guarded.

## Separate Signing Concerns

Distinguish platform code signing/notarization from Tauri updater signing. Store
private material in protected CI secrets, minimize access, and document recovery
and rotation. Never print keys, certificates, passwords, or decoded secret
contents.

## Build the Pipeline

1. Validate version and changelog policy.
2. Run normal frontend and Rust quality gates.
3. Build in an explicit platform matrix.
4. Sign and notarize where required.
5. verify artifact names, hashes, signatures, and updater metadata.
6. Publish atomically or keep the release in draft until all jobs pass.
7. Smoke-test installation and update from the previous supported version.

Use least-privilege GitHub permissions and pin third-party Actions to trusted
versions or commit SHAs according to repository policy.

## Design Update UX

Define automatic versus manual checks, channel selection, download progress,
restart behavior, offline behavior, signature failure, skipped versions, and
rollback support. Never apply an unverified update.

## Read Reference

Read [releases](references/releases.md) for signing setup, versioning, GitHub
workflow shape, updater behavior, artifacts, security, and troubleshooting.

The reference is a concrete example. Replace repository names, paths, target
matrix, package manager commands, signing providers, and release policy with
the target project's verified values.

## Verify

Validate workflow syntax, permissions, secret names, platform matrix,
version consistency, updater endpoint, signature generation, draft behavior,
and installation/update smoke tests. Clearly identify steps requiring protected
CI secrets or real signing infrastructure.
