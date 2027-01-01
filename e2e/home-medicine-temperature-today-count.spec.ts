import { expect, test } from '@playwright/test';

test('home medicine and temperature tiles show today counts', async ({ page }) => {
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

  // Medicine: first dose.
  await page.locator('button.tile-medicine').click();
  await expect(page.locator('#log-medicine')).toBeVisible();
  await page.locator('#log-medicine input[name="label"]').fill('Vitamin D');
  await page.locator('#log-medicine input[name="dose"]').fill('1 drop');
  await page.locator('#log-medicine').getByRole('button', { name: 'Save medicine' }).click();

  const medicineTile = page.locator('button.tile-medicine');
  await expect(medicineTile).toContainText('Vitamin D');
  await expect(medicineTile).toContainText('1 dose today');

  // Second medicine dose (different name) should bump the count.
  const now = new Date(Date.now() - 60 * 1000);
  const pad = (n: number) => String(n).padStart(2, '0');
  const local = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}T${pad(now.getHours())}:${pad(now.getMinutes())}`;
  const medRes = await page.request.post('/events', {
    form: { kind: 'medicine', at: local, label: 'Tylenol', dose: '2.5 ml', note: '' },
  });
  expect(medRes.ok()).toBeTruthy();

  await page.goto('/app');
  // The most recent medicine is still Vitamin D (logged just now); the older API log bumps the count.
  await expect(page.locator('button.tile-medicine')).toContainText('Vitamin D');
  await expect(page.locator('button.tile-medicine')).toContainText('2 doses today');

  // Temperature: first reading.
  await page.locator('button.tile-temperature').click();
  await expect(page.locator('#log-temperature')).toBeVisible();
  await page.locator('#temperature-value').fill('98.6');
  await page.locator('#log-temperature').getByRole('button', { name: 'Save temperature' }).click();

  const tempTile = page.locator('button.tile-temperature');
  await expect(tempTile).toContainText('98.6');
  await expect(tempTile).toContainText('1 reading today');

  // Second reading should bump the count.
  const now2 = new Date(Date.now() - 2 * 60 * 1000);
  const local2 = `${now2.getFullYear()}-${pad(now2.getMonth() + 1)}-${pad(now2.getDate())}T${pad(now2.getHours())}:${pad(now2.getMinutes())}`;
  const tempRes = await page.request.post('/events', {
    form: { kind: 'temperature', at: local2, temperature: '99.1', note: '' },
  });
  expect(tempRes.ok()).toBeTruthy();

  await page.goto('/app');
  // The most recent reading is still 98.6 (logged just now); the older API log bumps the count.
  // Use a timestamp two minutes back so it never ties with the dialog's minute-truncated time.
  await expect(page.locator('button.tile-temperature')).toContainText('98.6');
  await expect(page.locator('button.tile-temperature')).toContainText('2 readings today');
});
