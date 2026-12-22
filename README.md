# ATSYNC 1.2.0

ATSYNC is a Windows desktop controller for coordinating computational workloads across independent devices. The initial target is a Tauri 2 desktop application with a Rust orchestration core and Android devices connected over USB.

ATSYNC coordinates devices through software; it does not combine physical CPU, RAM, or GPU hardware.

## Current release

ATSYNC 1.2.0 provides Windows x64 desktop installers, bounded distributed
prime-count and sum-of-squares tasks across up to eight compatible Android ADB
workers, runtime capability checks, and on-demand device snapshots. Device
compatibility is determined at runtime rather than by model or serial.

This release is intended for controlled testing. Windows installers are unsigned, and the
Android companion is debug-signed. The companion flow was previously
smoke-tested on one Android phone; this rebuilt APK was not reinstalled because
no test device was connected during packaging. Broader device and multi-worker
verification is still pending.

The worker requires an authorized Android ADB shell with the `sh` and `awk`
commands. Devices that do not pass the runtime probe remain visible but cannot
be selected for distributed execution. The worker runs on demand; nothing is
installed on Android.

## Android companion 1.2.0

Download the arm64 `app-universal-debug.apk` asset from the release. Local
Android builds produce it at
`src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`.
It pairs over an explicitly authorized USB/ADB connection and provides laptop
status. The companion includes remote task controls for the supported operations.
The current workspace adds controls for the built-in distributed prime-count
and sum-of-squares tasks (limits 100–100,000), including cancellation. A fresh
Android build and matching desktop controller are required to use them; the
flow has not yet been verified on physical hardware. This debug APK is not a
signed production release.

The desktop Companion view can inspect a user-selected APK, verify that its
manifest package is `com.atsync.desktop`, show its SHA-256, and install/update
it on a selected authorized ADB phone after confirmation. It then attempts to
open the app. Updates use Android's replace-install behavior, preserving app
data when signatures and version rules permit; ATSYNC will not uninstall an
existing app to bypass a rejection.

The companion does not provide a terminal, arbitrary command execution,
screen capture, or remote input. Pairing uses a short-lived one-time code, a
loopback-only desktop HTTP service routed through `adb reverse`, and an
in-memory session token. See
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

The controller installer is built for Windows x64. ATSYNC 1.2.0 does not
support iOS, MTP-only devices, arbitrary USB devices, or remote desktop workers.
ADB-over-network devices are discoverable when already connected and authorized
in ADB, but have not been independently validated across Android vendors.

## Try ATSYNC

1. Install `ATSYNC_1.2.0_x64-setup.exe` (NSIS) or
   `ATSYNC_1.2.0_x64_en-US.msi` from the release assets.
2. Ensure `adb` is available on `PATH`, connect an Android device, enable USB
   debugging, and accept its authorization prompt.
3. Open ATSYNC and choose **Scan devices**. The Devices view reports each
   detected device and whether it passed the worker compatibility probe.
4. Open **Tasks**, select **Controller + Android workers**, choose compatible
   devices, select **Prime count** or **Sum of squares**, and enter a limit
   from 100 to 100,000.
5. Run the task. ATSYNC shows each participant's count and measured time, the
   combined count, and a local-only comparison.
6. For local lifecycle checks, choose **Controller only** and run a larger
   prime-count task. Observe its percentage, cancel it, and use **Retry** in
   task history. Close and reopen ATSYNC to confirm the task history remains;
   disconnecting a previously scanned phone and scanning again should show it
   as offline with its last-seen time.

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
sum of squares send that fixed program and validated numeric ranges over ADB.
The workspace has a separate, desktop-only Terminal view for commands entered
directly by the user; the companion and distributed worker API do not expose
arbitrary command execution.

Distribution does not guarantee a speedup. The current Android worker starts
through ADB for each request, so communication and process startup overhead can
outweigh the compute saved. This release distributes prime counting and sum of
squares, while Fibonacci remains controller-only. The app reports coarse phase
and percentage progress and can cancel active local and distributed tasks.
Discovered device records and submitted task history persist in SQLite under
the application data directory. On restart, unfinished tasks are marked
interrupted/failed and are never automatically rerun; retry is a manual action
that creates a separate history row. Task history is not checkpointed, and
local task cancellation is cooperative. The workspace Monitor view polls an
authorized phone every 5, 10, or 30 seconds while open, displaying battery
level/temperature/health/charging source, Android system wake state,
one-minute Linux load average (not CPU utilization), available memory, and
thermal status where available. It keeps the latest 20 readings in memory and
shows advisory health warnings; it does not yet control task scheduling or run
a CPU stress test. General-purpose
workload partitioning and cross-platform controllers also remain future work.
ATSYNC does not request root, unlock bootloaders, flash firmware, or combine
physical hardware.

This prerelease can schedule up to eight compatible workers and checks protocol
1.0 worker capabilities rather than relying on a device model; multi-device
hardware verification is still pending.

The current workspace persists discovered device records, worker registrations,
and task history in a local SQLite database. Local and distributed tasks show
percentage progress; local tasks can be cancelled, and failed/cancelled tasks
can be manually retried as a new history entry. These features are included in
the 1.2.0 build.

The workspace also adds a **Files** view for single-file ADB push/pull under
Android shared storage (`/sdcard`), with drag-and-drop, a source/destination
preview, overwrite confirmation, SHA-256 verification, byte progress, and
cancellation. One backend round trip has been tested on an authorized phone;
the desktop UI still needs the manual checks in `BACKLOG.md`.

The workspace **Screen** view can start and stop a visible scrcpy session for
one selected authorized phone. It opens scrcpy's separate window with remote
input; the official scrcpy executable must be installed and available on
`PATH`. The session lifecycle was tested on one phone, but the desktop UI still
needs manual verification.

The workspace also adds a desktop-only **Terminal** view for read and write
ADB shell commands and fastboot commands scoped to the selected device.
Command output and cancellation are available in the desktop UI. Flash, erase,
and format fastboot commands require separate confirmation; this view does not
bypass Android locks, FRP, accounts, or thermal protections.

The 1.2.0 companion includes paired, fixed-operation compute task controls;
physical-device verification is still required before claiming hardware
coverage.
The companion API does not provide phone-to-laptop remote desktop, a remote
terminal, or persistent secure keys. ATSYNC will not silently install a
companion or expose an unauthenticated arbitrary-command endpoint. See the
boundary in
[docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md) and staged work in
[docs/ROADMAP.md](./docs/ROADMAP.md).

See [CHANGELOG.md](./CHANGELOG.md) for release history,
[docs/KNOWN-LIMITATIONS.md](./docs/KNOWN-LIMITATIONS.md) for the verification
matrix and known limits, and [docs/ROADMAP.md](./docs/ROADMAP.md) for the
planned path toward multi-device computing and opt-in Android management.
