import type { Page } from '@playwright/test';

import { expect, login, test, type Person } from './fixtures';
import type { World } from './support/world';

type StreamEvent = [name: string, payload: Record<string, unknown>];

const ARGUMENTS = { resource: 'orders', filter: { total__gt: 500 } };

const ORDERS = {
    data: [
        { id: 'order-1', type: 'orders', attributes: { number: '#10482', customer: 'Northline Supply' } },
        { id: 'order-2', type: 'orders', attributes: { number: '#10476', customer: 'Harbor & Pine Co.' } },
    ],
    meta: { total: 18 },
};

const THINKING: StreamEvent[] = [
    ['reasoning_start', { id: 'thought' }],
    ['reasoning_delta', { id: 'thought', delta: 'Filtering the open orders by total' }],
    ['reasoning_end', { id: 'thought' }],
];

const CALL: StreamEvent = ['tool_call', { id: 'call', name: 'list_records', arguments: ARGUMENTS }];

async function openAssistant(page: Page, world: World, admin: Person): Promise<void> {
    await world.serve();
    await login(page, world, admin.email);
    await expect(page).toHaveURL(`${world.origin}/console`);
    await page.goto(`${world.origin}/console/assistant`);
}

/** Replace the provider's reply, so no test needs a real key. */
async function reply(page: Page, events: StreamEvent[]): Promise<void> {
    await page.route('**/console/assistant/messages', (route) =>
        route.fulfill({
            contentType: 'text/event-stream',
            body: events.map(([name, payload]) => `event: ${name}\ndata: ${JSON.stringify(payload)}\n\n`).join(''),
        }),
    );
}

async function ask(page: Page, question: string): Promise<void> {
    await page.getByLabel('Message Assistant').fill(question);
    await page.getByRole('button', { name: 'Send' }).click();
}

async function addPersonalKey(page: Page, world: World, name: string): Promise<void> {
    await page.goto(`${world.origin}/console/assistant/settings?add=personal`);
    await page.getByLabel('Name').fill(name);
    await page.getByRole('combobox', { name: 'Provider' }).selectOption('openai');
    await page.getByLabel('API key').fill('sk-test-not-a-real-key');
    await page.getByRole('checkbox', { name: 'Default for this provider' }).check();
    await page.getByRole('button', { name: 'Save key' }).click();
    await expect(page.getByRole('button', { name: `Edit key ${name}` })).toBeVisible();
}

test.describe('with a provider', () => {
    // Port 9 refuses connections, so a reply that is not mocked fails without leaving this machine.
    test.use({ worldOptions: { env: { OPENAI_API_KEY: 'sk-test', OPENAI_BASE_URL: 'http://127.0.0.1:9/v1' } } });

    test('the key picker works from the keyboard and names the chosen key in the request', async ({
        page,
        world,
        admin,
    }) => {
        await openAssistant(page, world, admin);
        await addPersonalKey(page, world, 'Prod OpenAI');
        await page.goto(`${world.origin}/console/assistant`);
        await reply(page, [['finished', { text: 'Done.' }]]);
        const picker = page.getByRole('combobox', { name: 'Key' });

        await picker.focus();
        await page.keyboard.press('Enter');
        const menu = page.getByRole('listbox', { name: 'Key' });
        await expect(menu.getByRole('option', { name: 'Automatic' })).toHaveAttribute('aria-selected', 'true');
        await expect(menu.getByRole('group', { name: 'Your keys' })).toContainText('Prod OpenAIOpenAI (default)');
        await expect(menu.getByRole('group', { name: 'Deployment credentials' })).toContainText('OpenAI');
        await expect(menu.getByText('System keys')).toHaveCount(0);

        await page.keyboard.press('Escape');
        await expect(menu).toHaveCount(0);
        await page.keyboard.press('ArrowDown');
        await page.keyboard.press('ArrowDown');
        await page.keyboard.press('Enter');
        await expect(picker).toHaveText('Prod OpenAI · OpenAI (default)');
        await expect(picker).toBeFocused();

        const request = page.waitForRequest('**/console/assistant/messages');
        await ask(page, 'Hello');
        const body = (await request).postDataJSON() as { key_id: string | null };
        expect(body.key_id).toMatch(/^[0-9a-f-]{36}$/);
        await expect(page.getByText('Done.', { exact: true })).toBeVisible();
    });

    test('a key moves between the active and inactive lists, and can be deleted', async ({ page, world, admin }) => {
        await openAssistant(page, world, admin);
        await addPersonalKey(page, world, 'Prod OpenAI');
        const keys = page.getByRole('region', { name: 'Your personal keys' });
        const row = keys.getByRole('row', { name: /Prod OpenAI/ });
        await expect(row).toContainText('active');
        await expect(row).toContainText(/\d{4}-\d{2}-\d{2}/);

        await keys.getByRole('button', { name: 'Edit key Prod OpenAI' }).click();
        await keys.getByRole('checkbox', { name: 'Enabled' }).uncheck();
        await keys.getByRole('button', { name: 'Save changes' }).click();
        await expect(keys.getByRole('tab', { name: 'Inactive 1' })).toHaveAttribute('aria-selected', 'true');
        await expect(row).toContainText('disabled');

        await keys.getByRole('button', { name: 'Delete key Prod OpenAI' }).click();
        await page.getByRole('alertdialog').getByRole('button', { name: 'Delete key' }).click();
        await expect(keys.getByText('You have no personal keys yet.')).toBeVisible();
    });

    test('returned records stay folded until asked for, and code can be copied', async ({
        page,
        world,
        admin,
        context,
    }) => {
        await context.grantPermissions(['clipboard-read', 'clipboard-write']);
        await openAssistant(page, world, admin);
        await reply(page, [
            ...THINKING,
            CALL,
            [
                'tool_result',
                { result: { id: 'call', name: 'list_records', output: { kind: 'json', value: ORDERS } } },
            ],
            ['finished', { text: 'Two orders are over $500.' }],
        ]);

        await ask(page, 'Which orders are over $500?');
        await page.getByRole('button', { name: /^Worked/ }).click();
        await page.getByRole('button', { name: /Read orders/ }).click();

        await expect(page.getByText('Returned 2 of 18 orders.')).toBeVisible();
        await expect(page.getByRole('table')).toHaveCount(0);
        await page.getByRole('button', { name: 'Show records' }).click();
        await expect(page.getByRole('table')).toContainText('Northline Supply');
        await page.getByRole('button', { name: 'Hide records' }).click();
        await expect(page.getByRole('table')).toHaveCount(0);

        await page.getByRole('button', { name: 'Copy arguments for list_records' }).click();
        await expect(page.getByRole('button', { name: 'Copied' })).toBeVisible();
        const copied = await page.evaluate(() => navigator.clipboard.readText());
        expect(JSON.parse(copied)).toEqual(ARGUMENTS);
    });

    test('a failed reply opens at the step that failed', async ({ page, world, admin }) => {
        await openAssistant(page, world, admin);
        await reply(page, [
            ...THINKING,
            CALL,
            [
                'tool_result',
                {
                    result: {
                        id: 'call',
                        name: 'list_records',
                        failed: true,
                        output: { kind: 'text', value: 'This tool call did not finish.' },
                    },
                },
            ],
            ['error', { message: 'The provider took too long to respond. Try again.' }],
        ]);

        await ask(page, 'Which orders are over $500?');

        await expect(page.getByText('The provider took too long to respond. Try again.')).toBeVisible();
        await expect(page.getByRole('button', { name: /^Worked/ })).toHaveAttribute('aria-expanded', 'true');
        await expect(page.getByRole('button', { name: /Reading orders/ })).toHaveAttribute('aria-expanded', 'true');
        await expect(page.getByRole('button', { name: /Thinking/ })).toHaveAttribute('aria-expanded', 'false');
        await expect(page.getByPlaceholder('Ask about resources, fields, or records…')).toBeEnabled();
    });

    test('the message box says a reply is in progress until it is stopped', async ({ page, world, admin }) => {
        await openAssistant(page, world, admin);
        // Left unanswered, so the run stays open until it is stopped.
        await page.route('**/console/assistant/messages', () => {});

        await ask(page, 'Which orders are over $500?');

        await expect(page.getByPlaceholder('Assistant is replying…')).toBeVisible();
        await expect(page.getByText('You can send another message when this reply finishes')).toBeVisible();
        await expect(page.getByRole('combobox', { name: 'Key' })).toBeDisabled();
        await page.getByRole('button', { name: 'Stop' }).click();
        await expect(page.getByText('You stopped this run before it answered.')).toBeVisible();
        await expect(page.getByText('Enter sends. Shift+Enter adds a new line.')).toBeVisible();
    });

    test('up arrow puts the last prompt back in the message box', async ({ page, world, admin }) => {
        await openAssistant(page, world, admin);
        await reply(page, [['finished', { text: 'I can list records.' }]]);

        await ask(page, 'what tools do you have?');
        await expect(page.getByText('I can list records.', { exact: true })).toBeVisible();

        const box = page.getByLabel('Message Assistant');
        await expect(box).toHaveValue('');
        await box.focus();
        await page.keyboard.press('ArrowUp');
        await expect(box).toHaveValue('what tools do you have?');
        await page.keyboard.press('ArrowDown');
        await expect(box).toHaveValue('');
    });

    test('while Assistant is off, past conversations open to read and nothing can be sent', async ({
        page,
        world,
        admin,
    }) => {
        await openAssistant(page, world, admin);
        await ask(page, 'Which orders are open?');
        await expect(page.getByText('Assistant could not reach the provider.')).toBeVisible();
        const saved = page.getByRole('navigation', { name: 'Saved conversations' }).getByRole('link');
        await expect(saved).toHaveCount(1);

        await page.goto(`${world.origin}/console/assistant/settings`);
        await page.getByRole('switch', { name: 'Enable Assistant' }).click();
        await expect(page.getByRole('switch', { name: 'Enable Assistant' })).toHaveAttribute('aria-checked', 'false');
        await page.getByRole('complementary', { name: 'Console navigation' }).getByRole('link', { name: 'Assistant' }).click();

        await expect(page.getByRole('heading', { name: 'Assistant is turned off' })).toBeVisible();
        await expect(page.getByText('An operator turned Assistant off. You can still read')).toBeVisible();
        await expect(page.getByRole('link', { name: 'Open Assistant settings' })).toBeVisible();
        await expect(page.getByRole('button', { name: 'New', exact: true })).toHaveCount(0);

        await saved.click();
        await expect(page.getByRole('region', { name: 'Messages' })).toContainText('Which orders are open?');
        await expect(page.getByText('An operator turned Assistant off.')).toBeVisible();
        await expect(page.getByLabel('Message Assistant')).toHaveCount(0);
        await expect(page.getByRole('combobox', { name: 'Key' })).toHaveCount(0);
    });
});

test.describe('with stored keys overridden', () => {
    test.use({
        worldOptions: {
            env: { OPENAI_API_KEY: 'sk-test', OPENAI_BASE_URL: 'http://127.0.0.1:9/v1', CHARTER_AI_KEY_OVERRIDE: 'true' },
        },
    });

    test('saving a key warns that it will be ignored', async ({ page, world, admin }) => {
        await openAssistant(page, world, admin);

        await page.goto(`${world.origin}/console/assistant/settings?add=personal`);
        await expect(page.getByText('You can save this key, but Assistant will ignore it')).toBeVisible();
        await addPersonalKey(page, world, 'Prod OpenAI');

        await expect(page.getByText('It stays your OpenAI default if the override is turned off.')).toBeVisible();
        await expect(page.getByText('default', { exact: true })).toHaveCount(0);
    });
});
