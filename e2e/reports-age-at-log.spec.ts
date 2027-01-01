import { expect, test } from '@playwright/test';

test('reports and home show age at time for growth logs', async ({ page }) => {
  const email = `e2e-age-at-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2026-01-01');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  // Log a growth measurement at a known age (14 days old).
  await page.locator('button.tile-growth').click();
  await expect(page.locator('#log-growth')).toBeVisible();
  await page.locator('#log-growth input[name="at"]').fill('2026-01-15T09:00');
  await page.locator('#log-growth input[name="weight"]').fill('8');
  await page.locator('#log-growth').getByRole('button', { name: 'Save growth' }).click();
  await expect(page.locator('.recent-list')).toContainText('Weight 8.0 lb');

  // Home recent logs should show the age at the time of the log.
  await expect(page.locator('.recent-list')).toContainText('2 wk old');

  // Reports day log list should also show the age.
  await page.goto('/reports?date=2026-01-15');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  const row = page.locator('.log-row').filter({ hasText: 'Weight 8.0 lb' });
  await expect(row).toBeVisible();
  await expect(row).toContainText('2 wk old');
});
