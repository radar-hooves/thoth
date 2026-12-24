<script lang="ts">
  /** The Statistics view: one screen, no scroll. */
  import { invoke } from '@tauri-apps/api/core';
  import { Segmented } from '@poodle64/ui/segmented';
  import Flame from '@lucide/svelte/icons/flame';
  import { formatTotalDuration } from '../utils/format';
  import { friendlyModelName } from '../utils/model-name';
  import ActivityHeatmap, { type ActivityDay } from './ActivityHeatmap.svelte';

  interface InsightsData {
    totals: {
      totalCount: number;
      totalAudioSeconds: number;
      totalWords: number;
      typingTimeSavedSeconds: number;
    };
    activity: ActivityDay[];
    currentStreak: number;
    longestStreak: number;
    throughput: { name: string; speedFactor: number; count: number }[];
    modelUsage: { enhancedPct: number };
    lengthHistogram: { bucketLabel: string; count: number }[];
    timeOfDay: number[];
  }

  let { revision }: { revision: number } = $props();

  const RANGES = [
    { value: 'week', label: 'Week' },
    { value: 'month', label: 'Month' },
    { value: 'year', label: 'Year' },
    { value: 'allTime', label: 'All time' },
  ] as const;

  /** The backend's buckets, shortened to fit seven across. */
  const BUCKETS: Record<string, string> = {
    '0-5s': '<5s',
    '5-10s': '5–10',
    '10-20s': '10–20',
    '20-40s': '20–40',
    '40-60s': '40–60',
    '60-120s': '1–2m',
    '120s+': '2m+',
  };

  let range = $state<(typeof RANGES)[number]['value']>('allTime');
  let data = $state.raw<InsightsData | null>(null);
  let error = $state('');

  let request = 0;
  $effect(() => {
    void revision;
    const mine = ++request;
    invoke<InsightsData>('get_insights', { range }).then(
      (next) => {
        if (mine !== request) return;
        data = next;
        error = '';
      },
      (e) => (error = e instanceof Error ? e.message : String(e))
    );
  });

  const tiles = $derived.by(() => {
    if (!data) return [];
    const { totalCount, totalWords, totalAudioSeconds, typingTimeSavedSeconds } = data.totals;
    const days = (n: number) => `${n} day${n === 1 ? '' : 's'}`;
    return [
      {
        value: totalWords.toLocaleString('en-AU'),
        label: 'Words dictated',
        sub: `${totalCount.toLocaleString('en-AU')} recordings`,
      },
      {
        value: formatTotalDuration(totalAudioSeconds),
        label: 'Audio recorded',
        sub: `avg ${formatTotalDuration(totalCount ? totalAudioSeconds / totalCount : 0)}`,
      },
      {
        value: formatTotalDuration(typingTimeSavedSeconds),
        label: 'Typing time saved',
        sub: 'at 40 wpm',
      },
      {
        value: days(data.currentStreak),
        label: 'Daily streak',
        sub: `longest ${days(data.longestStreak)}`,
        flame: true,
      },
    ];
  });

  const hour = (h: number) => `${h % 12 || 12} ${h < 12 ? 'am' : 'pm'}`;
  const peakHour = $derived(data ? data.timeOfDay.indexOf(Math.max(...data.timeOfDay)) : 0);
  const peakCount = $derived(Math.max(1, ...(data?.timeOfDay ?? [])));
  const longest = $derived(Math.max(1, ...(data?.lengthHistogram.map((b) => b.count) ?? [])));
  const models = $derived(
    [...(data?.throughput ?? [])].sort((a, b) => b.count - a.count).slice(0, 3)
  );
  const fastest = $derived(Math.max(1, ...models.map((m) => m.speedFactor)));

  const card = 'bg-card border-border rounded-lg border';
</script>

<div class="flex min-h-0 flex-1 flex-col gap-2.5 px-5 py-3.5 [@media(max-height:540px)]:gap-2 [@media(max-height:540px)]:py-2">
  <div class="flex items-center justify-between">
    <h2 class="text-[0.9375rem] font-semibold">Dictation overview</h2>
    <Segmented label="Range" size="sm" options={RANGES} bind:value={range} />
  </div>

  {#if error}
    <p class="text-destructive text-sm" role="alert">{error}</p>
  {:else if !data}
    <p class="text-muted-foreground m-auto text-sm">Loading…</p>
  {:else}
    <div class="grid grid-cols-4 gap-3">
      {#each tiles as tile (tile.label)}
        <div class={[card, 'px-3.5 py-2']}>
          <p class="flex items-center gap-1.5 text-xl leading-tight font-bold whitespace-nowrap tabular-nums">
            {#if tile.flame}<Flame class="text-primary size-4" />{/if}
            {tile.value}
          </p>
          <p class="mt-0.5 text-xs font-medium">{tile.label}</p>
          <p class="text-muted-foreground text-[0.71875rem] tabular-nums">{tile.sub}</p>
        </div>
      {/each}
    </div>

    <div class={[card, 'px-4 py-2.5']}>
      <ActivityHeatmap activity={data.activity} />
    </div>

    <div class="grid min-h-0 flex-1 grid-cols-3 gap-3">
      <section class={[card, 'flex min-h-0 flex-col gap-1.5 px-3.5 py-2.5']}>
        <div class="flex items-baseline justify-between">
          <h3 class="text-[0.8125rem] font-semibold">Time of day</h3>
          <span class="text-muted-foreground text-xs">Peak: {hour(peakHour)}</span>
        </div>
        <div class="flex min-h-0 flex-1 items-end gap-[3px]">
          {#each data.timeOfDay as count, h (h)}
            <div
              class={['flex-1 rounded-t-sm', h === peakHour ? 'bg-primary' : 'bg-primary/45']}
              style:height="{Math.max(4, (count / peakCount) * 100)}%"
              title="{hour(h)}: {count}"
            ></div>
          {/each}
        </div>
        <div class="text-muted-foreground grid grid-cols-4 text-[0.6875rem]">
          <span>12am</span><span>6am</span><span>12pm</span><span>6pm</span>
        </div>
      </section>

      <section class={[card, '@container flex min-h-0 flex-col gap-1.5 px-2.5 py-2.5']}>
        <div class="flex items-baseline justify-between px-1">
          <h3 class="text-[0.8125rem] font-semibold">Recording length</h3>
          <span class="text-muted-foreground text-xs">
            {data.totals.totalCount.toLocaleString('en-AU')} clips
          </span>
        </div>
        <div class="flex min-h-0 flex-1 gap-0.5">
          {#each data.lengthHistogram as bucket (bucket.bucketLabel)}
            <div class="flex min-w-0 flex-1 flex-col items-center gap-0.5">
              <div class="flex min-h-0 w-full flex-1 flex-col justify-end">
                <span class="text-muted-foreground text-center text-[0.6875rem] tabular-nums">
                  {bucket.count}
                </span>
                <div
                  class={[
                    'w-full flex-none rounded-t-sm',
                    bucket.count === longest ? 'bg-chart-2' : 'bg-primary/80',
                  ]}
                  style:height="{(bucket.count / longest) * 75}%"
                ></div>
              </div>
              <span class="text-muted-foreground text-[0.625rem] whitespace-nowrap @max-[14rem]:text-[0.5625rem] @max-[14rem]:tracking-tighter">
                {BUCKETS[bucket.bucketLabel] ?? bucket.bucketLabel}
              </span>
            </div>
          {/each}
        </div>
      </section>

      <section class={[card, 'flex min-h-0 flex-col gap-1.5 px-3.5 py-2.5']}>
        <div class="flex items-baseline justify-between">
          <h3 class="text-[0.8125rem] font-semibold">Speed &amp; models</h3>
          <span class="text-muted-foreground text-xs">Real-time</span>
        </div>
        <ul class="flex min-h-0 flex-1 flex-col justify-center gap-1 overflow-hidden">
          {#each models as model, i (model.name)}
            <li
              class={i === 2 ? '[@media(max-height:540px)]:hidden' : ''}
              title="{model.count} recordings"
            >
              <div class="flex justify-between gap-2 text-[0.71875rem]">
                <span class="truncate">{friendlyModelName(model.name)}</span>
                <span class="font-semibold tabular-nums">
                  {model.speedFactor.toFixed(model.speedFactor >= 10 ? 0 : 1)}×
                </span>
              </div>
              <div class="bg-muted h-1 overflow-hidden rounded-full">
                <div
                  class={['h-full rounded-full', i === 0 ? 'bg-primary' : 'bg-muted-foreground/60']}
                  style:width="{(model.speedFactor / fastest) * 100}%"
                ></div>
              </div>
            </li>
          {/each}
        </ul>
        <p class="border-border/60 text-muted-foreground border-t pt-1.5 text-[0.71875rem]">
          {data.modelUsage.enhancedPct.toFixed(0)}% rewritten with AI
        </p>
      </section>
    </div>
  {/if}
</div>
