import { expect, test } from '@playwright/test';

test('insights shows average feed interval', async ({ page }) => {
  const email = `e2e-insights-feed-interval-${Date.now()}@example.com`;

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

  const fmt = (d: Date) => {
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  };

  // Log first bottle 3 hours ago.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  const at1 = page.locator('#log-bottle input[name="at"]');
  const base = new Date(await at1.inputValue());
  const t1 = new Date(base.getTime() - 3 * 60 * 60 * 1000);
  const t2 = new Date(base.getTime() - 1 * 60 * 1000); // 2h after t1
  await at1.fill(fmt(t1));
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  // Log second bottle 1 hour ago (2h interval).
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#log-bottle input[name="at"]').fill(fmt(t2));
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/insights');
  const card = page.locator('.stat-card', { hasText: 'Avg feed interval' });
  await expect(card).toBeVisible();
  await expect(card).toContainText('2h');
  await expect(card).toContainText('1 interval across 2 feeds');
});
