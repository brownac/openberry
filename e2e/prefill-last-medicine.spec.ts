import { expect, test } from '@playwright/test';

test('medicine dialog prefills last medicine name and dose', async ({ page }) => {
  const email = `e2e-medicine-prefill-${Date.now()}@example.com`;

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

  // Log a medicine.
  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await page.locator('#log-medicine input[name="label"]').fill('Vitamin D');
  await page.locator('#log-medicine input[name="dose"]').fill('1 drop');
  await page.locator('#log-medicine').getByRole('button', { name: 'Save medicine' }).click();
  await expect(page.locator('.recent-list')).toContainText('Vitamin D');

  // Reopen medicine dialog - should prefill last values.
  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await expect(page.locator('#log-medicine input[name="label"]')).toHaveValue('Vitamin D');
  await expect(page.locator('#log-medicine input[name="dose"]')).toHaveValue('1 drop');
});
