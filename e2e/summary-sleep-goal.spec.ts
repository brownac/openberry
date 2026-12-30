import { expect, test } from '@playwright/test';

test('sleep goal appears in export day summary', async ({ page }) => {
  const email = `e2e-summary-goal-${Date.now()}@example.com`;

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

  // Set a custom sleep goal.
  await page.goto('/settings');
  await page.getByText('Edit Berry').click();
  await page.locator('input[name="sleep_goal_day_hours"]').fill('12');
  await page.locator('input[name="sleep_goal_night_hours"]').fill('10');
  await page.locator('form:has(input[name="sleep_goal_day_hours"]) button[type="submit"]').click();
  await expect(page).toHaveURL(/\/settings#family$/);

  // Day summary (export page) includes the goal.
  await page.goto('/reports/export');
  const summary = page.locator('#report-summary-text');
  await expect(summary).toBeAttached();
  const text = await summary.inputValue();
  expect(text).toContain('🌙 Goal:');
  expect(text).toContain('Day sleep 0m of 12h goal');
  expect(text).toContain('Night sleep 0m of 10h goal');
});
