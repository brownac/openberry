import { expect, test } from '@playwright/test';

test('a log created offline is queued and synced once on reconnect', async ({ page, context }) => {
  const email = `e2e-offline-queue-${Date.now()}@example.com`;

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
  await page.locator('#bottle-amount').fill('3');

  await context.setOffline(true);
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  const queue = page.locator('#offline-queue');
  await expect(queue).toBeVisible();
  await expect(queue).toContainText('Bottle');
  await expect(queue).toContainText('Waiting to sync');

  await context.setOffline(false);
  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('3 oz');

  // A page reload and a second online pass must not duplicate the log.
  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list .recent-item')).toHaveCount(1);
});
