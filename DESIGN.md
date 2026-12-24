---
name: Thoth
description: "Private, offline voice transcription for macOS, Linux and Windows: press a key, speak, and the text lands at your cursor"
version: 2026.8.1
status: "on @poodle64/design-tokens and @poodle64/ui, with the drift and craft gates holding it"
---

## Current state

Thoth's theme is **Scribe Amber**, light and dark, wired onto `@poodle64/design-tokens` + `@poodle64/ui` in `src/app.css`: a warm amber primary, warm neutrals in OKLCH, set as a full surface-ladder override of the shared `--ds-color-*` tokens (`:root` light, `.dark` dark). Dark is the default. `Settings › App › Appearance` (system, light, dark) sets the native window theme, and every page follows it through `prefers-color-scheme` (`ModeWatcher` in system mode, `static/theme-seed.js` before first paint). Text holds 4.5:1 on every surface, which is why the light primary is darker than the dark one. The recording indicator floats over anything and stays on the dark tokens.

The Settings window is the shared desktop frame (`SettingsWindow`, `SettingsGroup`, `SettingsRow`): four tabs, one line per setting, compact controls, long forms behind a dialogue.

### Typography

- **Body** is `--ds-font-body`, through Tailwind's `--font-sans`; **code** is `--ds-font-code`, through `font-mono`.
- **Display** (Fraunces) is unused: the app has no display typography.

No face is bundled, so the app needs no network: every stack falls back to a system face.

## Shared baseline

The household design language and binding constants live in two places:

- `docs/master/reference/guide-shared-design-language.md` -- canonical source for colour space (OKLCH), radius (`--ds-radius-lg: 0.625rem`), typography (Fraunces display, Hanken Grotesk body, JetBrains Mono code), status vocabulary (success / warning / error / info / neutral), spacing, and namespace (`--ds-*`).
- `@poodle64/design-tokens` (public npm) -- the compiled CSS custom-property package that projects consume. Provides the `--ds-*` token set and the wiring snippet for `app.css`.
- `@poodle64/ui` (public npm) -- the shared shadcn-svelte component layer. Provides the shadcn semantic surface registration (`--card`, `--popover`, `--muted`, …) plus the composed page-chrome components.

## Component adoption

Thoth's primitives come from `@poodle64/ui`. The one local primitive is `radio-group`, which the package does not ship.

## What holds this in place

Two gates, both on checked-in baselines, so they fail only on new findings:

- `pnpm lint:drift` — hand-rolling what `@poodle64/ui` already ships.
- `pnpm lint:design` — craft defects no other gate can see.

They run in pre-commit and in CI's Frontend job, alongside `pnpm check`, `pnpm lint:css` and the production build.
