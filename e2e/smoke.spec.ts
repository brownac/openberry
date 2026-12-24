import { expect, test } from '@playwright/test';

test('caregiver signs up, adds a child, and logs a bottle', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible();

  await page.getByRole('link', { name: 'Create an account' }).click();
  await expect(page).toHaveURL(/\/signup$/);
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await expect(page.getByRole('heading', { name: 'Add your child' })).toBeVisible();
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('4 oz');
});
