import { expect, test } from '@playwright/test';

test('reports shows weekly feed and diaper totals', async ({ page }) => {
  const email = `e2e-week-totals-${Date.now()}@example.com`;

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

  // Log a bottle (feed).
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  // Log a diaper.
  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper input[name="subtype"][value="wet"]').check();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Wet');

  await page.goto('/reports');
  const weekCard = page.locator('.week-card');
  await expect(weekCard).toContainText('This week:');
  await expect(weekCard).toContainText('1 feed');
  await expect(weekCard).toContainText('1 diaper');
});
