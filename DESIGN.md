---
name: Thoth
description: "Private, offline voice transcription for macOS, Linux and Windows: press a key, speak, and the text lands at your cursor"
version: 2026.8.1
status: "on @poodle64/design-tokens and @poodle64/ui, with the drift and craft gates holding it"
---

## Current state

Thoth's theme is **Scribe Amber**, light and dark, wired onto `@poodle64/design-tokens` + `@poodle64/ui` in `src/app.css`: a warm amber primary, warm neutrals in OKLCH, set as a full surface-ladder override of the shared `--ds-color-*` tokens (`:root` light, `.dark` dark). Dark is the default. `Settings › App › Appearance` (system, light, dark) sets the native window theme, and every page follows it through `prefers-color-scheme` (`ModeWatcher` in system mode, `static/dark-seed.js` before first paint). Text holds 4.5:1 on every surface, which is why the light primary is darker than the dark one. The recording indicator floats over anything and stays on the dark tokens.

The Settings window is the shared desktop frame (`SettingsWindow`, `SettingsGroup`, `SettingsRow`): four tabs, one line per setting, compact controls, long forms behind a dialogue.

### Typography

- **Body** is `--ds-font-body`, through Tailwind's `--font-sans`; **code** is `--ds-font-code`, through `font-mono`.
- **Display** (Fraunces) is unused: the app has no display typography.

No face is bundled, so the app needs no network: every stack falls back to a system face.

## Shared baseline

- `@poodle64/design-tokens` (public npm) provides the `--ds-*` token set.
- `@poodle64/ui` (public npm) provides the shadcn-svelte components, the shadcn semantic surface registration and the page-chrome components.

## Component adoption

Thoth's primitives come from `@poodle64/ui`. The one local primitive is `radio-group`, which the package does not ship.

## What holds this in place

Two gates, both on checked-in baselines, so they fail only on new findings:

- `pnpm lint:drift` — hand-rolling what `@poodle64/ui` already ships.
- `pnpm lint:design` — craft defects no other gate can see.

They run in pre-commit, alongside `pnpm check` and `pnpm lint:css`.
