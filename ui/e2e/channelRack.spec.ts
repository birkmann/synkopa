import type { Page } from '@playwright/test';
import { centre, drag, engine, expect, MOD, pollEngine, test } from './fixtures';

const stepsOf = async (page: Page, pattern: number, ch: number) =>
  (await engine(page)).project.patterns.find(p => p.id === pattern)!.notes.filter(n => n.ch === ch).map(n => n.step).sort((a, b) => a - b);

test('Channel rack: a click lights a step (again keeps it, FL), right-click clears it, a drag paints, undo restores', async ({ app }) => {
  await app.getByRole('button', { name: 'Channel rack' }).click();
  const rack = app.locator('.rackwin');
  await expect(rack).toBeVisible();
  await expect(app.getByRole('button', { name: 'Channel rack' })).toHaveAttribute('aria-pressed', 'true');

  const s = await engine(app);
  const pat = s.project.patterns[0].id;
  const snare = s.project.channels!.find(c => c.name === 'Snare')!;
  const before = await stepsOf(app, pat, snare.id);
  expect(before).not.toContain(0);

  // the step grid is a canvas: the first step of the Snare row is at its left edge, level with the row's name
  const steps = await rack.locator('canvas').evaluateAll(cs => cs.map(c => c.getBoundingClientRect()).map(r => ({ x: r.x, w: r.width, h: r.height })).sort((a, b) => b.w * b.h - a.w * a.h)[0]);
  const row = await centre(rack.getByRole('button', { name: 'Drums Snare' }));
  const step0 = { x: steps.x + 6, y: row.y };

  await app.mouse.click(step0.x, step0.y);
  await expect.poll(() => stepsOf(app, pat, snare.id)).toEqual([0, ...before]);
  // a left press on a lit step keeps it: a drag from it extends a run, never erases one
  await app.mouse.click(step0.x, step0.y);
  // edits reach the engine in order: once a later one (Hat, step 0) has landed, so has this press
  const hat = s.project.channels!.find(c => c.name === 'Hat')!;
  const hatBefore = await stepsOf(app, pat, hat.id);
  expect(hatBefore).not.toContain(0);
  await app.mouse.click(step0.x, (await centre(rack.getByRole('button', { name: 'Drums Hat' }))).y);
  await expect.poll(() => stepsOf(app, pat, hat.id)).toEqual([0, ...hatBefore]);
  expect(await stepsOf(app, pat, snare.id)).toEqual([0, ...before]);

  await app.mouse.click(step0.x, step0.y, { button: 'right' });
  await expect.poll(() => stepsOf(app, pat, snare.id)).toEqual(before);
  await app.keyboard.press(`${MOD}+z`);
  await expect.poll(() => stepsOf(app, pat, snare.id)).toEqual([0, ...before]);
  await pollEngine(app, st => st.canRedo).toBe(true);

  // a right-drag clears a run; a left-drag paints one
  const kick = s.project.channels!.find(c => c.name === 'Kick')!;
  const kickRow = await centre(rack.getByRole('button', { name: 'Drums Kick' }));
  await drag(app, { x: steps.x + 6, y: kickRow.y }, { x: steps.x + steps.w - 6, y: kickRow.y }, { button: 'right' });
  await expect.poll(() => stepsOf(app, pat, kick.id)).toEqual([]);
  await drag(app, step0, { x: steps.x + steps.w * 0.2, y: step0.y });
  await expect.poll(async () => (await stepsOf(app, pat, snare.id)).length).toBeGreaterThan(before.length + 1);

  // Escape closes the window
  await rack.click({ position: { x: 20, y: 10 } });
  await app.keyboard.press('Escape');
  await expect(rack).toBeHidden();
  await expect(app.getByRole('button', { name: 'Channel rack' })).toHaveAttribute('aria-pressed', 'false');
});

test('Channel rack: keyboard shifts wrap inside the selected channel loop', async ({ app }) => {
  await app.getByRole('button', { name: 'Channel rack' }).click();
  const rack = app.locator('.rackwin');
  const s = await engine(app);
  const pat = s.project.patterns[0];
  const hat = s.project.channels!.find(c => c.name === 'Hat')!;
  // Seed a three-step cell with a hit at each edge. The shortcuts must rotate it, not the whole bar.
  await app.evaluate(async ({ pattern, ch }) => {
    const mock = (window as unknown as { __waveMock: import('../src/api/mock').MockBackend }).__waveMock;
    await mock.applyOps([{ op: 'putPattern', pattern: {
      ...pattern,
      notes: [...pattern.notes.filter(n => n.ch !== ch), { ch, step: 0, len: 1, trig: true }, { ch, step: 2, len: 1, trig: true }],
      channelLoops: { ...pattern.channelLoops, [String(ch)]: 3 },
    } }]);
  }, { pattern: pat, ch: hat.id });
  await expect.poll(() => stepsOf(app, pat.id, hat.id)).toEqual([0, 2]);
  const grid = await rack.locator('canvas').first().boundingBox();
  const row = await centre(rack.getByRole('button', { name: 'Drums Hat' }));
  await app.mouse.click(grid!.x + 6, row.y);
  await app.keyboard.press(`${MOD}+Shift+ArrowRight`);
  await expect.poll(() => stepsOf(app, pat.id, hat.id)).toEqual([0, 1]);
  await app.keyboard.press(`${MOD}+Shift+ArrowLeft`);
  await expect.poll(() => stepsOf(app, pat.id, hat.id)).toEqual([0, 2]);
});

test('Channel rack lights (FL): a click turns a channel off, a right-click solos it, another right-click brings all back', async ({ app }) => {
  await app.getByRole('button', { name: 'Channel rack' }).click();
  const rack = app.locator('.rackwin');
  const leds = rack.locator('.rkled');
  const n = await leds.count();
  expect(n).toBeGreaterThan(2);
  const mutes = async () => (await engine(app)).project.channels!.map(c => !!c.mute);
  await expect(rack.locator('.rkled.on')).toHaveCount(n);

  await leds.nth(0).click();
  await expect(leds.nth(0)).not.toHaveClass(/\bon\b/);
  await expect.poll(mutes).toEqual(Array.from({ length: n }, (_, i) => i === 0));
  await leds.nth(0).click();
  await expect.poll(mutes).toEqual(Array(n).fill(false));

  // solo: only this light stays on
  await leds.nth(1).click({ button: 'right' });
  await expect(rack.locator('.rkled.on')).toHaveCount(1);
  await expect(leds.nth(1)).toHaveClass(/\bon\b/);
  await expect.poll(mutes).toEqual(Array.from({ length: n }, (_, i) => i !== 1));
  // a second sound joins it
  await leds.nth(2).click();
  await expect(rack.locator('.rkled.on')).toHaveCount(2);
  // Ctrl+click solos too; then right-click on the soloed one: everything back on
  await leds.nth(1).click({ modifiers: ['Control'] });
  await expect(rack.locator('.rkled.on')).toHaveCount(1);
  await leds.nth(1).click({ button: 'right' });
  await expect(rack.locator('.rkled.on')).toHaveCount(n);
  await expect.poll(mutes).toEqual(Array(n).fill(false));
  // no context menu came up on the way
  await expect(app.locator('.ctxmenu')).toHaveCount(0);
});

// FL's mixer track selector: the wheel over a row's mixer box steps its insert (up = higher), the mixer
// follows, one undo step per wheel burst.
test('Channel rack: the mouse wheel over a row\'s mixer box steps its insert; one Ctrl+Z undoes the burst', async ({ app }) => {
  await app.getByRole('button', { name: 'Channel rack' }).click();
  const rack = app.locator('.rackwin');
  const box = rack.locator('.cins').first();
  await expect(box).toHaveText('—');
  const kick = (await engine(app)).project.channels![0];
  const p = await centre(box);
  await app.mouse.move(p.x, p.y);
  for (let k = 0; k < 3; k++) await app.mouse.wheel(0, -100);
  await expect(box).toHaveText('3');
  const ins = (await engine(app)).project.inserts;
  await pollEngine(app, s => s.project.channels!.find(c => c.id === kick.id)!.insert).toBe(ins[3].id);
  await app.mouse.wheel(0, 100);
  await expect(box).toHaveText('2');
  // the mixer selects the insert the box walked to
  await expect(app.locator('.strip.on').first()).toContainText(ins[2].name);
  // the burst is one undo step (the wheel gesture closes after a short quiet)
  await app.waitForTimeout(700);
  await app.keyboard.press(`${MOD}+z`);
  await pollEngine(app, s => s.project.channels!.find(c => c.id === kick.id)!.insert).toBe(null);
});
