# Changelog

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
