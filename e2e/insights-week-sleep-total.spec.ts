import { expect, test } from '@playwright/test';

test('insights shows weekly sleep total', async ({ page }) => {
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

  // Log a past sleep using the default 1-hour window.
  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();

  await expect(page.locator('.recent-list')).toContainText('Sleep');

  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Sleep rhythm' })).toBeVisible();
  await expect(page.locator('.week-card')).toContainText('total');
  await expect(page.locator('.week-card')).toContainText('1h total');
  await expect(page.locator('.week-card')).toContainText('8m avg/day');
});
