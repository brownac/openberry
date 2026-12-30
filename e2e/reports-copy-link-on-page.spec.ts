import { expect, test } from '@playwright/test';

test('reports day view offers a copyable link to the selected day', async ({ page }) => {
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

  await page.goto('/reports?date=2026-05-10');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  const exportLink = page.getByRole('link', { name: 'Export & share' });
  await expect(exportLink).toHaveAttribute('href', '/reports/export?date=2026-05-10');
  await exportLink.click();
  await expect(page).toHaveURL(/\/reports\/export\?date=2026-05-10/);

  const copyBtn = page.locator('button[data-copy="#report-link"]');
  await expect(copyBtn).toBeVisible();
  await expect(copyBtn).toHaveAttribute('data-copy', '#report-link');

  const source = page.locator('#report-link');
  await expect(source).toBeAttached();
  await expect(source).toHaveAttribute('data-origin-path', '/reports?date=2026-05-10');
});
