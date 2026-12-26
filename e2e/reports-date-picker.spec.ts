import { expect, test } from '@playwright/test';

test('reports date picker jumps to a selected day', async ({ page }) => {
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

  // Log a past sleep so today has a log.
  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();
  await expect(page.locator('.recent-list')).toContainText('Sleep');

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await expect(page.locator('.logs-card')).toContainText('Sleep');

  // Jump to a day with no logs.
  await page.locator('#reports-date').fill('2024-06-01');
  await page.locator('.date-jump').getByRole('button', { name: 'Go' }).click();
  await expect(page).toHaveURL(/\/reports\?date=2024-06-01$/);
  await expect(page.locator('.date-pill')).toContainText('June 1');
  await expect(page.locator('.logs-card')).toContainText('No logs for this day.');

  // Jump back to today via the link.
  await page.getByRole('link', { name: 'Jump to today' }).click();
  await expect(page).toHaveURL(/\/reports$/);
  await expect(page.locator('.logs-card')).toContainText('Sleep');
});

test('reports clamps future dates to today', async ({ page }) => {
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

  await page.goto('/reports?date=2099-01-01');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  // Future dates are clamped to today, so the "Jump to today" link should not appear.
  await expect(page.getByRole('link', { name: 'Jump to today' })).toHaveCount(0);
  await expect(page.getByRole('link', { name: 'Next day' })).toHaveCount(0);
});
