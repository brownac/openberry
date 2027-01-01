import { expect, test } from '@playwright/test';

test('reports weekly totals show bottle count and volume', async ({ page }) => {
  const email = `e2e-reports-bottle-volume-${Date.now()}@example.com`;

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

  // Log two bottles with known amounts (default units are imperial/oz).
  await page.locator('button.tile-bottle').click();
  const first = page.locator('#log-bottle');
  await expect(first).toBeVisible();
  await first.locator('input[name="at"]').fill('2026-12-30T09:00');
  await first.locator('#bottle-amount').fill('4');
  await first.getByRole('button', { name: 'Save bottle' }).click();
  await expect(first).toBeHidden();

  await page.locator('button.tile-bottle').click();
  const second = page.locator('#log-bottle');
  await expect(second).toBeVisible();
  await second.locator('input[name="at"]').fill('2026-12-30T13:00');
  await second.locator('#bottle-amount').fill('3');
  await second.getByRole('button', { name: 'Save bottle' }).click();
  await expect(second).toBeHidden();

  await page.goto('/reports?date=2026-12-30');
  const weekTotals = page.locator('.week-totals');
  await expect(weekTotals).toContainText('2 bottles');
  await expect(weekTotals).toContainText('7 oz');
});
