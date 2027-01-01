import { expect, test } from '@playwright/test';

test('export page supports custom date range CSV and JSON downloads', async ({ page }) => {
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

  // Log a bottle so there is data in range.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports/export');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();
  await expect(page.getByText('Custom date range')).toBeVisible();
  await expect(page.getByLabel('Start date')).toBeVisible();
  await expect(page.getByLabel('End date')).toBeVisible();

  const start = '2026-12-01';
  const end = '2026-12-31';

  const csvResponse = await page.request.get(`/export.csv?start=${start}&end=${end}`);
  expect(csvResponse.ok()).toBeTruthy();
  expect(csvResponse.headers()['content-type']).toContain('text/csv');
  expect(csvResponse.headers()['content-disposition']).toContain(`openberry-berry-logs-${start}-to-`);
  expect(csvResponse.headers()['content-disposition']).toContain('.csv');
  const csv = await csvResponse.text();
  expect(csv).toContain('Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC)');
  expect(csv).toContain(',bottle,');

  const jsonResponse = await page.request.get(`/export.json?start=${start}&end=${end}`);
  expect(jsonResponse.ok()).toBeTruthy();
  expect(jsonResponse.headers()['content-type']).toContain('application/json');
  expect(jsonResponse.headers()['content-disposition']).toContain(`openberry-berry-logs-${start}-to-`);
  expect(jsonResponse.headers()['content-disposition']).toContain('.json');
  const json = await jsonResponse.json();
  expect(Array.isArray(json)).toBeTruthy();
  expect(json.some((e: any) => e.kind === 'bottle')).toBeTruthy();

  // The form buttons are present for manual use.
  await expect(page.getByRole('button', { name: 'Export range CSV' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Export range JSON' })).toBeVisible();
});
