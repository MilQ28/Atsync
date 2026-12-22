# ATSYNC Roadmap

This roadmap separates the **1.0.0 implementation** from the broader product
goal. Priorities are sequenced by dependency; no dates are promised until
hardware, platform, and workload validation is available.

## Product goal

ATSYNC should let a user contribute suitable compute from their controller and
authorized worker devices to workloads that can be safely partitioned, while
also offering carefully gated management of the user's Android devices.
“Universal” means a growing set of explicitly supported device adapters and
workers—not arbitrary USB hardware or every operating system automatically.

The app must report actual per-device contribution, combined result, and
measured speedup/slowdown against a same-workload local baseline. It must not
add unrelated vendor benchmark scores or imply that hardware has been
physically combined. Tasks that cannot benefit after communication overhead
must remain local or be reported as slower.

## Current release - 1.0.0

**Status: built; narrow first-release scope**

- Windows x64 Tauri desktop controller.
- ADB discovery and runtime compatibility probe for authorized Android shell
  workers; compatible devices can be selected individually.
- Local Fibonacci and prime-count tasks.
- One bounded prime-count task split between the controller and one Android
  worker, with result validation and local-only timing comparison.
- Read-only device details and an on-demand battery, Linux load-average,
  available-memory, and thermal-status snapshot where the device exposes them.
- Unsigned Windows MSI and NSIS installers; no updater.

The implementation does not yet satisfy the full product goal. See
`KNOWN-LIMITATIONS.md` for the supported matrix and test evidence.

The generated 1.0.0 installers predate multi-worker fan-out and still support
one selected Android worker. The current workspace has an un-packaged update
that can schedule up to eight compatible Android workers; only single-device
hardware execution has been verified so far.

## Priority 1 - Make the worker foundation device-independent

**Depends on:** 1.0.0 device discovery.

- **Implemented in the workspace:** a fixed Android worker handshake reports
  protocol version, supported operations, and ABI, and validates each
  advertised operation against a known result. Devices are selected by protocol
  and capability, not model or serial. Persistent sessions and worker identity
  remain future work.
- Establish explicit worker pairing, per-worker identity, and a way to revoke
  an authorized worker.
- Make scanning resilient: one offline, unauthorized, or unsupported device
  must not prevent other devices from being discovered or used.
- **Partially implemented in the workspace:** schedule one bounded task across
  the controller and up to eight compatible Android ADB workers; show each
  contribution, range, throughput, and duration. Multi-device hardware
  verification remains outstanding.
- Continue toward persistent workers and report each worker's state,
  capabilities, architecture, and supported operations.
- Add persistent Android worker lifecycle only after validating install,
  foreground execution, battery policy, and OS-version constraints.
- Add desktop workers through separately installed, signed agents for Windows,
  Linux, and macOS; do not treat an ADB endpoint as a generic computer.

**Exit criteria:** device compatibility comes from a worker handshake and
capability probe, not model/serial allowlists; tests cover multiple workers,
disconnects, unsupported versions, and mixed architectures.

## Priority 2 - Build a real workload API, not an arbitrary-code promise

**Depends on:** Priority 1 worker identity, pairing, and protocol.

- Define a workload contract for input validation, serialization, partitioning,
  progress, result aggregation, cancellation, and deterministic validation.
- Keep workload definitions in controller code or signed/explicitly trusted
  packages; workers must not accept arbitrary shell commands from the network.
- **Implemented in the workspace:** bounded prime counting and sum-of-squares
  workloads can be partitioned across the controller and compatible Android
  workers. More workload types and their parallelization limits remain future
  work.
- Keep non-partitionable or transfer-heavy work on the controller when that is
  measurably better.
- Document limits, output shape, and failure semantics for every workload.

**Exit criteria:** both current workloads are verified on real Android
hardware; at least two workers execute each workload together, with boundary
tests proving complete, non-overlapping partitions and correct aggregation.

## Priority 3 - Measure resources and aggregate performance honestly

**Depends on:** stable worker identity and repeatable workloads.

- Collect supported CPU capacity/load, memory availability, battery, thermal
  state, architecture, and transport latency, with platform-specific capability
  reporting and bounded polling.
- **Partially implemented in the workspace:** the Monitor view polls battery
  level/temperature/health/charging source, system wake state, one-minute Linux
  load average, `MemAvailable`, and Android thermal-service status at a
  user-selected 5/10/30-second interval while open. It keeps a short in-memory
  sample history and shows advisory warnings. It does not measure CPU
  utilization, persist samples, or influence scheduling. A bounded single-core
  CPU loop test is available in the Monitor view: it requires explicit
  confirmation and conservative battery/thermal/memory preflight, supports
  5/10/15-second limits and cancellation, and stops on unsafe or unavailable
  telemetry. It reports measured CPU frequency, battery temperature, and loop
  throughput where exposed. Thresholds are fixed; this is not a sustained
  stress test or calibrated benchmark.
- Benchmark the same ATSYNC workload locally and on each worker; expose
  throughput, contribution, transfer/startup overhead, total wall time, and
  local baseline in the UI.
- Report speedup as local-baseline time divided by distributed time, and
  efficiency separately. Keep raw per-worker results visible.
- Never sum incomparable benchmark-app scores. A cross-device aggregate score
  must come from a shared, reproducible ATSYNC benchmark suite.
- Implement Balanced, Performance, and Efficiency scheduling using measured
  capacity, transfer costs, battery, temperature, memory, and user limits.

**Exit criteria:** repeated tests on supported devices show reproducible
metrics, and scheduling avoids a worker when its measured contribution would
increase completion time or breach user-configured resource limits.

## Priority 4 - Reliability, security, and lifecycle

**Depends on:** Priorities 1-3; this hardens the initial pairing into production
session management and protects durable task execution.

- Session renewal, least-privilege permissions, and encrypted network transport
  where applicable.
- Task IDs, acknowledgement, bounded queues, backpressure, progress, and
  explicit worker/task state transitions.
- Cancellation, timeout, retry only for idempotent work, duplicate-execution
  protection, result validation, and recovery after disconnect or app restart.
- **Partially implemented in the workspace:** ADB discovery, device reads, and
  distributed compute are dispatched to Tauri blocking workers; phase-based
  progress is emitted to the active UI. Progress percentages, general task
  cancellation, and durable task recovery remain outstanding.
- **Partially implemented in the workspace:** active distributed tasks can be
  cancelled from the UI; their controller loops check
  cancellation and active ADB worker processes are terminated. This does not
  yet cover local/persistent jobs or shutdown recovery.
- Persist user settings and task history with schema migrations; do not persist
  secrets outside OS-protected storage.
- Separate the user's local device-management actions from distributed worker
  execution. A remote worker API must never become a general shell endpoint.

**Exit criteria:** tests cover worker crash/disconnect, malformed messages,
duplicate results, cancellation races, timeout, restart, and authorization
failure without silently losing or accepting results.

## Priority 5 - Android companion and laptop remote access

**Depends on:** explicit pairing, revocation, secure session transport, and
clear user consent on both devices.

- **Partially implemented in the workspace:** the Android arm64 debug companion
  pairs over USB/ADB using a short-lived code, a random in-memory bearer token,
  and a loopback-only desktop HTTP service. It reports laptop status and can
  request the fixed bounded prime-count and sum-of-squares tasks on the paired
  phone, including cancellation. The remote task-control changes still need
  hardware verification. This is HTTP over the ADB USB route, not end-to-end
  TLS. Pairing, status refresh, and revocation were tested on one physical
  Android phone; the desktop pairing panel and other Android models still
  need verification.
- Build and distribute a signed production companion. USB detection may offer
  installation but must not install or launch it without an explicit user
  action.
- Bind persistent identity to both devices, store long-lived keys only in
  OS-protected storage, and test reconnect, expiry, restart, and revocation.
- Expand task controls only with bounded, versioned operations and explicit
  authorization; do not turn worker APIs into general shell access.
- **Planned, not implemented:** add a distinct read-only Wi-Fi monitor for a
  third ATSYNC Android companion. It should poll a bounded snapshot of selected
  device telemetry and controller task summaries. Keep the existing USB API
  loopback-only; do not expose its compute-control routes over Wi-Fi. The
  service must bind only to a user-selected private interface and require
  TLS identity verification before pairing credentials are sent. The MVP
  design uses an ephemeral in-memory certificate, manual SHA-256 fingerprint
  comparison, and in-memory viewer pins/tokens; restart requires fresh
  pairing. Local-network availability alone is not trust. The endpoint,
  interface-selection UI, rate limits, and authorization tests are not
  implemented yet.
- **Implemented in the workspace:** a user-started desktop Screen view launches
  scrcpy for one selected authorized phone in its own visible window, with
  explicit start/stop and remote input. The external scrcpy dependency and
  desktop UI need broader validation; this is not exposed through the companion
  API.
- Do not expose an unauthenticated remote shell or arbitrary command endpoint.
  The desktop-only local terminal is implemented; any future remote terminal
  requires an authenticated paired session, visible target identity, explicit
  user initiation, and local audit history.
- Respect Android's accessibility and screen-capture consent. Do not promise
  unrestricted phone control; root, unlock, and flashing stay in a distinct,
  device-specific opt-in flow.

**Exit criteria:** fresh pair, reconnect, permission denial, session expiry,
revocation, and app restart are tested; a revoked companion cannot reconnect;
no control operation starts without visible user consent.

## Priority 6 - Android device management (separate, opt-in subsystem)

**Depends on:** robust device identity, official-source verification, and
explicit user-consent flows. This workstream is not required for compute tasks.

1. Improve read-only inventory: model/codename, build fingerprint, Android
   version, ABI, lock/verified-boot state, and clear “unknown” reporting.
2. Provide an owner-operated diagnostic command interface with visible device
   identity and command scope. Keep it local to the controller; do not expose it
   through worker APIs. Start with fixed read-only operations; any advanced
   command mode must be an explicit, informed opt-in.
3. Research OEM-supported bootloader unlock instructions and official firmware
   sources. Do not bypass authorization or use exploits to unlock a device.
4. Add fastboot/firmware actions only with exact model/codename/region and image
   compatibility checks, trusted-source and checksum/signature verification,
   backup and data-wipe warnings, battery/connection preflight, a final
   device-specific confirmation, and documented recovery/rollback steps.
5. Support root only through user-authorized, device-supported methods. Never
   silently gain root, hide bootloader state, or run privileged commands
   without an explicit confirmation.

**Exit criteria:** every write/destructive operation is opt-in, auditable,
preflighted, and tested against its documented device matrix; unsupported or
ambiguous firmware is refused. No operation is advertised as universal.

## Priority 7 - Expand supported devices and ship production releases

**Depends on:** the matching device adapter and worker being implemented and
validated.

- Add supported platforms in explicit increments: Android ADB first, then
  desktop worker agents, then other platforms only where OS APIs permit.
- Define the limits for iOS and restricted devices rather than promising
  unrestricted execution/control.
- Test install, launch, permissions, upgrade, rollback, and uninstall on clean
  supported systems and hardware; maintain a per-model/OS compatibility matrix.
- Produce signed platform installers, release checksums, security policy,
  update verification, and rollback instructions before public distribution.

**Exit criteria:** every advertised platform has a built, signed artifact and
repeatable hardware/packaging verification. Unverified devices stay marked
unsupported.

## Original foundation status

| Area | 1.0.0 state | Next milestone |
|---|---|---|
| Desktop UI and Rust command boundary | Implemented | Release hardening |
| Device discovery | ADB Android only; runtime probe | Multi-adapter support |
| Worker lifecycle | One-shot ADB command; workspace fan-out supports up to 8 | Persistent authenticated workers |
| Resource monitoring | On-demand battery/load-average/memory/thermal snapshot where available | Periodic monitoring, CPU utilization, telemetry-aware scheduling |
| Compute engine | Local tasks + distributed prime count | Workload API and multiple operations |
| Scheduling | Measured range split for one operation | Resource-aware modes and overhead rejection |
| Reliability | Basic bounds and validation | Cancellation, recovery, retries, persistence |
| Phone management | Read-only details/search | Separately gated diagnostics and official device operations |
| Packaging | Unsigned Windows x64 bundles | Signed, tested multi-platform releases |
