import { expect, test } from '@playwright/test';

test('caregiver searches the day logs on Reports', async ({ page }) => {
  const email = `e2e-search-${Date.now()}@example.com`;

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

  // A bottle with a note.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle textarea[name="note"]').fill('Left side leak');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  // A diaper with a different note.
  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper textarea[name="note"]').fill('Rash cream applied');
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.goto('/reports');
  await expect(page.locator('.log-list .log-row')).toHaveCount(2);
  await expect(page.locator('.logs-card .card-head')).toContainText('2 entries');

  // Search by note text.
  await page.locator('#log-search').fill('rash');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}&q=rash(&kind=)?$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('Rash cream applied');
  await expect(page.locator('.log-list')).not.toContainText('Left side leak');
  await expect(page.locator('.logs-card .card-head')).toContainText('1 of 2 entries');

  // Search by log type.
  await page.locator('#log-search').fill('bottle');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('Bottle');
  await expect(page.locator('.log-list')).not.toContainText('Rash cream applied');

  // A search with no matches shows an empty message.
  await page.locator('#log-search').fill('tylenol');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page.locator('.log-list')).toHaveCount(0);
  await expect(page.locator('.logs-card')).toContainText('No logs match your search');

  // Clearing restores the full day list.
  await page.locator('.log-search').getByRole('link', { name: 'Clear' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(2);
  await expect(page.locator('.logs-card .card-head')).toContainText('2 entries');
});

test('editing a filtered reports log keeps the search filter', async ({ page }) => {
  const email = `e2e-search-edit-${Date.now()}@example.com`;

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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle textarea[name="note"]').fill('Left side leak');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper textarea[name="note"]').fill('Rash cream applied');
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.goto('/reports');
  await page.locator('#log-search').fill('rash');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}&q=rash(&kind=)?$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);

  await page.locator('.log-row').first().getByRole('button', { name: /Edit/ }).click();
  await expect(page.locator('#edit-dialog .dialog-card')).toBeVisible();
  await page.locator('#edit-dialog textarea[name="note"]').fill('Rash cream applied twice');
  await page.locator('#edit-dialog').getByRole('button', { name: 'Save' }).click();

  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}&q=rash(&kind=)?$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('Rash cream applied twice');
  await expect(page.locator('.log-list')).not.toContainText('Left side leak');
});
