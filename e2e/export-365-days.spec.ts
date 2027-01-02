import { expect, test } from '@playwright/test';

test('export page offers last 365 day CSV and JSON downloads', async ({ page }) => {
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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports/export');

  const form = page.locator('form[data-export-form]');
  const range = form.getByLabel('Date range');
  const format = form.getByLabel('Format');
  await expect(range.locator('option[value="365"]')).toHaveText('Last 365 days');
  await range.selectOption('365');
  await format.selectOption('csv');
  const [csvDownload] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(csvDownload.suggestedFilename()).toBe('openberry-berry-logs-last-365-days.csv');
  await format.selectOption('json');
  const [jsonDownload] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(jsonDownload.suggestedFilename()).toBe('openberry-berry-logs-last-365-days.json');

  const csvResponse = await page.request.get('/export?range=365&format=csv');
  expect(csvResponse.ok()).toBeTruthy();
  expect(csvResponse.headers()['content-disposition']).toContain('last-365-days.csv');
  const csv = await csvResponse.text();
  expect(csv).toContain(',bottle,');

  const jsonResponse = await page.request.get('/export?range=365&format=json');
  expect(jsonResponse.ok()).toBeTruthy();
  expect(jsonResponse.headers()['content-disposition']).toContain('last-365-days.json');
  const json = await jsonResponse.json();
  expect(json.some((e: any) => e.kind === 'bottle')).toBeTruthy();

  // Regression: summary TXT for 365-day range must not be clamped to 90 days.
  await format.selectOption('txt');
  const [txtDownload] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  const txtName = txtDownload.suggestedFilename();
  expect(txtName).toContain('-visit-');
  expect(txtName).toMatch(/\.txt$/);
  const txtResponse = await page.request.get('/export?range=365&format=txt');
  expect(txtResponse.ok()).toBeTruthy();
  const disp = txtResponse.headers()['content-disposition'] || '';
  // Full 365-day window should start ~364 days ago, not ~89 days ago.
  const m = disp.match(/visit-(\d{4}-\d{2}-\d{2})-to-(\d{4}-\d{2}-\d{2})\.txt/);
  expect(m).toBeTruthy();
  const start = new Date(m![1] + 'T00:00:00Z');
  const end = new Date(m![2] + 'T00:00:00Z');
  const days = Math.round((end.getTime() - start.getTime()) / 86400000) + 1;
  expect(days).toBeGreaterThan(300);
});
