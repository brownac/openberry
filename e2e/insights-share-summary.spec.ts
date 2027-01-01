import { expect, test } from '@playwright/test';

test('insights share summary falls back to copy when Web Share is unavailable', async ({ page }) => {
  const email = `e2e-insights-share-${Date.now()}@example.com`;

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

  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export/);

  const shareButton = page.getByRole('button', { name: 'Share insights summary' });
  await expect(shareButton).toBeVisible();

  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await shareButton.click();
  await expect(page.locator('#toast')).toContainText('Insights summary copied.');
});
