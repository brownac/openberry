import { expect, test } from '@playwright/test';

test('reports shows weekly pumping, solids, and medicine totals', async ({ page }) => {
  const email = `e2e-week-care-${Date.now()}@example.com`;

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

  // Log a pumping session.
  await page.locator('button.tile-pumping').click();
  await expect(page.locator('#log-pumping')).toBeVisible();
  await page.locator('#pumping-amount').fill('4');
  await page.locator('#log-pumping').getByRole('button', { name: 'Save pumping' }).click();
  await expect(page.locator('.recent-list')).toContainText('Pumping');

  // Log a solid meal.
  await page.locator('button.tile-solids').click();
  await expect(page.locator('#log-solids')).toBeVisible();
  await page.locator('#log-solids input[name="label"]').fill('Banana');
  await page.locator('#log-solids').getByRole('button', { name: 'Save meal' }).click();
  await expect(page.locator('.recent-list')).toContainText('Banana');

  // Log a medicine dose.
  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await page.locator('#log-medicine input[name="label"]').fill('Vitamin D');
  await page.locator('#log-medicine').getByRole('button', { name: 'Save medicine' }).click();
  await expect(page.locator('.recent-list')).toContainText('Vitamin D');

  await page.goto('/reports');
  const weekCard = page.locator('.week-card');
  await expect(weekCard).toContainText('This week:');
  await expect(weekCard).toContainText('1 pumping session');
  await expect(weekCard).toContainText('1 solid (0.1/day)');
  await expect(weekCard).toContainText('1 medicine dose (0.1/day)');
});
