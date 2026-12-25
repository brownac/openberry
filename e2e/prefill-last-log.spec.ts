import { expect, test } from '@playwright/test';

test('bottle and pumping dialogs prefill from last log', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await page.getByRole('link', { name: 'Create an account' }).click();
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  // Log a bottle with a specific amount and type.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('5');
  await page.locator('#log-bottle select[name="subtype"]').selectOption('formula');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Reopen bottle dialog - should prefill last values.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await expect(page.locator('#bottle-amount')).toHaveValue('5');
  await expect(page.locator('#log-bottle select[name="subtype"]')).toHaveValue('formula');
  await page.locator('#log-bottle .icon-btn[data-close-dialog]').click();

  // Log a pumping amount, then confirm prefill.
  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await page.locator('#pumping-amount').fill('3.5');
  await page.locator('#log-pumping').getByRole('button', { name: 'Save pumping' }).click();
  await expect(page.locator('.recent-list')).toContainText('Pumping');

  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await expect(page.locator('#pumping-amount')).toHaveValue('3.5');
});
