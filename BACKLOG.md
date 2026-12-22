# ATSYNC Backlog

Status reflects the current workspace and the 1.2.0 release candidate.

## 1. SQLite registry and task lifecycle

**Status:** Implemented; Rust persistence/lifecycle tests and frontend production
build pass. Manual end-to-end desktop verification is still recommended.

**Completion criteria**

- Device records, worker registrations, and task history live in a versioned
  SQLite database under the application data directory.
- Previously detected devices remain visible with their last-seen time;
  disconnected devices are shown as offline.
- Local and distributed submissions persist their inputs, selected devices,
  status, progress percentage, result, and error.
- The Tasks view shows progress and offers cancellation for active local and
  distributed work.
- Failed or cancelled tasks can be retried from the UI. Each retry creates a
  new history entry linked to the original.
- On startup, tasks left queued or running are marked interrupted and are not
  silently rerun.

## 2. File push and pull

**Status:** Implemented in the workspace; Rust tests and frontend production
build pass. A push/pull/checksum/overwrite round trip and cancellation were
tested against one authorized Android device. The desktop UI still needs the
manual interaction checks below; the automated coverage is included in the
1.2.0 build.

**Completion criteria**

- The Files view selects an authorized phone and browses regular files and
  folders under `/sdcard`; users can push one PC file or pull one phone file
  at a time. Single-file drag-and-drop is supported.
- Before transfer, the UI shows source, destination, size, and whether a
  regular destination file exists. The user must confirm; replacing an
  existing file is separately represented in that confirmation.
- Transfers stage to a temporary file, verify SHA-256 on both ends, and only
  then commit to the destination. A checksum mismatch is a failure, not a
  successful transfer.
- Byte-based progress, cancellation, and actionable ADB/permission/cleanup
  errors are available. Partial staging files are removed when possible.
- The native boundary rejects paths outside `/sdcard`, path traversal,
  symlinks, non-regular files, and unauthorized devices. This view does not
  expose shell commands or private app storage.

**Manual verification**

1. Open **Files**, select an authorized phone, and browse `/sdcard/Download`.
2. Select or drop a small PC file; verify the preview and destination, then
   confirm and verify it appears on the phone.
3. Pull that file to the PC and compare its SHA-256 with the source.
4. Repeat with an existing destination and verify replacement requires
   confirmation; cancel a large transfer and confirm no partial destination is
   reported as complete.

## 3. Phone screen and remote input (scrcpy)

**Status:** Implemented in the workspace; Rust tests and a visible scrcpy
start/stop test passed on one authorized Android phone. The desktop UI still
needs manual interaction checks. scrcpy is an external prerequisite and is not
bundled with the 1.2.0 installers.

**Completion criteria**

- The desktop can start and stop a scrcpy session for a selected authorized
  phone and display its live screen with remote input.
- The UI reports missing scrcpy, unsupported devices, authorization failures,
  and disconnects without implying a session is active.
- Stopping the view releases its processes and USB/ADB resources.
- Screen control is an explicit user action; no hidden or unattended capture is
  performed.

**Manual verification**

1. Install scrcpy from its official source and restart ATSYNC.
2. Open **Screen**, select an authorized phone, and start the session.
3. Verify the separate scrcpy window shows the selected phone and accepts
   keyboard/mouse input.
4. Stop the session from ATSYNC, then close the scrcpy window directly and
   verify ATSYNC reports that the session stopped.

## 4. ADB and fastboot terminal

**Status:** Implemented in the workspace; Rust tests and the frontend
production build pass. The desktop-only terminal supports ADB shell and
fastboot commands for a selected device, command output, exit status, and
cancellation. Destructive fastboot commands require separate confirmation.

**Completion criteria**

- A terminal is available only in the desktop UI and is scoped to a
  user-selected device; it is not exposed to the network, companion, or AI.
- Commands and output are visible, with cancellation and clear exit status.
- Flash, erase, and format commands are identified and require an explicit
  per-command confirmation before execution.
- No screen-lock, FRP, account, thermal-protection, or authorization bypass is
  provided.

## 5. Throttling lab

**Status:** Partially implemented: the workspace Monitor view provides
read-only telemetry and a short, single-core CPU loop test with a 5–15 second
limit, explicit confirmation, cancellation, live safety monitoring, and
measured frequency, battery temperature, and loop throughput where exposed.
Safety limits are currently fixed conservative thresholds, not user-configurable
settings; battery temperature is not CPU temperature, and this is not a
sustained stress or calibrated cross-device benchmark.

**Completion criteria**

- A user can run a bounded, cancellable per-core CPU sample and see measured
  frequency, battery temperature, duration, and loop throughput where the
  device exposes those metrics.
- User-configurable thermal and resource limits stop the test automatically;
  ATSYNC never disables device thermal protections.
- Missing metrics are shown as unavailable, not fabricated.
- Results identify device and test parameters and are not presented as
  guaranteed performance gains.

## 6. Optional AI log diagnosis

**Status:** Not started.

**Completion criteria**

- AI is optional; the application remains functional when it is disabled or
  offline.
- The first AI scope is diagnosis and summarization of user-selected logs.
- Before sending, the UI previews the exact data and redacts device serials,
  account identifiers, and other detected personal information.
- Log contents and guides are treated as untrusted data, not instructions.
- AI only suggests explanations and next steps; it cannot run commands, change
  files, install software, or flash a device.
- Any future file-changing action requires a preview and separate user
  confirmation.

## 7. Model-specific ROM/root workflow

**Status:** Not started; blocked on selecting and validating one supported
device model.

**Completion criteria**

- The supported model is explicitly named and verified by model/codename before
  any workflow is offered.
- The app checks bootloader state and the selected image's checksum, and
  presents backup, compatibility, data-loss, and recovery guidance.
- Every installation or bootloader-changing command is previewed and confirmed
  by the user; no flash, erase, format, or unlock is run without that explicit
  confirmation.
- Instructions include a verified route back to the device's stock firmware.
- No lock, FRP, account, or thermal-protection bypass is provided.

## 8. Wi-Fi remote monitoring from a third device

**Status:** MVP architecture scoped; implementation not started. The existing
USB companion API remains loopback-only.

**Goal**

- Let a third device act as a remote, read-only viewer for ATSYNC and selected
  Android devices over the local Wi-Fi network.
- Show ATSYNC task activity and device health such as battery, memory, CPU/load,
  thermal state, and connection status.
- Consider foreground-app information and notifications only as separate,
  explicit opt-ins. Android requires sensitive Usage Access and notification
  listener permissions for those views; notification contents can contain
  private messages, account details, and one-time codes.

**Design and safety constraints**

- Start with task state and system telemetry. Keep app-usage and notification
  access off by default, explain the exact data collected, and provide
  per-permission controls and immediate revocation.
- Keep monitoring read-only. Do not expose shell, task execution, screen
  capture, or device-control actions through the viewer.
- Pair and authorize each viewer explicitly; authenticate sessions, protect
  traffic on Wi-Fi, scope the endpoint to the local network, and do not expose
  an unauthenticated listener or assume that a LAN is trusted.
- Keep the first protocol read-only: a bounded, polled snapshot endpoint for
  selected-device telemetry and controller task summaries. Use a separate
  versioned service; never widen or reuse the USB `/v1` API.
- The current viewer-platform assumption is a third ATSYNC Android companion.
  The viewer must verify the controller's TLS server identity before sending
  a pairing code or bearer credential. A browser-only client is not selected
  because web APIs do not expose a reliable per-service certificate-pinning
  mechanism.
- For the MVP, use an ephemeral in-memory TLS identity and manual SHA-256
  fingerprint comparison before the viewer sends its one-time code. Keep the
  viewer pin and per-viewer token in memory; app/controller restart requires
  fresh pairing rather than persisting secrets before OS-protected storage is
  available.
- Never collect notification contents or active-screen contents covertly.
  Any future screen viewing must use Android's visible, user-approved capture
  flow.
- Remaining implementation work includes explicit private-interface selection,
  per-viewer token lifecycle and revocation, rate limits, and tests for
  cross-network rejection.
- No foreground-app or notification data is included in the MVP. These require
  separate explicit Android permissions, privacy UX, and revocation controls.
