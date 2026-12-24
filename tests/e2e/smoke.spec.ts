import { test, expect } from '@playwright/test';

/**
 * Frontend boot smoke tests (#114), over the browser dev mock: does the History
 * window build, serve, initialise and render without throwing?
 */

test.describe('frontend boot', () => {
  test('serves the app shell without an uncaught page error', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));

    const response = await page.goto('/');
    expect(response?.status(), 'dev server should serve the root document').toBeLessThan(400);

    // The app is a SPA shell: wait for it to hydrate, or errors thrown during
    // mount have not been collected yet.
    await expect(page.locator('.history-window')).toBeVisible({ timeout: 15_000 });
    expect(pageErrors, `unexpected page errors: ${pageErrors.join('; ')}`).toEqual([]);
  });

  test('completes initialisation and lists the history', async ({ page }) => {
    await page.goto('/');

    // App.svelte holds the UI back until config and the pipeline listeners are
    // up, so records on screen prove initialisation completed.
    await expect(page.getByRole('option').first()).toBeVisible({ timeout: 15_000 });
    await expect(page.locator('.error-container')).toHaveCount(0);
  });

  test('serves the built stylesheet so the shell is not unstyled', async ({ page }) => {
    await page.goto('/');
    await expect(page.locator('.history-window')).toBeVisible({ timeout: 15_000 });

    // A broken CSS pipeline renders a readable-but-wrong page that the DOM
    // assertions above would pass.
    const height = await page.locator('.history-window').evaluate((el) => el.clientHeight);
    expect(height).toBe(page.viewportSize()!.height);
  });
});

test('Return pastes nothing while the import pane covers the selection', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('option').first()).toBeVisible({ timeout: 15_000 });
  await page.evaluate(() => {
    const w = window as unknown as {
      pastes: number;
      __TAURI_INTERNALS__: { invoke: (cmd: string, ...rest: unknown[]) => unknown };
    };
    const { invoke } = w.__TAURI_INTERNALS__;
    w.pastes = 0;
    w.__TAURI_INTERNALS__.invoke = (cmd, ...rest) => {
      if (cmd === 'paste_to_previous_app') w.pastes++;
      return invoke(cmd, ...rest);
    };
  });
  const pastes = () => page.evaluate(() => (window as unknown as { pastes: number }).pastes);
  const list = page.getByRole('listbox');
  const pane = page.getByText('Drop audio or video here');

  await list.press('Enter');
  await expect.poll(pastes).toBe(1);

  await page.getByRole('button', { name: /Transcribe file/ }).click();
  await expect(pane).toBeVisible();
  await list.press('Enter');

  // Moving the selection closes the pane; the next Return is the second paste.
  await list.press('ArrowDown');
  await expect(pane).toBeHidden();
  await list.press('Enter');
  await expect.poll(pastes).toBe(2);
});
