import { defineConfig, devices } from '@playwright/test';

const port = 3100;
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: 'list',
  use: {
    baseURL,
    headless: true,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
  webServer: {
    command: [
      'mkdir -p target/e2e',
      'rm -f target/e2e/openberry.db target/e2e/openberry.db-shm target/e2e/openberry.db-wal',
      `TURSO_DATABASE_URL=file:target/e2e/openberry.db BIND_ADDR=127.0.0.1:${port} DEV_RELOAD=0 VAPID_PUBLIC_KEY=BDOpxp7eLle0Lwn2h1vFXc0raSfdERDm9KoupcSHmSRnJ0N8I9t8rHqWASVmBBqNimKoHJjahI0nwTGOuVnTa1o VAPID_PRIVATE_KEY=u7PTW_ZMLHUM_scsNxYqDg9gj6SHK-sPPbrP6bGQENI VAPID_SUBJECT=mailto:e2e@example.com cargo run --quiet`,
    ].join(' && '),
    url: `${baseURL}/healthz`,
    reuseExistingServer: !process.env.CI,
    timeout: 180_000,
  },
  projects: [
    {
      name: 'chromium',
      use: { ...devices['Desktop Chrome'] },
    },
  ],
});
