<script lang="ts">
  let { viewport, markers, scrollTop, viewportHeight, contentHeight }: {
    viewport: HTMLDivElement | undefined;
    markers: readonly { date: Date | null; offset: number }[];
    scrollTop: number;
    viewportHeight: number;
    contentHeight: number;
  } = $props();

  const dayFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'long' });
  const monthFormat = new Intl.DateTimeFormat(undefined, { month: 'short' });
  const yearFormat = new Intl.DateTimeFormat(undefined, { month: 'short', year: 'numeric' });
  const minimumThumb = 32;
  const labelSpacing = 24;
  let track = $state<HTMLDivElement>();
  let trackHeight = $state(0);
  let hover = $state(false);
  let keyboardFocus = $state(false);
  let drag = $state.raw<{ pointer: number; offset: number }>();

  const maxScroll = $derived(Math.max(0, contentHeight - viewportHeight));
  const thumbHeight = $derived(Math.min(trackHeight, Math.max(minimumThumb, trackHeight * viewportHeight / (contentHeight || 1))));
  const thumbTravel = $derived(trackHeight - thumbHeight);
  const thumbTop = $derived(maxScroll ? Math.min(scrollTop / maxScroll, 1) * thumbTravel : 0);
  const active = $derived(hover || keyboardFocus || !!drag);
  const currentDate = $derived.by(() => {
    if (!active || !markers.length) return '';
    let first = 0;
    let afterLast = markers.length;
    while (first + 1 < afterLast) {
      const middle = Math.floor((first + afterLast) / 2);
      if (markers[middle].offset <= scrollTop) first = middle;
      else afterLast = middle;
    }
    const date = markers[first].date;
    return date ? dayFormat.format(date) : 'Date unknown';
  });
  const milestones = $derived.by(() => {
    if (!active) return [];
    const years: { top: number; label: string; year: boolean }[] = [];
    const months: typeof years = [];
    let previous: Date | null = null;
    for (const { date, offset } of markers) {
      if (!date) continue;
      const year = !previous || previous.getFullYear() !== date.getFullYear();
      const changed = year || previous?.getMonth() !== date.getMonth();
      previous = date;
      if (!changed) continue;
      const top = thumbHeight / 2 + Math.min(offset / maxScroll, 1) * thumbTravel;
      const list = year ? years : months;
      if (list.length && top - list[list.length - 1].top < labelSpacing) continue;
      list.push({ top, label: (year ? yearFormat : monthFormat).format(date), year });
    }
    return [...years, ...months.filter((month) => years.every((year) => Math.abs(year.top - month.top) >= labelSpacing))];
  });

  function scrollTo(top: number) {
    if (viewport) viewport.scrollTop = Math.min(maxScroll, Math.max(0, top));
  }

  function scrollFromPointer(event: PointerEvent, offset: number) {
    if (!track || !thumbTravel) return;
    scrollTo((event.clientY - track.getBoundingClientRect().top - offset) / thumbTravel * maxScroll);
  }

  function startDrag(event: PointerEvent) {
    if (!track || event.button !== 0 || drag) return;
    const top = event.clientY - track.getBoundingClientRect().top;
    const offset = top >= thumbTop && top <= thumbTop + thumbHeight ? top - thumbTop : thumbHeight / 2;
    drag = { pointer: event.pointerId, offset };
    track.setPointerCapture(event.pointerId);
    scrollFromPointer(event, offset);
    event.preventDefault();
  }

  function moveDrag(event: PointerEvent) {
    if (drag?.pointer === event.pointerId) scrollFromPointer(event, drag.offset);
  }

  function endDrag(event: PointerEvent) {
    if (!track || drag?.pointer !== event.pointerId) return;
    drag = undefined;
    // Pointer capture can suppress the leave event while the pointer is outside the track.
    const bounds = track.getBoundingClientRect();
    hover = event.pointerType === 'mouse' && event.clientX >= bounds.left && event.clientX <= bounds.right &&
      event.clientY >= bounds.top && event.clientY <= bounds.bottom;
  }

  function keyScroll(event: KeyboardEvent) {
    let top: number;
    switch (event.key) {
      case 'ArrowUp': top = scrollTop - 48; break;
      case 'ArrowDown': top = scrollTop + 48; break;
      case 'PageUp': top = scrollTop - viewportHeight; break;
      case 'PageDown': top = scrollTop + viewportHeight; break;
      case 'Home': top = 0; break;
      case 'End': top = maxScroll; break;
      default: return;
    }
    event.preventDefault();
    scrollTo(top);
  }
</script>

{#if viewport && viewportHeight && maxScroll > 0}
  <div class="date-scrollbar" class:active bind:this={track} bind:clientHeight={trackHeight}
    role="scrollbar" tabindex="0" aria-label="Photos by date" aria-controls={viewport.id}
    aria-orientation="vertical" aria-valuemin={0} aria-valuemax={maxScroll} aria-valuenow={Math.min(scrollTop, maxScroll)}
    aria-valuetext={currentDate || undefined}
    onpointerenter={(event) => { if (event.pointerType === 'mouse') hover = true; }}
    onpointerleave={() => { hover = false; }}
    onpointerdown={startDrag} onpointermove={moveDrag} onlostpointercapture={endDrag}
    onfocus={(event) => { keyboardFocus = event.currentTarget.matches(':focus-visible'); }}
    onblur={() => { keyboardFocus = false; }} onkeydown={keyScroll}>
    <span class="thumb" aria-hidden="true" style:top={`${thumbTop}px`} style:height={`${thumbHeight}px`}></span>
    {#if active}
      <div class="dates" aria-hidden="true">
        {#each milestones as mark (mark.label + mark.top)}
          {#if Math.abs(mark.top - thumbTop - thumbHeight / 2) >= labelSpacing}
            <span class="milestone" class:year={mark.year} style:top={`${mark.top}px`}>{mark.label}</span>
          {/if}
        {/each}
        {#if currentDate}
          <span class="current-date" style:top={`${thumbTop + thumbHeight / 2}px`}>{currentDate}</span>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .date-scrollbar {
    position: absolute;
    inset-block: 0;
    inset-inline-end: 0;
    z-index: 3;
    width: 24px;
    cursor: ns-resize;
    touch-action: none;
    user-select: none;
  }

  .date-scrollbar::before, .thumb {
    position: absolute;
    inset-inline-end: 3px;
    width: 5px;
    border-radius: 100px;
  }

  .date-scrollbar::before {
    content: '';
    inset-block: 0;
    background: var(--drive-border);
    opacity: 0;
  }

  .thumb { background: var(--drive-muted); opacity: 0.45; }
  .active::before { opacity: 0.8; }
  .active .thumb { background: var(--drive-accent); opacity: 1; }
  .date-scrollbar:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: -2px; }

  .dates { position: absolute; inset: 0; pointer-events: none; }
  .milestone, .current-date {
    position: absolute;
    inset-inline-end: 14px;
    padding: 0.15rem 0.4rem;
    border-radius: 0.25rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    font-size: 0.7rem;
    line-height: 1.15;
    white-space: nowrap;
    transform: translateY(-50%);
  }
  .year, .current-date { font-weight: 650; }
  .current-date { border: 1px solid var(--drive-accent); box-shadow: 0 0.2rem 0.8rem var(--drive-shadow); }
</style>
