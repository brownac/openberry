import { expect, test } from '@playwright/test';

test('caregiver can undo an accidental log delete before it is sent', async ({ page }) => {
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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Delete, then undo within the grace period.
  await page.getByRole('button', { name: 'Delete Bottle log' }).click();
  const undoBar = page.locator('#undo-delete-bar');
  await expect(undoBar).toBeVisible();
  await expect(undoBar).toContainText('Log will be deleted');
  await undoBar.getByRole('button', { name: 'Undo' }).click();
  await expect(undoBar).toBeHidden();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Reload confirms the delete was never sent.
  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Delete and let the grace period expire.
  await page.getByRole('button', { name: 'Delete Bottle log' }).click();
  await expect(undoBar).toBeVisible();
  await expect(page.locator('.recent-list')).toContainText('Bottle'); // still visible during grace period
  await page.waitForTimeout(5500);
  await expect(page.locator('.recent-card')).toContainText('Nothing logged yet');
  await expect(page.locator('.recent-list')).toHaveCount(0);

  await page.reload();
  await expect(page.locator('.recent-card')).toContainText('Nothing logged yet');
  await expect(page.locator('.recent-list')).toHaveCount(0);
});
