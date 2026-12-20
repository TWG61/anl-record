<script lang="ts">
  import { onMount } from "svelte";
  import { api, type PlaybackSource, type RecordingEntry } from "./api";
  import { clock, fileSize, t } from "./i18n.svelte";

  let {
    recording,
    onClose,
    onOpenFolder,
    onDelete,
  }: {
    recording: RecordingEntry;
    onClose: () => void;
    onOpenFolder: (r: RecordingEntry) => void;
    onDelete: (r: RecordingEntry) => void;
  } = $props();

  let source = $state<PlaybackSource | null>(null);
  let error = $state<string | null>(null);
  let videoEl = $state<HTMLVideoElement | null>(null);
  let stageEl = $state<HTMLDivElement | null>(null);

  let playing = $state(false);
  let buffering = $state(true);
  let volume = $state(1.0);
  let muted = $state(false);
  let seekOffset = $state(0);
  let localTime = $state(0);
  let streamSrc = $state("");
  let confirmDel = $state(false);

  const totalDur = $derived(Math.max(source?.duration_secs || recording.duration_secs || 0.1, 0.1));
  const currentTime = $derived(Math.min(totalDur, seekOffset + localTime));
  const marks = $derived(source?.marks ?? []);
  /** Oynatılan yerden önceki son işaret. */
  const currentMark = $derived(marks.findLast((m) => m <= currentTime + 0.1));

  onMount(async () => {
    try {
      const s = await api.getPlaybackSource(recording.path);
      source = s;
      streamSrc = s.url;
    } catch (e) {
      error = String(e);
      buffering = false;
    }
  });

  function togglePlay() {
    if (!videoEl) return;
    if (videoEl.paused) {
      videoEl.play().catch(() => {});
    } else {
      videoEl.pause();
    }
  }

  function seekTo(sec: number) {
    if (!source || !videoEl) return;
    const clamped = Math.max(0, Math.min(totalDur - 0.1, sec));
    if (!source.live_transcode) {
      videoEl.currentTime = clamped;
      localTime = clamped;
    } else {
      // Live HEVC/AV1 -> fMP4 stream: seek instantly on the local libav server!
      buffering = true;
      seekOffset = clamped;
      localTime = 0;
      streamSrc = `${source.url}&t=${clamped.toFixed(2)}`;
    }
  }

  function goToMark(sec: number) {
    seekTo(sec);
    if (source && !source.live_transcode) videoEl?.play().catch(() => {});
  }

  function toggleMute() {
    muted = !muted;
    if (videoEl) videoEl.muted = muted;
  }

  function changeVolume(v: number) {
    volume = v;
    muted = v === 0;
    if (videoEl) {
      videoEl.volume = v;
      videoEl.muted = muted;
    }
  }

  function toggleFullscreen() {
    if (!stageEl) return;
    if (document.fullscreenElement) {
      document.exitFullscreen().catch(() => {});
    } else {
      stageEl.requestFullscreen().catch(() => {});
    }
  }

  function handleKey(e: KeyboardEvent) {
    if (e.key === "Escape" && !document.fullscreenElement) onClose();
    if (e.key === " ") {
      e.preventDefault();
      togglePlay();
    }
    if (e.key === "ArrowRight") seekTo(currentTime + 5);
    if (e.key === "ArrowLeft") seekTo(currentTime - 5);
    if (e.key.toLowerCase() === "f") toggleFullscreen();
  }

  function handleDelete() {
    if (confirmDel) {
      onDelete(recording);
      onClose();
    } else {
      confirmDel = true;
      setTimeout(() => (confirmDel = false), 2500);
    }
  }
</script>

<svelte:window onkeydown={handleKey} />

{#snippet icon(d: string)}
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path {d} /></svg>
{/snippet}

<div class="backdrop" role="dialog" aria-modal="true" aria-label={t("player")}>
  <div bind:this={stageEl} class="player">
    <div class="flex items-center justify-between gap-3 py-2 pr-2 pl-4">
      <div class="min-w-0 truncate">
        {recording.folder} <span class="hint num ml-2">{recording.name}, {fileSize(recording.size_mb)}</span>
      </div>
      <div class="flex shrink-0 items-center gap-1">
        <button class="btn" onclick={() => onOpenFolder(recording)}>{t("showInFolder")}</button>
        <button class="btn" class:danger={confirmDel} onclick={handleDelete}>{confirmDel ? t("sure") : t("remove")}</button>
        <button class="btn" onclick={onClose}>{t("close")}</button>
      </div>
    </div>

    <div class="stage" onclick={togglePlay} role="presentation">
      {#if error}
        <p>{error}</p>
      {:else if streamSrc}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={videoEl}
          src={streamSrc}
          autoplay
          onplay={() => (playing = true)}
          onpause={() => (playing = false)}
          oncanplay={() => (buffering = false)}
          onwaiting={() => (buffering = true)}
          ontimeupdate={() => videoEl && (localTime = videoEl.currentTime)}
          onended={() => (playing = false)}
          onerror={() => {
            buffering = false;
            error = t("playFailed");
          }}
        ></video>
      {:else}
        <p class="hint">{t("noVideo")}</p>
      {/if}
      {#if buffering && streamSrc && !error}<p class="wait">{t("loading")}</p>{/if}
    </div>

    <div class="flex items-center gap-2 p-2.5">
      <button class="btn icon" onclick={togglePlay} aria-label={playing ? t("pause") : t("play")}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor"><path d={playing ? "M7 5h4v14H7zM13 5h4v14h-4z" : "M8 5v14l11-7z"} /></svg>
      </button>
      <span class="num min-w-12 shrink-0 text-right">{clock(currentTime)}</span>
      <div class="timeline">
        <input
          type="range"
          aria-label={t("position")}
          min="0"
          max={totalDur}
          step="0.1"
          value={currentTime}
          onchange={(e) => seekTo(Number(e.currentTarget.value))}
        />
        {#each marks as m}
          <!-- Aynı işaretler aşağıda düğme olarak da var; klavyeyle onlara gidilir. -->
          <button
            class="tick"
            tabindex="-1"
            aria-hidden="true"
            title={clock(m)}
            style:left="calc(8px + (100% - 16px) * {Math.min(1, m / totalDur)})"
            onclick={() => goToMark(m)}
          ></button>
        {/each}
      </div>
      <span class="num text-mute min-w-12 shrink-0">{clock(totalDur)}</span>
      <button class="btn icon" onclick={toggleMute} title={muted ? t("unmute") : t("mute")} aria-label={muted ? t("unmute") : t("mute")}>
        {@render icon(muted ? "M4 9v6h4l5 4V5L8 9zM17 9.5l5 5m0-5l-5 5" : "M4 9v6h4l5 4V5L8 9zM16.5 8.5a5 5 0 010 7M19 6a8.5 8.5 0 010 12")}
      </button>
      <input
        class="w-[80px]"
        type="range"
        aria-label={t("volume")}
        min="0"
        max="1"
        step="0.02"
        value={muted ? 0 : volume}
        oninput={(e) => changeVolume(Number(e.currentTarget.value))}
      />
      <button class="btn icon" onclick={toggleFullscreen} title="{t("fullscreen")} (F)" aria-label={t("fullscreen")}>
        {@render icon("M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5")}
      </button>
    </div>

    {#if marks.length}
      <div class="marks" role="group" aria-label={t("marks")}>
        <span class="hint">{t("marks")}</span>
        {#each marks as m}
          <button class="btn num" class:here={m === currentMark} aria-label={t("goTo", clock(m))} onclick={() => goToMark(m)}>
            {clock(m)}
          </button>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: absolute;
    inset: 0;
    z-index: 60;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.7);
  }
  .player {
    display: flex;
    flex-direction: column;
    width: 94%;
    height: 92%;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--color-base);
    overflow: hidden;
  }
  .stage {
    position: relative;
    display: grid;
    place-items: center;
    flex: 1;
    min-height: 0;
    background: #000;
  }
  .stage video {
    width: 100%;
    height: 100%;
    min-height: 0;
    object-fit: contain;
  }
  .timeline {
    position: relative;
    display: flex;
    align-items: center;
    flex: 1;
    min-width: 0;
    height: 30px;
  }
  .timeline input {
    width: 100%;
    margin: 0;
  }
  .tick {
    position: absolute;
    top: 0;
    width: 11px;
    height: 11px;
    margin-left: -5.5px;
    padding: 0;
    border: none;
    background: none;
    cursor: pointer;
  }
  .tick::after {
    content: "";
    position: absolute;
    inset: 1px 4px 0;
    border-radius: 1.5px;
    background: var(--color-crimson);
  }
  .tick:hover::after {
    inset: 0 3px 0;
  }
  .marks {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
    max-height: 88px;
    padding: 0 14px 12px;
    overflow-y: auto;
  }
  .marks .btn {
    min-height: 26px;
    padding: 0 9px;
  }
  .marks .here {
    border-color: var(--color-crimson);
  }
  .wait {
    position: absolute;
    margin: 0;
    padding: 6px 12px;
    border-radius: 6px;
    background: rgba(0, 0, 0, 0.7);
    pointer-events: none;
  }
</style>
