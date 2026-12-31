import { expect, test } from '@playwright/test';

test('export page shows child age and a Today link when viewing a past day', async ({ page }) => {
  const email = `e2e-export-context-${Date.now()}@example.com`;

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
  const sub = page.locator('.page-sub');
  await expect(sub).toContainText('Berry');
  await expect(sub).toContainText('12/20');
  // Age label is shown (Berry was born 2025-01-15, so on 2026-12-20 is ~23 months old).
  await expect(sub).toContainText(/\d+.*old/);

  const todayLink = page.locator('.page-actions').getByRole('link', { name: 'Jump to today', exact: true });
  await expect(todayLink).toBeVisible();
  await expect(todayLink).toHaveAttribute('href', '/reports/export');

  await todayLink.click();
  await expect(page).toHaveURL(/\/reports\/export$/);
  await expect(page.locator('.page-actions').getByRole('link', { name: 'Jump to today', exact: true })).toHaveCount(0);

  // Download section hint should mention the available export options.
  await expect(page.getByText('Save this day, a recent range, a custom range, or all logs for Berry as a file.')).toBeVisible();
});
