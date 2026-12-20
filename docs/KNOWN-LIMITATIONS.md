# Known Limitations

## Supported 1.0.0 matrix

- Controller: Windows x64 only.
- Workers: Android devices listed and authorized by ADB that pass the runtime
  shell-worker capability probe.
- Connections: USB ADB; already-connected ADB-over-network devices are
  discoverable, but have not been independently validated across vendors.
- Workloads: bounded prime counting (100 through 100,000) distributed between
  the controller and one selected Android worker. Fibonacci remains local.
- Installers: Windows NSIS and MSI packages are unsigned. No updater is
  configured.

The app does not currently support iOS, MTP-only devices, arbitrary USB
peripherals, non-Android workers, or non-Windows controller installers. Device
models and serials are displayed but are not used to determine worker
compatibility; each authorized Android device must pass the same runtime probe.

## Product behavior

- The Android worker is launched through ADB for each task and is not installed
  as a persistent service.
- ADB startup and transport overhead may make distributed execution slower
  than controller-only execution. In one hardware test at limit 10,000, the
  result was validated as 1,229, with 1,177 from the controller and 52 from
  Android; repeated runs measured 112-131 ms distributed versus a 1 ms local
  baseline. This is an observed sample, not a performance guarantee.
- Scheduling currently uses measured execution rates for this single
  operation; there is no battery-, memory-, CPU-, or thermal-aware scheduling.
- Worker registry and task history are in-memory and reset when the application
  closes.
- There is no task cancellation, retry policy, persistent checkpointing, or
  generic task protocol.
- The app does not provide root access, bootloader unlock, OS flashing, or
  arbitrary shell execution.

## Verification

The first release is built and tested on Windows x64. Unit tests cover parsing,
validation, bounded local compute, and range partitioning. An authorized Android
device was used for a real capability-probe and distributed-task integration
test. Other Android models/vendors and clean-machine installer installation,
upgrade, rollback, and uninstall have not been independently tested. A zero-bug
claim is not made.
