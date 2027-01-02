import { expect, test } from '@playwright/test';

function localInputValue(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function dateValue(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

test('caregiver searches logs across all days and opens the matching day', async ({ page }) => {
  const email = `e2e-global-search-${Date.now()}@example.com`;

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
  await page.locator('#log-bottle textarea[name="note"]').fill('Across days milk');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  // Move the bottle to a day a few days ago so it is not on today's report.
  const past = new Date(Date.now() - 3 * 86400000);
  past.setHours(10, 0, 0, 0);
  const pastDate = dateValue(past);

  await page.goto('/reports');
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await page.locator('.log-row').first().getByRole('button', { name: /Edit/ }).click();
  await expect(page.locator('#edit-dialog .dialog-card')).toBeVisible();
  await page.locator('#edit-dialog input[name="at"]').fill(localInputValue(past));
  await page.locator('#edit-dialog').getByRole('button', { name: 'Save' }).click();

  // Today's day view no longer has the log.
  await page.goto('/reports');
  await expect(page.locator('.log-list .log-row')).toHaveCount(0);

  // Global search finds it and shows the date context.
  await page.locator('#log-search').fill('Across days milk');
  await page.locator('#log-search-all').check();
  await page.locator('.log-search').getByRole('button', { name: 'Search' }).click();
  await expect(page).toHaveURL(/all=1/);
  await expect(page.locator('.global-search-results .log-row')).toHaveCount(1);
  await expect(page.locator('.global-search-results')).toContainText('Across days milk');
  const dayLink = page.locator('.global-search-results .search-result-date');
  await expect(dayLink).toHaveAttribute('href', `/reports?date=${pastDate}`);

  // Opening the matching day shows the log on that day.
  await dayLink.click();
  await expect(page).toHaveURL(new RegExp(`/reports\\?date=${pastDate}$`));
  await expect(page.locator('.log-list .log-row')).toHaveCount(1);
  await expect(page.locator('.log-list')).toContainText('Across days milk');
});
