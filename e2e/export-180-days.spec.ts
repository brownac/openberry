import { expect, test } from '@playwright/test';

test('export page offers last 180 day CSV and JSON downloads', async ({ page }) => {
  const email = `e2e-export-180-${Date.now()}@example.com`;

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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports/export');

  const csv180 = page.getByRole('link', { name: 'Last 180 days CSV' });
  const json180 = page.getByRole('link', { name: 'Last 180 days JSON' });
  await expect(csv180).toBeVisible();
  await expect(json180).toBeVisible();
  await expect(csv180).toHaveAttribute('href', '/export.csv?days=180');
  await expect(json180).toHaveAttribute('href', '/export.json?days=180');

  const csvResponse = await page.request.get('/export.csv?days=180');
  expect(csvResponse.ok()).toBeTruthy();
  expect(csvResponse.headers()['content-disposition']).toContain('last-180-days.csv');
  const csv = await csvResponse.text();
  expect(csv).toContain(',bottle,');

  const jsonResponse = await page.request.get('/export.json?days=180');
  expect(jsonResponse.ok()).toBeTruthy();
  expect(jsonResponse.headers()['content-disposition']).toContain('last-180-days.json');
  const json = await jsonResponse.json();
  expect(json.some((e: any) => e.kind === 'bottle')).toBeTruthy();
});
