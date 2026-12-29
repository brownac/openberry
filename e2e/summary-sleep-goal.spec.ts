import { expect, test } from '@playwright/test';

test('sleep goal appears in copied home and report summaries', async ({ page }) => {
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

  // Home "Today so far" summary text includes the goal.
  await page.goto('/app');
  const homeSummary = page.locator('#today-summary-text');
  await expect(homeSummary).toContainText('🌙 Goal:');
  await expect(homeSummary).toContainText('Day sleep 0m of 12h goal');
  await expect(homeSummary).toContainText('Night sleep 0m of 10h goal');

  // Reports day summary text includes the goal.
  await page.goto('/reports');
  const reportSummary = page.locator('#report-summary-text');
  await expect(reportSummary).toContainText('🌙 Goal:');
  await expect(reportSummary).toContainText('Day sleep 0m of 12h goal');
  await expect(reportSummary).toContainText('Night sleep 0m of 10h goal');
});
