// Help ▸ About Synkopa (#255): the version for a bug report without a trip to Settings.
import { expect, test } from './fixtures';

test('Help ▸ About Synkopa shows the version, copies it for a bug report and closes on Esc', async ({ app, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const version = await app.evaluate(() => (window as unknown as { __waveMock: { appInfo(): Promise<{ version: string }> } }).__waveMock.appInfo().then(i => i.version));
  await app.getByRole('menuitem', { name: 'Help', exact: true }).click();
  await app.getByRole('menuitem', { name: 'About Synkopa', exact: true }).click();
  const about = app.getByRole('dialog', { name: 'About Synkopa' });
  await expect(about).toBeVisible();
  await expect(about.getByTestId('about-version')).toHaveText(version);
  await expect(about.getByRole('button', { name: 'Close', exact: true }).and(about.locator('.primary'))).toBeFocused();
  await about.screenshot({ path: test.info().outputPath('about.png') });

  await about.getByRole('button', { name: 'Copy version info' }).click();
  await expect(about.getByRole('button', { name: 'Copied' })).toBeVisible();
  expect(await app.evaluate(() => navigator.clipboard.readText())).toMatch(new RegExp(`^Synkopa ${version.replace(/\./g, '\\.')}`));

  await app.keyboard.press('Escape');
  await expect(about).toBeHidden();
});

test('About Synkopa ▸ Source code opens the GitHub repository', async ({ app, context }) => {
  await context.route('https://github.com/miskibin/synkopa', route => route.fulfill({ body: 'Synkopa repository' }));
  await app.getByRole('menuitem', { name: 'Help', exact: true }).click();
  await app.getByRole('menuitem', { name: 'About Synkopa', exact: true }).click();
  const tabOpened = context.waitForEvent('page');
  await app.getByRole('dialog', { name: 'About Synkopa' }).getByRole('button', { name: 'Source code' }).click();
  const tab = await tabOpened;
  try {
    await tab.waitForURL('https://github.com/miskibin/synkopa');
    expect(tab.url()).toBe('https://github.com/miskibin/synkopa');
  } finally {
    await tab.close();
  }
});
