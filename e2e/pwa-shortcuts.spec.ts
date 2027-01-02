import { expect, test } from '@playwright/test';

test('action query param opens the matching log dialog and is cleaned from the URL', async ({ page }) => {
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
  await expect(page.getByRole('heading', { name: 'Today so far' })).toBeVisible();

  await page.goto('/app?action=bottle');
  await expect(page).toHaveURL(/\/app$/);
  await expect(page.locator('#log-bottle')).toBeVisible();
  await expect(page.locator('#log-bottle')).toHaveAttribute('open', '');

  // The dialog can be closed normally.
  await page.locator('#log-bottle').getByRole('button', { name: 'Close' }).click();
  await expect(page.locator('#log-bottle')).not.toHaveAttribute('open', '');

  // SPA navigation to an action deep link should also open the dialog.
  await page.evaluate(() => {
    const link = document.createElement('a');
    link.href = '/app?action=diaper';
    link.id = 'test-deeplink';
    link.textContent = 'deeplink';
    document.body.appendChild(link);
  });
  await page.locator('#test-deeplink').click();
  await expect(page).toHaveURL(/\/app$/);
  await expect(page.locator('#log-diaper')).toHaveAttribute('open', '');
});
