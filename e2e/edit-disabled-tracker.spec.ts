import { expect, test } from '@playwright/test';

test('editing a log is rejected when its tracker is disabled', async ({ page }) => {
  const email = `e2e-${Date.now()}@example.com`;

  await page.goto('/');
  await page.getByRole('link', { name: 'Create an account' }).click();
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  // Create a bottle log, then capture its edit URL.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports');
  const editButton = page.getByRole('button', { name: 'Edit Bottle log' });
  await expect(editButton).toBeVisible();
  const editPath = await editButton.getAttribute('hx-get');
  expect(editPath).toBeTruthy();
  const eventId = (editPath || '').match(/\/events\/(\d+)\/edit/)?.[1];
  expect(eventId).toBeTruthy();

  // Disable the bottle tracker.
  await page.goto('/settings');
  await expect(page.getByRole('heading', { name: 'Settings' })).toBeVisible();
  await page.getByRole('tab', { name: 'Tracking' }).click();
  await page.locator('input[name="tracked"][value="bottle"]').evaluate((el: HTMLInputElement) => { el.checked = false; });
  await page.getByRole('button', { name: 'Save trackers' }).click();
  await expect(page).toHaveURL(/\/settings/);

  // The edit endpoint should refuse to open or update a disabled-tracker log.
  const editPage = await page.request.get(`/events/${eventId}/edit`);
  expect(editPage.status()).toBe(400);
  await expect(editPage.text()).resolves.toContain('tracking is turned off');

  const update = await page.request.post(`/events/${eventId}`, {
    form: {
      kind: 'bottle',
      at: '2025-01-15T10:00',
      amount: '5',
      next: '/reports',
    },
  });
  expect(update.status()).toBe(400);
  await expect(update.text()).resolves.toContain('tracking is turned off');

  // Re-enable bottle tracking and confirm the original log was not changed.
  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Tracking' }).click();
  await page.locator('input[name="tracked"][value="bottle"]').evaluate((el: HTMLInputElement) => { el.checked = true; });
  await page.getByRole('button', { name: 'Save trackers' }).click();
  await expect(page).toHaveURL(/\/settings/);

  await page.goto('/reports');
  await expect(page.locator('.log-list')).toContainText('4 oz');
  await expect(page.locator('.log-list')).not.toContainText('5 oz');
});
