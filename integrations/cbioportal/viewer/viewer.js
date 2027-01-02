// SPDX-License-Identifier: Apache-2.0
// Shows the reads at one variant. The address says which:
//   #reads=<id in Ferrum>&normal=<id, optional>&chr=7&pos=140453136&ref=A&alt=T&sample=...&build=GRCh37
// The part after # never reaches a server. The address gives no access: Ferrum decides with the
// person's own sign-in, for every region anew.
"use strict";

const el = id => document.getElementById(id);
const say = text => { el("message").textContent = text; };
const ID = /^[A-Za-z0-9._-]{1,128}$/;

function wanted(hash) {
  const q = new URLSearchParams(hash);
  const v = Object.fromEntries(["reads", "normal", "chr", "pos", "ref", "alt", "sample", "build"].map(k => [k, q.get(k) || ""]));
  const ok = ID.test(v.reads) && (!v.normal || ID.test(v.normal)) && /^[A-Za-z0-9._-]{1,40}$/.test(v.chr) && /^[0-9]{1,10}$/.test(v.pos);
  return ok ? { ...v, pos: Number(v.pos) } : null;
}

// Back from the sign-in: the token is in the address. Keep it for this tab only, and take it out.
function takeToken() {
  const q = new URLSearchParams(location.hash.slice(1));
  const token = q.get("access_token");
  if (!token) return;
  sessionStorage.setItem("token", token);
  history.replaceState(null, "", location.pathname + "#" + (sessionStorage.getItem("variant") || ""));
}

function offerLogin(config, text) {
  sessionStorage.removeItem("token");
  say(text);
  el("login").hidden = false;
  el("login").onclick = () => {
    sessionStorage.setItem("variant", location.hash.slice(1));
    location.assign(config.login + "?return_url=" + encodeURIComponent(location.origin + location.pathname));
  };
}

// With a reference genome of your own, this page may talk to nobody but itself, Ferrum and the
// address of that genome. igv.js would otherwise ask igv.org for lists, and can send it sequences.
function staysInside(config, genome) {
  const own = Object.values(genome).filter(x => /^https?:/.test(x)).map(x => new URL(x).origin);
  const rule = document.createElement("meta");
  rule.httpEquiv = "Content-Security-Policy";
  rule.content = `connect-src 'self' ${[new URL(config.ferrum).origin, ...own].join(" ")}`;
  document.head.append(rule);
}

// How many reads show the variant. Only for a change of a single base: for anything longer the
// picture says more than a count.
async function count(track, v) {
  if (!/^[ACGT]$/.test(v.ref) || !/^[ACGT]$/.test(v.alt)) return null;
  const c = await track.featureSource.getAlignments(track.browser.genome.getChromosomeName(v.chr), v.pos - 1, v.pos);
  const at = c.coverageMap.coverage[v.pos - 1 - c.coverageMap.bpStart];
  return at && { all: at.total, alt: at["pos" + v.alt] + at["neg" + v.alt] };
}

async function main() {
  takeToken();
  const config = await (await fetch("config.json")).json();
  const v = wanted(location.hash.slice(1));
  if (!v) return say("This address names no variant.");
  const change = `${v.chr}:${v.pos.toLocaleString("en")} ${v.ref || "?"} > ${v.alt || "?"}`;
  el("title").textContent = v.sample ? `${v.sample}, ${change}` : change;

  const token = sessionStorage.getItem("token");
  if (!token) return offerLogin(config, "Sign in to see the reads.");
  const tracks = [];
  for (const [id, name] of [[v.reads, v.normal ? "Tumour" : "Reads"], [v.normal, "Normal"]]) {
    if (!id) continue;
    const answer = await fetch(`${config.ferrum}/ga4gh/drs/v1/objects/${id}`, { headers: { Authorization: `Bearer ${token}` } });
    if (answer.status === 401) return offerLogin(config, "Your sign-in has ended. Please sign in again.");
    if (answer.status === 403 || answer.status === 404) return say("You are signed in, but have no access to the reads of this sample. The people who run this portal can give it to you.");
    if (!answer.ok) return say(`The server with the reads answers ${answer.status}.`);
    tracks.push({ type: "alignment", format: "bam", sourceType: "htsget", name, height: v.normal ? 260 : 460,
      url: `${config.ferrum}/ga4gh/htsget/v1/reads/${id}`, oauthToken: token });
  }
  const genome = config.genomes[v.build || "GRCh37"];
  if (!genome) return say(`No reference genome is set up for ${v.build}.`);
  const own = typeof genome !== "string";
  if (own) staysInside(config, genome);
  const browser = await igv.createBrowser(el("igv"), {
    ...(own ? { reference: genome, loadDefaultGenomes: false } : { genome }),
    locus: `${v.chr}:${Math.max(1, v.pos - 40)}-${v.pos + 40}`, showCenterGuide: true, tracks });
  const found = [];
  for (const { track } of browser.trackViews.filter(t => t.track.type === "alignment")) {
    const n = await count(track, v).catch(() => null);
    if (n) found.push(`${track.name}: ${n.alt} of ${n.all} reads show ${v.alt}`);
  }
  say(found.join(". ") || "The line in the middle is the position of the variant.");
}

main().catch(e => say(`The reads cannot be shown: ${e && e.message || e}`)).finally(() => { document.body.dataset.done = "1"; });
