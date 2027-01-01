import { expect, test } from '@playwright/test';

test('export page offers a print day action', async ({ page }) => {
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

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export\?date=/);

  const printBtn = page.getByRole('button', { name: 'Print day' });
  await expect(printBtn).toBeVisible();
  await expect(printBtn).toHaveAttribute('data-print-href', /\/reports\?date=.*print=1/);

  await printBtn.click();
  await expect(page).toHaveURL(/\/reports\?date=.*print=1/);
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
});
