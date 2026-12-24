import { test, expect, type Page } from '@playwright/test';

/**
 * The Settings window at its own size, against the browser dev mock: every tab
 * renders, opening one writes nothing, and Escape belongs to whatever is open
 * before it belongs to the window.
 */

const TABS = ['Recording', 'Speech', 'Words', 'App'] as const;

/** Generous for a mocked, local render; well under what a user would call slow. */
const RENDER_BUDGET_MS = 1_000;

/** Commands that change something; none may run without a person asking. */
const WRITES = /^(patch_config|set_|delete_|start_audio_preview|enter_capture_mode|rotate_)/;

test.use({ viewport: { width: 680, height: 580 } });

/** The names of the IPC commands the page has sent. */
const calls = (page: Page) =>
  page.evaluate(() => (window as unknown as { ipc: string[] }).ipc ?? []);

async function open(page: Page) {
  // Note each command on its way into the dev mock.
  await page.route('**/src/lib/dev/tauri-mock.ts*', async (route) => {
    const response = await route.fetch();
    const body = (await response.text()).replace(
      /const handler = commandMap\[cmd\];/,
      '(window.ipc ??= []).push(cmd); const handler = commandMap[cmd];'
    );
    await route.fulfill({ response, body });
  });
  await page.goto('/settings');
  await expect(page.locator('[data-slot=settings-window]')).toBeVisible({ timeout: 15_000 });
  await page.evaluate(() => {
    window.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        (window as unknown as { claimed: boolean }).claimed = event.defaultPrevented;
      }
    });
  });
}

/** Press Escape and report whether something kept the window from taking it. */
async function escape(page: Page): Promise<boolean> {
  await page.keyboard.press('Escape');
  return page.evaluate(() => (window as unknown as { claimed: boolean }).claimed);
}

test.describe('settings window', () => {
  test('every tab renders within budget and writes nothing', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));
    await open(page);

    // Twice round, to catch state that survives a switch when it should not.
    for (const label of [...TABS, ...TABS]) {
      const started = Date.now();
      await page.getByRole('tab', { name: label }).click();
      await expect(page.getByRole('tabpanel').locator('section').first()).toBeVisible();
      expect(Date.now() - started, `switching to ${label}`).toBeLessThan(RENDER_BUDGET_MS);
    }
    await page.getByRole('button', { name: 'Advanced' }).click();
    await expect(page.getByText('Local HTTP API')).toBeVisible();

    expect(await calls(page)).toContain('get_config');
    expect((await calls(page)).filter((command) => WRITES.test(command))).toEqual([]);
    expect(pageErrors).toEqual([]);
  });

  test('Escape, and hiding the window, leave shortcut capture', async ({ page }) => {
    await open(page);
    await page.getByRole('tab', { name: 'Recording' }).click();
    const key = page.getByRole('button', { name: 'Copy last shortcut', exact: true });
    const exits = async () =>
      (await calls(page)).filter((command) => command === 'exit_capture_mode').length;

    await key.click();
    await expect(key).toHaveText('Press keys…');
    expect(await escape(page)).toBe(true);
    await expect(key).toHaveText('F14');
    await expect.poll(exits).toBe(1);

    await key.click();
    await expect(key).toHaveText('Press keys…');
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { get: () => 'hidden' });
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect(key).toHaveText('F14');
    await expect.poll(exits).toBe(2);
  });

  test('an open dialog or select takes Escape for itself', async ({ page }) => {
    await open(page);
    await page.getByRole('tab', { name: 'Speech' }).click();

    await page.getByLabel('Unload model when idle').click();
    await expect(page.getByRole('option', { name: 'Never' })).toBeVisible();
    expect(await escape(page)).toBe(true);
    await expect(page.getByRole('option')).toHaveCount(0);

    await page.getByRole('switch', { name: 'Rewrite with local AI' }).click();
    for (const button of ['Server…', 'Edit prompts…']) {
      await page.getByRole('button', { name: button }).click();
      await expect(page.getByRole('dialog')).toBeVisible();
      expect(await escape(page)).toBe(true);
      await expect(page.getByRole('dialog')).toHaveCount(0);
    }
  });

  test('closing the server dialog keeps what was typed in it', async ({ page }) => {
    await open(page);
    await page.getByRole('tab', { name: 'Speech' }).click();
    await page.getByRole('switch', { name: 'Rewrite with local AI' }).click();
    await page.getByRole('button', { name: 'Provider' }).or(page.getByLabel('Provider', { exact: true })).first().click();
    await page.getByRole('option', { name: 'OpenAI-compatible' }).click();
    const sent = async (name: string) =>
      (await calls(page)).filter((command) => command === name).length;

    await page.getByRole('button', { name: 'Server…' }).click();
    const patches = await sent('patch_config');
    await page.getByLabel('Server URL').fill('http://localhost:9999');
    await page.keyboard.press('Escape');
    await expect.poll(() => sent('patch_config')).toBeGreaterThan(patches);

    await page.getByRole('button', { name: 'Server…' }).click();
    await page.getByLabel('API key (optional)').fill('not-a-real-key');
    await page.keyboard.press('Escape');
    await expect.poll(() => sent('set_enhancement_api_key')).toBe(1);
  });
});
