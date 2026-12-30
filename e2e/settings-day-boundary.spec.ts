import { expect, test } from '@playwright/test';

test('family owner sets a report day boundary and Reports shows the day window', async ({ page }) => {
  const email = `e2e-day-boundary-${Date.now()}@example.com`;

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

  await page.goto('/reports');
  await expect(page.locator('.page-sub')).not.toContainText('Day window');

  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Tracking' }).click();
  await page.locator('select[name="day_start_hour"]').selectOption('4');
  await page.locator('form:has(select[name="day_start_hour"]) button[type="submit"]').click();
  await expect(page).toHaveURL(/\/settings$/);

  await page.goto('/reports');
  await expect(page.locator('.page-sub')).toContainText('Day window 4:00 AM – 4:00 AM');

  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Tracking' }).click();
  await expect(page.locator('select[name="day_start_hour"]')).toHaveValue('4');
  await page.locator('select[name="day_start_hour"]').selectOption('0');
  await page.locator('form:has(select[name="day_start_hour"]) button[type="submit"]').click();
  await page.goto('/reports');
  await expect(page.locator('.page-sub')).not.toContainText('Day window');
});
