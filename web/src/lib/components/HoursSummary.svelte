<script lang="ts">
	import { type Hours, unpaid } from '#lib/hours.ts';
	import { t } from '#lib/i18n.svelte.ts';
	import { clock } from '#lib/timers.svelte.ts';

	let { hours }: { hours: Hours } = $props();
</script>

<div class="totals">
	<span><small>{t('hours.spent')}</small><strong>{clock(hours.tracked)}</strong></span>
	<span><small>{t('hours.billable')}</small><strong>{clock(hours.billable)}</strong></span>
	<span><small>{t('hours.paid')}</small><strong>{clock(hours.paid)}</strong></span>
	<span>
		<small>{t('hours.unpaid')}</small><strong>{clock(unpaid(hours))}</strong>
		<small>{t('hours.invoiced')}: {clock(hours.invoiced)} · {t('hours.unbilled')}: {clock(unpaid(hours) - hours.invoiced)}</small>
	</span>
</div>

<style>
	.totals {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem 1.5rem;
	}
	span {
		display: flex;
		flex-direction: column;
	}
	small {
		color: var(--muted);
		font-size: 0.75rem;
	}
	strong {
		font: 600 1.25rem var(--font-display);
		font-variant-numeric: tabular-nums;
	}
</style>
