import { expect, test } from '@playwright/test';

test('visit summary exports selected date range as CSV and JSON', async ({ page }) => {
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

  // Visit export actions live on the Export & share page.
  await page.goto('/reports/export?range=7');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();

  const visitCard = page.locator('section.card', { has: page.getByRole('heading', { name: 'Pediatrician visit summary' }) });

  const csvLink = visitCard.getByRole('link', { name: 'Export range CSV' });
  await expect(csvLink).toBeVisible();
  const csvHref = await csvLink.getAttribute('href');
  expect(csvHref).toMatch(/\/reports\/visit\/export\.csv\?start=\d{4}-\d{2}-\d{2}&end=\d{4}-\d{2}-\d{2}/);

  const jsonLink = visitCard.getByRole('link', { name: 'Export range JSON' });
  await expect(jsonLink).toBeVisible();
  const jsonHref = await jsonLink.getAttribute('href');
  expect(jsonHref).toMatch(/\/reports\/visit\/export\.json\?start=\d{4}-\d{2}-\d{2}&end=\d{4}-\d{2}-\d{2}/);

  const csvResponse = await page.request.get(csvHref!);
  expect(csvResponse.ok()).toBeTruthy();
  expect(csvResponse.headers()['content-type']).toContain('text/csv');
  const csv = await csvResponse.text();
  expect(csv).toContain('Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC)');
  expect(csv).toContain(',bottle,');

  const jsonResponse = await page.request.get(jsonHref!);
  expect(jsonResponse.ok()).toBeTruthy();
  expect(jsonResponse.headers()['content-type']).toContain('application/json');
  const json = await jsonResponse.json();
  expect(Array.isArray(json)).toBeTruthy();
  expect(json.some((e: any) => e.kind === 'bottle')).toBeTruthy();

  // A past range with no data should not include today's bottle.
  const emptyCsv = await (await page.request.get('/reports/visit/export.csv?start=2000-01-01&end=2000-01-02')).text();
  expect(emptyCsv).not.toContain(',bottle,');
});
