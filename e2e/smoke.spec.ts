import { expect, test } from '@playwright/test';

test('caregiver signs up, adds a child, and logs a bottle', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible();

  await page.getByRole('link', { name: 'Create an account' }).click();
  await expect(page).toHaveURL(/\/signup$/);
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await expect(page.getByRole('heading', { name: 'Add your child' })).toBeVisible();
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();

  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('4 oz');
});

test('caregiver member list is visible on settings page', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  // Caregiver signs up and creates a family
  await page.goto('/');
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible();

  await page.getByRole('link', { name: 'Create an account' }).click();
  await expect(page).toHaveURL(/\/signup$/);
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();

  await expect(page).toHaveURL(/\/app$/);
  await expect(page.getByRole('heading', { name: 'Add your child' })).toBeVisible();
  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();

  await expect(page).toHaveURL(/\/app$/);

  // Log a bottle
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  // Verify the member list section is visible on settings page
  await page.goto('/settings');
  await expect(page.getByRole('heading', { name: 'Settings' })).toBeVisible();

  const memberList = page.locator('.member-list');
  await expect(memberList).toBeVisible();

  // Member list should be present even with one caregiver
  const memberItems = memberList.locator('li');
  await expect(memberItems).toHaveCount(1);
  await expect(memberItems.nth(0)).toContainText('E2E Caregiver');
});

test('caregiver can log an event again from recent logs', async ({ page }) => {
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

  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list li')).toHaveCount(1);

  await page.getByRole('button', { name: 'Log Bottle again' }).click();
  await expect(page.locator('.recent-list li')).toHaveCount(2);
  await expect(page.locator('.recent-list')).toContainText('4 oz');
});

test('reports export and share link opens the export subpage', async ({ page }) => {
  const email = `e2e-export-link-${Date.now()}@example.com`;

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
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.getByRole('link', { name: 'Export & share' }).click();

  await expect(page).toHaveURL(/\/reports\/export\?date=/);
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Share summary' })).toBeVisible();
  const exportForm = page.locator('form[data-export-form]');
  await expect(exportForm.getByLabel('Date range')).toBeVisible();
  await expect(exportForm.getByLabel('Format')).toBeVisible();
  await expect(exportForm.getByRole('button', { name: 'Export', exact: true })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Back to day' })).toBeVisible();
});

test('caregiver can duplicate a milestone from insights', async ({ page }) => {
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

  await page.goto('/insights');
  await expect(page.getByRole('heading', { name: 'Last 7 days' })).toBeVisible();
  await page.getByLabel('Milestone', { exact: true }).fill('First smile');
  await page.getByRole('button', { name: 'Save milestone' }).click();

  await expect(page.locator('.milestone-list li')).toHaveCount(1);
  await page.getByRole('button', { name: 'Log milestone again' }).click();
  await expect(page).toHaveURL(/\/insights$/);
  await expect(page.locator('.milestone-list li')).toHaveCount(2);
});

test('export page supports jumping to a selected date', async ({ page }) => {
  const email = `e2e-export-date-${Date.now()}@example.com`;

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

  await page.goto('/reports/export');
  await expect(page.getByRole('heading', { name: 'Export & share' })).toBeVisible();

  const dateInput = page.locator('#export-date');
  await expect(dateInput).toBeVisible();
  await dateInput.fill('2026-12-25');
  await page.getByRole('button', { name: 'Go' }).click();

  await expect(page).toHaveURL(/\/reports\/export\?date=2026-12-25$/);
  await expect(page.locator('#export-date')).toHaveValue('2026-12-25');
  await expect(page.getByRole('link', { name: 'Back to day' })).toHaveAttribute('href', '/reports?date=2026-12-25');
});

test('notifications settings expose the daily recap control', async ({ page }) => {
  const email = `e2e-recap-${Date.now()}@example.com`;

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

  await page.goto('/notifications');
  await expect(page.getByRole('heading', { name: 'Notifications', exact: true })).toBeVisible();
  const recap = page.locator('details.push-details', { hasText: 'Daily recap' }).first();
  await recap.locator('summary').click();
  const toggle = page.locator('#push-daily-recap-enabled');
  await expect(toggle).toBeVisible();
  await expect(toggle).not.toBeChecked();
  const time = page.locator('#push-daily-recap-time');
  await expect(time).toHaveValue('19:00');
  await time.fill('20:30');
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(time).toHaveValue('20:30');
});
