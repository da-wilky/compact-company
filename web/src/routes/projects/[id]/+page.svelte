<script lang="ts">
	import { page } from '$app/state';
	import { api, call, type ApiError, type Schemas } from '#lib/api/index.ts';
	import HoursSummary from '#lib/components/HoursSummary.svelte';
	import Icon from '#lib/components/Icon.svelte';
	import { loadHours, seesHours, total, unpaid } from '#lib/hours.ts';
	import { t } from '#lib/i18n.svelte.ts';
	import { formatMoney } from '#lib/money.ts';
	import { session } from '#lib/session.svelte.ts';
	import { clock, openTimer } from '#lib/timers.svelte.ts';
	import { namePage } from '#lib/title.svelte.ts';

	const id = $derived(Number(page.params.id));
	const works = $derived(['owner', 'staff'].includes(session.view?.user?.role ?? ''));
	let project = $state<Schemas['Project']>();
	namePage(() => project?.name);
	let todos = $state<Schemas['Todo'][]>([]);
	let hours = $state<Schemas['Hours'][]>([]);
	let error = $state<ApiError>();

	const rows = $derived.by(() => {
		const byTodo = new Map(hours.map((h) => [h.todo_id ?? null, h]));
		const list = todos.map((todo) => ({ id: todo.id, title: todo.title, done: todo.done, hours: byTodo.get(todo.id) }));
		const listed = new Set(todos.map((todo) => todo.id));
		for (const h of hours) {
			if (h.todo_id != null && !listed.has(h.todo_id))
				list.push({ id: h.todo_id, title: h.todo_title ?? '', done: false, hours: h });
		}
		const loose = byTodo.get(null);
		return loose ? [...list, { id: null, title: t('hours.without_todo'), done: false, hours: loose }] : list;
	});

	$effect(() => {
		const query = { project_id: id };
		call(api.GET('/api/projects/{id}', { params: { path: { id } } })).then((result) => {
			project = result.data;
			error = result.error;
		});
		if (works) call(api.GET('/api/todos', { params: { query } })).then((result) => (todos = result.data ?? []));
		loadHours(query).then((list) => (hours = list));
	});
</script>

{#if error}<p class="alert" role="alert">{t(error.message)}</p>{/if}

{#if project}
	<div class="page-head">
		<div>
			<p class="muted">
				<a href="/projects">{t('projects.title')}</a> · <a href="/customers/{project.customer_id}">{project.customer_name}</a>
			</p>
			<h1>{project.name}</h1>
			<p class="muted">
				{project.hourly_rate == null ? t('projects.uses_customer_rate') : formatMoney(project.hourly_rate, project.currency)}
				· {t(project.billable ? 'projects.billable' : 'projects.not_billable')}
			</p>
		</div>
		{#if works}
			<div class="row">
				{#if !project.closed}
					<button class="primary" onclick={() => openTimer({ project_id: id })}>
						<Icon name="play" size={16} />{t('time.start')}
					</button>
				{/if}
				<a class="button" href="/todos?project={id}">{t('todos.title')}</a>
			</div>
		{/if}
	</div>

	<div class="stack">
		{#if seesHours()}
			<section class="card stack">
				<h2>{t('hours.title')}</h2>
				<HoursSummary hours={total(hours)} />
				<p class="muted">{t('hours.intro')}</p>
			</section>
		{/if}

		<section class="card stack">
			<h2>{t('todos.title')}</h2>
			{#if rows.length}
				<div class="table-wrap stacked">
					<table>
						<thead>
							<tr>
								<th>{t('term.todo')}</th>
								{#if seesHours()}
									<th class="num">{t('hours.spent')}</th>
									<th class="num">{t('hours.paid')}</th>
									<th class="num">{t('hours.unpaid')}</th>
								{/if}
							</tr>
						</thead>
						<tbody>
							{#each rows as row (row.id)}
								<tr class:done={row.done}>
									<td data-label={t('term.todo')}>
										<span class="title">{#if row.id != null && works}<a href="/todos/{row.id}">{row.title}</a>{:else}{row.title}{/if}</span>
									</td>
									{#if seesHours()}
										<td class="num" data-label={t('hours.spent')}>{clock(row.hours?.tracked ?? 0)}</td>
										<td class="num" data-label={t('hours.paid')}>{clock(row.hours?.paid ?? 0)}</td>
										<td class="num" data-label={t('hours.unpaid')}>{clock(row.hours ? unpaid(row.hours) : 0)}</td>
									{/if}
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{:else}
				<p class="muted">{t('projects.no_todos')}</p>
			{/if}
		</section>
	</div>
{/if}

<style>
	.muted a {
		color: inherit;
	}
	section {
		max-width: 48rem;
	}
	td a {
		color: var(--text);
		font-weight: 500;
	}
	.done .title {
		color: var(--muted);
		text-decoration: line-through;
	}
	.done .title a {
		color: inherit;
	}
	.num {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}
</style>
