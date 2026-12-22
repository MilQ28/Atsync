# ATSYNC Architecture

## Desktop foundation

The current application is a Tauri 2 desktop shell:

- React and TypeScript own the presentation state.
- Tauri commands expose narrow Rust operations.
- Rust is responsible for local process and Android Debug Bridge integration.
- ADB output is parsed and serialized into explicit controller and device states.
- ADB discovery, device reads, and distributed compute run on Tauri blocking
  workers so subprocess waits and CPU work do not occupy the async runtime.
  Distributed compute reports device-check, benchmark,
  partition, execution, validation, completion, cancellation, and failure
  phases over a task-scoped Tauri event listener; it supports cooperative
  cancellation. Progress percentages and local/persistent task controls are
  not implemented yet.

## Ownership

Rust owns authoritative controller and device snapshots. React owns
presentation state and command loading/error states. Backend data is not
copied into a separate global frontend store.

## USB boundary

ADB remains a local trust boundary:

- The Rust application runs `adb devices -l`.
- It reports all ADB entries and marks only the `device` state as authorized.
- Every authorized device performs a versioned capability handshake with the
  fixed bounded worker before it is offered for compute; unsupported devices
  remain visible with the reported protocol and operation support.
- The handshake verifies protocol version, advertised operations, Android ABI,
  and a known result for each advertised operation. It does not depend on device
  model or serial.
- Device identifiers and optional model/product fields are returned to the UI.
- Distributed worker execution uses only the fixed, validated worker program;
  user-entered ADB shell and fastboot commands are available only in the
  explicit desktop Terminal view and never through the companion or network.
- USB authorization is controlled by Android and requires user approval.
- ADB-over-network devices can be used if ADB already lists and authorizes them;
  MTP-only and non-Android devices are outside the 1.0 support boundary.
- Android snapshots report battery level/temperature/health/charging source,
  system wake state, one-minute Linux load average, available memory, and
  thermal-service status where exposed. The Monitor view polls at a
  user-selected 5/10/30-second interval only while open, keeps up to 20
  in-memory readings, and raises local warnings for elevated battery
  temperature, Android thermal severity, low battery, or low available memory.
  Missing metrics remain unknown; wake state is not a physical-screen
  diagnostic, load average is not CPU utilization, and telemetry does not
  currently drive task scheduling. The Monitor also exposes an explicitly
  confirmed, cancellable 5/10/15-second CPU loop pinned to one online core.
  It requires safe battery/thermal/memory readings, uses Android `timeout` as
  a remote hard bound, and stops if safety telemetry becomes unsafe or
  unavailable. It reports measured core frequency, battery temperature, and
  loop throughput when available; the latter is not a calibrated benchmark.

## Distributed compute slice

The current workspace distributes bounded prime-count and sum-of-squares
operations. Rust measures the controller and up to eight selected compatible
Android workers, assigns every participant a non-overlapping subrange, then
executes the ranges concurrently. Each Android worker is a fixed program sent
to its already-authorized ADB shell over standard input; only validated
operation names and numeric arguments are passed for task execution. Worker
output is parsed, summed, and compared with a local reference computation. The
generated 1.0.0 installers still contain the older single-worker prime-count
implementation.

The operation is intentionally honest about overhead: each worker request
starts an ADB process and Android shell/awk, so small jobs can be substantially
slower than running on the controller alone. Task output reports both device
contributions and the measured local-only baseline.

## Phone companion and remote control

The workspace includes an Android 1.2.0 debug companion and a limited USB
pairing service in the desktop controller. The user explicitly starts pairing
for an ADB-authorized phone and enters a short-lived, one-time code in the
companion. The desktop service binds only to `127.0.0.1`; `adb reverse` maps
the connected phone's loopback port to that service. The service provides
controller status and authenticated controls for the fixed distributed
prime-count and sum-of-squares operations (limits 100 through 100,000). A
request is bound to the paired phone as its only Android worker; the desktop
controller claims it and runs the existing bounded compute path. The companion
can request cancellation and poll task status. Codes, tokens, and pairing
state are held in memory; codes expire after five minutes, lock after five
failed attempts, and sessions expire after at most eight hours.

The USB route uses HTTP over ADB reverse, not end-to-end TLS. The APK is a
debug build and is not a signed production release. The current workspace
pairing flow requires the current desktop build; existing 1.0.0 installers do
not include it. Pairing, status refresh, and revocation have been tested
through the Android UI on one connected phone. The new remote compute-control
flow and desktop pairing panel have not been independently hardware-tested;
other Android models have not been verified.

- The desktop Companion view can inspect a user-selected APK, require the
  expected Android package ID, display its SHA-256, and install/update it to
  the selected ADB-authorized phone after explicit confirmation. The install
  uses Android replace semantics and never uninstalls first to work around
  signing or downgrade rejection; launching is attempted after install.
  Disconnect/eject only ends the USB connection. APK removal is not automated
  and must remain a separate visible action.
- The companion can start and cancel only the two fixed, bounded compute
  operations above. It does not provide a terminal, execute arbitrary
  commands, capture the screen, or send remote input.
- The desktop workspace Screen view starts one user-selected, ADB-authorized
  phone in a separate scrcpy window. Rust owns the scrcpy child process and
  stops it on request or application shutdown; remote input remains available
  only in that visible session. This is separate from the companion API.
- The desktop-only Terminal view sends ADB shell or fastboot commands to one
  selected device. It captures output, reports exit status, and can cancel an
  active process. Destructive fastboot commands require explicit UI
  confirmation and are never exposed by the companion API.
- No unauthenticated remote shell or arbitrary command endpoint is allowed.
  Any future remote terminal must require pairing, an explicit session,
  visible target identity, and auditable user-initiated commands.
- The scrcpy executable is an external dependency, is not bundled, and has
  only been tested on one authorized Android phone. Root, bootloader unlocking,
  and firmware flashing remain separate device-specific workflows.

## Planned Wi-Fi remote monitor

The proposed third-device viewer is a separate, read-only Android Companion
client for task summaries and selected device telemetry on the local network.
It must not widen or reuse the existing USB Companion listener: that service
uses HTTP, binds to loopback, and also exposes fixed compute-control routes.
A future wireless service requires explicit session enablement, a selected
private interface, TLS with viewer-side server identity pinning, and
independently revocable read-only sessions. Active-app and notification access
are deferred pending Android permission and privacy design.

## Current limitations

The following capabilities are not included in 1.0.0:

- Persistent authenticated worker sessions and heartbeats
- CPU utilization and telemetry-aware scheduling; Monitor-view polling exists
  but is not a persistent background monitor
- General-purpose task queues and workload partitioning
- Python or native persistent worker runtime
- Retry and recovery
- Signed production Android packaging or non-Windows controller installers
