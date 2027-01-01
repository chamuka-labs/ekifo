// Runs the real `ekifo serve` and a real browser with touch input.
//
// EKIFO_BIN is the command to test, target/debug/ekifo by default. EKIFO_BROWSER is the path of a
// Chromium build. Without it, the installed Google Chrome is used. A missing browser is a failure.

import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright-core';

const BIN = process.env.EKIFO_BIN ?? new URL('../../target/debug/ekifo', import.meta.url).pathname;
const BROWSER = process.env.EKIFO_BROWSER;
const ACTION_TIMEOUT_MS = 10_000;
export const TABLET = { width: 1280, height: 800 };
export const PORTRAIT = { width: 800, height: 1280 };

/** Serves the demo, or a copy restored from an export of it that holds only `scope`. */
export async function serve(name = 'mini-lab', scope = null) {
  const dir = mkdtempSync(join(tmpdir(), 'ekifo-web-'));
  const origin = join(dir, 'origin.db');
  execFileSync(BIN, ['--db', origin, 'init', '--demo', '--name', name]);
  const db = scope === null ? origin : join(dir, 'copy.db');
  if (scope !== null) {
    const bundle = join(dir, 'bundle.ndjson');
    execFileSync(BIN, ['--db', origin, 'export', bundle, ...scope]);
    execFileSync(BIN, ['--db', db, 'import', bundle]);
  }
  const child = spawn(BIN, ['--db', db, '--json', 'serve'], { stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await new Promise((resolve, reject) => {
    let text = '';
    child.once('exit', () => reject(new Error('ekifo serve stopped')));
    child.stdout.on('data', (chunk) => {
      text += chunk;
      if (text.trimEnd().endsWith('}')) resolve(JSON.parse(text).url);
    });
  });
  const stop = () =>
    new Promise((resolve) => {
      if (child.exitCode !== null || child.signalCode !== null) return resolve();
      child.once('exit', resolve);
      child.kill();
    });
  return {
    url,
    child,
    stop,
    async close() {
      await stop();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

export async function launch() {
  return chromium.launch(
    BROWSER ? { executablePath: BROWSER } : { channel: 'chrome' },
  );
}

/** Opens a page that fails the test on any script error or blocked resource. */
export async function openPage(browser, url, viewport = TABLET) {
  const context = await browser.newContext({ hasTouch: true, viewport });
  context.setDefaultTimeout(ACTION_TIMEOUT_MS);
  const page = await context.newPage();
  const problems = [];
  page.on('pageerror', (error) => problems.push(String(error)));
  page.on('console', (message) => {
    const isLostConnection = message.text().includes('Failed to load resource');
    if (message.type() === 'error' && !isLostConnection) problems.push(message.text());
  });
  page.on('dialog', (dialog) => {
    problems.push(`dialog: ${dialog.message()}`);
    void dialog.dismiss();
  });
  await page.goto(url);
  return { page, problems, close: () => context.close() };
}

/** Starts a server and a page, runs `body`, and checks that the page had no problems. */
export async function withPage(browser, body, { name, scope, viewport } = {}) {
  const server = await serve(name, scope);
  const opened = await openPage(browser, server.url, viewport);
  try {
    await body(opened.page, server);
    assert.deepEqual(opened.problems, []);
  } finally {
    await opened.close();
    await server.close();
  }
}

export const tab = (page, name) =>
  page.getByRole('navigation', { name: 'Workspaces' }).getByRole('button', { name });

export const inspector = (page) => page.getByRole('complementary', { name: 'Inspector' });

/** Moves a range input the way a finger does, through an input event. */
export const scrub = (page, label, seq) =>
  page.getByLabel(label, { exact: true }).evaluate((input, value) => {
    input.value = String(value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  }, seq);
