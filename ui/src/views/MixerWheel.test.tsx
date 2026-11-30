import { describe, expect, it } from 'vitest';
import { wheelStrips } from './Mixer';

// The plain mouse wheel over the mixer scrolls its strips sideways (FL); controls keep their own wheel.
function row(scrollWidth = 2000, clientWidth = 800) {
  const el = document.createElement('div');
  Object.defineProperty(el, 'scrollWidth', { value: scrollWidth });
  Object.defineProperty(el, 'clientWidth', { value: clientWidth });
  const child = document.createElement('div');
  el.appendChild(child);
  document.body.appendChild(el);
  return { el, child };
}
const wheelOn = (target: HTMLElement, init: WheelEventInit) => {
  const e = new WheelEvent('wheel', { cancelable: true, bubbles: true, ...init });
  Object.defineProperty(e, 'target', { value: target });
  return e;
};

describe('mixer wheel', () => {
  it('scrolls the strips sideways on a vertical wheel', () => {
    const { el, child } = row();
    const e = wheelOn(child, { deltaY: 100 });
    wheelStrips(el, e);
    expect(el.scrollLeft).toBe(100);
    expect(e.defaultPrevented).toBe(true);
  });

  it('scrolls by strips for a line-mode wheel', () => {
    const { el, child } = row();
    wheelStrips(el, wheelOn(child, { deltaY: 3, deltaMode: 1 }));
    expect(el.scrollLeft).toBe(86);
  });

  it('leaves a wheel a control already took, a zoom, and a row that fits', () => {
    const { el, child } = row();
    const taken = wheelOn(child, { deltaY: 100 }); taken.preventDefault();
    wheelStrips(el, taken);
    wheelStrips(el, wheelOn(child, { deltaY: 100, ctrlKey: true }));
    expect(el.scrollLeft).toBe(0);
    const fits = row(800, 800);
    const e = wheelOn(fits.child, { deltaY: 100 });
    wheelStrips(fits.el, e);
    expect(e.defaultPrevented).toBe(false);
  });

  it('leaves the wheel to a list inside a strip that scrolls vertically', () => {
    const { el, child } = row();
    child.style.overflowY = 'auto';
    Object.defineProperty(child, 'scrollHeight', { value: 500 });
    Object.defineProperty(child, 'clientHeight', { value: 100 });
    const e = wheelOn(child, { deltaY: 100 });
    wheelStrips(el, e);
    expect(el.scrollLeft).toBe(0);
    expect(e.defaultPrevented).toBe(false);
  });
});
