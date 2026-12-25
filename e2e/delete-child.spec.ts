import { expect, test } from '@playwright/test';

test('caregiver can delete a child profile from settings', async ({ page }) => {
  const email = `e2e-delete-child-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('First');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.goto('/settings#family');
  const addForm = page.locator('form[action="/children"]');
  await addForm.getByLabel('Name').fill('Second');
  await addForm.getByLabel('Birth date').fill('2025-03-20');
  await addForm.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/settings/);

  await expect(page.locator('.child-list')).toContainText('First');
  await expect(page.locator('.child-list')).toContainText('Second');

  const firstRow = page.locator('.child-list li').filter({ hasText: 'First' });
  await firstRow.locator('summary').click();
  page.once('dialog', (dialog) => dialog.accept());
  await firstRow.getByRole('button', { name: 'Delete child' }).click();

  await expect(page).toHaveURL(/\/settings#family/);
  await expect(page.locator('.child-list')).not.toContainText('First');
  await expect(page.locator('.child-list')).toContainText('Second');
});
