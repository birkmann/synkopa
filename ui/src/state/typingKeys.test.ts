import { describe, expect, it, vi } from 'vitest';

// The typing keyboard comes back the way the user left it (FL Studio keeps it on across restarts).
vi.mock('../api/backend', () => ({ be: () => ({ typingNote: async () => {} }) }));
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
