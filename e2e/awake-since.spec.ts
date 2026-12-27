import { expect, test } from '@playwright/test';

function localInputValue(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

test('sleep tile shows awake duration after a logged sleep', async ({ page }) => {
  const email = `e2e-awake-${Date.now()}@example.com`;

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

  // Log a past sleep that ended 90 minutes ago and lasted 1 hour.
  const now = new Date();
  const ended = new Date(now.getTime() - 90 * 60 * 1000);
  const started = new Date(ended.getTime() - 60 * 60 * 1000);

  await page.locator('button.tile-plus[aria-label="Log a past sleep"]').click();
  const dialog = page.locator('#log-sleep');
  await expect(dialog).toBeVisible();
  await dialog.locator('input[name="started_at"]').fill(localInputValue(started));
  await dialog.locator('input[name="ended_at"]').fill(localInputValue(ended));
  await dialog.getByRole('button', { name: 'Save sleep' }).click();

  const sleepTile = page.locator('.tile-sleep');
  await expect(sleepTile).toContainText('Awake for');
  await expect(sleepTile).toContainText('last sleep 1h');
  // Should not show the old "Woke" phrasing.
  await expect(sleepTile).not.toContainText('Woke ');
});
