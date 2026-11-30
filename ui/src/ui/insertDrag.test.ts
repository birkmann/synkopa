import { describe, expect, it, vi } from 'vitest';

// FL's FX-track box: dragging up steps to higher inserts, down to lower ones, clamped to the list.
vi.mock('../state/store', () => ({
  S: { project: { inserts: [{ id: 0, name: 'Master' }, { id: 5, name: 'A' }, { id: 6, name: 'B' }, { id: 7, name: 'C' }] } },
  allocId: () => 1, insName: (m: { name: string }) => m.name, rawOf: (x: unknown) => x,
}));
vi.mock('../state/edit', () => ({ commit: () => {}, Gesture: class {}, wheelEdit: () => {} }));
vi.mock('../state/mixView', () => ({ showInsert: () => {} }));
vi.mock('../state/ui', () => ({ openMenu: () => {}, say: () => {}, setU: () => {} }));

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
