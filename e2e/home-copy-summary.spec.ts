import { expect, test } from '@playwright/test';

test('home shows a copyable today summary', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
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

  const todayCard = page.locator('.today-card');
  await todayCard.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export/);

  const summary = page.locator('#report-summary-text');
  const text = await summary.inputValue();
  expect(text).toContain('Berry —');
  expect(text).toContain('Sleep:');
  expect(text).toContain('Feeds:');

  await page.getByRole('button', { name: 'Share summary' }).click();
  await expect(page.locator('#toast')).toContainText('Day summary copied.');
});
