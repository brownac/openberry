import { expect, test } from '@playwright/test';

test('insights page can download a weekly summary text file', async ({ page }) => {
  const email = `e2e-insights-dl-${Date.now()}@example.com`;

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

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link', { name: 'Download summary' }).click(),
  ]);

  const suggested = download.suggestedFilename();
  expect(suggested).toMatch(/insights-summary\.txt$/);

  const path = await download.path();
  expect(path).toBeTruthy();
  const fs = await import('fs');
  const content = fs.readFileSync(path!, 'utf-8');
  expect(content).toContain('Berry');
  expect(content).toContain('Last 7 days');
});
