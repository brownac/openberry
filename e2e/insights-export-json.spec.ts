import { expect, test } from '@playwright/test';
import fs from 'fs';

test('export page offers insights JSON download', async ({ page }) => {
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

  await page.goto('/reports/export#insights-share');
  const form = page.locator('form[data-export-form]');
  await form.getByLabel('Format').selectOption('insights_json');
  await expect(page.locator('[data-export-insights-hint]')).toBeVisible();
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/insights-7-days\.json$/);

  const path = await download.path();
  const body = JSON.parse(fs.readFileSync(path!, 'utf-8'));
  expect(body.window).toBe('last_7_days');
  expect(body.child_name).toBe('Berry');
  expect(Array.isArray(body.cards)).toBe(true);
});
