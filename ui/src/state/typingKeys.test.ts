import { describe, expect, it, vi } from 'vitest';

// The typing keyboard comes back the way the user left it (FL Studio keeps it on across restarts).
const notes: { ch: number; key: number; vel?: number; on: boolean }[] = [];
const pluginTyping: boolean[] = [];
vi.mock('../api/backend', () => ({ be: () => ({
  typingNote: async (n: { ch: number; key: number; vel?: number; on: boolean }) => void notes.push(n),
  pluginTypingKeys: async (on: boolean) => void pluginTyping.push(on),
}) }));
vi.mock('./ui', () => ({ say: () => {} }));

const store = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => void store.set(k, v),
  removeItem: (k: string) => void store.delete(k),
});

async function boot(saved?: object) {
  store.clear();
  if (saved) store.set('wave.typingKeys', JSON.stringify(saved));
  vi.resetModules();
  return import('./typingKeys');
}

describe('typing keyboard across launches', () => {
  it('starts off on a first launch', async () => {
    expect((await boot()).typingOn()).toBe(false);
  });

  it('comes back on when it was left on, with its octave', async () => {
    const m = await boot({ on: true, base: 48 });
    expect(m.typingOn()).toBe(true);
    expect(m.typingBase()).toBe(48);
  });

  it('remembers switching it off', async () => {
    const m = await boot({ on: true, base: 60 });
    m.setTypingOn(false);
    expect(JSON.parse(store.get('wave.typingKeys')!)).toMatchObject({ on: false });
    expect((await import('./typingKeys')).typingOn()).toBe(false);
  });
});

describe('keys from a focused plugin window', () => {
  it('plugin windows hear when the typing keyboard turns on or off', async () => {
    const m = await boot();
    pluginTyping.length = 0;
    m.setTypingOn(true);
    m.setTypingOn(false);
    expect(pluginTyping).toEqual([true, false]);
    m.syncTypingToPlugins();
    expect(pluginTyping.at(-1)).toBe(false);
  });

  it('a piano key from a plugin window plays and ends a note on the target channel, as in the main window', async () => {
    const m = await boot({ on: true, base: 60 });
    notes.length = 0;
    const k = { code: 'KeyX', key: 'x', shift: true, ctrl: false, alt: false };
    expect(m.typingDown(m.pluginKeyEvent({ ...k, down: true }), () => 7)).toBe(true);
    expect(m.typingHeld()).toEqual([62]);
    m.typingUp(m.pluginKeyEvent({ ...k, down: false }));
    expect(notes).toEqual([{ ch: 7, key: 62, vel: 1, on: true }, { ch: 7, key: 62, on: false }]);
    expect(m.typingHeld()).toEqual([]);
  });

  it('Ctrl+letters from a plugin window are not notes', async () => {
    const m = await boot({ on: true, base: 60 });
    const e = m.pluginKeyEvent({ code: 'KeyT', key: 't', down: true, shift: false, ctrl: true, alt: false });
    expect(m.isTypingKey(e)).toBe(false);
    expect(e.target).toBeNull();
  });
});
