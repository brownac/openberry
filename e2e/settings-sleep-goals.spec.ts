import { expect, test } from '@playwright/test';

test('caregiver saves per-child sleep goals and SweetSpot uses them', async ({ page }) => {
  const email = `e2e-sleep-goals-${Date.now()}@example.com`;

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

  // The default state is the age-based SweetSpot window.
  await expect(page.locator('.sweetspot-meta')).toContainText('Typical wake window');
  await expect(page.locator('.sweetspot-goal')).toHaveCount(0);

  await page.goto('/settings');
  await expect(page.locator('[data-sleep-plan-status]')).toHaveText('Using age-based default');
  await page.getByText('Edit Berry').click();
  await page.locator('input[name="sleep_goal_day_hours"]').fill('12');
  await page.locator('input[name="sleep_goal_night_hours"]').fill('10');
  await page.locator('input[name="wake_window_override_minutes"]').fill('120');
  await page.locator('form:has(input[name="sleep_goal_day_hours"]) button[type="submit"]').click();

  await expect(page).toHaveURL(/\/settings#family$/);
  await expect(page.locator('.child-list')).toContainText('Custom sleep plan');
  await page.reload();
  await expect(page.locator('.child-list')).toContainText('Custom sleep plan');
  await expect(page.locator('[data-sleep-plan-status]')).toHaveText('Custom sleep plan');

  // SweetSpot uses the custom wake window and shows goal progress.
  await page.goto('/app');
  const meta = page.locator('.sweetspot-meta');
  await expect(meta).toContainText('Custom wake window 2h');
  await expect(page.locator('.sweetspot-goal')).toContainText('Day sleep 0m of 12h goal');
  await expect(page.locator('.sweetspot-goal')).toContainText('Night sleep 0m of 10h goal');

  // Reports show the same goal targets for the selected day.
  await page.goto('/reports');
  const sleepCard = page.locator('#sleep-summary');
  await expect(sleepCard).toContainText('Day sleep 0m of 12h goal');
  await expect(sleepCard).toContainText('Night sleep 0m of 10h goal');

  // Clearing the fields returns to the age-based default.
  await page.goto('/settings');
  await page.getByText('Edit Berry').click();
  await page.locator('input[name="sleep_goal_day_hours"]').fill('');
  await page.locator('input[name="sleep_goal_night_hours"]').fill('');
  await page.locator('input[name="wake_window_override_minutes"]').fill('');
  await page.locator('form:has(input[name="sleep_goal_day_hours"]) button[type="submit"]').click();
  await expect(page).toHaveURL(/\/settings#family$/);
  await expect(page.locator('.child-list')).toContainText('Using age-based default');
});
