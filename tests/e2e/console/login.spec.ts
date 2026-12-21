import { expect, login, test } from './fixtures';

test('admin signs in and lands on the console', async ({ page, world, admin }) => {
    // Arrange
    await world.serve();

    // Act
    await login(page, world, admin.email);

    // Assert
    await expect(page).toHaveURL(`${world.origin}/console`);
    await expect(page.getByRole('heading', { name: 'System Overview' })).toBeVisible();
    await expect(page.locator('aside[aria-label="Console navigation"]')).toBeVisible();
});

test('member signs in and lands on the account page', async ({ page, world, member }) => {
    // Arrange
    await world.serve();

    // Act
    await login(page, world, member.email);

    // Assert
    await expect(page).toHaveURL(`${world.origin}/account`);
    await expect(page.getByLabel('Email')).toHaveValue(member.email);
});

test('wrong password stays on the login page', async ({ page, world, admin }) => {
    // Arrange
    await world.serve();

    // Act
    await login(page, world, admin.email, 'wrong-password');

    // Assert
    await expect(page).toHaveURL(/\/login/);
    await expect(page.getByRole('alert')).toHaveText('These credentials do not match our records.');
    await page.goto(`${world.origin}/console`);
    await expect(page).toHaveURL(/\/login/);
});
