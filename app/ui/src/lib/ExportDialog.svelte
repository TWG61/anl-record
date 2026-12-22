<script lang="ts">
  import { onMount } from "svelte";
  import type { EditPlan, JobInfo, Quality, TranscodeResult } from "./api";
  import { captionPicture } from "./caption";
  import { onlyCuts, outputSize, planOf, type Edit, type Media } from "./editor";
  import { mb, percent, t } from "./i18n.svelte";
  import Pills from "./Pills.svelte";
  import Select from "./Select.svelte";

  let {
    edit,
    media,
    jobs,
    onExport,
    onStopJob,
    onPlay,
    onOpen,
    onLeave,
    onClose,
  }: {
    edit: Edit;
    media: Media;
    jobs: JobInfo[];
    onExport: (plan: EditPlan, quick: boolean) => Promise<TranscodeResult | null>;
    onStopJob: (id: number) => void;
    onPlay: (path: string) => void;
    onOpen: (path: string) => void;
    /** Düzenleyiciden çıkılır, video arkada hazırlanır. */
    onLeave: () => void;
    onClose: () => void;
  } = $props();

  let quality = $state<Quality>("good");
  /** Kısa kenarın piksel sayısı; 0 olduğu gibi demektir. */
  let side = $state(0);
  let quick = $state(false);
  let saving = $state(false);
  let result = $state.raw<TranscodeResult | null>(null);
  let main = $state<HTMLButtonElement | null>(null);

  onMount(() => main?.focus());

  const cutsOnly = $derived(onlyCuts(edit));
  const job = $derived(jobs.findLast((j) => j.kind === "edit"));
  const done = $derived(job?.progress ?? 0);

  const sizes = $derived.by(() => {
    const as = (s: number | null) => {
      const { width, height } = outputSize(edit, media, s);
      return `${width}×${height}`;
    };
    const o = outputSize(edit, media);
    const own = Math.min(o.width, o.height);
    // Kırpılıp küçülen görüntü, paylaşılan yerlerde bozulmasın diye 1080'e büyütülebilir.
    const sides = [1440, 1080, 720, 480].filter((s) => Math.abs(s - own) > 8 && s < Math.max(own, 1081));
    return [{ value: 0, label: t("sizeOriginal", as(null)) }, ...sides.map((s) => ({ value: s, label: as(s) }))];
  });

  const qualities = $derived([
    { id: "best", label: t("qualityBest") },
    { id: "good", label: t("qualityGood") },
    { id: "light", label: t("profileCompact") },
  ]);

  async function start() {
    saving = true;
    const fast = quick && cutsOnly;
    const plan = planOf(edit, media, fast || !side ? null : side);
    plan.quality = quality;
    plan.texts = edit.captions.filter((c) => c.text.trim()).map((c) => captionPicture(c, plan.width, plan.height));
    result = await onExport(plan, fast);
    saving = false;
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && !saving) onClose();
  }
</script>

<svelte:window {onkeydown} />

<div class="dialog-back" role="dialog" aria-modal="true" aria-labelledby="export-title">
  <div class="dialog w-[460px]">
    {#if result}
      {@const path = result.output_path}
      <h2 id="export-title" class="page-title">{t("editReady", mb(result.output_mb))}</h2>
      <p class="hint m-0 break-all select-text">{path}</p>
      <div class="flex justify-end gap-2">
        <button class="btn" onclick={() => onOpen(path)}>{t("showInFolder")}</button>
        <button class="btn" onclick={() => onPlay(path)}>{t("play")}</button>
        <button class="btn primary" onclick={onClose}>{t("ok")}</button>
      </div>
    {:else if saving}
      <h2 id="export-title" class="page-title num">{t("jobEdit", percent(done * 100))}</h2>
      <div class="progress"><i style:transform="scaleX({done})"></i></div>
      <div class="flex justify-end gap-2">
        <button class="btn" disabled={!job} onclick={() => job && onStopJob(job.id)}>{t("stop")}</button>
        <button class="btn" onclick={onLeave}>{t("background")}</button>
      </div>
    {:else}
      <div>
        <h2 id="export-title" class="page-title">{t("saveVideo")}</h2>
        <p class="hint m-0 mt-1">{t("exportHint")}</p>
      </div>
      {#if cutsOnly}
        <label class="flex cursor-pointer items-start justify-between gap-4">
          <span>{t("quickCut")}<span class="hint block">{t("quickCutHint")}</span></span>
          <input type="checkbox" class="mt-1 shrink-0" bind:checked={quick} />
        </label>
      {/if}
      {#if !(quick && cutsOnly)}
        <div class="flex flex-col gap-2">
          <h3 class="section-title">{t("quality")}</h3>
          <Pills items={qualities} value={quality} onselect={(v: string) => (quality = v as Quality)} />
        </div>
        <div class="flex items-center justify-between gap-4">
          <span>{t("pictureSize")}</span>
          <Select class="num min-w-[190px]" label={t("pictureSize")} options={sizes} value={side} onselect={(v) => (side = v)} />
        </div>
      {/if}
      <div class="flex justify-end gap-2">
        <button class="btn" onclick={onClose}>{t("cancel")}</button>
        <button bind:this={main} class="btn primary" onclick={start}>{t("save")}</button>
      </div>
    {/if}
  </div>
</div>
