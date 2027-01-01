import { expect, test } from '@playwright/test';

test('insights page links to export and share (visit summary on export page)', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await page.getByRole('link', { name: 'Create an account' }).click();
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();

  const exportLink = page.getByRole('link', { name: 'Export & share' });
  await expect(exportLink).toBeVisible();
  await expect(exportLink).toHaveAttribute('href', '/reports/export#insights-share');
  await exportLink.click();
  await expect(page).toHaveURL(/\/reports\/export#insights-share/);
  await expect(page.getByRole('link', { name: 'Open visit summary' })).toBeVisible();
});
