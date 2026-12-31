import { expect, test } from '@playwright/test';

test('export page has previous/next day navigation and shows event count', async ({ page }) => {
  const email = `e2e-export-day-nav-${Date.now()}@example.com`;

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

  await page.goto('/reports/export?date=2026-12-20');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();

  // Subhead includes the event count for the day.
  await expect(page.locator('.page-sub')).toContainText(/\d+ events?/);

  // Previous/next day controls navigate the export page by date.
  const prev = page.getByRole('link', { name: 'Previous day', exact: true });
  const next = page.getByRole('link', { name: 'Next day', exact: true });
  await expect(prev).toBeVisible();
  await expect(prev).toHaveAttribute('href', '/reports/export?date=2026-12-19');
  await expect(next).toBeVisible();
  await expect(next).toHaveAttribute('href', '/reports/export?date=2026-12-21');

  await prev.click();
  await expect(page).toHaveURL(/\/reports\/export\?date=2026-12-19$/);
  await expect(page.locator('.page-sub')).toContainText('12/19');

  await page.getByRole('link', { name: 'Next day', exact: true }).click();
  await expect(page).toHaveURL(/\/reports\/export\?date=2026-12-20$/);
});
