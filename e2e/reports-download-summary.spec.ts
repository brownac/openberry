import { expect, test } from '@playwright/test';
import fs from 'fs';

test('reports page can download a plain-text day summary', async ({ page }) => {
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

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export\?date=/);

  const form = page.locator('form[data-export-form]');
  await expect(form.getByLabel('Date range')).toHaveValue('day');
  await form.getByLabel('Format').selectOption('txt');

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^openberry-berry-logs-\d{4}-\d{2}-\d{2}\.txt$/);

  const filePath = await download.path();
  expect(filePath).toBeTruthy();
  const text = fs.readFileSync(filePath!, 'utf-8');
  expect(text).toContain('Berry —');
  expect(text).toContain('Bottle');
  expect(text).toContain('4 oz');
});
