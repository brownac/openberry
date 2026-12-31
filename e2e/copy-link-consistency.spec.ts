import { expect, test } from '@playwright/test';

test('home and insights link to export & share instead of inline copy actions', async ({ page }) => {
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

  // Home "Today so far" links to the export & share page (no inline copy buttons).
  const homeExportLink = page.getByRole('link', { name: 'Export & share' });
  await expect(homeExportLink).toBeVisible();
  await expect(homeExportLink).toHaveAttribute('href', '/reports/export');
  await expect(page.locator('[data-copy="#today-report-link"]')).toHaveCount(0);

  // Insights links to the export & share page (no inline copy buttons).
  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();
  const insightsExportLink = page.getByRole('link', { name: 'Export & share' });
  await expect(insightsExportLink).toBeVisible();
  await expect(insightsExportLink).toHaveAttribute('href', '/reports/export#insights-share');
  await expect(page.locator('[data-copy="#insights-link"]')).toHaveCount(0);
});
