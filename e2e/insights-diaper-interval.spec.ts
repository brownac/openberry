import { expect, test } from '@playwright/test';

test('insights shows average diaper interval', async ({ page }) => {
  const email = `e2e-insights-diaper-interval-${Date.now()}@example.com`;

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

  // Log two diaper changes 2 hours apart so the interval is measurable.
  await page.goto('/app');
  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper input[name="at"]').fill('2026-12-30T08:00');
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.locator('button.tile-diaper').click();
  const dialog = page.locator('#log-diaper');
  await expect(dialog).toBeVisible();
  await dialog.locator('input[name="at"]').fill('2026-12-30T10:00');
  await dialog.getByRole('button', { name: 'Save diaper' }).click();
  await expect(dialog).toBeHidden();

  await page.goto('/insights');
  const card = page.locator('.stat-card', { hasText: 'Avg diaper interval' });
  await expect(card).toBeVisible();
  await expect(card).toContainText('2h');
  await expect(card).toContainText('interval across 2 diaper changes');
});
