import { expect, test } from '@playwright/test';

test('reports day navigation preserves the kind filter', async ({ page }) => {
  const email = `e2e-kind-nav-${Date.now()}@example.com`;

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

  // Create logs so the kind filter options exist.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.goto('/reports');
  await page.locator('#log-kind').selectOption('diaper');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);

  await page.getByRole('link', { name: 'Previous day' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);
  await expect(page.locator('#log-kind')).toHaveValue('diaper');

  // Next day keeps the same filter.
  await page.getByRole('link', { name: 'Next day' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);
  await expect(page.locator('#log-kind')).toHaveValue('diaper');
});
