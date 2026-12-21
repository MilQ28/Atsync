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

The workspace supports bounded `prime-count` and `sum-squares` operations using
up to eight fixed, restricted-scope ADB shell workers; each receives its own
numeric range over standard input. Every device must be present in ADB's
authorized `device` state. Discovery sends a fixed worker handshake that
reports protocol version, supported operations, and Android ABI. The handshake
also checks each advertised operation against a known result. Only protocol
`1.0` workers that advertise and pass the probe for a requested operation are
offered for that distributed task. Task execution revalidates each selected
device against ADB before benchmarking and launching its range. Compatibility
is capability-based, not model- or serial-based.

Both distributed operations are bounded to inputs from 100 through 100,000.
These are fixed numeric workloads, not a general-purpose task or shell protocol.

Each worker is ephemeral; it is not installed on Android and does not provide
generic shell access. Ranges are bounded, each process has a 30-second deadline,
and results are aggregated and checked against a local reference. Total
wall-time includes discovery checks, worker benchmarks, and validation; ADB
startup and transport overhead can make a distributed run slower than
controller-only execution. Existing generated 1.0.0 installers still contain
the older single-worker prime-count implementation, and multi-device hardware
validation is pending.

## USB companion API

The 1.1.0 Android debug companion uses a separate versioned HTTP API over the
USB ADB reverse route. The desktop service binds only to `127.0.0.1:39541`;
the route is not an end-to-end encrypted network protocol.

- `POST /v1/pair` accepts an eight-digit one-time code and returns a random
  bearer session token.
- `GET /v1/status` returns the controller name, protocol version, online
  status, and maximum session lifetime; it requires the bearer token.
- `POST /v1/revoke` invalidates the active session and requires the bearer
  token.

Codes expire after five minutes and are invalidated after five failed
attempts. Sessions are held in memory and expire after at most eight hours;
restarting the controller invalidates them. This API exposes no task controls,
terminal, arbitrary command execution, screen capture, or remote input.

## Planned additions

Future protocol revisions must define:

- OS-protected persistent identity and session secrets
- Encrypted transport if the route extends beyond the local USB tunnel
- Persistent worker sessions and resource telemetry
- Task acknowledgement
- Heartbeat timeout and disconnect state
- Task cancellation and result validation
