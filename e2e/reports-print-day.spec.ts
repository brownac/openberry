import { expect, test } from '@playwright/test';

test('reports export page offers a print day action and report print media hides chrome', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await page.getByRole('link', { name: 'Create an account' }).click();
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

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();

  await expect(page).toHaveURL(/\/reports\/export\?date=/);
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();
  const printBtn = page.getByRole('button', { name: 'Print day' });
  await expect(printBtn).toBeVisible();
  await expect(printBtn).toHaveAttribute('data-print-href', /\/reports\?date=.*print=1/);

  // Print media should hide interactive chrome but keep the report content.
  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.emulateMedia({ media: 'print' });
  await expect(page.locator('.app-nav')).toBeHidden();
  await expect(page.locator('.page-actions')).toBeHidden();
  await expect(page.locator('.log-search')).toBeHidden();
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await expect(page.locator('.summary-grid')).toBeVisible();
});
