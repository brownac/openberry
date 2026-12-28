import { expect, test } from '@playwright/test';

test('home and reports show solids and medicine day totals', async ({ page }) => {
  const email = `e2e-daily-totals-${Date.now()}@example.com`;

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

  // Log a solid.
  await page.locator('button.tile-solids').click();
  await expect(page.locator('#log-solids')).toBeVisible();
  await page.locator('#log-solids input[name="label"]').fill('Banana');
  await page.locator('#log-solids').getByRole('button', { name: 'Save meal' }).click();
  await expect(page.locator('.recent-list')).toContainText('Banana');

  // Log a medicine.
  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await page.locator('#log-medicine input[name="label"]').fill('Vitamin D');
  await page.locator('#log-medicine').getByRole('button', { name: 'Save medicine' }).click();
  await expect(page.locator('.recent-list')).toContainText('Vitamin D');

  // Home today summary should show solids and medicine totals.
  const todayCard = page.locator('.today-card');
  await expect(todayCard.getByText('Solids', { exact: true })).toBeVisible();
  await expect(todayCard.getByText('Medicine', { exact: true })).toBeVisible();
  await expect(todayCard).toContainText('1 meal');
  await expect(todayCard).toContainText('1 dose');

  // Reports should show the same totals and include them in copy summary.
  await page.goto('/reports');
  const summaryGrid = page.locator('.summary-grid');
  await expect(summaryGrid.getByText('Solids', { exact: true })).toBeVisible();
  await expect(summaryGrid.getByText('Medicine', { exact: true })).toBeVisible();
  await expect(summaryGrid).toContainText('1 meal');
  await expect(summaryGrid).toContainText('1 dose');

  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export\?date=/);
  const summaryText = await page.locator('#report-summary-text').inputValue();
  // Summary text format includes solids and medicine totals with " · last Xm ago"
  expect(summaryText).toContain('Solids: 1 (1 meal · last');
  expect(summaryText).toContain('Medicine: 1 (1 dose · last');
});
