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

  const summary = page.locator('#today-summary-text');
  await expect(summary).toHaveText(/Berry — Today so far/);
  await expect(summary).toHaveText(/Sleep:/);
  await expect(summary).toHaveText(/Feeds:/);

  await page.getByRole('button', { name: 'Copy summary' }).click();
  await expect(page.locator('#toast')).toContainText("Today's summary copied.");
});
