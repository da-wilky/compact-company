import { api, call, type Schemas } from '#lib/api/index.ts';
import { session } from '#lib/session.svelte.ts';

export type Hours = Pick<Schemas['Hours'], 'tracked' | 'billable' | 'paid' | 'invoiced'>;

const none = (): Hours => ({ tracked: 0, billable: 0, paid: 0, invoiced: 0 });

/** Whether the signed-in user may see hours: they show what has been paid. */
export const seesHours = () => ['owner', 'accountant'].includes(session.view?.user?.role ?? '');

export async function loadHours(query: { customer_id?: number; project_id?: number; todo_id?: number } = {}) {
	if (!seesHours()) return [];
	return (await call(api.GET('/api/hours', { params: { query } }))).data ?? [];
}

export function total(rows: Hours[]): Hours {
	return rows.reduce(
		(sum, row) => ({
			tracked: sum.tracked + row.tracked,
			billable: sum.billable + row.billable,
			paid: sum.paid + row.paid,
			invoiced: sum.invoiced + row.invoiced
		}),
		none()
	);
}

export function totalsBy<K>(rows: Schemas['Hours'][], key: (row: Schemas['Hours']) => K): Map<K, Hours> {
	const groups = new Map<K, Schemas['Hours'][]>();
	for (const row of rows) groups.set(key(row), [...(groups.get(key(row)) ?? []), row]);
	return new Map([...groups].map(([k, list]) => [k, total(list)]));
}

export const unpaid = (hours: Hours) => hours.billable - hours.paid;
