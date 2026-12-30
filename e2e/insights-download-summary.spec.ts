import { expect, test } from '@playwright/test';
import fs from 'fs';

test('insights summary can be downloaded from the export page', async ({ page }) => {
  const email = `e2e-insights-dl-${Date.now()}@example.com`;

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

  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();
  await expect(page).toHaveURL(/\/reports\/export#insights-share/);

  const insightsSection = page.locator('#insights-share');
  const downloadLink = insightsSection.getByRole('link', { name: 'Download summary (.txt)' });
  await expect(downloadLink).toBeVisible();

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    downloadLink.click(),
  ]);
  expect(download.suggestedFilename()).toBe('openberry-berry-insights-7-days.txt');

  const filePath = await download.path();
  expect(filePath).toBeTruthy();
  const text = fs.readFileSync(filePath!, 'utf-8');
  expect(text).toContain('Berry');
  expect(text).toContain('Last 7 days');
});
