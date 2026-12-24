import { expect, test } from '@playwright/test';

test('growth measurements and their change appear on Insights', async ({ page }) => {
  const email = `e2e-growth-${Date.now()}@example.com`;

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

  // First measurement, dated earlier.
  await page.locator('button.tile-growth').click();
  await expect(page.locator('#log-growth')).toBeVisible();
  await page.locator('#log-growth input[name="at"]').fill('2026-12-20T09:00');
  await page.locator('#log-growth input[name="weight"]').fill('10');
  await page.locator('#log-growth input[name="height"]').fill('20');
  await page.locator('#log-growth').getByRole('button', { name: 'Save growth' }).click();
  await expect(page.locator('.recent-list')).toContainText('Weight 10.0 lb');

  // Second measurement, today.
  await page.locator('button.tile-growth').click();
  await expect(page.locator('#log-growth')).toBeVisible();
  await page.locator('#log-growth input[name="weight"]').fill('11');
  await page.locator('#log-growth input[name="height"]').fill('21');
  await page.locator('#log-growth').getByRole('button', { name: 'Save growth' }).click();
  await expect(page.locator('.recent-list')).toContainText('Weight 11.0 lb');

  await page.goto('/insights');
  const card = page.locator('#growth-card');
  await expect(card).toBeVisible();
  await expect(card).toContainText('Weight');
  await expect(card).toContainText('11.0 lb');
  await expect(card).toContainText('+1.0 lb since Dec 20');
  await expect(card).toContainText('21.0 in');
  await expect(card).toContainText('+1.0 in since Dec 20');
  await expect(card.locator('.growth-list .log-row')).toHaveCount(2);
});
