import type { Page } from '@playwright/test';

import { expect, login, test, type Person } from './fixtures';
import type { World } from './support/world';

const PERSON_ID = '7d0f6c1e-3a52-4c1b-9a3e-2f4b8c6d1e90';

const TICKET = {
    title: 'Tpyo in the title',
    notes: 'Customer asked for a refund',
    score: 42,
    due_at: '2027-01-15T09:30:00Z',
    details: { channel: 'phone' },
    priority: 'high',
    urgent: true,
    owner: PERSON_ID,
    watchers: [PERSON_ID],
};

/** Change only the title of a record whose other fields the role can edit but not read. */
async function renameRecord(page: Page, world: World, admin: Person, resource: string, data: object): Promise<string> {
    await world.importConfig('write_only_fields.toml');
    const id = await world.insertRecord(resource, data);
    await world.serve();
    await login(page, world, admin.email);
    await expect(page).toHaveURL(`${world.origin}/console`);

    // The page must not reveal the hidden value, or this is not the write-only case.
    const response = await page.goto(`${world.origin}/console/resources/${resource}/records/${id}`);
    expect(await response?.text()).not.toContain(TICKET.notes);

    const title = page.locator('#record-editor-form input[type="text"]').and(page.locator(`[value="${TICKET.title}"]`));
    await title.fill('Typo in the title');
    await page.getByRole('button', { name: 'Save changes' }).click();
    await expect
        .poll(async () => (await world.recordData(resource, id)).title, { message: 'the new title is saved', timeout: 5_000 })
        .toBe('Typo in the title');
    return id;
}

test('saving a record keeps the fields a role can edit but not read', async ({ page, world, admin }) => {
    const id = await renameRecord(page, world, admin, 'tickets', TICKET);

    expect(await world.recordData('tickets', id)).toEqual({ ...TICKET, title: 'Typo in the title' });
});

test('a required field a role cannot read does not block saving other fields', async ({ page, world, admin }) => {
    const memo = { title: TICKET.title, notes: TICKET.notes };
    const id = await renameRecord(page, world, admin, 'memos', memo);

    expect(await world.recordData('memos', id)).toEqual({ ...memo, title: 'Typo in the title' });
});

test('a hidden field can be replaced or cleared, and its value kept after a change of mind', async ({
    page,
    world,
    admin,
}) => {
    const id = await renameRecord(page, world, admin, 'tickets', TICKET);
    const save = page.getByRole('button', { name: 'Save changes' });
    await expect(save).toBeDisabled();

    await page.getByRole('button', { name: 'Replace priority' }).click();
    await page.locator('#record-editor-form input[type="text"]').last().fill('low');
    await page.getByRole('button', { name: 'Replace urgent' }).click();
    await page.getByRole('button', { name: 'Replace details' }).click();
    await page.getByRole('button', { name: 'Replace notes' }).click();
    await page.getByRole('button', { name: 'Keep current notes' }).click();
    await save.click();

    // The field is hidden again once the save has finished.
    await expect(page.getByRole('button', { name: 'Replace priority' })).toBeVisible();
    expect(await world.recordData('tickets', id)).toEqual({
        ...TICKET,
        title: 'Typo in the title',
        priority: 'low',
        urgent: false,
        details: null,
    });
});

test('saving leaves alone a field someone else changed in the meantime', async ({ page, world, admin }) => {
    await world.serve();
    const slug = 'first-slug';
    const id = await world.insertRecord('pages', { title: 'Old title', slug, body: 'Old body', published: true });
    await login(page, world, admin.email);
    await expect(page).toHaveURL(`${world.origin}/console`);
    const path = `${world.origin}/console/resources/pages/records/${id}`;
    await page.goto(path);
    const other = await page.context().newPage();
    await other.goto(path);

    await other.locator('#record-editor-form textarea').fill('New body');
    await other.getByRole('button', { name: 'Save changes' }).click();
    await expect.poll(async () => (await world.recordData('pages', id)).body).toBe('New body');
    await page.locator('#record-editor-form input[value="Old title"]').fill('New title');
    await page.getByRole('button', { name: 'Save changes' }).click();
    await expect.poll(async () => (await world.recordData('pages', id)).title).toBe('New title');

    expect(await world.recordData('pages', id)).toEqual({ title: 'New title', slug, body: 'New body', published: true });
});
