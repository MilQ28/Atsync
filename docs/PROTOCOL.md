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

The Android debug companion uses a separate versioned HTTP API over the USB
ADB reverse route. The desktop service binds only to `127.0.0.1:39541`; the
route is not an end-to-end encrypted network protocol.

- `POST /v1/pair` accepts an eight-digit one-time code and returns a random
  bearer session token.
- `GET /v1/status` returns the controller name, protocol version, online
  status, and maximum session lifetime; it requires the bearer token.
- `POST /v1/compute` queues one fixed `prime-count` or `sum-squares` task with
  a numeric limit from 100 through 100,000; the paired phone is selected as the
  sole Android worker. It requires the bearer token and rejects a second active
  companion task.
- `GET /v1/compute` returns the latest companion task snapshot and requires the
  bearer token.
- `POST /v1/compute/cancel` requests cancellation for the supplied
  `request_id`; it requires the bearer token.
- `POST /v1/revoke` invalidates the active session and requires the bearer
  token.

Codes expire after five minutes and are invalidated after five failed
attempts. Sessions are held in memory and expire after at most eight hours;
restarting the controller invalidates them. The desktop webview claims queued
requests and reports state transitions; task validation and execution still
use the existing controller compute path. Requests cannot select arbitrary
commands or workers. The API exposes no terminal, arbitrary command
execution, screen capture, or remote input. The desktop workspace has a
separate local Screen view using scrcpy; it is not exposed through this
companion API. The task-control flow has not yet been verified on physical
hardware.

The desktop's local install/update action is separate from this HTTP API. The
user selects an APK in the desktop file picker; Rust checks the manifest
package ID and SHA-256, then calls ADB's replace-install operation for the
selected authorized device. Android verifies signature and downgrade rules.
The existing app is never automatically uninstalled after a failed update,
and disconnect/eject does not remove it. The desktop bundle does not yet
include a companion APK.

## Wi-Fi remote monitor (planned; not implemented)

The first wireless viewer is scoped to a third ATSYNC Android companion on the
same local network. It will be read-only and report controller task state plus
selected device health snapshots (battery, memory, CPU/load, thermal, and
connection state). Foreground-app information and notification data are out
of scope for this first protocol revision.

Do not expose the existing USB `/v1` service to Wi-Fi: it binds to loopback,
uses HTTP, has broad CORS headers, and includes compute-control routes. A
wireless monitor must use a separate listener and a versioned, read-only API.
It must be disabled until the desktop user explicitly enables a pairing
session, bind only to a selected private-network interface, require
per-viewer authorization, and use TLS with a server identity pinned by the
viewer. Do not rely on a LAN being trusted or transmit bearer tokens over
plain HTTP.

For the MVP, use the existing ATSYNC Android companion as the viewer, not a
browser. The controller creates a fresh, in-memory TLS identity for each
monitoring session and shows its SHA-256 certificate fingerprint beside the
pairing code. The viewer first connects without sending credentials, displays
the observed fingerprint, and requires the user to compare and confirm it
against the controller before pinning it in memory. Only after that explicit
confirmation may it submit the one-time pairing code over the verified TLS
connection. Restarting either app or the controller session clears the
viewer-side pin/session and requires pairing again; no long-lived private key
or token is persisted for this first iteration.

The proposed snapshot API is a bounded `GET /v2/monitor/snapshot` response
with only selected device identifiers, task summaries, and supported resource
metrics. The client polls at a controlled interval; the server does not stream
unbounded data or accept shell, task-execution, screen-capture, or device
control requests. Pairing codes are short-lived and single-use; each viewer
gets a separately revocable, expiring read-only session.

The interface must be selected explicitly from private-network interfaces;
the service must not bind to all interfaces by default. Keep the MVP
single-network and manually addressed rather than adding discovery. The
Android viewer requests snapshots at a bounded interval and the server applies
per-session rate limits. Tests must cover unauthorized, expired, revoked,
malformed, and cross-network requests. Notification and active-app access
require a separate privacy review and explicit Android permissions.

## Planned additions

Future protocol revisions must define:

- OS-protected persistent identity and session secrets
- Encrypted transport if the route extends beyond the local USB tunnel
- Persistent worker sessions and resource telemetry
- Task acknowledgement
- Heartbeat timeout and disconnect state
- Task cancellation and result validation
