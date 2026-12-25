import { expect, test } from '@playwright/test';

test('solids dialog prefills last foods', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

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

  await page.locator('button.tile-solids').click();
  const dialog = page.locator('#log-solids');
  await expect(dialog).toBeVisible();
  await dialog.getByLabel('Foods').fill('Oatmeal, banana');
  await dialog.getByRole('button', { name: 'Save meal' }).click();
  await expect(dialog).toBeHidden();

  // Reopen - last foods should be prefilled.
  await page.locator('button.tile-solids').click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByLabel('Foods')).toHaveValue('Oatmeal, banana');
});
