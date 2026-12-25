import { expect, test } from '@playwright/test';

test('home pumping tile shows today total pumped', async ({ page }) => {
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

  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await page.locator('#pumping-amount').fill('4');
  await page.locator('#log-pumping').getByRole('button', { name: 'Save pumping' }).click();

  const pumpingTile = page.locator('button.tile-pumping');
  await expect(pumpingTile).toContainText('4 oz');
  await expect(pumpingTile).toContainText('4 oz today');

  // Log another session; latest is 2 oz but today's total is 6 oz.
  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await page.locator('#pumping-amount').fill('2');
  await page.locator('#log-pumping').getByRole('button', { name: 'Save pumping' }).click();

  await expect(pumpingTile).toContainText('2 oz');
  await expect(pumpingTile).toContainText('6 oz today');
});
