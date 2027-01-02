import { expect, test } from '@playwright/test';

test('visit summary shows approximate WHO growth percentiles when sex is set', async ({ page }) => {
  const email = `e2e-visit-percentiles-${Date.now()}@example.com`;
  const now = new Date();
  const birth = new Date(now.getFullYear(), now.getMonth() - 6, 15);
  const pad = (value: number) => String(value).padStart(2, '0');
  const birthDate = `${birth.getFullYear()}-${pad(birth.getMonth() + 1)}-15`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill(birthDate);
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.locator('button.tile-growth').click();
  await expect(page.locator('#log-growth')).toBeVisible();
  await page.locator('#log-growth input[name="weight"]').fill('16');
  await page.locator('#log-growth input[name="height"]').fill('26');
  await page.locator('#log-growth').getByRole('button', { name: 'Save growth' }).click();
  await expect(page.locator('.recent-list')).toContainText('Weight');

  // Without sex the visit summary shows a hint instead of percentiles.
  await page.goto('/reports/visit');
  await expect(page.locator('.visit-growth-percentile-hint')).toContainText("Set the child's sex");

  // Set the child's sex in Settings.
  await page.goto('/settings');
  const details = page.locator('details.child-edit-details').first();
  await details.locator('summary').click();
  await details.locator('select[name="sex"]').selectOption('male');
  await details.getByRole('button', { name: 'Save' }).click();
  await expect(page).toHaveURL(/\/settings/);

  await page.goto('/reports/visit');
  const percentiles = page.locator('.visit-growth-percentiles');
  await expect(percentiles).toBeVisible();
  await expect(percentiles.locator('li')).toHaveCount(2);
  await expect(percentiles).toContainText('Weight');
  await expect(percentiles).toContainText('Height');
  await expect(percentiles).toContainText('percentile');
  await expect(page.locator('section.card', { has: percentiles })).toContainText(
    'not medical advice'
  );
});
