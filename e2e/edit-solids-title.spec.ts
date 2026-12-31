import { expect, test } from '@playwright/test';

test('editing a solids log shows a translated meal title', async ({ page }) => {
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

  await page.locator('button.tile-solids').click();
  await expect(page.locator('#log-solids')).toBeVisible();
  await page.locator('#log-solids input[name="label"]').fill('Banana');
  await page.locator('#log-solids').getByRole('button', { name: 'Save meal' }).click();
  await expect(page.getByText('Meal logged.')).toBeVisible();

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline', exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Edit Solids log' }).click();
  await expect(page.locator('#edit-event-title')).toHaveText('Edit meal');
});
