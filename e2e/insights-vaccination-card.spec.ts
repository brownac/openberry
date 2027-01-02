import { expect, test } from '@playwright/test';

test('insights shows vaccinations per-day average', async ({ page }) => {
  const email = `e2e-insights-vax-${Date.now()}@example.com`;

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

  await page.locator('button.tile-vaccination').click();
  await expect(page.locator('#log-vaccination')).toBeVisible();
  await page.locator('#log-vaccination input[name="label"]').fill('Hepatitis B');
  await page.locator('#log-vaccination').getByRole('button', { name: 'Save vaccination' }).click();
  await expect(page.locator('.recent-list')).toContainText('Hepatitis B');

  await page.goto('/insights');
  const card = page.locator('.stat-card', { hasText: 'Vaccinations / day' });
  await expect(card).toBeVisible();
  await expect(card).toContainText('0.1');
  await expect(card).toContainText('Vaccinations logged, last 7 days');
});
