# ATSYNC Architecture

## Desktop foundation

The current application is a Tauri 2 desktop shell:

- React and TypeScript own the presentation state.
- Tauri commands expose narrow Rust operations.
- Rust is responsible for local process and Android Debug Bridge integration.
- ADB output is parsed and serialized into explicit controller and device states.

## Ownership

Rust owns authoritative controller and device snapshots. React owns
presentation state and command loading/error states. Backend data is not
copied into a separate global frontend store.

## USB boundary

ADB remains a local trust boundary:

- The Rust application runs `adb devices -l`.
- It reports all ADB entries and marks only the `device` state as authorized.
- Every authorized device is probed with the fixed bounded worker before it is
  offered for compute; unsupported devices remain visible but not selectable.
- Device identifiers and optional model/product fields are returned to the UI.
- The application does not execute arbitrary shell commands.
- USB authorization is controlled by Android and requires user approval.
- ADB-over-network devices can be used if ADB already lists and authorizes them;
  MTP-only and non-Android devices are outside the 1.0 support boundary.

## Distributed compute slice

The currently distributed operation is prime counting over a bounded range.
Rust measures controller and one selected compatible Android worker, assigns
non-overlapping subranges, then executes them concurrently. The Android worker
is a fixed program sent to the already-authorized ADB shell over standard input;
only validated numeric arguments are passed. Its output is parsed as an integer
and the merged result is compared with a local reference computation.

The operation is intentionally honest about overhead: each worker request
starts an ADB process and Android shell/awk, so small jobs can be substantially
slower than running on the controller alone. Task output reports both device
contributions and the measured local-only baseline.

## Current limitations

The following capabilities are not included in 1.0.0:

- Persistent authenticated worker sessions and heartbeats
- CPU, memory, and thermal resource telemetry
- General-purpose task queues and workload partitioning
- Python or native persistent worker runtime
- Cancellation, retry, and recovery
- Mobile packaging or non-Windows controller installers
