# ATSYNC Roadmap

## Phase 1 - Desktop Foundation

Complete:

- Tauri 2, React, and TypeScript scaffold
- Desktop controller interface
- Rust command boundary
- Loading and error states

## Phase 2 - Device Detection

Complete for the 1.0 ADB/Android scope:

- Local ADB discovery
- Authorized, unauthorized, and offline device visibility
- Device model and product parsing
- Runtime worker capability probe for each authorized Android device
- Disconnected, unsupported-device, and error states

## Phase 3 - Worker Infrastructure

In progress:

- Protocol 1.0 registration contract
- In-memory worker registry
- Worker heartbeat contract
- Devices UI showing registered workers

## Phase 4 - Resource Monitoring

In progress:

- Battery snapshots through fixed, read-only ADB commands
- Device snapshot types and UI state
- Configurable polling
- Further CPU, memory, thermal, and capability records remain planned

## Phase 5 - Compute Engine

Partially complete:

- Local Fibonacci and prime-count execution
- Bounded Android prime-count worker via authorized ADB
- Measured task partitioning and parallel controller/device execution
- Result aggregation and independent correctness validation
- General workload partitioning, cancellation, retries, and persistence remain planned

## Phase 6 - Scheduling

Partially complete:

- Benchmark-derived controller/Android range allocation for prime counting
- ADB startup and transfer overhead included in measured device throughput
- Balanced, performance, and efficiency modes remain planned

## Phase 7 - Reliability and Optimization

Planned:

- Failure recovery
- Duplicate execution protection
- Backpressure
- Controlled telemetry

## Phase 8 - Packaging and Release

Initial Windows x64 packaging complete:

- Version 1.0.0 metadata aligned across package manifests and app config
- Windows MSI and NSIS bundles produced
- Release notes and supported-device boundaries documented
- Signing and public distribution remain outstanding
- No updater is configured
