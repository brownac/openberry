import { expect, test } from '@playwright/test';

test('export page offers last 7/14/30/90 day CSV and JSON downloads', async ({ page }) => {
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

  const form = page.locator('form[data-export-form]');
  const range = form.getByLabel('Date range');
  const format = form.getByLabel('Format');
  for (const value of ['7', '14', '30', '90', '180', '365']) {
    await expect(range.locator(`option[value="${value}"]`)).toHaveCount(1);
  }
  for (const value of ['csv', 'json']) {
    await expect(format.locator(`option[value="${value}"]`)).toHaveCount(1);
  }
  await range.selectOption('7');
  await format.selectOption('csv');
  const [csv7Download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(csv7Download.suggestedFilename()).toBe('openberry-berry-logs-last-7-days.csv');
  await format.selectOption('json');
  const [json7Download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(json7Download.suggestedFilename()).toBe('openberry-berry-logs-last-7-days.json');

  const csvResponse = await page.request.get('/export?range=7&format=csv');
  expect(csvResponse.ok()).toBeTruthy();
  expect(csvResponse.headers()['content-type']).toContain('text/csv');
  expect(csvResponse.headers()['content-disposition']).toContain('last-7-days.csv');
  const csv = await csvResponse.text();
  expect(csv).toContain('Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC)');
  expect(csv).toContain(',bottle,');

  const jsonResponse = await page.request.get('/export?range=7&format=json');
  expect(jsonResponse.ok()).toBeTruthy();
  expect(jsonResponse.headers()['content-type']).toContain('application/json');
  expect(jsonResponse.headers()['content-disposition']).toContain('last-7-days.json');
  const json = await jsonResponse.json();
  expect(Array.isArray(json)).toBeTruthy();
  expect(json.some((e: any) => e.kind === 'bottle')).toBeTruthy();

  const csv14Response = await page.request.get('/export.csv?days=14');
  expect(csv14Response.ok()).toBeTruthy();
  expect(csv14Response.headers()['content-disposition']).toContain('last-14-days.csv');
  const csv14Text = await csv14Response.text();
  expect(csv14Text).toContain(',bottle,');

  const json14Response = await page.request.get('/export.json?days=14');
  expect(json14Response.ok()).toBeTruthy();
  expect(json14Response.headers()['content-disposition']).toContain('last-14-days.json');
  const json14Body = await json14Response.json();
  expect(json14Body.some((e: any) => e.kind === 'bottle')).toBeTruthy();

  const csv30Response = await page.request.get('/export.csv?days=30');
  expect(csv30Response.ok()).toBeTruthy();
  expect(csv30Response.headers()['content-disposition']).toContain('last-30-days.csv');

  const csv90Response = await page.request.get('/export.csv?days=90');
  expect(csv90Response.ok()).toBeTruthy();
  expect(csv90Response.headers()['content-disposition']).toContain('last-90-days.csv');
  const csv90Text = await csv90Response.text();
  expect(csv90Text).toContain(',bottle,');

  const json90Response = await page.request.get('/export.json?days=90');
  expect(json90Response.ok()).toBeTruthy();
  expect(json90Response.headers()['content-disposition']).toContain('last-90-days.json');
  const json90Body = await json90Response.json();
  expect(json90Body.some((e: any) => e.kind === 'bottle')).toBeTruthy();

});
