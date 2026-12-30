import { expect, test } from '@playwright/test';

test('caregiver can log an activity using a subtype preset', async ({ page }) => {
  const email = `e2e-preset-${Date.now()}@example.com`;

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

  // Look for the Activity tile and log an activity with a preset subtype
  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();

  // Click the "Bath time" preset button
  await page.locator('button[data-subtype="bath time"]').click();
  await page.locator('#log-activity input[name="label"]').fill('Bath time');

  // Submit the form
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  // Verify the activity appears in recent logs with the preset subtype
  await expect(page.locator('.recent-list')).toContainText('Bath time');
  await expect(page.locator('.recent-list')).toContainText('activity');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Bath time');
  await expect(page.locator('.recent-list')).toContainText('activity');
});

test('caregiver can log an activity using the "Play time" preset', async ({ page }) => {
  const email = `e2e-preset2-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver 2');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  // Look for the Activity tile and log an activity with a preset subtype
  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();

  // Click the "Play time" preset button
  await page.locator('button[data-subtype="play time"]').click();
  await page.locator('#log-activity input[name="label"]').fill('Play time');

  // Submit the form
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  // Verify the activity appears in recent logs with the preset subtype
  await expect(page.locator('.recent-list')).toContainText('Play time');
  await expect(page.locator('.recent-list')).toContainText('activity');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Play time');
  await expect(page.locator('.recent-list')).toContainText('activity');
});

test('caregiver can still log an activity with a free-text subtype (not using presets)', async ({ page }) => {
  const email = `e2e-preset3-${Date.now()}@example.com`;

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver 3');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill('correct-horse-battery');
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  // Look for the Activity tile and log an activity with a free-text subtype
  await expect(page.locator('button.tile-activity')).toBeVisible();
  await page.locator('button.tile-activity').click();
  await expect(page.locator('#log-activity')).toBeVisible();

  // Fill in label and subtype freely
  await page.locator('#log-activity input[name="label"]').fill('Custom activity');
  await page.locator('#log-activity input[name="subtype"]').fill('Custom subtype');

  // Submit the form
  await page.locator('#log-activity').getByRole('button', { name: 'Save activity' }).click();

  // Verify the activity appears in recent logs with the custom subtype
  await expect(page.locator('.recent-list')).toContainText('Custom activity');
  await expect(page.locator('.recent-list')).toContainText('Custom subtype');

  await page.reload();
  await expect(page.locator('.recent-list')).toContainText('Custom activity');
  await expect(page.locator('.recent-list')).toContainText('Custom subtype');
});
