// GEN-10 (assumed from ADR-005): everything works by touch, and a lost server is never hidden.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { inspector, launch, openPage, PORTRAIT, scrub, serve, TABLET, tab, withPage } from './harness.mjs';

const TOUCH_PX = 44;
const LOST = 'Cannot reach Ekifo.';

let browser;
before(async () => {
  browser = await launch();
});
after(() => browser?.close());

async function smallControls(page) {
  return page.locator('button, summary, input, [role="button"]').evaluateAll(
    (all, least) =>
      all
        .filter((one) => one.checkVisibility())
        .map((one) => ({ box: one.getBoundingClientRect(), words: one.textContent || one.id }))
        .filter(({ box }) => box.height < least - 0.5 || box.width < least - 0.5)
        .map(({ words }) => words),
    TOUCH_PX,
  );
}

const overflow = (page) =>
  page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

for (const [name, viewport] of Object.entries({ landscape: TABLET, portrait: PORTRAIT })) {
  test(`every control fits a finger and the page fits the screen in ${name}`, () =>
    withPage(
      browser,
      async (page) => {
        const check = async (where) => {
          assert.deepEqual(await smallControls(page), [], where);
          assert.ok((await overflow(page)) <= 0, `${where} is wider than the screen`);
        };
        await page.locator('#radar .card').first().waitFor();
        await check('radar');
        await tab(page, 'World').tap();
        await page.locator('#world svg.graph').waitFor();
        await check('graph');
        for (const shape of ['List', 'Grid']) {
          await page.getByRole('button', { name: shape }).tap();
          await page.locator(shape === 'List' ? '#world table' : '#world .cards').waitFor();
          await check(shape);
        }
        await tab(page, 'Chronicle').tap();
        await page.locator('#chronicle .range').waitFor();
        await check('chronicle');
        await page.locator('#chronicle button.entity').first().tap();
        await inspector(page).getByRole('heading', { name: 'Created by' }).waitFor();
        await check('inspector');
      },
      { viewport },
    ));
}

test('nothing is shown on hover only', () =>
  withPage(browser, async (page) => {
    await page.locator('#radar .card').first().waitFor();
    const rules = await page.evaluate(() =>
      [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules].map((rule) => rule.cssText)),
    );
    assert.ok(rules.length > 10);
    assert.deepEqual(rules.filter((rule) => rule.includes(':hover')), []);
    assert.equal(await page.locator('[title]').count(), 0);
  }));

test('turning the tablet keeps what was open', () =>
  withPage(browser, async (page) => {
    await tab(page, 'Chronicle').tap();
    await page.locator('#chronicle .range').waitFor();
    await scrub(page, 'Up to', 40);
    await page.locator('#chronicle .range', { hasText: 'up to seq 40 ' }).waitFor();
    await page.locator('#chronicle button.entity').first().tap();
    await inspector(page).getByRole('heading', { name: 'Created by' }).waitFor();
    await page.setViewportSize({ width: 700, height: 1000 });
    assert.ok(await inspector(page).isVisible());
    await inspector(page).getByRole('button', { name: 'Close' }).tap();
    assert.ok(await page.locator('#chronicle .range', { hasText: 'up to seq 40 ' }).isVisible());
  }));

test('a stopped server is announced and old answers are marked', () =>
  withPage(browser, async (page, server) => {
    await tab(page, 'Chronicle').tap();
    await page.locator('#chronicle .range', { hasText: 'up to seq 45 ' }).waitFor();
    await page.locator('#chronicle button.entity').first().tap();
    await inspector(page).getByRole('heading', { name: 'Created by' }).waitFor();
    await server.stop();

    // Nobody touches anything. The page has to notice by itself.
    await page.getByRole('alert').getByText(LOST).waitFor();
    assert.ok(await page.locator('#chronicle').getByText('Possibly out of date').isVisible());
    assert.ok(await inspector(page).getByText('Possibly out of date').isVisible());

    // The scrubber goes back to the positions that are on screen.
    await scrub(page, 'Up to', 20);
    await page.waitForFunction(() => document.getElementById('scrub-to').value === '45');
    assert.ok(await page.locator('#chronicle .range', { hasText: 'up to seq 45 ' }).isVisible());

    // Details of another entity are not left standing under the new request.
    await inspector(page).getByRole('button', { name: 'Close' }).tap();
    await page.locator('#chronicle button.entity').nth(3).tap();
    assert.equal(await inspector(page).getByRole('heading').count(), 0);
    assert.ok(await page.getByRole('alert').getByText(LOST).isVisible());
  }));

/** Answers questions to one endpoint with `change` applied to the real answer. */
const rewrite = (page, endpoint, change) =>
  page.route(`**/api/${endpoint}?*`, async (route) => {
    const response = await route.fetch();
    const answer = await response.json();
    change(answer);
    await route.fulfill({ response, json: answer });
  });

test('a value that ages without any event changes on screen by itself', () =>
  withPage(browser, async (page) => {
    let freshness = { status: 'Fresh' };
    let evaluatedAt = 1_900_002_000_000_000;
    await rewrite(page, 'radar', (answer) => {
      answer.at.evaluated_at_us = evaluatedAt;
      for (const item of answer.page.items) item.resolution.freshness = freshness;
    });
    await page.clock.install();
    await page.reload();
    const mark = page.locator('#radar [data-axis="freshness"]').first();
    await page.locator('#radar [data-status="Fresh"]').first().waitFor();
    const evidence = page.locator('#radar details').first();
    await evidence.locator('summary').tap();

    // Time alone moves the coordinates and leaves what is open alone.
    evaluatedAt += 60_000_000;
    await page.clock.runFor(20_000);
    await page.locator('#radar [data-coordinates]', { hasText: 'judged at 2030-03-17 18:21:00' }).waitFor();
    assert.equal(await evidence.getAttribute('open'), '');

    freshness = { status: 'Stale', since_us: 1_900_002_000_000_000 };
    await page.clock.runFor(20_000);
    await page.locator('#radar [data-status="Stale"]').first().waitFor();
    assert.ok((await mark.textContent()).startsWith('Stale since'));
  }));

test('one failed check does not end the watch over the connection', () =>
  withPage(browser, async (page, server) => {
    await page.locator('#radar .card').first().waitFor();
    let failures = 1;
    await page.route('**/api/status?*', async (route) => {
      if (failures === 0) return route.continue();
      failures -= 1;
      return route.fulfill({ status: 503, json: { error: { code: 'world_unavailable', message: 'busy' } } });
    });
    const alert = page.getByRole('alert').getByText('cannot read its world');
    await alert.waitFor();
    assert.ok(await page.locator('#radar').getByText('Possibly out of date').isVisible());
    await alert.waitFor({ state: 'hidden' });
    await server.stop();
    await page.getByRole('alert').getByText(LOST).waitFor();
  }));

test('a regained connection refreshes what is open', () =>
  withPage(browser, async (page) => {
    await page.locator('#radar button.entity').first().tap();
    await inspector(page).getByRole('heading', { name: 'Created by' }).waitFor();
    await page.context().setOffline(true);
    await page.getByRole('alert').getByText(LOST).waitFor();
    await page.context().setOffline(false);
    await page.getByRole('button', { name: 'Try again' }).tap();
    await page.getByRole('alert').getByText(LOST).waitFor({ state: 'hidden' });
    // A workspace that is not open stays marked until it is opened and loads again.
    await page.waitForFunction(() => !document.querySelector('#radar[data-outdated], #inspector [data-outdated]'));
    assert.ok(await page.locator('#radar .card').first().isVisible());
  }));

test('a page without a valid token says what to do and shows nothing', async () => {
  const server = await serve();
  const wrong = `${server.url.split('#')[0]}#token=${'0'.repeat(64)}`;
  const { page, problems, close } = await openPage(browser, wrong);
  try {
    await page.getByRole('alert').getByText('Open the address that ekifo serve printed').waitFor();
    assert.equal(await page.locator('.card').count(), 0);
    assert.deepEqual(problems, []);
  } finally {
    await close();
    await server.close();
  }
});
