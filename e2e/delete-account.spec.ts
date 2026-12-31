import { expect, test } from '@playwright/test';

test('last caregiver deletes their account and family data', async ({ page }) => {
  const email = `e2e-delete-${Date.now()}@example.com`;
  const password = 'correct-horse-battery';

  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.locator('button.tile-bottle').click();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Account' }).click();

  // A wrong password keeps the account and shows an error.
  await page.locator('form[action="/settings/account/delete"] input[name="password"]').fill('wrong-password');
  await page.getByRole('button', { name: 'Delete account' }).click();
  await expect(page.getByRole('alert')).toContainText('Password is incorrect.');

  // The correct password deletes the account and signs out.
  await page.goto('/settings');
  await page.getByRole('tab', { name: 'Account' }).click();
  await page.locator('form[action="/settings/account/delete"] input[name="password"]').fill(password);
  await page.getByRole('button', { name: 'Delete account' }).click();
  await expect(page).toHaveURL(/\/login$/);

  // The account can no longer sign in.
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(page.getByRole('alert')).toContainText('Email or password is incorrect.');

  // Signing up again with the same email starts a fresh account.
  await page.goto('/signup');
  await page.getByLabel('Your name').fill('E2E Caregiver');
  await page.getByLabel('Email').fill(email);
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);
  await expect(page.getByRole('heading', { name: 'Add your child' })).toBeVisible();
});

test('caregiver in a shared family deletes only their own account', async ({ page, browser }) => {
  const ownerEmail = `e2e-owner-${Date.now()}@example.com`;
  const helperEmail = `e2e-helper-${Date.now()}@example.com`;
  const password = 'correct-horse-battery';

  // Owner creates the family, child and a log.
  await page.goto('/signup');
  await page.getByLabel('Your name').fill('Owner Caregiver');
  await page.getByLabel('Email').fill(ownerEmail);
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Create account' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.getByLabel("Child's name").fill('Berry');
  await page.getByLabel('Birth date').fill('2025-01-15');
  await page.getByRole('button', { name: 'Add child' }).click();
  await expect(page).toHaveURL(/\/app$/);

  await page.locator('button.tile-bottle').click();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.goto('/settings');
  const inviteCode = (await page.locator('#invite-code').textContent())!.trim();

  // Helper signs up with the invite code and joins the same family.
  const helperContext = await browser.newContext();
  const helper = await helperContext.newPage();
  await helper.goto('/signup');
  await helper.getByLabel('Your name').fill('Helper Caregiver');
  await helper.getByLabel('Email').fill(helperEmail);
  await helper.getByLabel('Password', { exact: true }).fill(password);
  await helper.getByLabel('Caregiver invite code').fill(inviteCode);
  await helper.getByRole('button', { name: 'Create account' }).click();
  await expect(helper).toHaveURL(/\/app$/);
  await expect(helper.locator('.recent-list')).toContainText('4 oz');

  // Helper deletes their account.
  await helper.goto('/settings');
  await helper.getByRole('tab', { name: 'Account' }).click();
  await helper.locator('form[action="/settings/account/delete"] input[name="password"]').fill(password);
  await helper.getByRole('button', { name: 'Delete account' }).click();
  await expect(helper).toHaveURL(/\/login$/);
  await helperContext.close();

  // The owner's account, child and log remain.
  await page.goto('/app');
  await expect(page).toHaveURL(/\/app$/);
  await expect(page.locator('.recent-list')).toContainText('Bottle');
  await expect(page.locator('.recent-list')).toContainText('4 oz');

  await page.goto('/settings');
  await expect(page.locator('.member-list')).toHaveCount(1);
  await expect(page.locator('.member-list')).toContainText('Owner Caregiver');

  // The helper's credentials no longer work.
  const checkContext = await browser.newContext();
  const checkPage = await checkContext.newPage();
  await checkPage.goto('/login');
  await checkPage.getByLabel('Email').fill(helperEmail);
  await checkPage.getByLabel('Password', { exact: true }).fill(password);
  await checkPage.getByRole('button', { name: 'Sign in', exact: true }).click();
  await expect(checkPage.getByRole('alert')).toContainText('Email or password is incorrect.');
  await checkContext.close();
});
