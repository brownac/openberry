import { expect, test } from '@playwright/test';

test('bottle dialog remembers last amount and milk type', async ({ page }) => {
  const email = `e2e-remember-bottle-${Date.now()}@example.com`;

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
  await page.locator('#bottle-amount').fill('5');
  await page.locator('#log-bottle select[name="subtype"]').selectOption('formula');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('5 oz');
  await expect(page.locator('.recent-list')).toContainText('Formula');

  // Reopen: last values should be prefilled.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await expect(page.locator('#bottle-amount')).toHaveValue('5');
  await expect(page.locator('#log-bottle select[name="subtype"]')).toHaveValue('formula');
});
