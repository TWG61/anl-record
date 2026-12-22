<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { api, type PlaybackSource, type RecordingEntry } from "./api";
  import { clock, fileSize, short, t } from "./i18n.svelte";
  import { newestPicture } from "./pointer";
  import SeekBar from "./SeekBar.svelte";
  import Select from "./Select.svelte";

  let {
    recording,
    onClose,
    onOpenFolder,
    onEdit,
    onDelete,
  }: {
    recording: RecordingEntry;
    onClose: () => void;
    onOpenFolder: (r: RecordingEntry) => void;
    onEdit: (r: RecordingEntry) => void;
    onDelete: (r: RecordingEntry) => void;
  } = $props();

  let source = $state.raw<PlaybackSource | null>(null);
  let error = $state<string | null>(null);
  let videoEl = $state<HTMLVideoElement | null>(null);
  let stageEl = $state<HTMLDivElement | null>(null);

  let src = $state("");
  /** Video oynarken dönüştürülüyor: atlamak için yayın o andan yeniden başlatılır. */
  let live = $state(false);
  let offset = $state(0);
  let local = $state(0);
  /** Atlanan yer; video oraya varana kadar çubuk burada durur. */
  let target = $state<number | null>(null);
  /** Yayın yeniden başlarken görünen resim. */
  let cover = $state("");
  let playing = $state(false);
  let buffering = $state(true);
  let speed = $state(1);
  let volume = $state(1.0);
  let muted = $state(false);
  let confirmDel = $state(false);
  let wantPlay = true;
  let dragging = false;
  let liveTimer: ReturnType<typeof setTimeout> | undefined;
  let confirmTimer: ReturnType<typeof setTimeout> | undefined;

  const speeds = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3];

  const totalDur = $derived(Math.max(source?.duration_secs || recording.duration_secs || 0.1, 0.1));
  const currentTime = $derived(Math.min(totalDur, target ?? offset + local));
  const marks = $derived(source?.marks ?? []);
  /** Oynatılan yerden önceki son işaret. */
  const currentMark = $derived(marks.findLast((m) => m <= currentTime + 0.1));

  /** HEVC ve AV1'i kendisi açabilen pencerede dönüştürmeye gerek kalmaz; sarmak da çok daha hızlı olur. */
  function playsItself(s: PlaybackSource): boolean {
    const type = { HEVC: 'video/mp4; codecs="hvc1.1.6.L153.B0"', AV1: 'video/mp4; codecs="av01.0.09M.08"' }[s.codec];
    if (!type || !recording.name.toLowerCase().endsWith(".mp4")) return false;
    return document.createElement("video").canPlayType(type) === "probably";
  }

  onMount(async () => {
    try {
      const s = await api.getPlaybackSource(recording.path);
      source = s;
      live = s.live_transcode && !playsItself(s);
      src = s.live_transcode && !live ? s.raw_url : s.url;
    } catch (e) {
      error = String(e);
      buffering = false;
    }
  });

  onDestroy(() => {
    clearTimeout(liveTimer);
    clearTimeout(confirmTimer);
  });

  function failed() {
    if (!src) return;
    if (source?.live_transcode && !live) {
      // Pencere açabileceğini söyledi ama açamadı.
      live = true;
      restart(currentTime);
      return;
    }
    buffering = false;
    error = t("playFailed");
  }

  function opened() {
    if (!videoEl) return;
    if (!live && videoEl.videoWidth === 0) return failed();
    videoEl.playbackRate = speed;
    videoEl.volume = volume;
    videoEl.muted = muted;
    if (!live && target !== null) videoEl.currentTime = target;
    if (wantPlay) videoEl.play().catch(() => {});
  }

  function togglePlay() {
    if (!videoEl || error) return;
    wantPlay = videoEl.paused;
    if (!wantPlay) videoEl.pause();
    else if (currentTime >= totalDur - 0.15) seekTo(0);
    else videoEl.play().catch(() => {});
  }

  function restart(sec: number) {
    if (!source) return;
    offset = sec;
    local = 0;
    target = null;
    buffering = true;
    src = `${source.url}&t=${sec.toFixed(2)}`;
  }

  const loadCover = newestPicture((img) => {
    if (target !== null || buffering) cover = img.src;
  });

  function seekTo(sec: number) {
    if (!source || !videoEl) return;
    const to = Math.max(0, Math.min(totalDur - 0.05, sec));
    target = to;
    if (!live) {
      // Video bir yere giderken yenisi istenirse, varınca en son istenene gider (bkz. onseeked).
      if (!videoEl.seeking) videoEl.currentTime = to;
      if (wantPlay && !dragging) videoEl.play().catch(() => {});
      return;
    }
    loadCover(`${source.frame_url}&t=${to.toFixed(1)}&h=720`);
    clearTimeout(liveTimer);
    // Art arda basılan tuşlarda yayın her seferinde baştan açılmasın.
    if (!dragging) liveTimer = setTimeout(() => restart(to), 180);
  }

  function arrived() {
    if (!videoEl || target === null || live) return;
    if (Math.abs(videoEl.currentTime - target) > 0.02) videoEl.currentTime = target;
    else if (!dragging) {
      local = videoEl.currentTime;
      target = null;
    }
  }

  function dragStart() {
    dragging = true;
    videoEl?.pause();
  }
  function dragEnd(sec: number) {
    dragging = false;
    seekTo(sec);
  }

  function goToMark(sec: number) {
    wantPlay = true;
    seekTo(sec);
  }

  /** Bir kare ileri ya da geri. */
  function step(by: number) {
    wantPlay = false;
    videoEl?.pause();
    seekTo(currentTime + by / (source?.fps || 60));
  }

  function setSpeed(v: number) {
    speed = v;
    if (videoEl) videoEl.playbackRate = v;
  }

  function toggleMute() {
    muted = !muted;
    if (videoEl) videoEl.muted = muted;
  }

  function changeVolume(v: number) {
    volume = Math.max(0, Math.min(1, v));
    muted = volume === 0;
    if (videoEl) {
      videoEl.volume = volume;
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
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const keys: Record<string, () => void> = {
      Escape: () => !document.fullscreenElement && onClose(),
      " ": togglePlay,
      k: togglePlay,
      ArrowRight: () => seekTo(currentTime + 5),
      ArrowLeft: () => seekTo(currentTime - 5),
      l: () => seekTo(currentTime + 10),
      j: () => seekTo(currentTime - 10),
      ".": () => step(1),
      ",": () => step(-1),
      Home: () => seekTo(0),
      End: () => seekTo(totalDur),
      ArrowUp: () => changeVolume(volume + 0.1),
      ArrowDown: () => changeVolume(volume - 0.1),
      m: toggleMute,
      f: toggleFullscreen,
    };
    const act = keys[e.key.length === 1 ? e.key.toLowerCase() : e.key];
    if (!act) return;
    e.preventDefault();
    act();
  }

  function handleDelete() {
    if (confirmDel) {
      onDelete(recording);
    } else {
      confirmDel = true;
      confirmTimer = setTimeout(() => (confirmDel = false), 2500);
    }
  }
</script>

<svelte:window onkeydown={handleKey} />

{#snippet icon(d: string)}
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path {d} /></svg>
{/snippet}

{#snippet jump(by: number, label: string, key: string)}
  <button class="btn icon num jump" title="{label} ({key})" aria-label={label} onclick={() => seekTo(currentTime + by)}>
    {by > 0 ? "+" : "−"}{Math.abs(by)}
  </button>
{/snippet}

<div class="backdrop" role="dialog" aria-modal="true" aria-label={t("player")}>
  <div bind:this={stageEl} class="player">
    <div class="flex items-center justify-between gap-3 py-2 pr-2 pl-4">
      <div class="min-w-0 truncate">
        {recording.folder} <span class="hint num ml-2">{recording.name}, {fileSize(recording.size_mb)}</span>
      </div>
      <div class="flex shrink-0 items-center gap-1">
        {#if !error}<button class="btn" onclick={() => onEdit(recording)}>{t("edit")}</button>{/if}
        <button class="btn" onclick={() => onOpenFolder(recording)}>{t("showInFolder")}</button>
        <button class="btn" class:danger={confirmDel} onclick={handleDelete}>{confirmDel ? t("sure") : t("remove")}</button>
        <button class="btn" onclick={onClose}>{t("close")}</button>
      </div>
    </div>

    <div class="stage" onclick={togglePlay} role="presentation">
      {#if error}
        <p>{error}</p>
      {:else if src}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={videoEl}
          {src}
          preload="auto"
          onloadedmetadata={opened}
          onplay={() => (playing = true)}
          onpause={() => (playing = false)}
          oncanplay={() => {
            buffering = false;
            if (target === null) cover = "";
          }}
          onwaiting={() => (buffering = true)}
          onplaying={() => (buffering = false)}
          onseeked={arrived}
          ontimeupdate={() => videoEl && target === null && (local = videoEl.currentTime)}
          onended={() => {
            playing = false;
            wantPlay = false;
          }}
          onerror={failed}
        ></video>
        {#if cover && live}<img class="cover" src={cover} alt="" />{/if}
      {:else}
        <p class="hint">{t("noVideo")}</p>
      {/if}
      {#if buffering && src && !error}<p class="wait">{t("loading")}</p>{/if}
    </div>

    <div class="flex items-center gap-1.5 p-2.5">
      {@render jump(-10, t("backSecs", 10), "J")}
      <button class="btn icon" onclick={togglePlay} aria-label={playing ? t("pause") : t("play")}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor"><path d={playing ? "M7 5h4v14H7zM13 5h4v14h-4z" : "M8 5v14l11-7z"} /></svg>
      </button>
      {@render jump(10, t("forwardSecs", 10), "L")}
      <span class="num min-w-12 shrink-0 text-right">{clock(currentTime)}</span>
      <div class="flex min-w-0 flex-1 px-2">
        <SeekBar
          duration={totalDur}
          time={currentTime}
          {marks}
          frameUrl={source?.frame_url}
          aspect={source?.width && source.height ? source.width / source.height : undefined}
          onstart={dragStart}
          onmove={seekTo}
          onend={dragEnd}
        />
      </div>
      <span class="num text-mute min-w-12 shrink-0">{clock(totalDur)}</span>
      <Select
        class="w-[76px]"
        label={t("speed")}
        value={speed}
        options={speeds.map((v) => ({ value: v, label: `${short(v)}×` }))}
        onselect={setSpeed}
      />
      <button class="btn icon" onclick={toggleMute} title="{muted ? t('unmute') : t('mute')} (M)" aria-label={muted ? t("unmute") : t("mute")}>
        {@render icon(muted ? "M4 9v6h4l5 4V5L8 9zM17 9.5l5 5m0-5l-5 5" : "M4 9v6h4l5 4V5L8 9zM16.5 8.5a5 5 0 010 7M19 6a8.5 8.5 0 010 12")}
      </button>
      <input
        class="w-[72px]"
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
  .stage video,
  .cover {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .cover {
    background: #000;
  }
  .jump {
    font-size: 12px;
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
    /* Kısa beklemelerde yazı yanıp sönmesin. */
    animation: appear 0.01s 0.35s backwards;
  }
  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
