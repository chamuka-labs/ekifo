// GEN-09 (assumed from ADR-005): three workspaces, one Inspector Drawer, four axes in two channels.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { inspector, launch, scrub, tab, withPage } from './harness.mjs';

const HOSTILE = '<img src=x onerror=alert(1)><script>alert(2)</script>';

let browser;
before(async () => {
  browser = await launch();
});
after(() => browser?.close());

test('the token leaves the address bar and a reload still works', () =>
  withPage(browser, async (page, { url }) => {
    await page.getByRole('heading', { name: 'Bridge Radar' }).waitFor();
    const token = url.split('#token=')[1];
    assert.equal(page.url(), url.split('#')[0]);
    assert.equal(await page.evaluate(() => history.length), 2);
    assert.ok(!(await page.content()).includes(token));
    await page.reload();
    await page.getByRole('heading', { name: 'Bridge Radar' }).waitFor();
  }));

test('the Inspector Drawer opens from every workspace', () =>
  withPage(browser, async (page) => {
    const drawer = inspector(page);
    const inspectNode = async (button) => {
      await button.tap();
      await drawer.getByRole('heading', { name: 'Compute node alpha' }).waitFor();
      await drawer.locator('[data-assertion="as:node-state-monitor"]').waitFor();
      const closer = drawer.getByRole('button', { name: 'Close' });
      await closer.tap();
      await drawer.waitFor({ state: 'hidden' });
    };
    const named = (root) => root.getByRole('button', { name: 'Compute node alpha' }).first();
    await inspectNode(named(page.locator('#radar')));

    await tab(page, 'World').tap();
    await page.getByRole('button', { name: 'List' }).tap();
    await inspectNode(named(page.locator('#world table')));
    await page.getByRole('button', { name: 'Grid' }).tap();
    await inspectNode(named(page.locator('#world .cards')));
    await page.getByRole('button', { name: 'Graph' }).tap();
    await page.getByRole('button', { name: '3 steps' }).tap();
    await inspectNode(page.locator('#world svg.graph').getByRole('button', { name: /Compute node alpha/ }));

    await tab(page, 'Chronicle').tap();
    await inspectNode(named(page.locator('#chronicle')));
  }));

test('closing the Inspector gives the focus back', () =>
  withPage(browser, async (page) => {
    const opener = page.locator('#radar button.entity').first();
    await opener.focus();
    await page.keyboard.press('Enter');
    await inspector(page).getByRole('heading', { name: 'Properties' }).waitFor();
    await page.keyboard.press('Escape');
    await inspector(page).waitFor({ state: 'hidden' });
    assert.ok(await opener.evaluate((element) => element === document.activeElement));
  }));

test('each axis is told apart by a mark and by words, without color', () =>
  withPage(browser, async (page) => {
    await page.locator('#radar .card').first().waitFor();
    const resolutions = await page.locator('#radar .resolution').evaluateAll((all) =>
      all.map((one) =>
        [...one.querySelectorAll('[data-axis]')].map((mark) => mark.dataset.axis),
      ),
    );
    for (const axes of resolutions) {
      for (const axis of ['value', 'freshness', 'health']) assert.ok(axes.includes(axis), axes.join());
    }
    const statuses = await page.locator('#radar [data-axis="value"]').evaluateAll((all) =>
      all.map((one) => one.dataset.status),
    );
    assert.ok(statuses.includes('Conflict') && statuses.includes('Unknown'));

    await page.getByText('What the marks mean').tap();
    const marks = await page.locator('#legend .mark').evaluateAll((all) =>
      all.map((one) => ({
        glyph: one.querySelector('svg').innerHTML,
        words: one.textContent.trim(),
        color: getComputedStyle(one).color,
      })),
    );
    assert.equal(marks.length, 18);
    assert.equal(new Set(marks.map((mark) => mark.glyph)).size, marks.length);
    assert.equal(new Set(marks.map((mark) => mark.words)).size, marks.length);
    assert.equal(new Set(marks.map((mark) => mark.color)).size, 1);
    const lines = await page.locator('#legend .edge path').evaluateAll((all) =>
      all.map((one) => `${getComputedStyle(one).strokeDasharray} ${getComputedStyle(one).strokeWidth}`),
    );
    assert.equal(lines.length, 6);
    assert.equal(new Set(lines).size, lines.length);
  }));

test('a drawn relation says how it is known in words and by its line', () =>
  withPage(browser, async (page) => {
    const kinds = ['observed', 'reported', 'inferred'];
    await page.route('**/api/graph?*', async (route) => {
      const response = await route.fetch();
      const answer = await response.json();
      answer.neighborhood.edges.forEach((edge, index) => (edge.epistemic_kind = kinds[index % kinds.length]));
      await route.fulfill({ response, json: answer });
    });
    await tab(page, 'World').tap();
    await page.locator('#world .edge').first().waitFor();
    const edges = await page.locator('#world .edge').evaluateAll((all) =>
      all.map((one) => {
        const { strokeDasharray, strokeWidth } = getComputedStyle(one.querySelector('path'));
        return { kind: one.dataset.kind, words: one.textContent, line: `${strokeDasharray} ${strokeWidth}` };
      }),
    );
    for (const { kind, words } of edges) assert.ok(words.endsWith(`, ${kind}`), words);
    assert.equal(new Set(edges.map((edge) => edge.kind)).size, kinds.length);
    assert.equal(new Set(edges.map((edge) => edge.line)).size, kinds.length);
  }));

test('the Inspector tells assertions that count from those that do not', () =>
  withPage(browser, async (page) => {
    await tab(page, 'World').tap();
    await page.getByRole('button', { name: 'Grid' }).tap();
    await page.getByRole('button', { name: 'Calibrate the bench meter' }).tap();
    const standing = (id) => inspector(page).locator(`[data-assertion="${id}"]`);
    await standing('as:status-3').getByText('Counts here', { exact: true }).waitFor();
    await standing('as:status-2').getByText('Does not count here').waitFor();
  }));

test('scrubbing compares positions at fixed instants', () =>
  withPage(browser, async (page) => {
    await tab(page, 'Chronicle').tap();
    const range = page.locator('#chronicle .range');
    await range.getByText('seq 45').waitFor();
    const instants = () => page.locator('#chronicle .quiet').first().textContent();
    const validAt = (await instants()).split(',')[0];

    // Only the last of many quick moves may end up on screen.
    for (let seq = 1; seq <= 41; seq += 1) await scrub(page, 'Up to', seq);
    await scrub(page, 'After', 39);
    await page.locator('#chronicle .range', { hasText: /After seq 39 .*up to seq 41 / }).waitFor();
    assert.equal((await instants()).split(',')[0], validAt);
    const changes = page.locator('#chronicle .change');
    assert.equal(await changes.count(), 1);
    assert.equal(await changes.first().getAttribute('data-property'), 'intent.status');

    await page.getByRole('button', { name: 'Up to: one event on' }).tap();
    await page.locator('#chronicle .range', { hasText: 'up to seq 42 ' }).waitFor();
    // The ends cannot cross.
    await scrub(page, 'Up to', 10);
    await page.locator('#chronicle .range', { hasText: /After seq 10 .*up to seq 10 / }).waitFor();
  }));

test('a scoped copy calls only position 0 the start', () =>
  withPage(
    browser,
    async (page, { url }) => {
      const [origin, token] = url.split('/#token=');
      const ask = async (path) => {
        const response = await fetch(`${origin}/api/${path}`, { headers: { Authorization: `Bearer ${token}` } });
        return response.json();
      };
      const { head, at } = await ask('diff');
      const instants = `valid_at=${at.valid_at_us}&evaluated_at=${at.evaluated_at_us}`;
      const isMissing = async (seq) => (await ask(`diff?from=${seq}&to=${seq}&${instants}`)).from.event === null;
      let missing = 1;
      while (missing < head && !(await isMissing(missing))) missing += 1;
      assert.ok(missing < head, 'the scope left nothing out');

      await tab(page, 'Chronicle').tap();
      const range = page.locator('#chronicle .range');
      await range.getByText(/^After seq 0 \(the start\), up to seq \d+ \(recorded /).waitFor();
      await scrub(page, 'After', missing);
      await range.getByText(`After seq ${missing} (its event is not in this copy), up to seq`).waitFor();
      await scrub(page, 'Up to', missing);
      await range.getByText(`up to seq ${missing} (its event is not in this copy).`).waitFor();
      assert.ok(!(await range.textContent()).includes('the start'));
    },
    { scope: ['--kind', 'physical.space'] },
  ));

test('the Inspector opened from a past position shows that position', () =>
  withPage(browser, async (page) => {
    await tab(page, 'Chronicle').tap();
    await page.locator('#chronicle .range').waitFor();
    await scrub(page, 'Up to', 43);
    await page.locator('#chronicle .range', { hasText: 'up to seq 43 ' }).waitFor();
    await page.locator('#chronicle .change button.entity', { hasText: 'Compute node alpha' }).tap();
    const drawer = inspector(page);
    await drawer.getByText('Seen from a past position').waitFor();
    assert.equal(await drawer.locator('[data-assertion="as:node-state-monitor"]').count(), 1);
    assert.equal(await drawer.locator('[data-assertion="as:node-state-operator"]').count(), 0);
  }));

test('text from a journal is never read as markup', () =>
  withPage(
    browser,
    async (page) => {
      await page.route('**/api/**', async (route) => {
        const response = await route.fetch();
        const keep = /^(status|lens|epistemic_kind|entity_id|subject_id|object_id|signals|hub)$/;
        const poison = (value, key = '') => {
          if (keep.test(key)) return value;
          if (typeof value === 'string') return HOSTILE;
          if (Array.isArray(value)) return value.map((item) => poison(item));
          if (value === null || typeof value !== 'object') return value;
          return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, poison(item, name)]));
        };
        await route.fulfill({ response, json: poison(await response.json()) });
      });
      await page.reload();
      await page.locator('#radar .card button.entity').first().tap();
      await inspector(page).getByRole('heading', { name: 'Properties' }).waitFor();
      await tab(page, 'World').tap();
      await page.locator('#world svg.graph').waitFor();
      await page.getByRole('button', { name: 'List' }).tap();
      await page.locator('#world table').waitFor();
      await tab(page, 'Chronicle').tap();
      await page.locator('#chronicle .change').first().waitFor();
      assert.equal(await page.locator('img, body script, [onerror]').count(), 0);
      assert.ok((await page.locator('#chronicle').textContent()).includes(HOSTILE));
      assert.equal(await page.locator('#world-name').textContent(), HOSTILE);
    },
    { name: HOSTILE },
  ));
