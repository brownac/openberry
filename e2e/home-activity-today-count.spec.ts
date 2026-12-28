import { expect, test } from '@playwright/test';

test('home activity tile shows today count', async ({ page }) => {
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

  // First activity.
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();
  await page.locator('#log-activity input[name="label"]').fill('Tummy time');
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  const activityTile = page.locator('button.tile-activity');
  await expect(activityTile).toContainText('Tummy time');
  await expect(activityTile).toContainText('1 activity today');

  // Second activity logged via API should bump the count while keeping latest summary.
  const now = new Date(Date.now() - 60 * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  const local = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}T${pad(now.getHours())}:${pad(now.getMinutes())}`;
  const res = await page.request.post('/events', {
    form: { kind: 'activity', at: local, label: 'Bath', note: '' },
  });
  expect(res.ok()).toBeTruthy();

  await page.goto('/app');
  await expect(page.locator('button.tile-activity')).toContainText('Tummy time');
  await expect(page.locator('button.tile-activity')).toContainText('2 activities today');
});
