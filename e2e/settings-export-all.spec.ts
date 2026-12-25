import { expect, test } from '@playwright/test';

test('settings offers export of all logs for selected child', async ({ page }) => {
  const email = `e2e-export-all-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Tracking' }).click();
  const exportLink = page.getByRole('link', { name: 'Export all logs (CSV)' });
  await expect(exportLink).toBeVisible();

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    exportLink.click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^openberry-.*logs\.csv$/);
});
