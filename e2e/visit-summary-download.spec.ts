import { expect, test } from '@playwright/test';
import fs from 'fs';

test('visit summary supports download txt and copy link', async ({ page }) => {
  const email = `e2e-visit-dl-${Date.now()}@example.com`;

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

  // Visit export/share actions live on the Export & share page.
  await page.goto('/reports/export?range=7');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();

  const visitCard = page.locator('section.card', { has: page.getByRole('heading', { name: 'Pediatrician visit summary' }) });

  // Copy link
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  const copyLink = visitCard.getByRole('button', { name: 'Copy link' });
  await expect(copyLink).toBeVisible();
  await copyLink.click();
  await expect(page.locator('#toast')).toContainText('Visit link copied.');

  // Download summary from the unified export form (visit range was preselected).
  const form = page.locator('form[data-export-form]');
  await expect(form.getByLabel('Date range')).toHaveValue('7');
  await form.getByLabel('Format').selectOption('txt');

  const [download] = await Promise.all([
    page.waitForEvent('download'),
    form.getByRole('button', { name: 'Export', exact: true }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/^openberry-berry-visit-\d{4}-\d{2}-\d{2}-to-\d{4}-\d{2}-\d{2}\.txt$/);

  const filePath = await download.path();
  expect(filePath).toBeTruthy();
  const text = fs.readFileSync(filePath!, 'utf-8');
  expect(text).toContain('Pediatrician visit summary — Berry');
  expect(text).toContain('Feeds:');
});
