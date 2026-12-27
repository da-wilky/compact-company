<script lang="ts">
	import { api, call, type ApiError, type Schemas } from '#lib/api/index.ts';
	import Segmented from '#lib/components/Segmented.svelte';
	import { loadHours, seesHours, totalsBy, unpaid } from '#lib/hours.ts';
	import { t } from '#lib/i18n.svelte.ts';
	import { clock } from '#lib/timers.svelte.ts';

	let archived = $state(false);
	let projects = $state<Schemas['Project'][]>([]);
	let hours = $state<Schemas['Hours'][]>([]);
	let search = $state('');
	let error = $state<ApiError>();

	const byProject = $derived(totalsBy(hours, (row) => row.project_id));
	const shown = $derived(
		projects.filter((p) =>
			`${p.customer_name} ${p.name}`.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase())
		)
	);

	async function load() {
		const result = await call(api.GET('/api/projects', { params: { query: { archived } } }));
		projects = result.data ?? [];
		error = result.error;
	}

	$effect(() => {
		archived;
		load();
	});
	loadHours().then((rows) => (hours = rows));
</script>

<div class="page-head">
	<h1>{t('projects.title')}</h1>
</div>

<div class="stack">
	<div class="row">
		<Segmented
			label={t('projects.title')}
			options={[
				{ value: 'active', label: t('app.active') },
				{ value: 'archived', label: t('app.archived') }
			]}
			value={archived ? 'archived' : 'active'}
			onchange={(v) => (archived = v === 'archived')}
		/>
		<input class="search" type="search" placeholder={t('app.search')} aria-label={t('app.search')} bind:value={search} />
	</div>

	{#if error}<p class="alert" role="alert">{t(error.message)}</p>{/if}

	{#if shown.length}
		<div class="table-wrap stacked">
			<table>
				<thead>
					<tr>
						<th>{t('term.project')}</th>
						<th>{t('term.customer')}</th>
						{#if seesHours()}
							<th class="num">{t('hours.spent')}</th>
							<th class="num">{t('hours.paid')}</th>
							<th class="num">{t('hours.unpaid')}</th>
						{/if}
					</tr>
				</thead>
				<tbody>
					{#each shown as project (project.id)}
						{const h = $derived(byProject.get(project.id))}
						<tr>
							<td data-label={t('term.project')}><a href="/projects/{project.id}">{project.name}</a></td>
							<td data-label={t('term.customer')}>
								<a class="customer" href="/customers/{project.customer_id}">{project.customer_name}</a>
							</td>
							{#if seesHours()}
								<td class="num" data-label={t('hours.spent')}>{clock(h?.tracked ?? 0)}</td>
								<td class="num" data-label={t('hours.paid')}>{clock(h?.paid ?? 0)}</td>
								<td class="num" data-label={t('hours.unpaid')}>{clock(h ? unpaid(h) : 0)}</td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{:else}
		<p class="card empty">{t(archived ? 'projects.none_archived' : 'projects.none')}</p>
	{/if}
</div>

<style>
	.search {
		flex: 1 1 12rem;
		width: auto;
	}
	a {
		color: var(--text);
		font-weight: 500;
	}
	.customer {
		color: var(--muted);
		font-weight: 400;
	}
	.num {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}
</style>
