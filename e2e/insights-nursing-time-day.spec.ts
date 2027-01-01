import { expect, test } from '@playwright/test';

test('insights shows average nursing time per day and session', async ({ page }) => {
  const email = `e2e-insights-nursing-${Date.now()}@example.com`;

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

  // Log a past nursing session (10 min left + 5 min right = 15 min).
  await page.getByRole('button', { name: 'Log a past nursing' }).click();
  const dialog = page.locator('#log-nursing');
  await expect(dialog).toBeVisible();
  await dialog.locator('input[name="left_minutes"]').fill('10');
  await dialog.locator('input[name="right_minutes"]').fill('5');
  await dialog.getByRole('button', { name: 'Save nursing' }).click();
  await expect(dialog).toBeHidden();

  await page.goto('/insights');

  const perDay = page.locator('.stat-card', { hasText: 'Nursing / day' });
  await expect(perDay).toBeVisible();
  await expect(perDay).toContainText('2m');
  await expect(perDay).toContainText('Last 7 days');

  const avgSession = page.locator('.stat-card', { hasText: 'Avg nursing session' });
  await expect(avgSession).toBeVisible();
  await expect(avgSession).toContainText('15m');
  await expect(avgSession).toContainText('1 nursing session');
  await expect(avgSession).toContainText('15 min total');
});
