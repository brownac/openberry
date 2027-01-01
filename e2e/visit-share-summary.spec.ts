import { expect, test } from '@playwright/test';

test('visit summary share summary falls back to copy when Web Share is unavailable', async ({ page }) => {
  const email = `e2e-visit-share-${Date.now()}@example.com`;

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

  // Visit share actions live on the Export & share page (single place for exports/shares).
  await page.goto('/reports/export?range=7');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();

  const visitCard = page.locator('section.card', { has: page.getByRole('heading', { name: 'Pediatrician visit summary' }) });
  const visitShare = visitCard.getByRole('button', { name: 'Share visit summary' });
  await expect(visitShare).toBeVisible();

  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await visitShare.click();
  await expect(page.locator('#toast')).toContainText('Summary copied.');
});
