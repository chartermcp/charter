import { test as base, expect, type Page } from '@playwright/test';

import { person, type Person } from './support/person';
import { World, type WorldOptions } from './support/world';

export { expect, person };
export type { Person };

interface ConsoleFixtures {
    world: World;
    admin: Person;
    member: Person;
}

export const test = base.extend<ConsoleFixtures & { worldOptions: WorldOptions }>({
    worldOptions: [{}, { option: true }],
    world: async ({ worldOptions }, use) => {
        const world = await World.fresh(worldOptions);
        try {
            await world.importFixture();
            await use(world);
        } finally {
            await world.close();
        }
    },
    admin: async ({ world }, use) => {
        const admin = person();
        await world.createUser(admin.name, admin.email, ['admin']);
        await use(admin);
    },
    member: async ({ world }, use) => {
        const member = person();
        await world.createUser(member.name, member.email, ['editor']);
        await use(member);
    },
});

export async function login(page: Page, world: World, email: string, password = world.password): Promise<void> {
    await page.goto(`${world.origin}/login`);
    await page.getByLabel('Email').fill(email);
    await page.locator('#login-password').fill(password);
    await page.getByRole('button', { name: 'Sign in' }).click();
}

export async function csrfHeaders(page: Page): Promise<Record<string, string>> {
    const cookies = await page.context().cookies();
    const token = cookies.find((cookie) => cookie.name === 'XSRF-TOKEN');
    if (!token) {
        throw new Error('XSRF-TOKEN cookie is missing');
    }
    return {
        'X-XSRF-TOKEN': decodeURIComponent(token.value),
        Accept: 'text/html, application/xhtml+xml',
    };
}
