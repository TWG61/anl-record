<script lang="ts">
  import { isBroken, thumbUrl, type JobInfo, type RecordingEntry } from "./api";
  import { clock, dateTime, fileSize, percent, t } from "./i18n.svelte";
  import Select from "./Select.svelte";

  let {
    items,
    jobs,
    deletingPath = null,
    onRefresh,
    onPlay,
    onEdit,
    onOpen,
    onDelete,
    onExportH264,
    onOptimizeAv1,
    onStopJob,
  }: {
    items: RecordingEntry[];
    jobs: JobInfo[];
    deletingPath?: string | null;
    onRefresh: () => void;
    onPlay: (r: RecordingEntry) => void;
    onEdit: (r: RecordingEntry) => void;
    onOpen: (r: RecordingEntry) => void;
    onDelete: (r: RecordingEntry) => void;
    onExportH264: (r: RecordingEntry) => void;
    onOptimizeAv1: (r: RecordingEntry) => void;
    onStopJob: (id: number) => void;
  } = $props();

  let query = $state("");
  let filter = $state("ALL");
  let confirming = $state<string | null>(null);

  const folders = $derived([
    { value: "ALL", label: t("all") },
    { value: "CLIPS", label: t("clips") },
    ...[...new Set(items.map((r) => r.folder))].map((f) => ({ value: f, label: f })),
  ]);

  const copies = $derived([
    { value: "share", label: t("copyShare") },
    { value: "small", label: t("copySmall") },
  ]);

  const filtered = $derived(
    items.filter((r) => {
      if (filter === "CLIPS" && !r.is_clip) return false;
      if (filter !== "ALL" && filter !== "CLIPS" && r.folder !== filter) return false;
      if (query.trim()) {
        const q = query.trim().toLowerCase();
        return r.name.toLowerCase().includes(q) || r.folder.toLowerCase().includes(q);
      }
      return true;
    }),
  );

  const totalMb = $derived(filtered.reduce((a, b) => a + b.size_mb, 0));

  function dur(s: number): string {
    return s > 0 ? clock(Math.round(s)) : "";
  }
  function jobText(j: JobInfo): string {
    const key = j.kind === "edit" ? "jobEdit" : j.kind === "repair" ? "jobRepair" : "jobCopy";
    return t(key, percent(j.progress * 100));
  }
  function del(r: RecordingEntry) {
    if (confirming === r.path) {
      confirming = null;
      onDelete(r);
    } else {
      confirming = r.path;
      setTimeout(() => confirming === r.path && (confirming = null), 2500);
    }
  }
</script>

{#snippet icon(d: string)}
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d} /></svg>
{/snippet}
{#snippet copyIcon()}
  {@render icon("M9 9h10a1 1 0 011 1v10a1 1 0 01-1 1H9a1 1 0 01-1-1V10a1 1 0 011-1zM5 15H4a1 1 0 01-1-1V4a1 1 0 011-1h10a1 1 0 011 1v1")}
{/snippet}

<div class="flex items-center justify-between gap-4">
  <div>
    <h1 class="page-title">{t("navRecordings")}</h1>
    <p class="hint num m-0 mt-1">{t("videoCount", filtered.length, fileSize(totalMb))}</p>
  </div>
  <div class="flex items-center gap-2">
    <input class="field w-[200px]" type="search" placeholder={t("searchRecordings")} aria-label={t("search")} bind:value={query} />
    <Select class="max-w-[180px] min-w-[96px]" label={t("folder")} options={folders} value={filter} onselect={(v) => (filter = v)} />
    <button class="btn" onclick={onRefresh}>{t("refresh")}</button>
  </div>
</div>

<div class="grid grid-cols-3 gap-4">
  {#each filtered as r (r.path)}
    {@const src = thumbUrl(r.thumbnail)}
    {@const job = jobs.find((j) => j.path === r.path)}
    {@const broken = isBroken(r)}
    {@const deleting = deletingPath === r.path}
    <article class="panel flex flex-col overflow-hidden" class:opacity-50={deleting}>
      <button class="thumb" disabled={broken || deleting} onclick={() => onPlay(r)} aria-label={t("playOf", r.folder)}>
        {#if src}
          <img {src} alt="" loading="lazy" />
        {:else if broken}
          {@render icon("M4 5h16v14H4zM4 5l16 14")}
        {:else}
          <svg width="26" height="26" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z" /></svg>
        {/if}
        {#if dur(r.duration_secs)}<span class="num">{dur(r.duration_secs)}</span>{/if}
      </button>
      <div class="flex flex-col gap-2 p-3">
        <div class="min-w-0">
          <div class="truncate font-semibold">{broken ? t("brokenFile") : r.is_clip ? t("clipOf", r.folder) : r.folder}</div>
          <div class="hint num truncate" title={r.name}>{dateTime(r.modified_unix)}, {fileSize(r.size_mb)}</div>
        </div>
        {#if deleting}
          <p class="hint m-0 flex h-[30px] items-center">{t("deleting")}</p>
        {:else}
          <div class="flex items-center gap-1">
            {#if job}
              <div class="min-w-0 flex-1">
                <div class="hint num truncate" title={jobText(job)}>{t("jobShort", percent(job.progress * 100))}</div>
                <div class="progress"><i style:transform="scaleX({job.progress})"></i></div>
              </div>
              <button class="btn icon" title={t("stop")} aria-label={t("stop")} onclick={() => onStopJob(job.id)}>
                <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="2" /></svg>
              </button>
            {:else if broken}
              <span class="hint min-w-0 flex-1 leading-tight!">{t("brokenHint")}</span>
            {:else}
              <button class="btn min-w-0 flex-1" onclick={() => onEdit(r)}><span class="truncate">{t("edit")}</span></button>
              <Select
                icon={copyIcon}
                label={t("makeCopy")}
                options={copies}
                disabled={jobs.length > 0}
                onselect={(v) => (v === "share" ? onExportH264(r) : onOptimizeAv1(r))}
              />
            {/if}
            <button class="btn icon" title={t("showInFolder")} aria-label={t("showInFolder")} onclick={() => onOpen(r)}>
              {@render icon("M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z")}
            </button>
            <button
              class="btn icon"
              class:danger={confirming === r.path}
              title={confirming === r.path ? t("deleteAgain") : t("remove")}
              aria-label={confirming === r.path ? t("deleteConfirm") : t("remove")}
              onclick={() => del(r)}
            >
              {@render icon("M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 002 2h6a2 2 0 002-2l1-12M9 7V4h6v3")}
            </button>
          </div>
        {/if}
      </div>
    </article>
  {:else}
    <p class="hint col-span-3 m-0">{items.length ? t("noMatch") : t("noRecordings")}</p>
  {/each}
</div>

<style>
  .thumb {
    position: relative;
    display: grid;
    place-items: center;
    width: 100%;
    aspect-ratio: 16 / 9;
    padding: 0;
    border: none;
    background: var(--color-raised);
    color: var(--color-mute);
    cursor: pointer;
  }
  .thumb:disabled {
    cursor: default;
  }
  .thumb:focus-visible {
    outline-offset: -3px;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .thumb span {
    position: absolute;
    right: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.75);
    color: #fff;
    font-size: 11.5px;
  }
</style>
