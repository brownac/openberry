import { expect, test } from '@playwright/test';

test('visit summary shows bottle count and volume', async ({ page }) => {
  const email = `e2e-visit-bottle-${Date.now()}@example.com`;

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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('#toast')).toContainText('Bottle saved.');

  await page.goto('/reports/visit?range=7');
  await expect(page.getByRole('heading', { name: 'Pediatrician visit summary' })).toBeVisible();

  const feedsCard = page.locator('.visit-totals .summary-card', { hasText: 'Feeds' });
  await expect(feedsCard).toBeVisible();
  await expect(feedsCard).toContainText('1 bottle');
  await expect(feedsCard).toContainText('total');
});
