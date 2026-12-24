/** Keyboard shortcut display, validation and the report of refused bindings. */

import { toast } from 'svelte-sonner';

/** A shortcut the system refused to register */
export interface ShortcutConflict {
  /** The shortcut that failed to register */
  shortcut: string;
  /** The ID of the shortcut that was being registered */
  shortcutId: string;
  /** Human-readable reason for the failure */
  reason: string;
}

/** Tell the user which shortcuts the system refused, and why. */
export function reportShortcutFailures(failed: ShortcutConflict[] | null | undefined): void {
  for (const f of failed ?? []) {
    toast.error(`Shortcut ${formatForDisplay(f.shortcut)} could not be registered`, {
      description: f.reason,
    });
  }
}

/**
 * Format an accelerator string for human-readable display
 *
 * @param accelerator - The Tauri accelerator string
 * @returns Human-readable display string
 */
export function formatForDisplay(accelerator: string): string {
  if (!accelerator) return '';

  const isMac = navigator.platform.includes('Mac');
  const isWindows = navigator.platform.includes('Win');

  return (
    accelerator
      // Handle right-side modifier codes first (before generic replacements)
      .replace(/ShiftRight/g, 'Right ⇧')
      .replace(/ShiftLeft/g, 'Left ⇧')
      .replace(/AltRight/g, isMac ? 'Right ⌥' : 'Right Alt')
      .replace(/AltLeft/g, isMac ? 'Left ⌥' : 'Left Alt')
      .replace(/ControlRight/g, isWindows ? 'Right Ctrl' : 'Right ⌃')
      .replace(/ControlLeft/g, isWindows ? 'Left Ctrl' : 'Left ⌃')
      .replace(/MetaRight/g, isWindows ? 'Right Win' : 'Right ⌘')
      .replace(/MetaLeft/g, isWindows ? 'Left Win' : 'Left ⌘')
      // Then generic modifiers
      .replace(/CommandOrControl/g, isMac ? '⌘' : 'Ctrl')
      .replace(/Command/g, '⌘')
      .replace(/Control/g, isWindows ? 'Ctrl' : '⌃')
      .replace(/\b(?:Meta|Super)\b/g, (key) => (isWindows ? 'Win' : key))
      .replace(/Alt/g, isMac ? '⌥' : 'Alt')
      .replace(/Shift/g, '⇧')
      .replace(/\+/g, ' ')
  );
}

/**
 * Validate a shortcut accelerator string
 *
 * @param accelerator - The accelerator string to validate
 * @returns An error message if invalid, or null if valid
 */
export function validateShortcut(accelerator: string): string | null {
  if (!accelerator || accelerator.trim() === '') {
    return 'Shortcut cannot be empty';
  }

  // Check for valid format (no leading/trailing +, no empty parts)
  if (accelerator.startsWith('+') || accelerator.endsWith('+')) {
    return 'Invalid shortcut format';
  }
  if (accelerator.includes('++')) {
    return 'Invalid shortcut format';
  }

  const parts = accelerator.split('+');

  if (parts.length === 0) {
    return 'Invalid shortcut format';
  }

  // Check for at least one non-modifier key
  // Side-specific modifier codes (ShiftRight, AltRight, etc.) count as main keys.
  const modifiers = new Set([
    'CommandOrControl',
    'Command',
    'Control',
    'Alt',
    'Shift',
    'Meta',
    'Super',
  ]);
  const hasNonModifier = parts.some((part) => !modifiers.has(part));

  if (!hasNonModifier) {
    return 'Shortcut must include a non-modifier key';
  }

  // Any key or key combination is valid - no requirement for modifiers
  return null;
}
