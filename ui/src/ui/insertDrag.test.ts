import { describe, expect, it, vi } from 'vitest';

// FL's FX-track box: dragging up steps to higher inserts, down to lower ones, clamped to the list.
vi.mock('../state/store', () => ({
  S: { project: { inserts: [{ id: 0, name: 'Master' }, { id: 5, name: 'A' }, { id: 6, name: 'B' }, { id: 7, name: 'C' }] } },
  allocId: () => 1, insName: (m: { name: string }) => m.name, rawOf: (x: unknown) => x,
}));
const calls = vi.hoisted(() => ({ wheel: [] as unknown[][], follow: [] as unknown[], sel: [] as unknown[][] }));
vi.mock('../state/edit', () => ({ commit: () => {}, Gesture: class {}, wheelEdit: (...a: unknown[]) => { calls.wheel.push(a); } }));
vi.mock('../state/mixView', () => ({ showInsert: () => {}, followInsert: (id: unknown) => { calls.follow.push(id); } }));
vi.mock('../state/ui', () => ({ openMenu: () => {}, say: () => {}, setU: (...a: unknown[]) => { calls.sel.push(a); } }));

describe('dragging the mixer box', () => {
  it('steps through the inserts, the null choice first, and stops at the ends', async () => {
    const { insertAfterDrag } = await import('./InsertPicker');
    const p = { value: 5, nullLabel: 'track', ops: () => [], label: 'x', wheelKey: 'k' };
    expect(insertAfterDrag(p, 5, 1)).toBe(6);
    expect(insertAfterDrag(p, 5, 2)).toBe(7);
    expect(insertAfterDrag(p, 5, 9)).toBe(7);
    expect(insertAfterDrag(p, 5, -1)).toBe(null);
    expect(insertAfterDrag(p, 5, -9)).toBe(null);
    expect(insertAfterDrag(p, null, 1)).toBe(5);
  });
});

describe('the mouse wheel over a mixer box (the Channel Rack row and the window headers)', () => {
  const wheel = (deltaY: number) => ({ deltaY, deltaX: 0, preventDefault: vi.fn(), stopPropagation: vi.fn() }) as unknown as WheelEvent;
  it('up = the next (higher) insert, down = the previous, clamped; the mixer follows; one wheel gesture key', async () => {
    const { wheelInsert } = await import('./InsertPicker');
    const p = { value: 5 as number | null, nullLabel: 'track', ops: (id: number | null) => [{ op: 'route', id }] as never, label: 'x', wheelKey: 'row7' };
    calls.wheel.length = 0; calls.follow.length = 0; calls.sel.length = 0;
    const up = wheel(-100);
    wheelInsert(p, up);
    // the rack's own scroll does not also move
    expect(up.preventDefault).toHaveBeenCalled(); expect(up.stopPropagation).toHaveBeenCalled();
    expect(calls.wheel).toEqual([['row7', 'x', [{ op: 'route', id: 6 }]]]);
    expect(calls.sel).toEqual([['mixSel', 6]]);
    expect(calls.follow).toEqual([6]);
    wheelInsert(p, wheel(100));
    expect(calls.wheel[1]).toEqual(['row7', 'x', [{ op: 'route', id: null }]]);
    wheelInsert({ ...p, value: 7 }, wheel(-100)); // the last insert: nothing to step to
    wheelInsert({ ...p, value: null }, wheel(100)); // the first choice: nothing below
    expect(calls.wheel).toHaveLength(2);
  });
});
