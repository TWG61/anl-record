<script lang="ts" generics="V extends string | number">
  // Kendi seçme kutumuz. Sistemin açılır listesi Linux'ta yanlış yerde ya da hiç açılmayabiliyor.
  // `value` verilmezse seçme kutusu değil, bir iş seçtiren menü olur.
  import { tick, type Snippet } from "svelte";

  let {
    label,
    options,
    value = null,
    disabled = false,
    text,
    icon,
    class: extra = "",
    onselect,
  }: {
    /** Ekran okuyucunun ve menüde fareyle bekleyenin göreceği ad. */
    label: string;
    options: { value: V; label: string }[];
    value?: V | null;
    disabled?: boolean;
    /** Menünün düğmesindeki yazı. */
    text?: string;
    icon?: Snippet;
    class?: string;
    onselect: (v: V) => void;
  } = $props();

  const id = $props.id();
  const menu = $derived(value === null);
  const chosen = $derived(options.findIndex((o) => o.value === value));

  let open = $state(false);
  let active = $state(0);
  let place = $state("");
  let button = $state<HTMLButtonElement | null>(null);
  let list = $state<HTMLDivElement | null>(null);
  let typed = "";
  let typedAt = 0;

  async function show() {
    if (disabled || !options.length) return;
    active = Math.max(0, chosen);
    place = "visibility:hidden";
    open = true;
    await tick();
    put();
    await tick();
    reveal();
  }

  /** Liste sığdığı yöne açılır ve pencereden taşmaz. */
  function put() {
    if (!button || !list) return;
    const b = button.getBoundingClientRect();
    const [gap, edge] = [4, 8];
    const need = list.scrollHeight + 2;
    const below = window.innerHeight - b.bottom - gap - edge;
    const above = b.top - gap - edge;
    const up = need > below && above > below;
    const high = Math.min(need, up ? above : below, 340);
    const wide = Math.min(Math.max(Math.ceil(list.getBoundingClientRect().width) + 1, b.width), window.innerWidth - 2 * edge);
    const left = Math.max(edge, Math.min(b.left, window.innerWidth - edge - wide));
    const top = up ? b.top - gap - high : b.bottom + gap;
    place = `left:${left}px;top:${top}px;width:${wide}px;max-height:${high}px`;
  }

  function reveal() {
    list?.children[active]?.scrollIntoView({ block: "nearest" });
  }

  function go(i: number) {
    active = Math.max(0, Math.min(options.length - 1, i));
    tick().then(reveal);
  }

  function choose(i: number) {
    open = false;
    button?.focus();
    const o = options[i];
    if (o && (menu || o.value !== value)) onselect(o.value);
  }

  /** Yazılan harflerle başlayan seçeneğe gider. */
  function find(key: string) {
    const now = Date.now();
    typed = now - typedAt < 700 ? typed + key : key;
    typedAt = now;
    const q = typed.toLocaleLowerCase();
    const from = typed.length === 1 ? active + 1 : active;
    for (let i = 0; i < options.length; i++) {
      const at = (from + i) % options.length;
      if (options[at].label.toLocaleLowerCase().startsWith(q)) return go(at);
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const k = e.key;
    const letter = k.length === 1 && k !== " ";
    if (!open) {
      if (!["ArrowDown", "ArrowUp", "Enter", " "].includes(k)) return;
      show();
    } else if (k === "Tab") {
      open = false;
      return;
    } else if (k === "Escape") open = false;
    else if (k === "Enter" || k === " ") choose(active);
    else if (k === "ArrowDown") go(active + 1);
    else if (k === "ArrowUp") go(active - 1);
    else if (k === "Home" || k === "PageUp") go(0);
    else if (k === "End" || k === "PageDown") go(options.length - 1);
    else if (letter) find(k);
    else return;
    // Tuş burada kullanıldı; arkadaki oynatıcı ya da düzenleyici de kullanmasın.
    e.preventDefault();
    e.stopPropagation();
  }

  $effect(() => {
    if (!open) return;
    const inside = (n: EventTarget | null) => n instanceof Node && (list?.contains(n) || button?.contains(n));
    const outside = (e: Event) => {
      if (!inside(e.target)) open = false;
    };
    const close = () => (open = false);
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("scroll", outside, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("scroll", outside, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
    };
  });
</script>

<button
  bind:this={button}
  type="button"
  class="{icon ? 'btn icon' : 'field'} {extra}"
  class:open
  {disabled}
  title={icon ? label : undefined}
  role={menu ? undefined : "combobox"}
  aria-label={menu ? label : `${label}: ${options[chosen]?.label ?? ""}`}
  aria-haspopup={menu ? "menu" : "listbox"}
  aria-expanded={open}
  aria-controls="{id}-list"
  aria-activedescendant={open ? `${id}-${active}` : undefined}
  onclick={() => (open ? (open = false) : show())}
  {onkeydown}
>
  {#if icon}
    {@render icon()}
  {:else}
    <span class="text">{menu ? (text ?? label) : (options[chosen]?.label ?? "")}</span>
    <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 3.5l3 3 3-3" /></svg>
  {/if}
</button>

{#if open}
  <div bind:this={list} id="{id}-list" class="list" role={menu ? "menu" : "listbox"} aria-label={label} style={place}>
    {#each options as o, i (o.value)}
      <!-- Klavye düğmede kalır; tuşları o dinler. -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        id="{id}-{i}"
        class="option"
        class:active={i === active}
        role={menu ? "menuitem" : "option"}
        tabindex="-1"
        aria-selected={menu ? undefined : i === chosen}
        onpointermove={() => (active = i)}
        onpointerdown={(e) => e.preventDefault()}
        onclick={() => choose(i)}
      >
        <span class="text">{o.label}</span>
        {#if !menu && i === chosen}
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 6.5L4.8 9 10 3" /></svg>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .field {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    text-align: left;
    cursor: pointer;
  }
  .field:disabled {
    cursor: default;
  }
  .field:focus-visible {
    outline: 2px solid var(--color-ink);
    outline-offset: 1px;
  }
  .field.open {
    border-color: var(--line-strong);
  }
  .field svg {
    flex-shrink: 0;
    color: var(--color-mute);
  }
  .btn.open {
    background: var(--color-raised);
    color: var(--color-ink);
  }
  .text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .list {
    position: fixed;
    z-index: 90;
    width: max-content;
    max-width: calc(100vw - 16px);
    padding: 4px;
    border: 1px solid var(--line-strong);
    border-radius: 8px;
    background: var(--color-raised);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
    overflow-y: auto;
  }
  .option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    min-height: 30px;
    padding: 0 9px;
    border-radius: 5px;
    outline: none;
    font-size: 12.5px;
    cursor: pointer;
  }
  .option.active {
    background: #3a3a42;
  }
  .option svg {
    flex-shrink: 0;
  }
</style>
