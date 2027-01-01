import { expect, test } from '@playwright/test';

test('export page offers a copyable insights link', async ({ page }) => {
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
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export#insights-share/);

  const insightsSection = page.locator('#insights-share');
  const copyBtn = insightsSection.getByRole('button', { name: 'Copy link' });
  await expect(copyBtn).toBeVisible();
  await expect(copyBtn).toHaveAttribute('data-copy', '#insights-link');

  const source = page.locator('#insights-link');
  await expect(source).toBeAttached();
  await expect(source).toHaveAttribute('data-origin-path', '/insights');
});
