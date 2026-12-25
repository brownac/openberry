import { expect, test } from '@playwright/test';

test('home nursing tile shows today total nursing time', async ({ page }) => {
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

  const now = new Date(Date.now() - 20 * 60 * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  const local = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}T${pad(now.getHours())}:${pad(now.getMinutes())}`;

  const res = await page.request.post('/events', {
    form: {
      kind: 'nursing',
      started_at: local,
      left_minutes: '5',
      right_minutes: '10',
      note: '',
    },
  });
  expect(res.ok()).toBeTruthy();

  await page.goto('/app');
  const nursingTile = page.locator('article.tile-nursing');
  await expect(nursingTile).toContainText('15m today');
  await expect(nursingTile).toContainText('L 5m · R 10m');
});

test('home nursing tile today total ignores sessions that started yesterday', async ({ page }) => {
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

  const pad = (n: number) => String(n).padStart(2, '0');
  const fmt = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

  // Yesterday session (fully yesterday) should not count toward today's total.
  const yesterday = new Date(Date.now() - 26 * 60 * 60 * 1000);
  yesterday.setMinutes(0, 0, 0);
  const resYesterday = await page.request.post('/events', {
    form: {
      kind: 'nursing',
      started_at: fmt(yesterday),
      left_minutes: '10',
      right_minutes: '10',
      note: '',
    },
  });
  expect(resYesterday.ok()).toBeTruthy();

  // Today session should count.
  const today = new Date(Date.now() - 20 * 60 * 1000);
  const resToday = await page.request.post('/events', {
    form: {
      kind: 'nursing',
      started_at: fmt(today),
      left_minutes: '3',
      right_minutes: '4',
      note: '',
    },
  });
  expect(resToday.ok()).toBeTruthy();

  await page.goto('/app');
  const nursingTile = page.locator('article.tile-nursing');
  await expect(nursingTile).toContainText('7m today');
  await expect(nursingTile).not.toContainText('27m today');
});
