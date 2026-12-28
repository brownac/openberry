import { expect, test } from '@playwright/test';

test('caregiver signs up, adds a child, and logs an activity with a subtype', async ({ page }) => {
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

  // Look for the Activity tile and log an activity with a subtype
  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();
  await page.locator('#log-activity input[name="label"]').fill('Tummy time');
  await page.locator('#log-activity input[name="subtype"]').fill('Tummy time');
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  await expect(page.locator('.recent-list')).toContainText('Tummy time');
  await expect(page.locator('.recent-list')).toContainText('Tummy time');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Tummy time');
  await expect(page.locator('.recent-list')).toContainText('Tummy time');
});

test('caregiver can log an activity without a subtype', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver 2');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await expect(page.getByRole('heading', { name: 'Add your child' })).toBeVisible();
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();

  await expect(page).toHaveURL(/\/app$/);

  // Look for the Activity tile and log an activity without a subtype
  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();
  await page.locator('#log-activity input[name="label"]').fill('Bathtime');
  // Leave subtype empty
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  // Activity should appear with just the label, no subtype
  await expect(page.locator('.recent-list')).toContainText('Bathtime');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bathtime');
});