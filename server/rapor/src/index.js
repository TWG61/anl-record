// AnL Record hata bildirme sunucusu (Cloudflare Worker).
//
// Uygulamadan gelen raporu özel bir GitHub deposunda "issue" olarak açar. GitHub anahtarı
// yalnızca burada, Cloudflare'in gizli değişkenlerinde durur; uygulamanın içinde değildir.
// Raporu yazan kişiye bir numara ve bir "anahtar" verilir: durumunu ve cevapları yalnızca
// o görür, isterse iptal eder.
//
//   POST /reports                {message, version, os, lang, system?}  -> {id, key}
//   GET  /reports/:id?key=...                                           -> {status, replies}
//   POST /reports/:id/cancel     {key}                                  -> {status}
//
// Gizli değişkenler: GITHUB_TOKEN (yalnızca o depoda Issues okuma/yazma), REPORT_SECRET.
// Düz değişken: REPO ("kullanici/depo").

const MARK = "<!-- anl-record -->";
const MAX_MESSAGE = 4000;
const MAX_FIELD = 300;

const json = (body, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" },
  });
const fail = (status, error) => json({ error }, status);

async function github(env, path, init = {}) {
  const res = await fetch(`https://api.github.com/repos/${env.REPO}${path}`, {
    ...init,
    headers: {
      authorization: `Bearer ${env.GITHUB_TOKEN}`,
      accept: "application/vnd.github+json",
      "x-github-api-version": "2022-11-28",
      "user-agent": "anl-record-reports",
      ...(init.body ? { "content-type": "application/json" } : {}),
    },
  });
  if (!res.ok) throw new Error(`github ${res.status}`);
  return res.status === 204 ? null : res.json();
}

const b64url = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

/** Only the person who sent report `id` knows this. */
async function keyFor(env, id) {
  const k = await crypto.subtle.importKey("raw", new TextEncoder().encode(env.REPORT_SECRET), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const sig = new Uint8Array(await crypto.subtle.sign("HMAC", k, new TextEncoder().encode(`report:${id}`)));
  return b64url(sig.slice(0, 18));
}

async function keyOk(env, id, key) {
  if (typeof key !== "string" || key.length > 64) return false;
  const want = await keyFor(env, id);
  if (want.length !== key.length) return false;
  let diff = 0;
  for (let i = 0; i < want.length; i++) diff |= want.charCodeAt(i) ^ key.charCodeAt(i);
  return diff === 0;
}

const clean = (v, max) => (typeof v === "string" ? v.replace(/\u0000/g, "").trim().slice(0, max) : "");
// The text goes into a GitHub page: no mentions or hidden markup that could reach other people.
const quote = (s) => s.replace(/@/g, "@\u200b").replace(/<!--/g, "&lt;!--");

function statusOf(issue) {
  if (issue.state === "open") return "open";
  return (issue.labels || []).some((l) => l.name === "iptal") ? "cancelled" : "closed";
}

async function create(request, env) {
  const ip = request.headers.get("cf-connecting-ip") || "?";
  if (env.LIMIT) {
    const { success } = await env.LIMIT.limit({ key: ip });
    if (!success) return fail(429, "too_many");
  }
  let body;
  try {
    body = await request.json();
  } catch {
    return fail(400, "bad_json");
  }
  const message = clean(body.message, MAX_MESSAGE);
  if (message.length < 10) return fail(400, "too_short");
  const version = clean(body.version, 20);
  const os = clean(body.os, 40);
  const lang = clean(body.lang, 5);
  const system = clean(body.system, MAX_FIELD * 4);

  const first = message.split("\n")[0].slice(0, 70);
  const issue = await github(env, "/issues", {
    method: "POST",
    body: JSON.stringify({
      title: `[${version || "?"}] ${quote(first)}`,
      body: [
        MARK,
        quote(message),
        "",
        "---",
        `Sürüm: ${version || "?"} · Sistem: ${os || "?"} · Dil: ${lang || "?"}`,
        system ? `\n<details><summary>Sistem bilgisi</summary>\n\n${quote(system)}\n</details>` : "",
      ].join("\n"),
      labels: ["rapor"],
    }),
  });
  return json({ id: issue.number, key: await keyFor(env, issue.number) }, 201);
}

async function show(env, id, key) {
  if (!(await keyOk(env, id, key))) return fail(404, "not_found");
  const [issue, comments] = await Promise.all([
    github(env, `/issues/${id}`),
    github(env, `/issues/${id}/comments?per_page=50`),
  ]);
  const replies = comments
    .filter((c) => !c.body.includes(MARK) && ["OWNER", "MEMBER", "COLLABORATOR"].includes(c.author_association))
    .map((c) => ({ at: c.created_at, text: c.body.slice(0, MAX_MESSAGE) }));
  return json({ status: statusOf(issue), replies });
}

async function cancel(request, env, id) {
  let body;
  try {
    body = await request.json();
  } catch {
    return fail(400, "bad_json");
  }
  if (!(await keyOk(env, id, body.key))) return fail(404, "not_found");
  await github(env, `/issues/${id}/comments`, {
    method: "POST",
    body: JSON.stringify({ body: `${MARK}\nGönderen bu raporu iptal etti.` }),
  });
  await github(env, `/issues/${id}/labels`, { method: "POST", body: JSON.stringify({ labels: ["iptal"] }) });
  await github(env, `/issues/${id}`, { method: "PATCH", body: JSON.stringify({ state: "closed", state_reason: "not_planned" }) });
  return json({ status: "cancelled" });
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const parts = url.pathname.split("/").filter(Boolean);
    try {
      if (parts[0] !== "reports") return fail(404, "not_found");
      if (parts.length === 1 && request.method === "POST") return await create(request, env);
      const id = Number(parts[1]);
      if (!Number.isInteger(id) || id <= 0) return fail(404, "not_found");
      if (parts.length === 2 && request.method === "GET") return await show(env, id, url.searchParams.get("key"));
      if (parts.length === 3 && parts[2] === "cancel" && request.method === "POST") return await cancel(request, env, id);
      return fail(404, "not_found");
    } catch (e) {
      console.log(String(e));
      return fail(502, "unavailable");
    }
  },
};
