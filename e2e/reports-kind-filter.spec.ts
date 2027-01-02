import { expect, test } from '@playwright/test';

test('caregiver filters the day logs by type on Reports', async ({ page }) => {
  const email = `e2e-kind-${Date.now()}@example.com`;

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
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.goto('/reports');
  await expect(page.locator('.log-list .log-row')).toHaveCount(2);

  // Filter by type.
  await page.locator('#log-kind').selectOption('diaper');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('Diaper');
  await expect(page.locator('.log-list')).not.toContainText('Bottle');
  await expect(page.locator('.logs-card .card-head')).toContainText('1 of 2 entries');

  // Filter + search narrows further.
  await page.locator('#log-search').fill('no-match');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}&q=no-match&kind=diaper$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(0);
  await expect(page.locator('.logs-card')).toContainText('No logs match');

  // Clearing restores the full day list.
  await page.locator('.log-search').getByRole('link', { name: 'Clear' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(2);
});

test('editing a kind-filtered reports log keeps the type filter', async ({ page }) => {
  const email = `e2e-kind-edit-${Date.now()}@example.com`;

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
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.locator('button.tile-diaper').click();
  await expect(page.locator('#log-diaper')).toBeVisible();
  await page.locator('#log-diaper textarea[name="note"]').fill('Before edit');
  await page.locator('#log-diaper').getByRole('button', { name: 'Save diaper' }).click();
  await expect(page.locator('.recent-list')).toContainText('Diaper');

  await page.goto('/reports');
  await page.locator('#log-kind').selectOption('diaper');
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);

  await page.locator('.log-row').first().getByRole('button', { name: /Edit/ }).click();
  await expect(page.locator('#edit-dialog .dialog-card')).toBeVisible();
  await page.locator('#edit-dialog textarea[name="note"]').fill('After edit');
  await page.locator('#edit-dialog').getByRole('button', { name: 'Save' }).click();

  await expect(page).toHaveURL(/\/reports\?date=\d{4}-\d{2}-\d{2}(&q=)?&kind=diaper$/);
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('After edit');
  await expect(page.locator('.log-list')).not.toContainText('Bottle');
});
