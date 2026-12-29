import { expect, test } from '@playwright/test';

test('insights shows diaper wet/dirty breakdown', async ({ page }) => {
  const email = `e2e-insights-diaper-${Date.now()}@example.com`;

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

  // Log a wet diaper.
  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper input[name="subtype"][value="wet"]').check();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Wet');

  // Log a dirty diaper.
  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper input[name="subtype"][value="dirty"]').check();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Dirty');

  await page.goto('/insights');
  const diaperCard = page.locator('.stat-card', { hasText: 'Diapers / day' });
  await expect(diaperCard).toBeVisible();
  await expect(diaperCard).toContainText('2 changes');
  await expect(diaperCard).toContainText('1 wet');
  await expect(diaperCard).toContainText('1 dirty');
});
