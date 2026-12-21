# ATSYNC 1.1.0 Beta

ATSYNC is a Windows desktop controller for coordinating computational workloads across independent devices. The initial target is a Tauri 2 desktop application with a Rust orchestration core and Android devices connected over USB.

ATSYNC coordinates devices through software; it does not combine physical CPU, RAM, or GPU hardware.

## Current prerelease

ATSYNC 1.1.0 Beta provides Windows x64 desktop installers, bounded distributed
prime-count and sum-of-squares tasks across up to eight compatible Android ADB
workers, runtime capability checks, and on-demand device snapshots. Device
compatibility is determined at runtime rather than by model or serial.

This is a prerelease for testing. Windows installers are unsigned, and the
Android companion is debug-signed. The companion flow was previously
smoke-tested on one Android phone; this rebuilt APK was not reinstalled because
no test device was connected during packaging. Broader device and multi-worker
verification is still pending.

The worker requires an authorized Android ADB shell with the `sh` and `awk`
commands. Devices that do not pass the runtime probe remain visible but cannot
be selected for distributed execution. The worker runs on demand; nothing is
installed on Android.

## Android companion 1.1.0

Download the arm64 `app-universal-debug.apk` asset from the prerelease. Local
Android builds produce it at
`src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`.
It pairs over an explicitly authorized USB/ADB connection and provides
read-only laptop name and session status. Pairing requires the 1.1.0 desktop
prerelease, which includes the pairing service. Pairing, status refresh, and
revocation have been exercised on one connected Android phone. This debug APK
is not a signed production release.

The companion does not provide a terminal, arbitrary command execution,
screen capture, remote input, or task control. Pairing uses a short-lived
one-time code, a loopback-only desktop HTTP service routed through `adb
reverse`, and an in-memory session token. See
[docs/KNOWN-LIMITATIONS.md](./docs/KNOWN-LIMITATIONS.md) for what has and has
not been verified.

## Repository layout

- `src/`: React and TypeScript desktop interface
- `src-tauri/`: Tauri configuration and Rust application core
- `.agents/skills/`: project-local engineering skills
- `AGENTS.md`: engineering and repository governance
- `skills-lock.json`: skill installation manifest

The skill manifest currently records source-oriented paths, while project-local
skills are installed under `.agents/skills/<skill-name>/`. `AGENTS.md` and this
README use the actual canonical workspace paths.

## Prerequisites

- Windows 10 or 11
- Android Debug Bridge (`adb`) available on `PATH`
- Android device with USB debugging enabled and ADB authorization accepted

The controller installer is built for Windows x64. ATSYNC 1.1.0 does not
support iOS, MTP-only devices, arbitrary USB devices, or remote desktop workers.
ADB-over-network devices are discoverable when already connected and authorized
in ADB, but have not been independently validated across Android vendors.

## Try ATSYNC

1. Install `ATSYNC_1.1.0_x64-setup.exe` (NSIS) or
   `ATSYNC_1.1.0_x64_en-US.msi` from the prerelease assets.
2. Ensure `adb` is available on `PATH`, connect an Android device, enable USB
   debugging, and accept its authorization prompt.
3. Open ATSYNC and choose **Scan devices**. The Devices view reports each
   detected device and whether it passed the worker compatibility probe.
4. Open **Tasks**, select **Controller + Android workers**, choose compatible
   devices, select **Prime count** or **Sum of squares**, and enter a limit
   from 100 to 100,000.
5. Run the task. ATSYNC shows each participant's count and measured time, the
   combined count, and a local-only comparison.

The Windows installers are unsigned. Windows SmartScreen may show a warning;
verify the release source before installing.

## Development

```powershell
npm install
npm run tauri dev
```

Run Rust tests and checks:

```powershell
cd src-tauri
cargo test
cargo check
```

For a desktop production build:

```powershell
npm run tauri build
```

## Current hardware behavior

The controller runs `adb devices -l` and includes unauthorized/offline device
states in discovery. For each authorized device it runs a small capability
probe using the same fixed worker as the task. Distributed prime counting and
sum of squares send that fixed program and validated numeric ranges over ADB;
the app does not expose a generic shell command API.

Distribution does not guarantee a speedup. The current Android worker starts
through ADB for each request, so communication and process startup overhead can
outweigh the compute saved. This release distributes prime counting and sum of
squares, while Fibonacci remains controller-only. The app reports coarse phase
progress and can cancel active distributed tasks, but local-task cancellation
and progress percentages are not implemented. An on-demand device snapshot
reports battery, one-minute Linux load average (not CPU utilization), available
memory, and thermal status when Android exposes those metrics; telemetry-aware
scheduling and periodic monitoring are still future work. Worker persistence,
general-purpose workload partitioning, retries, and cross-platform controllers
also remain future work. ATSYNC does not request root, unlock bootloaders,
flash firmware, or combine physical hardware.

This prerelease can schedule up to eight compatible workers and checks protocol
1.0 worker capabilities rather than relying on a device model; multi-device
hardware verification is still pending.

The 1.1.0 prerelease includes a limited Android companion that exposes only
read-only laptop status after USB pairing. Phone-to-laptop remote desktop,
remote terminal, task control, and persistent secure keys are not implemented.
ATSYNC will not silently install a companion or expose an unauthenticated
arbitrary-command endpoint. See the boundary in
[docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md) and staged work in
[docs/ROADMAP.md](./docs/ROADMAP.md).

See [CHANGELOG.md](./CHANGELOG.md) for release history,
[docs/KNOWN-LIMITATIONS.md](./docs/KNOWN-LIMITATIONS.md) for the verification
matrix and known limits, and [docs/ROADMAP.md](./docs/ROADMAP.md) for the
planned path toward multi-device computing and opt-in Android management.
