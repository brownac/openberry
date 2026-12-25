import { expect, test } from '@playwright/test';

test('home bottle tile shows today total volume', async ({ page }) => {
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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  const bottleTile = page.locator('button.tile-bottle');
  await expect(bottleTile).toContainText('4 oz');
  await expect(bottleTile).toContainText('4 oz today');

  // Log another bottle; latest is 2 oz but today's total is 6 oz.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('2');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  await expect(bottleTile).toContainText('2 oz');
  await expect(bottleTile).toContainText('6 oz today');
});
