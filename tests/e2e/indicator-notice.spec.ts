/**
 * The indicator window's notice, at the window's real size, over the dev IPC mock.
 */
import { test, expect, type Page } from '@playwright/test';

test.use({ viewport: { width: 360, height: 60 } });

function emit(page: Page, event: string, payload: unknown) {
  return page.evaluate(
    ([event, payload]) =>
      (
        window as unknown as {
          __TAURI_INTERNALS__: { invoke: (cmd: string, args: unknown) => Promise<unknown> };
        }
      ).__TAURI_INTERNALS__.invoke('plugin:event|emit', { event, payload }),
    [event, payload] as const
  );
}

test('a notice fits the window and gives way to the visualiser', async ({ page }) => {
  // The widest title and the widest detail Rust sends, by rendered width. They
  // belong to different notices; each has its own line.
  const title = 'Could not type your words';
  const detail = 'Press Ctrl+V, or copy your words from History.';
  await page.goto('/recording-indicator');
  const notice = page.getByRole('alert');

  // Emitted until the page has registered its listener.
  await expect(async () => {
    await emit(page, 'dictation-notice', { title, detail, cause: null });
    await expect(notice).toBeVisible({ timeout: 250 });
  }).toPass();

  for (const text of [title, detail]) {
    const line = notice.getByText(text, { exact: true });
    await expect(line).toBeVisible();
    expect(await line.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    const box = await line.boundingBox();
    expect(box && box.x + box.width <= 360 && box.y + box.height <= 60).toBe(true);
  }
  // Linux fonts are wider than the macOS ones.
  const spare = await notice.getByText(detail, { exact: true }).evaluate((el) => {
    const text = document.createRange();
    text.selectNodeContents(el);
    const box = el.closest('[role="alert"]')!;
    const style = getComputedStyle(box);
    const edge = box.getBoundingClientRect().right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
    return edge - el.getBoundingClientRect().left - text.getBoundingClientRect().width;
  });
  expect(spare).toBeGreaterThanOrEqual(12);
  await expect(page.locator('canvas')).toBeHidden();

  await emit(page, 'indicator-style', 'pill');

  await expect(notice).toHaveCount(0);
  await expect(page.locator('canvas')).toBeVisible();
});
