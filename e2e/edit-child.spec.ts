import { expect, test } from '@playwright/test';

test('caregiver edits a child profile from Settings', async ({ page }) => {
  const email = `e2e-child-${Date.now()}@example.com`;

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

  await page.goto('/settings');
  await page.getByText('Edit Berry').click();
  const editForm = page.locator('form[action^="/children/"]');
  await editForm.getByLabel('Name').fill('Blueberry');
  await editForm.getByLabel('Birth date').fill('2025-02-20');
  await editForm.getByRole('button', { name: 'Save' }).click();

  await expect(page).toHaveURL(/\/settings#family$/);
  await expect(page.locator('.child-list')).toContainText('Blueberry');
  await expect(page.locator('.child-list')).toContainText('Born 2025-02-20');

  await page.reload();
  await expect(page.locator('.child-list')).toContainText('Blueberry');
  await expect(page.locator('.child-list')).toContainText('Born 2025-02-20');

  await page.goto('/app');
  await expect(page.locator('#child-select')).toContainText('Blueberry');
});
