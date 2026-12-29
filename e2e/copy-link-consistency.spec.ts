import { expect, test } from '@playwright/test';

test('insights and home offer copyable links', async ({ page }) => {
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

  // Home "Today so far" has a copy-link to the reports page.
  const homeCopyLink = page.getByRole('button', { name: 'Copy link' });
  await expect(homeCopyLink).toBeVisible();
  await expect(homeCopyLink).toHaveAttribute('data-copy', '#today-report-link');
  await expect(page.locator('#today-report-link')).toHaveAttribute('data-origin-path', '/reports');

  // Insights page has a copy-link to the insights page.
  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();
  const insightsCopyLink = page.getByRole('button', { name: 'Copy link' });
  await expect(insightsCopyLink).toBeVisible();
  await expect(insightsCopyLink).toHaveAttribute('data-copy', '#insights-link');
  await expect(page.locator('#insights-link')).toHaveAttribute('data-origin-path', '/insights');
});
