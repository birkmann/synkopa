// The key badge's picker: a pick keeps the pop open (root, then scale, at your own pace) and Esc
// closes it no matter where the keyboard lives — the roll's grid gets the keyboard after a pick,
// so the app's own Escape (which clears the note selection) must not see it.
import { render, fireEvent } from '@solidjs/testing-library';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { MockBackend } from '../api/mock';
import { syncEngine } from '../test/engine';
import { nextTask, settle } from '../test/settle';

vi.mock('../ui/Confirm', () => ({ confirmUnsaved: async () => 'discard', confirmRecover: async () => 'later' }));

let mock: MockBackend;
let KeyBadge: typeof import('./KeyBadge').KeyBadge;

beforeEach(async () => {
  const backend = await import('../api/backend');
  mock = (await backend.getBackend()) as MockBackend;
  const store = await import('../state/store');
  const edit = await import('../state/edit');
  ({ KeyBadge } = await import('./KeyBadge'));
  await syncEngine(mock, store, edit);
  await nextTask();
  settle();
});

const breathe = async () => {
  for (let i = 0; i < 3; i++) { await nextTask(); settle(); }
};
const pop = () => document.querySelector('.keypop');
const openPicker = async () => {
  render(() => <KeyBadge />);
  await breathe();
  fireEvent.click(document.querySelector('.keybadge')!);
  await breathe();
};

describe('KeyBadge picker', () => {
  it('a pick keeps the pop open (root, then scale, at your own pace)', async () => {
    await openPicker();
    expect(pop()).not.toBeNull();
    fireEvent.click(document.querySelector('.fifths .wedge')!);
    await breathe();
    expect(pop()).not.toBeNull(); // the root landed, the picker stays for the scale
    fireEvent.click(document.querySelector('.scalelist button')!);
    await breathe();
    expect(pop()).not.toBeNull();
  });

  it('Esc closes the picker and does not reach the app (the roll keeps its selection)', async () => {
    await openPicker();
    const seen: string[] = [];
    window.addEventListener('keydown', e => seen.push(e.key));
    fireEvent(document, new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await breathe();
    expect(pop()).toBeNull();
    expect(seen).toEqual([]); // stopped before the app's own Escape handler
  });

  it('after a pick the journey is: keyboard on the roll window, Esc there closes the picker before the roll sees it', async () => {
    await openPicker();
    // a pick, exactly like choosing a root in the roll's badge (the pop stays for the scale)
    fireEvent.click(document.querySelector('.fifths .wedge')!);
    await breathe();
    expect(pop()).not.toBeNull();
    // `backToRoll` hands the keyboard to the roll's window; a stand-in with the same class and
    // a listener where the roll's own Escape handler (which clears the note selection) lives
    const roll = document.createElement('div');
    roll.className = 'win';
    roll.tabIndex = -1;
    document.body.appendChild(roll);
    roll.focus();
    const fromRoll: string[] = [];
    roll.addEventListener('keydown', e => fromRoll.push(e.key));
    // Esc on the focused roll window
    fireEvent(roll, new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await breathe();
    expect(pop()).toBeNull(); // the picker is dismissed
    expect(fromRoll).toEqual([]); // the roll's handler never ran: nothing can clear the selection
    roll.remove();
  });
});

describe('KeyBadge update mark', () => {
  const ks = () => import('../state/keySuggest');
  const setKey = async (key: number | null, scale: number) => {
    await mock.applyOps([{ op: 'setKey', key, scale }]);
    const store = await import('../state/store'), edit = await import('../state/edit');
    await syncEngine(mock, store, edit);
  };
  const recheck = async () => { (await ks()).recheckProjectKey(); await breathe(); await new Promise(r => setTimeout(r, 30)); await breathe(); };

  it('shows when the song sounds in another key than the one set; Use takes it, Keep hides it', async () => {
    (await ks()).resetKeySuggest();
    // the demo's notes are in one key: set a key a tritone away from it
    const found = await mock.projectKey();
    expect(found.key).not.toBeNull();
    const k = found.key!;
    await setKey((k.root + 6) % 12, k.minor ? 2 : 1);
    render(() => <KeyBadge />);
    await recheck();
    const badge = () => document.querySelector('.keybadge')!;
    expect(badge().classList.contains('upd')).toBe(true);
    expect(badge().querySelector('.kupd')).not.toBeNull();
    fireEvent.click(badge());
    await breathe();
    const sug = document.querySelector('.keysug')!;
    expect(sug.textContent).toMatch(/Sounds like/);
    // Use: the song key becomes the one heard, the mark goes
    fireEvent.click([...sug.querySelectorAll('button')].find(b => b.textContent!.startsWith('Use'))!);
    await breathe();
    const store = await import('../state/store'), edit = await import('../state/edit');
    await syncEngine(mock, store, edit);
    await recheck();
    expect(store.S.project.key).toBe(k.root);
    expect(badge().classList.contains('upd')).toBe(false);

    // move it away again, then Keep: the mark goes and stays gone for this suggestion
    await setKey((k.root + 6) % 12, k.minor ? 2 : 1);
    await recheck();
    expect(badge().classList.contains('upd')).toBe(true);
    fireEvent.click(badge());
    await breathe();
    fireEvent.click([...document.querySelectorAll('.keysug button')].find(b => b.textContent!.startsWith('Keep'))!);
    await breathe();
    expect(badge().classList.contains('upd')).toBe(false);
    await recheck();
    expect(badge().classList.contains('upd')).toBe(false);
    // another unsaved song (File → New / Open) is a different song: Keep there was not said here
    (await ks()).newProjectIdentity();
    await recheck();
    expect(badge().classList.contains('upd')).toBe(true);
  });
});
