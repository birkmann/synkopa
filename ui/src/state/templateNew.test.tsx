// The template open carries the revision the user approved: one captured BEFORE the
// unsaved-changes prompt (and recaptured only after a save). An edit that lands while the
// dialog is open must refuse the open after Discard — it would otherwise replace a project
// the user has not seen.
import { cleanup, fireEvent, render, screen } from '@solidjs/testing-library';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { settle } from '../test/settle';
import { t } from '../lib/i18n';
import type { MockBackend } from '../api/mock';

let mock: MockBackend;
let A: typeof import('../state/actions');
let store: typeof import('../state/store');

const stateEvent = async () => {
  // what the app receives over the wire while it runs: a state event applied to the store
  store.replaceState(await mock.getState());
  await settle();
};

beforeEach(async () => {
  localStorage.clear();
  const backend = await import('../api/backend');
  mock = (await backend.getBackend()) as MockBackend;
  store = await import('../state/store');
  A = await import('../state/actions');
  const { ConfirmDialog } = await import('../ui/Confirm');
  render(() => <ConfirmDialog />);
  await settle();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('templateNew vs an edit that lands during the prompt', () => {
  it('a state event mid-prompt refuses the open after Discard (the pre-prompt revision is carried)', async () => {
    // unsaved work: the prompt actually asks
    await mock.applyOps([{ op: 'setBpm', bpm: 100 }]);
    await stateEvent();
    const before = store.S.revision;
    const open = vi.spyOn(mock, 'templateOpen');
    const done = A.templateNew('Slow');
    expect(await screen.findByRole('alertdialog', { name: t('d.ui.unsaved') })).toBeTruthy();
    // a CLI edit lands while the dialog is open: its state event moves the project forward
    await mock.applyOps([{ op: 'setBpm', bpm: 150 }]);
    await stateEvent();
    expect(store.S.revision).toBe(before + 1);
    // Discard: the open carries the revision the user approved — the pre-prompt one — and refuses
    fireEvent.click(screen.getByRole('button', { name: t('d.ui.discard') }));
    expect(await done).toBe(false);
    expect(open.mock.calls[0]?.[1]).toBe(before);
    await settle();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('without a mid-prompt edit the Discard open goes through at the pre-prompt revision', async () => {
    await mock.applyOps([{ op: 'setBpm', bpm: 100 }]);
    await stateEvent();
    const before = store.S.revision;
    const open = vi.spyOn(mock, 'templateOpen');
    // the template exists (the guard test saves one through the backend directly)
    await mock.templateSave('Slow');
    const done = A.templateNew('Slow');
    expect(await screen.findByRole('alertdialog', { name: t('d.ui.unsaved') })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: t('d.ui.discard') }));
    expect(await done).toBe(true);
    expect(open.mock.calls[0]?.[1]).toBe(before);
    expect(store.S.dirty).toBe(true);
    expect(store.S.path).toBeNull();
  });
});
