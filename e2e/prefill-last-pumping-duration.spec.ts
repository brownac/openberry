import { expect, test } from '@playwright/test';

test('pumping dialog prefills last duration', async ({ page }) => {
  const email = `e2e-pumping-prefill-${Date.now()}@example.com`;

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

  // Log a pumping session with amount and duration.
  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await page.locator('#pumping-amount').fill('4');
  await page.locator('#log-pumping input[name="duration_minutes"]').fill('15');
  await page.locator('#log-pumping').getByRole('button', { name: 'Save pumping' }).click();
  await expect(page.locator('.recent-list')).toContainText('Pumping');

  // Reopen pumping dialog - duration should be prefilled.
  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await expect(page.locator('#log-pumping input[name="duration_minutes"]')).toHaveValue('15');
  await expect(page.locator('#pumping-amount')).toHaveValue('4');
});
