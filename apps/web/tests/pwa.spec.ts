import { expect, test } from '@playwright/test';

test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

test('offers a valid app manifest and installation icons before sign-in', async ({ page }) => {
  await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'oidc' } }));
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Sign in with Keycloak' })).toBeVisible();

  const manifestUrl = await page.locator('link[rel="manifest"]').evaluate((link: HTMLLinkElement) => link.href);
  const response = await page.request.get(manifestUrl);
  expect(response.ok()).toBe(true);
  expect(response.headers()['content-type']).toContain('application/manifest+json');
  const manifest = await response.json();
  expect(manifest).toMatchObject({
    id: '/', name: 'ArcDOS', short_name: 'ArcDOS', start_url: '/files', scope: '/',
    display: 'standalone', prefer_related_applications: false
  });

  for (const [src, size, purpose] of [
    ['/icons/arcdos-192.png', 192, 'any'],
    ['/icons/arcdos-512.png', 512, 'any'],
    ['/icons/arcdos-maskable-512.png', 512, 'maskable']
  ] as const) {
    expect(manifest.icons).toContainEqual({ src, sizes: `${size}x${size}`, type: 'image/png', purpose });
    const icon = await page.request.get(new URL(src, manifestUrl).href);
    expect(icon.ok()).toBe(true);
    expect(icon.headers()['content-type']).toContain('image/png');
    const bytes = await icon.body();
    expect(bytes.subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]));
    expect(bytes.readUInt32BE(16)).toBe(size);
    expect(bytes.readUInt32BE(20)).toBe(size);
  }

  const cdp = await page.context().newCDPSession(page);
  const parsed = await cdp.send('Page.getAppManifest');
  expect(parsed.url).toBe(manifestUrl);
  expect(parsed.errors).toEqual([]);
  expect((await cdp.send('Page.getInstallabilityErrors')).installabilityErrors).toEqual([]);
  await cdp.detach();
});

test('keeps one app identity on deep links and supplies light and dark browser colors', async ({ page }) => {
  await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'oidc' } }));
  await page.goto('/files/PWA%20fixture/nested.txt');
  await expect(page.getByRole('button', { name: 'Sign in with Keycloak' })).toBeVisible();
  await expect(page.locator('link[rel="manifest"]')).toHaveAttribute('href', '/manifest.webmanifest');
  await expect(page.locator('meta[name="theme-color"][media="(prefers-color-scheme: light)"]'))
    .toHaveAttribute('content', '#f5f7f3');
  await expect(page.locator('meta[name="theme-color"][media="(prefers-color-scheme: dark)"]'))
    .toHaveAttribute('content', '#111217');
});
