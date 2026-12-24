import { test, expect } from '@playwright/test';

/**
 * Permanent delete from the Trash asks first (UX audit 08/10/2026, §4): the
 * reversible "Move to Trash" must never be safer than the irreversible purge.
 * Runs against the browser dev mock.
 */
test('deleting a trashed recording permanently needs a confirmation', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('option').first()).toBeVisible({ timeout: 15_000 });

  // Put one recording in the Trash through the reversible path.
  await page.getByRole('button', { name: 'Short' }).click();
  await page.getByRole('option', { name: /Thank you\./ }).click();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Move to Trash' }).click();
  await page.getByRole('button', { name: /^Trash \(/ }).click();

  const entries = page.getByRole('option');
  await expect(entries.filter({ hasText: 'Thank you.' })).toHaveCount(1);
  const before = await entries.count();
  const purge = page.getByRole('main').getByRole('button', { name: 'Delete permanently' });

  // One click only asks; cancelling keeps the entry.
  await purge.click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('Delete this recording permanently?');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(entries).toHaveCount(before);

  // Confirming deletes it.
  await purge.click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete permanently' }).click();
  await expect(entries).toHaveCount(before - 1);
});
