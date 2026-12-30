import { expect, test } from '@playwright/test';

test('insights shows solids and medicine per-day averages', async ({ page }) => {
  const email = `e2e-insights-solids-meds-${Date.now()}@example.com`;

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
  await expect(page.locator('.recent-list')).toContainText('Banana');

  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await page.locator('#log-medicine input[name="label"]').fill('Vitamin D');
  await page.locator('#log-medicine').getByRole('button', { name: 'Save medicine' }).click();
  await expect(page.locator('.recent-list')).toContainText('Vitamin D');

  await page.goto('/insights');
  const solids = page.locator('.stat-card', { hasText: 'Solids / day' });
  await expect(solids).toBeVisible();
  await expect(solids).toContainText('0.1');
  await expect(solids).toContainText('Solid meals, last 7 days');

  const meds = page.locator('.stat-card', { hasText: 'Medicine / day' });
  await expect(meds).toBeVisible();
  await expect(meds).toContainText('0.1');
  await expect(meds).toContainText('Doses logged, last 7 days');
});
