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

  await page.getByRole('link', { name: 'Open Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export$/);

  const csvLink = page.getByRole('link', { name: 'All logs CSV' });
  await expect(csvLink).toBeVisible();
  await expect(csvLink).toHaveAttribute('href', '/export.csv');
  const [csvDownload] = await Promise.all([
    page.waitForEvent('download'),
    csvLink.click(),
  ]);
  expect(csvDownload.suggestedFilename()).toMatch(/^openberry-.*logs\.csv$/);

  const jsonLink = page.getByRole('link', { name: 'All logs JSON' });
  await expect(jsonLink).toBeVisible();
  await expect(jsonLink).toHaveAttribute('href', '/export.json');
  const [jsonDownload] = await Promise.all([
    page.waitForEvent('download'),
    jsonLink.click(),
  ]);
  expect(jsonDownload.suggestedFilename()).toMatch(/^openberry-.*logs\.json$/);
});
