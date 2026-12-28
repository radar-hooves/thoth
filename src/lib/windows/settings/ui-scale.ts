/** Zoom each window's contents to the chosen percentage. */
export async function applyUiScale(
  percent: number,
  windows: ({ setZoom(factor: number): Promise<void> } | null)[]
): Promise<void> {
  await Promise.all(windows.map((w) => w?.setZoom(percent / 100)));
}
