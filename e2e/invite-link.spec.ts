import { expect, test } from '@playwright/test';

test('signup prefill and settings invite link', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/signup?invite_code=ABCD-EFGH');
  await expect(page.getByLabel(/Caregiver invite code/)).toHaveValue('ABCD-EFGH');

  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  // Clear the bogus prefilled code so this test creates a fresh family.
  await page.getByLabel(/Caregiver invite code/).fill('');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.goto('/settings');
  await expect(page.getByRole('button', { name: 'Copy code' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Copy link' })).toBeVisible();
  const inviteCode = (await page.locator('#invite-code').textContent())?.trim() || '';
  expect(inviteCode).toMatch(/^[A-Z2-9]{4}-[A-Z2-9]{4}$/);
  await expect(page.locator('#invite-link')).toHaveAttribute('data-origin-path', `/signup?invite_code=${inviteCode}`);
});
