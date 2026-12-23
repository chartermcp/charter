import { expect, login, test } from './fixtures';

const EVENT = { title: 'Launch', starts_at: '2027-01-15T09:30:00Z', synced_at: 1_800_000_000 };

// Behind UTC, so reading a UTC time as local time would move it by five hours.
test.use({ timezoneId: 'America/New_York' });

test('dates are edited in UTC and timestamps as numbers', async ({ page, world, admin }) => {
    await world.importConfig('dates.toml');
    const id = await world.insertRecord('events', EVENT);
    await world.serve();
    await login(page, world, admin.email);
    await expect(page).toHaveURL(`${world.origin}/console`);
    await page.goto(`${world.origin}/console/resources/events/records/${id}`);
    const startsAt = page.locator('#record-editor-form input[type="datetime-local"]').first();
    const syncedAt = page.locator('#record-editor-form input[type="number"]');
    const save = page.getByRole('button', { name: 'Save changes' });

    await expect(startsAt).toHaveValue('2027-01-15T09:30');
    await startsAt.fill('2027-01-15T10:45');
    await expect(startsAt).toHaveValue('2027-01-15T10:45');
    await save.click();
    await expect
        .poll(async () => (await world.recordData('events', id)).starts_at)
        .toBe('2027-01-15T10:45:00.000Z');

    await expect(syncedAt).toHaveValue('1800000000');
    await syncedAt.fill('1800000060');
    await save.click();
    await expect.poll(async () => (await world.recordData('events', id)).synced_at).toBe(1_800_000_060);

    await startsAt.fill('');
    await save.click();
    await expect.poll(async () => (await world.recordData('events', id)).starts_at).toBeNull();
});
