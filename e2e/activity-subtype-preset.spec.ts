import { expect, test } from '@playwright/test';

test('caregiver can log an activity with a subtype', async ({ page }) => {
  const email = `e2e-activity-${Date.now()}@example.com`;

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

  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();

  await page.locator('#log-activity input[name="label"]').fill('Bath time');
  await page.locator('#log-activity input[name="subtype"]').fill('Bath time');
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  await expect(page.locator('.recent-list')).toContainText('Bath time');
});
