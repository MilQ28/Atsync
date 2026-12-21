# Known Limitations

## Supported 1.0.0 matrix

- Controller: Windows x64 only.
- Workers: Android devices listed and authorized by ADB that pass the runtime
  shell-worker capability probe.
- Connections: USB ADB; already-connected ADB-over-network devices are
  discoverable, but have not been independently validated across vendors.
- Workloads in the current workspace: bounded prime counting and sum of squares
  (100 through 100,000), distributable across the controller and up to eight
  selected Android workers. Fibonacci remains local.
- Installers: Windows NSIS and MSI packages are unsigned. No updater is
  configured.

The app does not currently support iOS, MTP-only devices, arbitrary USB
peripherals, non-Android workers, or non-Windows controller installers. Device
models and serials are displayed but are not used to determine worker
compatibility; each authorized Android device must pass the same runtime probe.

The generated 1.0.0 installers support one Android worker and prime counting
only. The current un-packaged workspace has multi-worker fan-out for up to
eight compatible devices and supports both listed operations, but multi-device
execution has unit-tested partitioning, not a multi-device hardware test. The
workspace performs a protocol `1.0` capability handshake for each operation
and reports Android ABI, but does not yet provide persistent authenticated
worker sessions or protocol negotiation over a network transport.

## Product behavior

- The Android worker is launched through ADB for each task and is not installed
  as a persistent service.
- ADB startup and transport overhead may make distributed execution slower
  than controller-only execution. In one hardware test at limit 10,000, the
  result was validated as 1,229, with 1,177 from the controller and 52 from
  Android; repeated runs measured 112-131 ms distributed versus a 1 ms local
  baseline. This is an observed sample, not a performance guarantee.
- Scheduling currently uses measured execution rates for these fixed
  operations; there is no battery-, memory-, CPU-, or thermal-aware scheduling.
- The workspace can read an on-demand resource snapshot containing battery,
  one-minute Linux load average, available memory, and Android thermal-service
  status when available. It does not poll periodically; load average is not CPU
  utilization, and unavailable device metrics remain unknown.
- Worker registry and task history are in-memory and reset when the application
  closes.
- ADB discovery, device reads, and distributed compute run on Tauri blocking
  workers so their synchronous subprocess/CPU work does not occupy the async
  runtime. Distributed tasks report coarse phase progress and support
  user-requested cancellation. Progress percentages, cancellation for local
  jobs, retries, persistent checkpointing, and general-purpose workload
  partitioning remain unimplemented.
- A 1.1.0 arm64 Android debug companion APK builds and launches on the attached
  phone. It provides only read-only laptop name/status over a USB ADB reverse
  route; the existing 1.0.0 Windows installers do not include the matching
  pairing service. Pairing, status refresh, and revocation were exercised on
  one connected Android phone using the companion UI and the Rust pairing
  service. The desktop pairing panel's full command flow and other Android
  models have not been independently hardware-tested.
- The companion uses HTTP over the ADB USB route, in-memory session tokens,
  and a debug signature. It is not a signed production release and has no
  terminal, arbitrary command execution, task control, screen capture, or
  remote input.
- The app does not provide root access, bootloader unlock, OS flashing, or
  arbitrary shell execution.

## Verification

The first release is built and tested on Windows x64. Unit tests cover parsing,
validation, bounded local compute, and range partitioning. An authorized Android
device was used for a real capability-probe and distributed-task integration
test. Other Android models/vendors and clean-machine installer installation,
upgrade, rollback, and uninstall have not been independently tested. A zero-bug
claim is not made.
