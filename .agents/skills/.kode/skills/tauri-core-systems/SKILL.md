---
name: tauri-core-systems
description: Build and review core interaction systems in Tauri v2 applications, including typed commands, command registries and palettes, keyboard shortcuts, native menus, plugins, capabilities, events, quick panels, and multiple windows. Use when adding frontend-to-Rust operations, registering application actions, integrating native menus or shortcuts, choosing or configuring Tauri plugins, or implementing detached and auxiliary windows.
---

# Tauri Core Systems

Build interaction systems around one action model, a typed native boundary, and
least-privilege capabilities.

## Inspect Existing Integration

Locate command registration, generated bindings, frontend handlers, action
registries, menu builders, shortcut listeners, event names, window creation,
plugin setup, and capability files. Reuse the established contract generator
and command envelope.

## Unify User Actions

Represent a user action once, then expose it through the surfaces that need it:

```text
action definition
  -> command palette
  -> keyboard shortcut
  -> native menu
  -> toolbar or contextual UI
```

Keep action identity, title key, enablement, and execution semantics together.
Keep presentation details in each surface. Avoid separate implementations that
drift.

## Keep Native Commands Typed and Thin

1. Define request, response, event, and stable error contracts.
2. Implement and test domain behavior below Tauri.
3. Add a thin command adapter.
4. Register it through the repository's established binding mechanism.
5. Generate TypeScript; never hand-edit generated output.
6. Add one frontend handler and matching mock.
7. Consume through Query or an action command as appropriate.

Use commands for requests and bounded snapshots. Use events for Rust-initiated
changes. Always unsubscribe listeners and handle async registration racing with
unmount.

## Integrate Menus and Shortcuts

- Normalize platform modifiers deliberately.
- Prevent default browser behavior only for shortcuts the app owns.
- Route menu and shortcut actions into the same command registry.
- Rebuild localized native menus after language changes.
- Test focus, repeat, disabled, text-input, and multi-window behavior.
- Keep global OS shortcuts in Rust or the appropriate plugin; keep focused
  webview shortcuts in the frontend when possible.

## Evaluate Plugins and Capabilities

Before adding a plugin, verify Tauri core cannot already provide the feature,
supported targets match the application, and frontend access is necessary.
Grant only required permissions to explicit window labels. Treat capability
changes as security changes.

## Build Auxiliary Windows

Create expensive or platform-constrained windows once when appropriate, then
show and hide them. Give every window its own frontend entry point and narrow
capabilities. Communicate via identifiers, commands, and events rather than an
assumed shared Zustand or React instance.

## Read References Selectively

- [Command system](references/command-system.md): registries, palettes,
  contexts, groups, and action integration.
- [Keyboard shortcuts](references/keyboard-shortcuts.md): browser and platform
  modifier handling.
- [Native menus](references/menus.md): localized menu construction and action
  routing.
- [Quick panes](references/quick-panes.md): reusable windows, global shortcuts,
  cross-window events, and platform-specific panels.
- [Tauri commands](references/tauri-commands.md): generated bindings, result
  handling, registration, and mocks.
- [Tauri plugins](references/tauri-plugins.md): plugin selection, registration,
  permissions, and common integration patterns.

References contain concrete implementation examples. Confirm every path,
library, plugin, permission, and platform assumption against the target repo.

## Verify

Test action execution from every exposed surface, generated-contract drift,
listener cleanup, denied permissions, duplicate shortcuts, window reopen/close,
and platform-specific behavior.
