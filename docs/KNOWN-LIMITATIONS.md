# Known Limitations

## Supported workspace matrix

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
- The workspace Monitor view polls an authorized Android phone every 5, 10, or
  30 seconds while that view is open. It reports battery level, temperature,
  health and charging source, system wake state, one-minute Linux load average,
  available memory, and thermal-service status when available. It keeps only
  the last 20 samples in memory; leaving the view pauses polling. Wake state
  does not detect a physically broken display, load average is not CPU
  utilization, and unavailable device metrics remain unknown.
- General Monitor warnings remain advisory and do not stop unrelated compute
  tasks. The optional short CPU loop test enforces its own fixed preflight and
  stop thresholds, but it does not offer configurable limits, persist results,
  measure CPU-die temperature, or provide a calibrated cross-device benchmark.
  Resource readings do not influence task scheduling.
- The current workspace stores discovered device records, worker registrations,
  and task history in a versioned SQLite database in the application data
  directory. Device records retain model/product and first/last-seen timestamps;
  previously detected devices are displayed as offline after disconnecting.
- Task submissions from the current workspace persist inputs, execution mode,
  selected worker IDs, status, result/error, and progress. Progress is reported
  as a percentage for local and distributed tasks. Local cancellation is
  cooperative; distributed cancellation is supported by the existing worker
  lifecycle.
- Failed or cancelled tasks can be manually retried from the Tasks view.
  Retrying creates a new queued history row linked to the original and never
  overwrites it. Tasks still queued or running when ATSYNC opens are marked as
  interrupted failures; they are not automatically rerun. There is no
  checkpoint/resume support, and tasks from older in-memory sessions cannot be
  recovered.
- ADB discovery, device reads, and distributed compute run on Tauri blocking
  workers so their synchronous subprocess/CPU work does not occupy the async
  runtime. Progress is persisted during execution, but SQLite writes are not a
  substitute for computation checkpoints. General-purpose workload
  partitioning remains unimplemented.
- A 1.2.0 arm64 Android debug companion APK builds and launches on the attached
  phone. The published companion flow provides read-only laptop name/status
  over a USB ADB reverse route; workspace changes add fixed-operation compute
  start/cancel controls, but that flow has not been hardware-tested. Pairing,
  status refresh, and revocation were exercised on one connected Android
  phone using the companion UI and Rust pairing service. Existing packaged
  releases do not include the workspace task-control changes.
- Desktop install/update accepts a user-selected APK and checks package ID and
  SHA-256 before sending it through ADB. Android's package manager remains
  authoritative for signatures, version ordering, device compatibility, and
  install permission. Install/update and launch have not been tested on
  physical hardware; the current desktop installer does not bundle an APK.
  Disconnecting or ejecting never uninstalls the companion. Uninstall remains
  a separate action and cannot promise to erase Android/package-manager
  records.
- The workspace Files view supports one regular file per transfer, using ADB
  push/pull within Android shared storage under `/sdcard`. It rejects traversal,
  symlink entries, non-regular files, and paths outside that root; it does not
  expose private app data or a shell. The destination is previewed and must be
  confirmed, including a separate indication when a regular file will be
  replaced. Files are staged and SHA-256 checked before commit.
- File-transfer progress is measured from the staged byte count and the
  transfer is cancellable. ATSYNC permits one active file transfer at a time;
  transfer progress/history is in memory only, with no retry or resume.
  Cancellation attempts to stop the ADB process and remove its temporary file;
  if the phone disconnects, cleanup may fail and the UI reports that failure.
  The phone must provide `find`, `readlink`, `stat`, and `sha256sum` in its ADB
  shell. These commands were available on the one device used for the backend
  smoke test; other Android builds may differ.
- The workspace Screen view starts the separately installed `scrcpy` executable
  for one selected authorized ADB phone and opens scrcpy's own visible window.
  Remote input is available only in that user-started session. ATSYNC does not
  bundle scrcpy; it must be on `PATH`, and ATSYNC may need restarting after
  installation so it receives the updated environment. Backend start/stop was
tested on one authorized phone; the desktop UI and other Android models still
need manual verification. The 1.2.0 installers include this workspace feature.
- The companion uses HTTP over the ADB USB route, in-memory session tokens,
  and a debug signature. It is not a signed production release and has no
  terminal, arbitrary command execution, screen capture, or remote input.
- There is no Wi-Fi remote-monitoring service or third-device viewer yet.
  The USB companion listener remains loopback-only; do not make it reachable
  over Wi-Fi. A separate service needs TLS identity verification, explicit
  viewer pairing/revocation, and a read-only telemetry contract before
  implementation.
- The app does not provide root access, bootloader unlock, or OS flashing.
  User-entered shell commands are only available in the explicit desktop
  Terminal view; the companion and worker APIs do not expose them.
- The desktop Terminal view exposes ADB shell and fastboot commands only to the
  desktop process. It is not exposed through the companion or network API;
  flash, erase, and format fastboot commands require an explicit UI
  confirmation. It does not bypass lock, FRP, account, or thermal protections.

## Verification

The current workspace's SQLite migration, device/task persistence across
database reopen, worker-offline recovery, retry lineage, local cancellation,
and bounded compute are covered by Rust unit tests. The React/TypeScript
production build verifies the task-history and progress UI compiles. The
1.2.0 installers contain these workspace changes. An
authorized Android device was used for a real capability probe and
distributed-task integration test, but local/distributed progress, retry, and
cancellation UI flows have not been manually verified on the attached phone.
File-transfer path validation, listing parsing, overwrite confirmation, local
staged replacement, progress completion, and error handling have Rust unit
coverage. A unique temporary file was pushed to and pulled from one authorized
Android phone with SHA-256 verification; confirmed replacement and cancellation
were also exercised, and the test file was removed. The Files desktop UI has
not yet been manually exercised for drag-and-drop, progress display, or
cancellation. A visible scrcpy process start/stop test passed on one authorized
phone; the Screen UI still needs manual verification.
Other Android models/vendors and clean-machine installer installation, upgrade,
rollback, and uninstall have not been independently tested. A zero-bug claim is
not made.
