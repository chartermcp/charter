const FIRST = [
    'Mira',
    'Jonah',
    'Priya',
    'Ellis',
    'Noor',
    'Soren',
    'Leila',
    'Theo',
    'Anika',
    'Callum',
    'Yara',
    'Felix',
];
const LAST = [
    'Okoye',
    'Berg',
    'Nakamura',
    'Silva',
    'Kaur',
    'Novak',
    'Haddad',
    'Iversen',
    'Costa',
    'Rahman',
    'Bergstrom',
    'Diallo',
];

let next = 1;

export interface Person {
    name: string;
    email: string;
}

export function person(): Person {
    const first = FIRST[Math.floor(Math.random() * FIRST.length)] ?? 'Mira';
    const last = LAST[Math.floor(Math.random() * LAST.length)] ?? 'Okoye';
    const n = next++;
    return {
        name: `${first} ${last}`,
        email: `${slug(first)}.${slug(last)}+${process.pid}.${n}@example.com`,
    };
}

export function uniqueToken(prefix: string): string {
    const n = next++;
    return `${prefix}${process.pid}${n}`.toLowerCase().replace(/[^a-z0-9]/g, '');
}

function slug(value: string): string {
    const cleaned = value
        .toLowerCase()
        .replace(/[^a-z0-9]/g, '')
        .slice(0, 20);
    return cleaned === '' ? 'user' : cleaned;
}
