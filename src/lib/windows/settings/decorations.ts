/** Linux only: native title bars on or off, on every window given. */
export async function applyWindowDecorations(
  on: boolean,
  windows: ({ setDecorations(on: boolean): Promise<void> } | null)[],
): Promise<void> {
  await Promise.all(windows.map((window) => window?.setDecorations(on)));
}
