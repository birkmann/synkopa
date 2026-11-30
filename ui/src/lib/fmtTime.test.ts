import { describe, expect, it } from 'vitest';
import { exportSeconds } from './export';
import { fmtTime } from './format';

describe('fmtTime (the toolbar clock in minutes:seconds)', () => {
  it('shows M:SS:CS like FL', () => {
    expect(fmtTime(0)).toBe('0:00:00');
    expect(fmtTime(5.237)).toBe('0:05:23');
    expect(fmtTime(61.5)).toBe('1:01:50');
    expect(fmtTime(3599.999)).toBe('59:59:99');
    expect(fmtTime(-2)).toBe('COUNT 2');
  });
  it('follows the tempo map for the song position', () => {
    // 8 beats at 120, then 4 beats at 60: 4 s + 4 s
    expect(fmtTime(exportSeconds(0, 12, 120, 0, [{ beat: 8, bpm: 60 }]))).toBe('0:08:00');
  });
});
