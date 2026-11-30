// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { favs, isFav, toggleFav } from './browserFavs';

const file = (i: number) => ({ path: 'lib:' + i, name: 'Sample ' + i, group: 'Kicks' });

describe('browser favourites', () => {
  beforeEach(() => {
    localStorage.clear();
    for (const f of favs()) toggleFav(f);
  });
  it('stars and unstars a sample, newest first, one row per path', () => {
    toggleFav(file(1));
    toggleFav(file(2));
    expect(favs().map(f => f.path)).toEqual(['lib:2', 'lib:1']);
    expect(isFav('lib:1')).toBe(true);
    toggleFav(file(1));
    expect(isFav('lib:1')).toBe(false);
    expect(favs()).toHaveLength(1);
    // re-starring keeps the latest metadata (a renamed file shows its new name)
    toggleFav({ ...file(1), name: 'Renamed' });
    expect(favs()[0].name).toBe('Renamed');
    expect(favs()[0].path).toBe('lib:1');
  });
  it('writes the list through, and skips entries without a name or group', () => {
    toggleFav(file(3));
    expect(JSON.parse(localStorage.getItem('wave.browser.fav')!)).toEqual([file(3)]);
    const before = favs().length;
    toggleFav({ path: 'lib:x' });
    expect(favs()).toHaveLength(before);
    expect(isFav('lib:x')).toBe(false);
  });
});
