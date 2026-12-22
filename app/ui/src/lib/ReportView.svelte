<script lang="ts">
  // Hata bildir: rapor geliştiricinin Discord kanalına gider; cevaplar ve durum burada görünür.
  // İnternete yalnızca bu sayfa açıkken (ve gönderirken) bağlanılır.
  import { onMount } from "svelte";
  import { api, type ReportState, type SentReport } from "./api";
  import { i18n, t } from "./i18n.svelte";

  let { onError }: { onError: (msg: string) => void } = $props();

  let message = $state("");
  let withSystem = $state(true);
  let sending = $state(false);
  let thanks = $state<string | null>(null);
  let reports = $state<SentReport[]>([]);
  let states = $state<Record<string, ReportState | "loading" | "error">>({});
  let confirmCancel = $state<string | null>(null);
  let server = $state<"checking" | "online" | "offline" | "closed" | "blocked">("checking");

  const enough = $derived(message.trim().length >= 10);

  function date(secs: number) {
    return new Date(secs * 1000).toLocaleString(i18n.lang, { dateStyle: "medium", timeStyle: "short" });
  }
  function replyDate(iso: string) {
    return new Date(iso).toLocaleString(i18n.lang, { dateStyle: "medium", timeStyle: "short" });
  }

  async function refresh(id: string) {
    states[id] = "loading";
    try {
      states[id] = await api.reportState(id);
    } catch {
      states[id] = "error";
    }
  }

  async function send() {
    if (!enough || sending) return;
    sending = true;
    try {
      const r = await api.sendReport(message, withSystem);
      reports = [r, ...reports];
      states[r.id] = { status: "open", replies: [] };
      thanks = r.id;
      message = "";
    } catch (e) {
      onError(String(e));
    } finally {
      sending = false;
    }
  }

  async function cancel(id: string) {
    if (confirmCancel !== id) {
      confirmCancel = id;
      return;
    }
    confirmCancel = null;
    try {
      const s = await api.cancelReport(id);
      const old = states[id];
      states[id] = { status: s.status, replies: typeof old === "object" ? old.replies : [] };
    } catch (e) {
      onError(String(e));
    }
  }

  async function check() {
    server = "checking";
    server = await api.reportServerState().catch(() => "offline" as const);
    if (server !== "online") return;
    // Yalnızca son raporlara bakılır; eskiler tıklanınca yenilenir.
    for (const r of reports.slice(0, 10)) refresh(r.id);
  }

  onMount(async () => {
    reports = await api.myReports().catch(() => []);
    await check();
  });
</script>

<div>
  <h1 class="page-title">{t("reportTitle")}</h1>
  <p class="hint m-0 mt-1">{t("reportIntro")}</p>
</div>

{#if server === "checking"}
  <p class="hint m-0">{t("reportChecking")}</p>
{:else if server !== "online"}
  <div class="panel flex items-center justify-between gap-4 p-4">
    <p class="m-0">{t(server === "offline" ? "reportNoInternet" : server === "blocked" ? "reportBlocked" : "reportUnavailable")}</p>
    {#if server !== "closed"}<button class="btn shrink-0" onclick={check}>{t("reportRetry")}</button>{/if}
  </div>
{:else}
<section class="panel flex flex-col gap-3 p-4">
  <textarea
    class="field box"
    rows="6"
    maxlength="4000"
    placeholder={t("reportPlaceholder")}
    aria-label={t("reportTitle")}
    bind:value={message}
    oninput={() => (thanks = null)}
  ></textarea>
  <label class="flex items-start gap-2">
    <input type="checkbox" bind:checked={withSystem} />
    <span>
      {t("reportWithSystem")}
      <span class="hint block">{t("reportWithSystemHint")}</span>
    </span>
  </label>
  <div class="flex items-center justify-between gap-4">
    <span class="hint" role="status">
      {#if thanks !== null}<span class="ok">{t("reportThanks", thanks)}</span>{/if}
    </span>
    <button class="btn primary" disabled={!enough || sending} onclick={send}>
      {sending ? t("reportSending") : t("reportSend")}
    </button>
  </div>
</section>
{/if}

{#if reports.length}
  <section class="flex flex-col gap-2">
    <h2 class="section-title">{t("myReports")}</h2>
    <div class="panel">
      {#each reports as r (r.id)}
        {@const s = states[r.id]}
        <div class="report">
          <div class="flex items-center justify-between gap-3">
            <span class="min-w-0 truncate">
              <span class="num hint">{r.id} · {date(r.sent_at)}</span>
              <span class="block truncate">{r.excerpt}</span>
            </span>
            <span class="flex shrink-0 items-center gap-2">
              {#if s === "loading"}
                <span class="hint">{t("reportChecking")}</span>
              {:else if s === "error" || s === undefined}
                <button class="btn" onclick={() => refresh(r.id)}>{t("reportCheck")}</button>
              {:else}
                <span class="state {s.status}">{t(s.status === "open" ? "reportOpen" : s.status === "cancelled" ? "reportCancelled" : "reportClosed")}</span>
                {#if s.status === "open"}
                  <button class="btn" class:danger={confirmCancel === r.id} onclick={() => cancel(r.id)}>
                    {confirmCancel === r.id ? t("reportCancelSure") : t("reportCancel")}
                  </button>
                {/if}
              {/if}
            </span>
          </div>
          {#if typeof s === "object" && s.replies.length}
            {#each s.replies as reply}
              <div class="reply">
                <span class="hint num">{t("reportReply")} · {replyDate(reply.at)}</span>
                <p class="m-0 whitespace-pre-wrap">{reply.text}</p>
              </div>
            {/each}
          {/if}
        </div>
      {/each}
    </div>
  </section>
{/if}

<p class="hint m-0">{t("reportPrivacy")}</p>

<style>
  .box {
    height: auto;
    min-height: 120px;
    padding: 8px 10px;
    resize: vertical;
    font: inherit;
    line-height: 1.45;
    user-select: text;
  }
  .ok {
    color: var(--color-level);
  }
  .report {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
  }
  .report + .report {
    border-top: 1px solid var(--line);
  }
  .state {
    font-size: 12px;
    color: var(--color-mute);
  }
  .state.open {
    color: var(--color-warn);
  }
  .state.closed {
    color: var(--color-level);
  }
  .reply {
    margin-left: 12px;
    padding-left: 10px;
    border-left: 2px solid var(--line-strong);
    user-select: text;
  }
</style>
