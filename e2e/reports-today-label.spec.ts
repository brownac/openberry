import { expect, test } from '@playwright/test';

test('reports date pill labels today and yesterday', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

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

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await expect(page.locator('.date-pill')).toContainText('Today ·');

  // Go to yesterday via the previous-day arrow and confirm the label.
  await page.getByRole('link', { name: 'Previous day' }).click();
  await expect(page).toHaveURL(/\/reports\?date=/);
  await expect(page.locator('.date-pill')).toContainText('Yesterday ·');
  await expect(page.getByRole('link', { name: 'Jump to today' })).toBeVisible();
});
