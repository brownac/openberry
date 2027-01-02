import { expect, test } from '@playwright/test';

test('export page shows total log count for the selected child', async ({ page }) => {
  const email = `e2e-export-total-count-${Date.now()}@example.com`;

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
  await expect(page.locator('.recent-list li')).toHaveCount(1);

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('2');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list li')).toHaveCount(2);

  await page.goto('/reports/export');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();
  const count = page.locator('[data-all-logs-count]');
  await expect(count).toBeVisible();
  await expect(count).toContainText('2 logs total for this child');
});
