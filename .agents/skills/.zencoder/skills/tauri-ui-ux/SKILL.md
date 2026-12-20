---
name: tauri-ui-ux
description: Design and implement production desktop UI and UX for Tauri v2 React applications, including component and CSS architecture, desktop interaction behavior, themes, internationalization, RTL, notifications, title bars, and macOS, Windows, and Linux adaptations. Use when building or reviewing Tauri frontend components, localization, native-feeling interactions, cross-platform window chrome, or user feedback surfaces.
---

# Tauri UI and UX

Build desktop interfaces that respect the target design system, operating
system conventions, accessibility, localization, and webview constraints.

## Read the Existing UI

Inspect the component library, CSS pipeline, tokens, theme provider, routing,
window chrome, drag regions, i18n initialization, notification abstraction,
platform detection, and responsive behavior. Extend existing conventions
before adding new design primitives.

## Build Desktop-First Interaction

- Optimize for repeated work, scanning, keyboard use, resizing, and dense
  information rather than marketing composition.
- Keep stable dimensions for toolbars, trees, grids, title bars, and controls.
- Preserve stateful components when hiding panels if remounting would destroy
  user state.
- Distinguish draggable title-bar regions from interactive controls.
- Test focus, selection, context menus, zoom/scaling, reduced motion, and high
  contrast.

## Keep Styling Systematic

Use project tokens and component variants. Prefer CSS logical properties for
RTL. Treat dark mode, platform chrome, and custom colors as token-level
concerns. Do not mix unrelated styling systems without a migration plan.

## Internationalize Complete Workflows

Translate user-facing text, native menus, notifications, validation, empty
states, and recovery actions. Keep stable semantic keys, interpolation values,
plural rules, locale persistence, system-locale fallback, and document
direction in one initialization flow.

Never use translated labels as command identifiers, query keys, or persisted
enum values.

## Choose Notification Surface

Use in-app feedback for immediate results while the app is active. Use native
notifications for background or time-sensitive events. Request OS permission
at a meaningful moment, deduplicate repeated failures, and provide an in-app
fallback when native delivery is unavailable.

## Treat Platforms as Capabilities

Detect capabilities and compile-time targets, not user-agent strings alone.
Separate platform configuration where Tauri supports overrides. Normalize paths
at the native boundary. Test title bars, menus, global shortcuts, notifications,
installer behavior, and GPU/webview rendering on every supported OS.

## Read References Selectively

- [UI patterns](references/ui-patterns.md): styling, themes, desktop CSS,
  component organization, and stateful visibility.
- [i18n patterns](references/i18n-patterns.md): keys, interpolation, plurals,
  locale initialization, menus, RTL, and testing.
- [Notifications](references/notifications.md): toast/native selection,
  permissions, abstraction, and troubleshooting.
- [Cross-platform](references/cross-platform.md): platform detection, title
  bars, paths, config overrides, builds, and CSS quirks.

References use particular libraries and paths as examples. Match the target
repository's UI kit, i18n library, notification package, and supported OS list.

## Verify

Check light/dark themes, long translations, RTL, keyboard-only use, scaling,
window resize, native permission denial, inactive-window behavior, and each
supported platform configuration.
