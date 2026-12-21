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
- The application does not execute arbitrary shell commands.
- USB authorization is controlled by Android and requires user approval.
- ADB-over-network devices can be used if ADB already lists and authorizes them;
  MTP-only and non-Android devices are outside the 1.0 support boundary.
- On-demand Android snapshots report battery, one-minute Linux load average,
  available memory, and thermal-service status when exposed. Missing metrics
  remain unknown; load average is not CPU utilization, and these snapshots do
  not currently drive task scheduling.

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

The workspace includes an Android 1.1.0 debug companion and a limited USB
pairing service in the desktop controller. The user explicitly starts pairing
for an ADB-authorized phone and enters a short-lived, one-time code in the
companion. The desktop service binds only to `127.0.0.1`; `adb reverse` maps
the connected phone's loopback port to that service. The service provides
read-only controller name and session status, requires a bearer token after
pairing, and supports revocation. Codes, tokens, and pairing state are held in
memory; codes expire after five minutes, lock after five failed attempts, and
sessions expire after at most eight hours.

The USB route uses HTTP over ADB reverse, not end-to-end TLS. The APK is a
debug build and is not a signed production release. The current workspace
pairing flow requires the current desktop build; existing 1.0.0 installers do
not include it. Pairing, status refresh, and revocation have been tested
through the Android UI on one connected phone. The desktop pairing panel and
other Android models have not been independently hardware-tested.

- Companion installation and launch are user-initiated; ATSYNC does not
  silently install or launch it.
- The current companion does not control tasks, provide a terminal, execute
  arbitrary commands, capture the screen, or send remote input.
- Remote desktop access requires an obvious active-session indicator and
  explicit OS permissions. It must not be hidden or start automatically.
- No unauthenticated remote shell or arbitrary command endpoint is allowed.
  Initial remote actions should be narrowly scoped; any interactive terminal
  must require pairing, an explicit session, visible target identity, and
  auditable user-initiated commands.
- Android input/screen control depends on Android's user-granted accessibility
  and screen-capture permissions; it is not universal. Root, bootloader
  unlocking, and firmware flashing remain separate device-specific workflows.

## Current limitations

The following capabilities are not included in 1.0.0:

- Persistent authenticated worker sessions and heartbeats
- Periodic resource monitoring, CPU utilization, and telemetry-aware scheduling
- General-purpose task queues and workload partitioning
- Python or native persistent worker runtime
- Retry and recovery
- Signed production Android packaging or non-Windows controller installers
