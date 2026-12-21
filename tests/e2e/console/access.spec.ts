import { csrfHeaders, expect, login, person, test } from './fixtures';

test('guest visiting /console is redirected to /login', async ({ page, world }) => {
    // Arrange
    await world.serve();

    // Act
    const response = await page.goto(`${world.origin}/console`);

    // Assert
    expect(response?.request().redirectedFrom()?.url() ?? '').toContain('/console');
    await expect(page).toHaveURL(`${world.origin}/login`);
    await expect(page.getByRole('button', { name: 'Sign in' })).toBeVisible();
});

test('signed-in member gets 403 on /console and cannot POST console mutations', async ({
    page,
    world,
    member,
}) => {
    // Arrange
    await world.serve();
    await login(page, world, member.email);
    await expect(page).toHaveURL(`${world.origin}/account`);

    // Act
    const visit = await page.goto(`${world.origin}/console`);
    const created = person();
    const mutation = await page.request.post(`${world.origin}/console/users`, {
        headers: {
            ...(await csrfHeaders(page)),
            'Content-Type': 'application/json',
            Accept: 'application/json',
            'X-Inertia': 'true',
        },
        data: {
            name: created.name,
            email: created.email,
            password: world.password,
            role_ids: [],
        },
        maxRedirects: 0,
    });

    // Assert
    expect(visit?.status()).toBe(403);
    await expect(page.getByText('Console access requires an administrator role.')).toBeVisible();
    expect(mutation.status(), await mutation.text()).toBe(403);
    expect(mutation.headers()['x-csrf-error']).toBeUndefined();

    const listed = await world.cli(['users:list']);
    expect(listed.status).toBe(0);
    expect(listed.stdout).not.toContain(created.email);
});

test.describe('disabled console', () => {
    test.use({ worldOptions: { disableConsole: true } });

    test('CHARTER_DISABLE_CONSOLE hides console routes', async ({ page, world, admin }) => {
        // Arrange
        await world.serve();
        await login(page, world, admin.email);
        await expect(page).toHaveURL(`${world.origin}/account`);

        // Act
        const dashboard = await page.goto(`${world.origin}/console`);
        const users = await page.request.get(`${world.origin}/console/users`, { maxRedirects: 0 });

        // Assert
        expect(dashboard?.status()).toBe(404);
        expect(users.status()).toBe(404);
    });
});
