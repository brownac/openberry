import { expect, test } from '@playwright/test';

test('home diaper tile shows today wet/dirty breakdown', async ({ page }) => {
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

  const diaperTile = page.locator('button.tile-diaper');

  // Log a wet diaper via the UI.
  await diaperTile.click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper').getByRole('radio', { name: 'Wet', exact: true }).check();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();

  await expect(diaperTile).toContainText('Wet');
  await expect(diaperTile).toContainText('1 wet today');

  // Log a dirty diaper (via request) and confirm the tile shows the combined breakdown.
  const now = new Date(Date.now() - 60 * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  const local = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}T${pad(now.getHours())}:${pad(now.getMinutes())}`;
  const res = await page.request.post('/events', {
    form: { kind: 'diaper', at: local, subtype: 'dirty', note: '' },
  });
  expect(res.ok()).toBeTruthy();

  await page.goto('/app');
  // The breakdown reflects both diapers logged today.
  await expect(page.locator('button.tile-diaper')).toContainText('1 wet, 1 dirty today');
});
