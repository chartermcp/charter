import { expandTryIt, expect, loginToDocs, test } from './fixtures';

test('overview shows the first-run path', async ({ page, world }) => {
    await page.goto(`${world.origin}/docs`);

    await expect(page.getByRole('heading', { name: 'Make the first call' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Open log in →' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Open list customers →' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Open create →' })).toBeVisible();
});

test('docs login stores a token and the header shows Token ready', async ({ page, world }) => {
    await loginToDocs(page, world.origin);

    await expect(page.getByRole('link', { name: /Token ready/ })).toBeVisible();
    const stored = await page.evaluate(() => window.sessionStorage.getItem('charter.docs.token'));
    expect(stored).toBeTruthy();
    expect(stored).toContain('token');
});

test('create customer uses form controls and renders the 201 body', async ({ page, world }) => {
    await loginToDocs(page, world.origin);
    await page.goto(`${world.origin}/docs/customers/create`);
    await expandTryIt(page);

    await fillCustomerForm(page);
    await page.getByRole('button', { name: 'Send request' }).click();

    const live = liveResponse(page);
    await expect(live).toBeVisible();
    await expect(live.getByText('201', { exact: true })).toBeVisible();
    await expect(live.locator('pre')).toContainText('"type": "customers"');
    await expect(page.locator('textarea')).toHaveCount(0);
});

test('list customers with no filters, then filter by tier=gold', async ({ page, world }) => {
    await loginToDocs(page, world.origin);
    await page.goto(`${world.origin}/docs/customers/list`);
    await expandTryIt(page);

    await expect(page.getByText('No filters. The list returns the first page.')).toBeVisible();
    await page.getByRole('button', { name: 'Send request' }).click();
    const live = liveResponse(page);
    await expect(live).toBeVisible();
    await expect(live.locator('pre')).toContainText('"meta"');
    const unfiltered = (await live.locator('pre').textContent()) ?? '';

    await page.getByRole('button', { name: 'Add filter' }).click();
    const filterRow = page.locator('div.grid').filter({ has: page.getByRole('button', { name: 'Remove' }) }).last();
    await filterRow.locator('select').nth(0).selectOption('tier');
    const valueSelect = filterRow.locator('select').nth(2);
    if (await valueSelect.count()) {
        const gold = valueSelect.locator('option[value="gold"]');
        await valueSelect.selectOption((await gold.count()) ? 'gold' : { index: 1 });
    } else {
        await filterRow.getByPlaceholder('Value').fill('gold');
    }
    await page.getByRole('button', { name: 'Send request' }).click();
    await expect(live.locator('pre')).toContainText('"meta"');
    if (unfiltered.includes('"gold"')) {
        await expect(live.locator('pre')).toContainText('"gold"');
    }
});

test('method page has no action dropdown', async ({ page, world }) => {
    await page.goto(`${world.origin}/docs/customers/create`);

    await expect(page.getByRole('heading', { name: /Create/ })).toBeVisible();
    await expect(page.getByLabel('Try it action')).toHaveCount(0);
});

function liveResponse(page: import('@playwright/test').Page) {
    return page.locator('div.overflow-hidden').filter({
        has: page.getByRole('button', { name: 'Copy live response' }),
    });
}

async function fillCustomerForm(page: import('@playwright/test').Page): Promise<void> {
    const stamp = `${Date.now()}`;
    await fillIfPresent(page, 'full_name', `Docs Customer ${stamp}`);
    await fillIfPresent(page, 'email', `docs.customer.${stamp}@example.com`);
    await fillIfPresent(page, 'phone', '+1 415 555 0100');
    await fillIfPresent(page, 'website', 'https://example.com');
    await fillIfPresent(page, 'country_code', 'US');

    const tier = page.locator('#try-tier');
    if (await tier.count()) {
        const gold = tier.locator('option[value="gold"]');
        await tier.selectOption((await gold.count()) ? 'gold' : { index: 1 });
    }

    const marketing = page.locator('label').filter({ hasText: 'marketing_opt_in' });
    if (await marketing.count()) {
        await marketing.getByRole('button', { name: 'true', exact: true }).click();
    }

    const manager = page.locator('label').filter({ hasText: 'account_manager_id' }).locator('select');
    if (await manager.count()) {
        await expect(manager.locator('option')).not.toHaveCount(1);
        await manager.selectOption({ index: 1 });
    }
}

async function fillIfPresent(page: import('@playwright/test').Page, name: string, value: string): Promise<void> {
    const input = page.locator(`#try-${name}`);
    if (await input.count()) {
        await input.fill(value);
    }
}
