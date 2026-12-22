# Changelog

## 1.2.0

### Included

- Persistent device records, worker registrations, and task history in SQLite.
- Local and distributed task progress, cooperative cancellation, and manual
  retry history.
- Android resource monitoring with battery, memory, load, charging, wake, and
  thermal status where the device exposes those metrics.
- Single-file ADB push/pull with overwrite confirmation, progress,
  cancellation, and SHA-256 verification.
- Optional scrcpy screen control for an authorized selected device.
- Desktop-only ADB shell and fastboot terminal with destructive-command
  confirmation.
- Wi-Fi monitor pairing with short-lived codes, hashed session tokens, local
  network restrictions, temporary TLS identity, and rate limiting.
- Fixed-operation companion compute controls for supported prime-count and
  sum-of-squares workloads.

### Verification and limitations

- Frontend production build, Rust formatting, tests, check, and Clippy pass on
  Windows.
- Android-device, scrcpy-window, installer-installation, and multi-device
  verification require connected hardware and are not claimed here.
- Windows installers remain unsigned and the Android companion remains a
  debug-signed APK.

## 1.1.0 Beta

### Included

- Distributed prime counting and sum-of-squares across up to eight compatible
  Android ADB workers, with per-worker result validation and cancellation.
- Runtime worker capability checks and on-demand device resource snapshots.
- Android companion pairing over an explicitly authorized USB/ADB route, with
  read-only laptop status, session refresh, and revocation.

### Distribution and limitations

- Windows x64 MSI and NSIS installers are unsigned; Windows may show a
  SmartScreen warning.
- The Android companion is a debug-signed APK, not a production-signed app.
- Companion behavior was previously smoke-tested on one Android phone; this
  rebuilt APK was not reinstalled because no test device was connected during
  packaging. It provides no terminal, arbitrary command execution, screen
  capture, remote input, or task control.
- Distributed workloads are limited to the supported bounded operations;
  performance depends on transfer and worker startup overhead. Hardware and
  multi-device verification remain limited.

## 1.0.0 - First Windows release

### Included

- Tauri 2 desktop controller for Windows x64.
- ADB discovery for authorized, unauthorized, and offline Android devices.
- Runtime compatibility probing for an authorized Android `sh` + `awk` worker.
- Selection between all currently compatible ADB-connected Android devices.
- Bounded prime counting split between the controller and one selected Android
  device, with parallel execution, contribution reporting, and result validation.
- Local-only Fibonacci and prime-count tasks.
- Read-only Android model, OS, bootloader-state, and battery snapshots.
- Content Security Policy restricted to bundled app assets, Tauri IPC, and the
  local Vite development server.

### Distribution and limitations

- Windows NSIS and MSI bundles are produced unsigned. SmartScreen may show a
  warning; verify the origin before installing.
- Android worker execution requires an authorized ADB shell and the Android
  commands detected by the runtime probe. Unsupported devices remain visible
  but cannot run distributed work.
- The worker is launched per task. Small distributed jobs can be slower than
  controller-only execution.
- Only the bounded prime-count operation is distributed. Persistent workers,
  general-purpose task partitioning, cancellation, retry, durable task history,
  and CPU/memory/thermal scheduling are not included.
- iOS, MTP-only devices, arbitrary USB devices, non-Android workers, and
  non-Windows controller installers are not supported by this release.
