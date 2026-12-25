import { expect, test } from '@playwright/test';

test('diaper dialog prefills last subtype', async ({ page }) => {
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

  await page.locator('button.tile-diaper').click();
  const dialog = page.locator('#log-diaper');
  await expect(dialog).toBeVisible();
  await dialog.getByRole('radio', { name: 'Dirty', exact: true }).check();
  await dialog.getByRole('button', { name: 'Save diaper' }).click();
  await expect(dialog).toBeHidden();

  // Reopen - last subtype should be preselected.
  await page.locator('button.tile-diaper').click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('radio', { name: 'Dirty', exact: true })).toBeChecked();
  await expect(dialog.getByRole('radio', { name: 'Wet', exact: true })).not.toBeChecked();
});
