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
  const dayLink = page.getByRole('link', { name: 'Export day CSV' });
  await expect(dayLink).toBeVisible();
  const href = await dayLink.getAttribute('href');
  expect(href).toMatch(/\/export\.csv\?date=\d{4}-\d{2}-\d{2}/);

  const allLink = page.getByRole('link', { name: 'All logs CSV', exact: true });
  await expect(allLink).toHaveAttribute('href', '/export.csv');

  // The day export should contain the bottle row.
  const dayResponse = await page.request.get(href!);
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
