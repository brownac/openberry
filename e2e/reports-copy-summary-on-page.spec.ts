import { expect, test } from '@playwright/test';

test('reports page has copy and download summary actions directly on the day view', async ({ page }) => {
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

  const copyBtn = page.getByRole('button', { name: 'Copy summary' });
  await expect(copyBtn).toBeVisible();
  const downloadLink = page.getByRole('link', { name: 'Download summary' });
  await expect(downloadLink).toBeVisible();
  await expect(downloadLink).toHaveAttribute('href', /\/reports\/summary\.txt\?date=/);

  const summary = page.locator('#report-summary-text');
  await expect(summary).toBeAttached();
  const text = await summary.inputValue();
  expect(text).toContain('Berry —');
  expect(text).toContain('Bottle');
  expect(text).toContain('4 oz');
});
