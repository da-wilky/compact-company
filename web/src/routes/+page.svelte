<script lang="ts">
	import { api, call, type Schemas } from '#lib/api/index.ts';
	import { dueLabel, formatDay } from '#lib/dates.ts';
	import { daysUntil, deadlineTitle } from '#lib/deadlines.ts';
	import { formatMoney } from '#lib/money.ts';
	import GettingStarted from '#lib/components/GettingStarted.svelte';
	import { t } from '#lib/i18n.svelte.ts';
	import { session } from '#lib/session.svelte.ts';
	import { clock, timers } from '#lib/timers.svelte.ts';

	const user = $derived(session.view?.user);
	const works = $derived(user?.role === 'owner' || user?.role === 'staff');
	let todos = $state<Schemas['Todo'][]>([]);
	let week = $state<Schemas['TimeEntry'][]>([]);

	$effect(() => {
		if (!works || !user) return;
		call(api.GET('/api/todos', { params: { query: { assignee_id: user.id, done: false } } })).then(
			({ data }) =>
				(todos = (data ?? [])
					.toSorted((a, b) => (a.due_date ?? '9999').localeCompare(b.due_date ?? '9999'))
					.slice(0, 8))
		);
		const now = new Date();
		const monday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - ((now.getDay() + 6) % 7));
		const from = monday.getTime() / 1000;
		call(api.GET('/api/time', { params: { query: { from, to: from + 7 * 86400 } } })).then(
			({ data }) => (week = data ?? [])
		);
	});

	let overview = $state<Schemas['Overview']>();
	const money = $derived(user?.role === 'owner' || user?.role === 'accountant');
	$effect(() => {
		if (!user) return;
		timers.list.length;
		call(api.GET('/api/overview')).then(({ data }) => (overview = data));
	});

	let deadlines = $state<Schemas['Deadline'][]>([]);
	$effect(() => {
		if (!money) return;
		call(api.GET('/api/deadlines')).then(
			({ data }) => (deadlines = (data ?? []).filter((d) => daysUntil(d.due) >= 0).slice(0, 3))
		);
	});

	const year = new Date().getFullYear();
	let euer = $state<Schemas['EuerView']>();
	$effect(() => {
		if (!money || !session.view?.simple_books) return;
		call(api.GET('/api/tax/euer', { params: { query: { year } } })).then(({ data }) => (euer = data));
	});

	const hours = $derived(week.reduce((sum, e) => sum + (e.ended_at ?? timers.now) - e.started_at, 0));
</script>

<div class="page-head">
	<div>
		<p class="muted">{t('nav.overview')}</p>
		<h1>{t('home.greeting', { name: user?.name ?? '' })}</h1>
	</div>
</div>

{#if overview?.backup_failure}
	<p class="alert" role="alert">{t('home.backup_failed')} <a href="/backup">{t('backup.title')}</a></p>
{/if}

{#if overview?.getting_started}
	<GettingStarted steps={overview.getting_started} />
{/if}

{#if works}
	<div class="grid">
		<section class="card stack">
			<h2>{t('home.my_todos')}</h2>
			{#if todos.length}
				<ul class="list">
					{#each todos as todo (todo.id)}
						{const due = $derived(dueLabel(todo.due_date, todo.done))}
						<li>
							<div>
								<a href="/todos/{todo.id}">{todo.title}</a>
								<small class="muted">{todo.customer_name} · {todo.project_name}</small>
							</div>
							{#if due}<small class={{ overdue: due.overdue }}>{due.text}</small>{/if}
						</li>
					{/each}
				</ul>
			{:else}
				<p class="muted">{t('home.no_todos')}</p>
			{/if}
			<a href="/todos">{t('home.all_todos')}</a>
		</section>
		<section class="card stack">
			<h2>{t('home.this_week')}</h2>
			<p class="hours">{clock(hours)}<small class="muted"> h</small></p>
			<p class="muted">{t('home.timers', { count: timers.list.length })}</p>
			<a href="/time">{t('home.to_time')}</a>
		</section>
	</div>
{/if}


{#if overview && (money || overview.running.length)}
	<div class="cards">
		{#if euer}
			<section class="card stack">
				<h2>{t('simple.year', { year })}</h2>
				<dl class="figures">
					<dt>{t('tax.income')}</dt><dd>{formatMoney(euer.income, 'EUR')}</dd>
					<dt>{t('tax.expenses')}</dt><dd>{formatMoney(euer.expenses, 'EUR')}</dd>
					<dt><strong>{t('simple.profit')}</strong></dt><dd><strong>{formatMoney(euer.profit, 'EUR')}</strong></dd>
				</dl>
				<a href="/tax?tab=euer">{t('simple.to_euer')}</a>
			</section>
		{/if}
		{#if money}
			<section class="card stack">
				<h2>{t('home.deadlines')}</h2>
				{#if deadlines.length}
					<ul class="list">
						{#each deadlines as deadline (deadline.key)}
							{const left = $derived(daysUntil(deadline.due))}
							<li>
								<strong>{deadlineTitle(deadline)}</strong>
								<small class={{ overdue: left <= 7 }}>{formatDay(deadline.due, { dateStyle: 'medium' })}</small>
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">{t('tax.no_deadlines')}</p>
				{/if}
				<a href="/tax?tab=deadlines">{t('tax.deadlines')}</a>
			</section>
		{/if}
		{#if user?.role === 'accountant'}
			<section class="card stack">
				<h2>{t('home.books')}</h2>
				<ul class="list links">
					<li><a href="/books">{t('term.journal')}</a></li>
					<li><a href="/tax">{t('home.tax_figures')}</a></li>
					<li><a href="/tax?tab=exports">{t('home.exports')}</a></li>
					<li><a href="/open-items">{t('open_items.title')}</a></li>
				</ul>
			</section>
		{/if}
		{#if overview.running.length && user?.role === 'owner'}
			<section class="card stack">
				<h2>{t('home.running')}</h2>
				<ul class="list">
					{#each overview.running as timer (timer.id)}
						<li>
							<div>
								<strong>{timer.todo_title ?? timer.description ?? timer.project_name}</strong>
								<small class="muted">{timer.user_name} · {timer.customer_name} · {timer.project_name}</small>
							</div>
							<small class="muted">{clock(timers.now - timer.started_at)}</small>
						</li>
					{/each}
				</ul>
			</section>
		{/if}
		{#if money}
			<section class="card stack">
				<h2>{t('home.unbilled')}</h2>
				{#if overview.unbilled.length}
					<ul class="list">
						{#each overview.unbilled as project (project.project_id)}
							<li>
								<div>
									<strong>{project.project_name}</strong>
									<small class="muted">{project.customer_name} · {t('documents.unbilled_hours', { hours: (project.minutes / 60).toLocaleString(undefined, { maximumFractionDigits: 2 }) })}</small>
								</div>
								{#if project.amount}<span class="amount">{formatMoney(project.amount.minor, project.amount.currency)}</span>{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">{t('home.nothing_unbilled')}</p>
				{/if}
			</section>
			<section class="card stack">
				<h2>{t('home.open_invoices')}</h2>
				{#if overview.open_invoices.length}
					<ul class="list">
						{#each overview.open_invoices as invoice (invoice.id)}
							<li>
								<div>
									<a href={`/documents/${invoice.id}`}>{invoice.number}</a>
									<small class="muted">{invoice.customer_name}{#if invoice.due_date}&nbsp;· {t('documents.due_date')} {formatDay(invoice.due_date, { dateStyle: 'medium' })}{/if}</small>
								</div>
								<span class={['amount', { overdue: invoice.overdue }]}>{formatMoney(invoice.due.minor, invoice.due.currency)}</span>
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">{t('home.no_open_invoices')}</p>
				{/if}
				<a href="/documents">{t('documents.title')}</a>
			</section>
			{#if overview.recurring_drafts.length}
				<section class="card stack">
					<h2>{t('home.recurring_drafts')}</h2>
					<ul class="list">
						{#each overview.recurring_drafts as draft (draft.id)}
							<li>
								<div>
									<a href={`/documents/${draft.id}`}>{draft.title ?? t('term.draft')}</a>
									<small class="muted">{draft.customer_name} · {formatDay(draft.recurring_date, { dateStyle: 'medium' })}</small>
								</div>
							</li>
						{/each}
					</ul>
					<a href="/recurring">{t('recurring.title')}</a>
				</section>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.grid {
		display: grid;
		gap: 1rem;
		align-items: start;
	}
	@media (min-width: 900px) {
		.grid {
			grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
		}
	}
	li a {
		color: var(--text);
		font-weight: 500;
		text-decoration: none;
	}
	.overdue {
		color: var(--danger);
	}
	.cards {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(min(100%, 20rem), 1fr));
		gap: 1rem;
		margin-top: 1rem;
		align-items: start;
	}
	.amount {
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
	}
	.figures {
		display: grid;
		grid-template-columns: 1fr auto;
		gap: 0.375rem 1rem;
		margin: 0;
	}
	.figures dd {
		margin: 0;
		text-align: right;
		font-variant-numeric: tabular-nums;
	}
	.hours {
		font: 700 2.5rem var(--font-display);
		font-variant-numeric: tabular-nums;
	}
</style>
