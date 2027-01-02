import { expect, test } from '@playwright/test';

test('reports day view shows longest sleep stretch for the selected day', async ({ page }) => {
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

  // Log two past sleeps (default 1-hour window each).
  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();
  await expect(page.locator('.recent-list')).toContainText('Sleep');

  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();
  await expect(page.locator('.recent-list li')).toHaveCount(2);

  await page.goto('/reports');
  const sleepCard = page.locator('#sleep-summary');
  await expect(sleepCard).toBeVisible();
  await expect(sleepCard).toContainText('Longest stretch');
  await expect(sleepCard).toContainText('1h');
});
