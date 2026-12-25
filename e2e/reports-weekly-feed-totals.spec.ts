import { expect, test } from '@playwright/test';

test('reports shows weekly nursing time and bottle volume totals', async ({ page }) => {
  const email = `e2e-week-feed-totals-${Date.now()}@example.com`;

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

  // Log a bottle (4 oz default metric off).
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Log a nursing session via the timer save endpoint (10 min left + 5 min right).
  const now = Math.floor(Date.now() / 1000);
  const res = await page.request.post('/nursing/save', {
    form: {
      started_ts: String(now - 900),
      ended_ts: String(now),
      left_seconds: '600',
      right_seconds: '300',
    },
  });
  expect(res.ok()).toBeTruthy();

  await page.goto('/reports');
  const weekCard = page.locator('.week-card');
  await expect(weekCard).toContainText('This week:');
  await expect(weekCard).toContainText('feed');
  await expect(weekCard).toContainText('15m nursed');
  await expect(weekCard).toContainText('4 oz bottled');
});
