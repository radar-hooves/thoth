<script lang="ts" module>
  export interface ActivityDay {
    /** `YYYY-MM-DD`, local. */
    day: string;
    count: number;
    words: number;
  }
</script>

<script lang="ts">
  /** A year of days, one column a week, filling the width it is given. */
  let { activity }: { activity: ActivityDay[] } = $props();

  const LEGEND = [0, 0.25, 0.5, 0.75, 1];

  const shade = (level: number) =>
    level
      ? `color-mix(in oklab, var(--primary) ${25 + level * 75}%, var(--ds-color-surface-1))`
      : 'var(--ds-color-surface-1)';

  const grid = $derived.by(() => {
    const byDay = new Map(activity.map((d) => [d.day, d]));
    const max = Math.max(1, ...activity.map((d) => d.count));
    const today = new Date();
    const cursor = new Date(today);
    cursor.setDate(cursor.getDate() - 364);
    cursor.setDate(cursor.getDate() - cursor.getDay());

    const cells: { key: string; level: number; title: string }[] = [];
    const months: { label: string; column: number }[] = [];
    let month = cursor.getMonth();
    while (cursor <= today) {
      if (cursor.getDay() === 0 && cursor.getMonth() !== month) {
        month = cursor.getMonth();
        months.push({
          label: cursor.toLocaleDateString('en-AU', { month: 'short' }).slice(0, 3),
          column: cells.length / 7 + 1,
        });
      }
      const key = cursor.toLocaleDateString('sv-SE');
      const day = byDay.get(key);
      const count = day?.count ?? 0;
      cells.push({
        key,
        level: count / max,
        title: `${key}: ${count} recording${count === 1 ? '' : 's'}${day?.words ? `, ${day.words} words` : ''}`,
      });
      cursor.setDate(cursor.getDate() + 1);
    }
    return { cells, months, weeks: Math.ceil(cells.length / 7) };
  });

  const columns = $derived(`repeat(${grid.weeks}, minmax(0, 1fr))`);
</script>

<div class="flex items-center justify-between">
  <h3 class="text-[0.8125rem] font-semibold">Activity</h3>
  <div class="text-muted-foreground flex items-center gap-1 text-[0.6875rem]">
    Less
    {#each LEGEND as level (level)}
      <span class="size-2.5 rounded-sm" style:background={shade(level)}></span>
    {/each}
    More
  </div>
</div>
<div class="text-muted-foreground mx-auto mt-1 flex w-full max-w-[52rem] gap-1.5 text-[0.6875rem] [@media(max-height:540px)]:max-w-[38rem]">
  <div class="flex w-6 flex-none flex-col justify-around pt-4" aria-hidden="true">
    <span>Mon</span><span>Wed</span><span>Fri</span>
  </div>
  <div class="min-w-0 flex-1">
    <div class="grid h-4" style:grid-template-columns={columns} aria-hidden="true">
      {#each grid.months as m (m.column)}
        <span class="row-start-1 whitespace-nowrap" style:grid-column={m.column}>{m.label}</span>
      {/each}
    </div>
    <div class="grid grid-flow-col grid-rows-7 gap-0.5" style:grid-template-columns={columns}>
      {#each grid.cells as cell (cell.key)}
        <div class="aspect-square w-full rounded-sm" style:background={shade(cell.level)} title={cell.title}></div>
      {/each}
    </div>
  </div>
</div>
