import { expect, test } from '@playwright/test';

test('temperature shows as a home tile and appears in today summary after logging', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await page.getByRole('link', { name: 'Create an account' }).click();
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();

  await expect(page.locator('button.tile-temperature')).toBeVisible();
  await expect(page.locator('button.tile-milestone')).toBeVisible();

  await page.locator('button.tile-temperature').click();
  await expect(page.locator('#log-temperature')).toBeVisible();
  await page.locator('#log-temperature input[name="temperature"]').fill('98.6');
  await page.locator('#log-temperature').getByRole('button', { name: 'Save temperature' }).click();

  await expect(page.locator('.recent-list')).toContainText('Temperature');
  await expect(page.locator('.today-card')).toContainText('Temp');
  await expect(page.locator('.today-card')).toContainText('98.6');
});
