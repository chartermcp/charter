import { test as base, expect, type Page } from '@playwright/test';

import { World } from '../console/support/world';

export { expect };

export const ADMIN_EMAIL = 'alex@chartermcp.com';
export const ADMIN_PASSWORD = 'password123';

interface DocsWorkerFixtures {
    world: World;
}

export const test = base.extend<object, DocsWorkerFixtures>({
    world: [
        async ({ browser: _browser }, use) => {
            const world = await World.fresh();
            try {
                await world.migrateAndSeed();
                await world.serve();
                await use(world);
            } finally {
                await world.close();
            }
        },
        { scope: 'worker', timeout: 180_000 },
    ],
});

export async function loginToDocs(page: Page, origin: string): Promise<void> {
    await page.goto(`${origin}/docs/authentication/issue-token`);
    await page.getByLabel('Email').fill(ADMIN_EMAIL);
    await page.getByLabel('Password').fill(ADMIN_PASSWORD);
    await page.getByRole('button', { name: 'Get token' }).click();
    await expect(page.getByText('Token ready').first()).toBeVisible();
}

export async function expandTryIt(page: Page): Promise<void> {
    const toggle = page.getByRole('button', { name: /Try it/ });
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
}
