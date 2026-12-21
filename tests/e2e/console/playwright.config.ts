import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
    testDir: '.',
    testMatch: '*.spec.ts',
    fullyParallel: true,
    forbidOnly: Boolean(process.env.CI),
    retries: 0,
    timeout: 90_000,
    expect: { timeout: 15_000 },
    reporter: 'list',
    use: {
        ...devices['Desktop Chrome'],
        headless: true,
        trace: 'retain-on-failure',
    },
});
