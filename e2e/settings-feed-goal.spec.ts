import { expect, test } from '@playwright/test';

test('caregiver sets a daily bottle goal and sees progress on Today and Reports', async ({ page }) => {
  const email = `e2e-feed-goal-${Date.now()}@example.com`;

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

  await page.goto('/settings');
  await expect(page.locator('.child-list')).toContainText('No daily bottle goal set');
  await page.getByText('Edit Berry').click();
  await page.locator('input[name="feed_goal"]').fill('20');
  await page.locator('form:has(input[name="feed_goal"]) button[type="submit"]').click();
  await expect(page).toHaveURL(/\/settings#family$/);
  await expect(page.locator('.child-list')).toContainText('Daily bottle goal: 20 oz');
  await page.reload();
  await expect(page.locator('.child-list')).toContainText('Daily bottle goal: 20 oz');

  await page.goto('/app');
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  await expect(page.locator('button.tile-bottle')).toContainText('4 oz / 20 oz today');
  await expect(page.locator('.today-card')).toContainText('4 oz / 20 oz today');

  await page.goto('/reports');
  await expect(page.locator('.summary-grid')).toContainText('4 oz / 20 oz today');

  await page.goto('/settings');
  await page.getByText('Edit Berry').click();
  await page.locator('input[name="feed_goal"]').fill('');
  await page.locator('form:has(input[name="feed_goal"]) button[type="submit"]').click();
  await expect(page).toHaveURL(/\/settings#family$/);
  await expect(page.locator('.child-list')).toContainText('No daily bottle goal set');
});
