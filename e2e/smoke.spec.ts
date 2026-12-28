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

test('reports export menu stays above the cards below it', async ({ page }) => {
  const email = `e2e-export-menu-${Date.now()}@example.com`;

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

  // Log a bottle so the summary cards and timeline render below the header.
  await page.locator('button.tile-bottle').click();
  await expect(page.locator('#log-bottle')).toBeVisible();
  await page.locator('#bottle-amount').fill('4');
  await page.locator('#log-bottle').getByRole('button', { name: 'Save bottle' }).click();
  await expect(page.locator('.recent-list')).toContainText('Bottle');

  await page.goto('/reports');
  await expect(page.getByRole('heading', { name: 'Day timeline' })).toBeVisible();
  await page.getByText('Export & share').click();

  const menu = page.locator('.export-actions');
  await expect(menu).toBeVisible();

  const result = await page.evaluate(() => {
    const menu = document.querySelector('.export-actions');
    if (!menu) return { hitsInMenu: false, overlapsCard: false };
    const items = Array.from(menu.querySelectorAll('.btn'));
    const hitsInMenu = items.length > 0 && items.every((item) => {
      const rect = item.getBoundingClientRect();
      const top = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
      return !!top && menu.contains(top);
    });
    const card = document.querySelector('.summary-grid, .timeline-card');
    let overlapsCard = false;
    if (card) {
      const m = menu.getBoundingClientRect();
      const c = card.getBoundingClientRect();
      overlapsCard = m.bottom > c.top && m.top < c.bottom && m.right > c.left && m.left < c.right;
    }
    return { hitsInMenu, overlapsCard };
  });

  // The menu must sit over the cards, not behind them.
  expect(result.overlapsCard).toBe(true);
  expect(result.hitsInMenu).toBe(true);
});
