import { uniqueToken } from './support/person';
import { expect, login, person, test } from './fixtures';

test('admin can manage resources, records, roles, users, and tokens', async ({ page, world, admin }) => {
    // Arrange
    await world.serve();
    await login(page, world, admin.email);
    await expect(page).toHaveURL(`${world.origin}/console`);

    const resource = uniqueToken('notes');
    const role = uniqueToken('reviewer');
    const createdUser = person();
    const tokenName = uniqueToken('console');
    const pageTitle = `Harbor ${uniqueToken('page')}`;
    const pageSlug = uniqueToken('slug');

    // Act / Assert: resources
    await page.goto(`${world.origin}/console/resources/posts`);
    await page.getByRole('button', { name: 'New resource' }).click();
    await page.locator('#create-resource-drawer-form').getByLabel('Name').fill(resource);
    await page.locator('#create-resource-drawer-form').getByLabel('Description').fill('Console e2e notes');
    await page.getByRole('button', { name: 'Create resource' }).click();
    await expect(page).toHaveURL(`${world.origin}/console/resources/${resource}`);
    await expect(page.getByText(`/v1/${resource}`)).toBeVisible();

    // Act / Assert: records
    await page.goto(`${world.origin}/console/resources/pages/records/create`);
    await expect(page.getByRole('heading', { name: 'New Pages record' })).toBeVisible();
    await field(page, 'Title').fill(pageTitle);
    await field(page, 'Slug').fill(pageSlug);
    await field(page, 'Body').fill('Created from the console e2e suite.');
    await page.getByRole('button', { name: 'Create record' }).click();
    await expect(page).toHaveURL(/\/console\/resources\/pages\/records\/[0-9a-f-]{36}$/);
    await page.goto(`${world.origin}/console/resources/pages/records`);
    await expect(page.getByText(pageTitle)).toBeVisible();

    // Act / Assert: roles
    await page.goto(`${world.origin}/console/permissions`);
    await page.getByRole('button', { name: 'New role' }).click();
    await page.locator('#new-role-form').getByLabel('Role name').fill(role);
    await page.locator('#new-role-form').getByLabel('Description').fill('Console e2e role');
    await page.getByRole('button', { name: 'Create role' }).click();
    await expect(page).toHaveURL(new RegExp(`/console/permissions\\?role=${role}`));
    await expect(page.getByRole('tab', { name: new RegExp(role) })).toBeVisible();

    // Act / Assert: users
    await page.goto(`${world.origin}/console/users`);
    await page.getByRole('button', { name: 'New user' }).click();
    await page.locator('#user-drawer-form').getByLabel('Name').fill(createdUser.name);
    await page.locator('#user-drawer-form').getByLabel('Email').fill(createdUser.email);
    await page.locator('#user-drawer-form').getByLabel('Password').fill(world.password);
    await page.getByRole('button', { name: 'Create user' }).click();
    await expect(page.locator('p.font-mono', { hasText: createdUser.email })).toBeVisible();

    // Act / Assert: tokens
    await page.goto(`${world.origin}/console/tokens`);
    await page.getByRole('button', { name: 'Issue token' }).click();
    await page.locator('#issue-token-form').getByLabel('Token name').fill(tokenName);
    await page.locator('button[form="issue-token-form"]').click();
    await expect(page.getByText('Copy your new API token now')).toBeVisible();
    await expect(page.getByText(tokenName, { exact: true })).toBeVisible();
});

function field(page: import('@playwright/test').Page, label: string) {
    return page.locator('div.space-y-1\\.5').filter({ hasText: label }).locator('input, textarea').first();
}
