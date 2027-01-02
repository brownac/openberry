import { expect, test } from '@playwright/test';

test('reports export day CSV downloads only the selected day', async ({ page }) => {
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

  // Log a bottle so there is data today.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports');
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export\?date=/);
  const form = page.locator('form[data-export-form]');
  await expect(form.getByLabel('Date range')).toHaveValue('day');
  await expect(form.getByLabel('Format')).toHaveValue('csv');
  const dateValue = await form.locator('input[name="date"]').inputValue();
  expect(dateValue).toMatch(/^\d{4}-\d{2}-\d{2}$/);

  // The export button downloads the selected day as CSV.
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^openberry-berry-logs-\d{4}-\d{2}-\d{2}\.csv$/);

  // All logs is a preset in the same range select.
  await form.getByLabel('Date range').selectOption('all');
  const [allDownload] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(allDownload.suggestedFilename()).toMatch(/^openberry-berry-logs\.csv$/);

  // The day export should contain the bottle row.
  const dayResponse = await page.request.get(`/export?range=day&format=csv&date=${dateValue}`);
  expect(dayResponse.ok()).toBeTruthy();
  expect(dayResponse.headers()['content-type']).toContain('text/csv');
  const dayCsv = await dayResponse.text();
  expect(dayCsv).toContain('Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC)');
  expect(dayCsv).toContain(',bottle,');

  // A different day should not contain today's bottle.
  const emptyResponse = await page.request.get('/export.csv?date=2000-01-01');
  expect(emptyResponse.ok()).toBeTruthy();
  const emptyCsv = await emptyResponse.text();
  expect(emptyCsv).toContain('Date,Time,Type,Title,Summary,Note,Caregiver,Started (UTC),Ended (UTC)');
  expect(emptyCsv).not.toContain(',bottle,');
});
