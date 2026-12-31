import { expect, test } from '@playwright/test';

test('insights shows average bottle volume per day', async ({ page }) => {
  const email = `e2e-insights-bottle-day-${Date.now()}@example.com`;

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

  // Log a bottle so there is volume data in the last 7 days.
  await page.locator('button.tile-bottle').click();
  const dialog = page.locator('#log-bottle');
  await expect(dialog).toBeVisible();
  await dialog.locator('#bottle-amount').fill('7');
  await dialog.getByRole('button', { name: 'Save bottle' }).click();
  await expect(dialog).toBeHidden();

  await page.goto('/insights');
  const card = page.locator('.stat-card', { hasText: 'Bottle volume / day' });
  await expect(card).toBeVisible();
  await expect(card).toContainText('1 oz');
  await expect(card).toContainText('Last 7 days');
});
