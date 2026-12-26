import { expect, test } from '@playwright/test';

test('growth charts show points, tooltips, and follow the unit setting', async ({ page }) => {
  const email = `e2e-growth-chart-${Date.now()}@example.com`;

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
  const weightChart = page.locator('.growth-chart[data-metric="weight"]');
  await expect(weightChart).toBeVisible();
  await expect(weightChart.locator('circle.growth-point')).toHaveCount(2);
  await expect(weightChart.locator('polyline.growth-line')).toHaveCount(1);
  await expect(weightChart.locator('circle.growth-point').first().locator('title')).toHaveText(
    'Dec 20, 2026 · 10.0 lb'
  );
  await expect(weightChart.locator('circle.growth-point').last().locator('title')).toContainText(
    '11.0 lb'
  );

  const heightChart = page.locator('.growth-chart[data-metric="height"]');
  await expect(heightChart).toBeVisible();
  await expect(heightChart.locator('circle.growth-point')).toHaveCount(2);
  await expect(page.locator('.growth-chart[data-metric="head"]')).toHaveCount(0);

  // Metric families see metric values on the charts.
  await page.goto('/settings#tracking');
  await page.getByLabel('Metric (ml, kg, cm, °C)').check();
  await page.getByRole('button', { name: 'Save units' }).click();
  await expect(page).toHaveURL(/\/settings$/);

  await page.goto('/insights');
  await expect(
    page.locator('.growth-chart[data-metric="weight"] circle.growth-point').last().locator('title')
  ).toContainText('4.99 kg');
});
