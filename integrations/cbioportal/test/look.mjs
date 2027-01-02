// SPDX-License-Identifier: Apache-2.0
// What a person does, in a browser: follow the link, sign in, be refused, get access, see the reads.
//   node look.mjs LINK-OR-PORTAL OUT-FOLDER GRANT-COMMAND
// With an address of the viewer it starts there; with a page of cBioPortal it clicks the link in the table.
import { createRequire } from "module";
import { execSync } from "child_process";
const { chromium } = createRequire(process.cwd() + "/")("playwright-core");
const [, , start, out, grant] = process.argv;

const browser = await chromium.launch({ executablePath: process.env.CHROME || "/usr/bin/google-chrome", args: ["--no-sandbox"] });
const context = await browser.newContext({ viewport: { width: 1400, height: 900 } });
let page = await context.newPage();
const watch = p => {
  p.on("console", m => { if (m.type() === "error") console.log("  console:", m.text().slice(0, 300)); });
  p.on("requestfailed", r => console.log("  failed:", r.url().slice(0, 160), r.failure()?.errorText));
};
watch(page);
const fail = async text => { await page.screenshot({ path: `${out}/failed.png`, fullPage: true }); console.log("FAIL:", text); await browser.close(); process.exit(1); };
const settled = async () => { await page.waitForFunction(() => document.body?.dataset.done === "1", null, { timeout: 120000 }); return page.locator("#message").innerText(); };
const expect = async (pattern, what) => { const m = await settled(); console.log(`${what}: ${m}`); if (!pattern.test(m)) await fail(`expected ${pattern}`); };

await page.goto(start, { waitUntil: "domcontentloaded" });
if (!start.includes("#reads=")) {
  const links = page.locator('a[href*="#reads="]');
  await links.first().waitFor({ timeout: 180000 }).catch(() => fail("cBioPortal shows no link to the reads"));
  await page.waitForTimeout(3000);
  console.log("links in the table:", await links.count());
  await page.screenshot({ path: `${out}/cbioportal.png` });
  const before = page.url();
  const opened = context.waitForEvent("page", { timeout: 8000 }).catch(() => null);
  await page.locator('a[href*="pos=140453136"]').first().click();
  page = (await opened) || page;
  watch(page);
  console.log(page.url() === before ? "nothing opened" : "the click opens " + page.url().slice(0, 60));
}
await expect(/^Sign in/, "without signing in");
await page.click("#login");
await page.waitForURL(/#reads=/, { timeout: 60000 });
await expect(/no access/, "signed in, no access yet");
if (/access_token/.test(page.url())) await fail("the token stays in the address");
const sub = await page.evaluate(() => JSON.parse(atob(sessionStorage.getItem("token").split(".")[1].replace(/-/g, "+").replace(/_/g, "/"))).sub);
execSync(`${grant} ${sub}`, { stdio: "inherit" });
await page.reload();
await expect(/Tumour: [1-9]\d* of [1-9]\d* reads show \w\. Normal: 0 of [1-9]\d* reads/, "with access");
await page.waitForTimeout(3000);
await page.screenshot({ path: `${out}/reads.png` });
await browser.close();
console.log("RESULT: PASS");
