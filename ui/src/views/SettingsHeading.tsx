import { Icon } from '../ui/icons';

const icons = {
  project: 'M3 7V5h6l2 2h10v12H3z',
  edit: 'M4 20l4.5-1L19 8.5 15.5 5 5 15.5z M13.5 7l3.5 3.5',
  rec: 'M9 10V6a3 3 0 0 1 6 0v4a3 3 0 0 1-6 0z M6 10a6 6 0 0 0 12 0 M12 16v4 M9 20h6',
  net: 'M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0 M3 12h18 M12 3c-4 5-4 13 0 18 4-5 4-13 0-18z',
  device: 'M4 14v-3a8 8 0 1 1 16 0v3 M4 13h4v7H4z M16 13h4v7h-4z',
  perf: 'M2 12h5l3-7 4 14 3-7h5',
  cli: 'M4 6l6 6-6 6 M13 18h7',
  theme: 'M3 12a9 9 0 1 1 18 0h-6a2 2 0 0 0-1 4c2 2 0 5-3 5a9 9 0 0 1-8-9z M7 11h.01 M10 7h.01 M15 7h.01',
  ui: 'M3 4h18v13H3z M9 21h6 M12 17v4',
  midi: 'M3 5h18v14H3z M8 5v8 M12 5v8 M16 5v8 M3 13h18',
  updates: 'M20 12a8 8 0 1 1-2.35-5.65 M20 4v5h-5',
} as const;

export function SettingsHeading(p: { icon: keyof typeof icons; label: string }) {
  return <h3 class="sechd setsection"><Icon d={icons[p.icon]} size={18} sw={1.7} />{p.label}</h3>;
}
