import { expect, test } from '@playwright/test';

test('visit summary shows longest sleep stretch', async ({ page }) => {
  const email = `e2e-visit-longest-${Date.now()}@example.com`;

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

  // Log two sleeps on the same day: 1h and 2h.
  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep input[name="started_at"]').fill('2026-12-20T08:00');
  await page.locator('#log-sleep input[name="ended_at"]').fill('2026-12-20T09:00');
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();
  await expect(page.locator('.recent-list')).toContainText('1h');

  await page.getByRole('button', { name: 'Log a past sleep' }).click();
  await expect(page.locator('#log-sleep')).toBeVisible();
  await page.locator('#log-sleep input[name="started_at"]').fill('2026-12-20T12:00');
  await page.locator('#log-sleep input[name="ended_at"]').fill('2026-12-20T14:00');
  await page.locator('#log-sleep').getByRole('button', { name: 'Save sleep' }).click();
  await expect(page.locator('.recent-list')).toContainText('2h');

  await page.goto('/reports/visit?start=2026-12-20&end=2026-12-20');
  await expect(page.getByRole('heading', { name: 'Pediatrician visit summary' })).toBeVisible();
  await expect(page.locator('.visit-totals')).toContainText('longest 2h');
});
