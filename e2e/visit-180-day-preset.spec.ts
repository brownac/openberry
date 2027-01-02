import { expect, test } from '@playwright/test';

test('visit summary supports a 180-day preset range', async ({ page }) => {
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

  await page.goto('/reports/visit?range=180');
  await expect(page.getByRole('heading', { name: 'Pediatrician visit summary' })).toBeVisible();

  const preset180 = page.getByRole('link', { name: 'Last 180 days' });
  await expect(preset180).toBeVisible();
  await expect(preset180).toHaveAttribute('href', '/reports/visit?range=180');
  await expect(preset180).toHaveClass(/btn-primary/);

  await expect(page.getByRole('link', { name: 'Last 90 days' })).toHaveClass(/btn-secondary/);
  await expect(page.getByRole('link', { name: 'Last 365 days' })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Last 365 days' })).toHaveClass(/btn-secondary/);
});
