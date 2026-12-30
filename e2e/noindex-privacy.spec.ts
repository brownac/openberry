import { expect, test } from '@playwright/test';

test('public and app pages discourage search indexing', async ({ page }) => {
  const login = await page.goto('/login');
  expect(login?.status()).toBe(200);
  expect(login?.headers()['x-robots-tag']).toBe('noindex, nofollow, noarchive');
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute('content', 'noindex, nofollow, noarchive');

  const email = `e2e-noindex-${Date.now()}@example.com`;
  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  const app = await page.goto('/app');
  expect(app?.status()).toBe(200);
  expect(app?.headers()['x-robots-tag']).toBe('noindex, nofollow, noarchive');
  await expect(page.locator('meta[name="robots"]')).toHaveAttribute('content', 'noindex, nofollow, noarchive');
});
