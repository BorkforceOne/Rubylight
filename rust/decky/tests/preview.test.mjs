/** Exercise the packaged React panel in Chrome using the preview's stand-in Decky. */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import test from "node:test";

async function checkFocus() {
  const button = label => [...document.querySelectorAll("button")].find(b => b.textContent === label);
  const wait = async predicate => {
    for (let i = 0; i < 100; i++) {
      if (predicate()) return;
      await new Promise(resolve => setTimeout(resolve, 10));
    }
    throw Error("Timed out waiting for " + predicate);
  };
  const focused = label => {
    if (document.activeElement !== button(label)) throw Error("Expected focus on " + label);
  };
  await wait(() => button("Stop host"));
  for (const [action, safe] of [
    ["Stop host", "Cancel"], ["Restart host", "Cancel"], ["Show pairing QR code", "Hide code"],
  ]) {
    const original = button(action);
    original.focus();
    original.click();
    await wait(() => button(safe));
    if (original.isConnected) throw Error("Reused action button for " + action);
    focused(safe);
    // A second press goes to the newly focused control and must leave the host streaming.
    document.activeElement.click();
    await wait(() => button(action));
    focused(action);
    if (!button("Disconnect viewer")) throw Error("Stream ended after " + action);
  }
}

test("repeated activation cancels service changes or hides the invitation and restores focus", () => {
  const dir = mkdtempSync("out/test-");
  try {
    const page = pathToFileURL(dir + "/focus.html");
    const html = readFileSync("out/preview.html", "utf8");
    const script = `<script>
      addEventListener("DOMContentLoaded", () => (${checkFocus})().then(
        () => document.body.dataset.result = "passed",
        error => document.body.dataset.result = error.message));
    </script>`;
    writeFileSync(page, html.replace("</body>", script + "</body>"));
    const dom = execFileSync(process.env.CHROME_BIN || "google-chrome", [
      "--headless", "--disable-gpu", "--no-first-run", "--virtual-time-budget=8000",
      "--dump-dom", page.href + "#live",
    ], { encoding: "utf8", timeout: 60000, stdio: "pipe" });
    assert.equal(dom.match(/<body data-result="([^"]+)"/)?.[1], "passed");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
