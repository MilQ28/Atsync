# ATSYNC 1.0.0

ATSYNC is a Windows desktop controller for coordinating computational workloads across independent devices. The initial target is a Tauri 2 desktop application with a Rust orchestration core and Android devices connected over USB.

ATSYNC coordinates devices through software; it does not combine physical CPU, RAM, or GPU hardware.

## First release

ATSYNC 1.0.0 provides a Windows x64 desktop controller and a working, bounded
distributed prime-count task. The controller discovers every device listed by
ADB, displays authorization state, and probes each authorized Android device
with a tiny fixed worker job. Compatible devices can be selected individually;
device model or serial is not used to determine compatibility.

The worker requires an authorized Android ADB shell with the `sh` and `awk`
commands. Devices that do not pass the runtime probe remain visible but cannot
be selected for distributed execution. The worker runs on demand; nothing is
installed on Android.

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

The controller installer is built for Windows x64. ATSYNC 1.0.0 does not
support iOS, MTP-only devices, arbitrary USB devices, or remote desktop workers.
ADB-over-network devices are discoverable when already connected and authorized
in ADB, but have not been independently validated across Android vendors.

## Try ATSYNC

1. Install `ATSYNC_1.0.0_x64-setup.exe` (NSIS) or
   `ATSYNC_1.0.0_x64_en-US.msi` from the generated installer artifacts.
2. Ensure `adb` is available on `PATH`, connect an Android device, enable USB
   debugging, and accept its authorization prompt.
3. Open ATSYNC and choose **Scan devices**. The Devices view reports each
   detected device and whether it passed the worker compatibility probe.
4. Open **Tasks**, select **Controller + Android worker**, choose a compatible
   device, select **Prime count**, and enter a limit from 100 to 100,000.
5. Run the task. ATSYNC shows each participant's count and measured time, the
   combined count, and a local-only comparison.

The Windows installers are currently unsigned. Windows SmartScreen may show a
warning; do not bypass it unless the installer came from a trusted ATSYNC
distribution source.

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
probe using the same fixed worker as the task. Distributed prime counting sends
that fixed program and validated numeric ranges over ADB; it does not expose a
generic shell command API.

Distribution does not guarantee a speedup. The current Android worker starts
through ADB for each request, so communication and process startup overhead can
outweigh the compute saved. Only prime counting is distributed in 1.0.0;
Fibonacci remains controller-only. Worker persistence, general workload
partitioning, CPU/memory/thermal telemetry, cancellation, retries, and
cross-platform controllers remain future work. ATSYNC does not request root,
unlock bootloaders, flash firmware, or combine physical hardware.

See [CHANGELOG.md](./CHANGELOG.md) for the first-release scope and
[docs/KNOWN-LIMITATIONS.md](./docs/KNOWN-LIMITATIONS.md) for the verification
matrix and known limits.
