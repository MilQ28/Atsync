# ATSYNC Worker Protocol

## Version

The current registry contract requires protocol version `1.0`.

## Registration

A worker registers with:

- `worker_id`: stable, non-empty worker identifier
- `device_id`: stable, non-empty device identifier
- `protocol_version`: currently `1.0`

Duplicate registration for the same worker ID refreshes its in-memory
registration and heartbeat state.

## Heartbeat

A registered worker must provide its `worker_id` to heartbeat.
Unknown worker IDs are rejected. Heartbeat updates the server-side
`last_seen_at_ms` value.

## Current implementation

The registry is process-local and held by the Tauri Rust runtime. It is not
persisted and it is not exposed by network endpoints yet.

The desktop also supports one actual Android execution path: a fixed,
read-only-in-scope ADB shell worker receives bounded numeric prime-count ranges
over standard input. The device must be present in ADB's authorized `device`
state. The controller checks that the selected serial is in its current authorized
ADB device list, probes each authorized device with the fixed worker, validates
the numeric bounds, enforces a 30-second process deadline, validates worker
output, and compares the merged result with a local reference calculation.
The runtime probe is capability-based, not model- or serial-based. Only devices
that pass it are offered for distributed execution.

This worker is ephemeral; it is not installed on Android and does not provide
generic shell access. ADB process startup and transport overhead are included
in the displayed measurements, and can make a distributed run slower than
controller-only execution.

## Planned additions

Future protocol revisions must define:

- Authentication and session secrets
- Encrypted local or USB transport
- Worker capabilities and resource telemetry
- Task acknowledgement
- Heartbeat timeout and disconnect state
- Task cancellation and result validation
