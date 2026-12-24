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
