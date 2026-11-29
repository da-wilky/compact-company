import type { Schemas } from '#lib/api/index.ts';

export function contactName(contact: Schemas['CustomerContact']): string {
	return [contact.title, contact.first_name, contact.last_name].filter(Boolean).join(' ');
}
