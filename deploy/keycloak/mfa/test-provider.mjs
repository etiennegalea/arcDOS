import { createHash, createHmac, randomBytes } from 'node:crypto';
import { createRequire } from 'node:module';
import assert from 'node:assert/strict';
import path from 'node:path';

const { chromium } = createRequire(path.join(process.cwd(), 'apps/web/package.json'))('playwright');
// Requires an isolated Keycloak 26.8.2 fixture. See docs/development.md.
const origin = 'http://127.0.0.1:18180';
const realmName = 'arcdos-mfa-' + Date.now();
const issuer = origin + '/realms/' + realmName;
const adminApi = origin + '/admin/realms';
const adminRealm = adminApi + '/' + realmName;
const account = 'fixture-user';
const password = 'synthetic-user-secret';
const webSecret = 'synthetic-client-secret';
const otpSecret = 'JBSWY3DPEHPK3PXP';
const webRedirect = 'http://fixture.example.test/auth/callback';
const androidRedirect = 'io.arcdos.mobile:/oauth2redirect';
const lifetime = 30 * 86400;
const clock = () => Math.floor(Date.now() / 1000);
const hmac = input => createHmac('sha256', Buffer.alloc(32, 1)).update(input).digest('base64url');

const form = options => ({ method: 'POST', body: new URLSearchParams(options) });
async function request(url, options = {}, expected = 200) {
  const response = await fetch(url, options);
  assert.equal(response.status, expected, new URL(url).pathname);
  if (expected !== 204 && expected !== 201) return response.json();
}
const admin = await request(origin + '/realms/master/protocol/openid-connect/token', form({
  grant_type: 'password', client_id: 'admin-cli', username: 'smoke-admin', password: 'synthetic-admin-only'
}));
const headers = { Authorization: 'Bearer ' + admin.access_token, 'Content-Type': 'application/json' };
const adminGet = endpoint => request(adminRealm + endpoint, { headers });
const adminWrite = (endpoint, body, method = 'POST', expected = 201) => request(adminRealm + endpoint, {
  method, headers, body: JSON.stringify(body)
}, expected);
const defaults = {
  protocol: 'openid-connect', standardFlowEnabled: true, directAccessGrantsEnabled: false,
  implicitFlowEnabled: false, attributes: { 'pkce.code.challenge.method': 'S256', 'arcdos.mfa.enforce': 'true' },
};
await request(adminApi, { method: 'POST', headers, body: JSON.stringify({
  realm: realmName, enabled: true, sslRequired: 'none', otpPolicyCodeReusable: true, revokeRefreshToken: true,
  offlineSessionMaxLifespanEnabled: true, offlineSessionMaxLifespan: 60 * 86400,
  clients: [
    { ...defaults, clientId: 'arcdos-web', secret: webSecret, publicClient: false, redirectUris: [webRedirect] },
    { ...defaults, clientId: 'arcdos-android', publicClient: true, redirectUris: [androidRedirect] },
  ],
  users: [{
    username: account, enabled: true, firstName: 'Synthetic', lastName: 'User', email: 'fixture@example.test',
    emailVerified: true, realmRoles: ['offline_access'], credentials: [
      { type: 'password', value: password, temporary: false },
      { type: 'otp', userLabel: 'Fixture TOTP', secretData: JSON.stringify({ value: otpSecret }),
        credentialData: JSON.stringify({ subType: 'totp', digits: 6, counter: 0, period: 5, algorithm: 'HmacSHA1', secretEncoding: 'BASE32' }) }
    ]
  }]
}) }, 201);
const flowName = 'arc-mfa-fixture';
let browser;
try {
  browser = await chromium.launch();
  const profile = await adminGet('/users/profile');
  profile.attributes.push({ name: 'arcdos_mfa_country', permissions: { view: ['admin'], edit: ['admin'] } });
  await adminWrite('/users/profile', profile, 'PUT', 200);
  await adminWrite('/authentication/flows', { alias: flowName, providerId: 'basic-flow', topLevel: true });
  for (const provider of ['auth-username-password-form', 'arcdos-remembered-otp']) {
    await adminWrite('/authentication/flows/' + flowName + '/executions/execution', { provider });
  }
  for (const execution of await adminGet('/authentication/flows/' + flowName + '/executions')) {
    await adminWrite('/authentication/flows/' + flowName + '/executions',
      { ...execution, requirement: 'REQUIRED' }, 'PUT', 204);
  }
  const flow = (await adminGet('/authentication/flows')).find(candidate => candidate.alias === flowName);
  const clients = {};
  for (const client of ['arcdos-web', 'arcdos-android']) {
    const [representation] = await adminGet('/clients?clientId=' + client);
    clients[client] = representation.id;
    await adminWrite('/clients/' + representation.id, {
      ...representation, authenticationFlowBindingOverrides: { browser: flow.id }
    }, 'PUT', 204);
    if (client === 'arcdos-android') {
      const offline = (await adminGet('/client-scopes')).find(scope => scope.name === 'offline_access');
      await adminWrite('/clients/' + representation.id + '/optional-client-scopes/' + offline.id, {}, 'PUT', 204);
    }
  }
  const [user] = await adminGet('/users?username=' + account);
  const metadata = await request(issuer + '/.well-known/openid-configuration');
  const realm = await adminGet('');
  const credential = (await adminGet('/users/' + user.id + '/credentials')).find(c => c.type === 'otp');
  const newBrowser = () => browser.newContext();
  function code(secret = otpSecret, period = 5) {
    const base32 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
    const characters = secret.toUpperCase().replace(/[^A-Z2-7]/g, '');
    const bits = [...characters].map(character => base32.indexOf(character).toString(2).padStart(5, '0')).join('');
    const key = Buffer.from(bits.match(/.{8}/g).map(byte => parseInt(byte, 2)));
    const counter = Buffer.alloc(8);
    counter.writeBigUInt64BE(BigInt(Math.floor(clock() / period)));
    const digest = createHmac('sha1', key).update(counter).digest();
    return String((digest.readUInt32BE(digest.at(-1) & 15) & 0x7fffffff) % 1_000_000).padStart(6, '0');
  }
  const cookies = async context => (await context.cookies(origin)).filter(cookie => cookie.name.startsWith('__Host-arcdos-mfa-'));
  const countryForUser = async () => (await adminGet('/users/' + user.id)).attributes?.arcdos_mfa_country;
  const claims = jwt => JSON.parse(Buffer.from(jwt.split('.')[1], 'base64url'));
  let lastOtp;
  async function login(context, country, expectOtp, {
    client = 'arcdos-web', tamper = false, finishOtp = true, expiredProof = false, wrongOtp = false, enroll = false
  } = {}) {
    const page = await context.newPage();
    try {
      const redirect = client === 'arcdos-web' ? webRedirect : androidRedirect;
      if (client === 'arcdos-web') await page.route(webRedirect + '**', route => route.fulfill({ status: 204 }));
      const verifier = randomBytes(32).toString('base64url');
      const challenge = createHash('sha256').update(verifier).digest('base64url');
      const state = randomBytes(32).toString('base64url');
      const issued = clock() - (expiredProof ? 620 : 0);
      const query = new URLSearchParams({
        client_id: client, redirect_uri: redirect, response_type: 'code', state,
        scope: client === 'arcdos-android' ? 'openid offline_access' : 'openid', prompt: 'login',
        code_challenge_method: 'S256', code_challenge: challenge
      });
      if (country !== null) {
        const signature = hmac(['arcdos-country-v1', issuer, client, state, challenge, issued, country].join('\n'));
        query.set('arcdos_mfa', [issued, tamper ? 'GB' : country, signature].join('.'));
      }
      await page.goto(metadata.authorization_endpoint + '?' + query);
      await page.locator('#username').fill(enroll ? 'fixture-enrollment' : account);
      await page.locator('#password').fill(password);
      const completion = finishOtp ? page.waitForResponse(response =>
        response.headers().location?.startsWith(redirect), { timeout: 15000 }) : null;
      await page.locator('#kc-login').click();
      const otpInput = page.locator('input[name=otp], input[name=totp]');
      if (expectOtp && !enroll) await otpInput.waitFor();
      if (enroll) await page.locator('a[href*="mode=manual"]').click();
      assert.equal(await otpInput.count(), expectOtp ? 1 : 0, 'OTP requirement for ' + country);
      if (expectOtp && wrongOtp) {
        await otpInput.fill(code() === '000000' ? '000001' : '000000');
        await otpInput.press('Enter');
        await otpInput.waitFor();
      }
      if (!finishOtp) return;
      if (enroll) {
        const enrollmentSecret = await page.locator('#kc-totp-secret-key').innerText();
        await page.locator('input[name=userLabel]').fill('Fixture Authy');
        await otpInput.fill(code(enrollmentSecret, 30));
        await page.locator('#kc-totp-settings-form').getByRole('button', { name: 'Submit', exact: true }).click();
      } else if (expectOtp) {
        if (code() === lastOtp) await new Promise(resolve => setTimeout(resolve, 5100 - Date.now() % 5000));
        lastOtp = code();
        await otpInput.fill(lastOtp);
        await otpInput.press('Enter');
      }
      const callback = new URL((await completion).headers().location);
      assert.equal(callback.searchParams.get('state'), state);
      assert.ok(callback.searchParams.get('code'));
      return request(metadata.token_endpoint, form({
        grant_type: 'authorization_code', client_id: client, redirect_uri: redirect,
        code: callback.searchParams.get('code'), code_verifier: verifier,
        ...(client === 'arcdos-web' ? { client_secret: webSecret } : {})
      }));
    } finally { await page.close(); }
  }
  const unknownFirst = await newBrowser();
  await login(unknownFirst, '-', true);
  assert.equal(await countryForUser(), undefined);
  await login(unknownFirst, 'NL', false);
  assert.equal(await countryForUser(), undefined);
  const webContext = await newBrowser();
  await login(webContext, 'NL', true, { finishOtp: false, wrongOtp: true });
  assert.deepEqual(await cookies(webContext), []);
  const first = await login(webContext, 'NL', true);
  assert.deepEqual(await countryForUser(), ['NL']);
  const [original] = await cookies(webContext);
  assert.ok(original?.secure && original?.httpOnly);
  assert.equal(claims(first.refresh_token).arcdos_mfa_deadline, Number(original.value.split('.')[0]) + lifetime);
  await login(webContext, 'NL', false);
  assert.equal((await cookies(webContext))[0].value, original.value);
  for (const [country, extra] of [[null, {}], ['NL', { tamper: true }], ['NL', { expiredProof: true }]]) {
    await login(webContext, country, true, { finishOtp: false, ...extra });
  }
  await login(webContext, '-', false);
  await login(webContext, 'US', true);
  assert.deepEqual(await countryForUser(), ['US']);
  await login(webContext, '-', false);
  await login(webContext, 'NL', true, { finishOtp: false });
  await login(await newBrowser(), 'US', true);
  // A deliberately old signed cookie tests the exact absolute bound without waiting 30 days.
  const nativeContext = await newBrowser();
  await login(nativeContext, 'US', true, { client: 'arcdos-android' });
  const [nativeCookie] = await cookies(nativeContext);
  const shortened = clock() + 12;
  const evidence = [shortened - lifetime, randomBytes(16).toString('base64url')].join('.');
  const payload = ['arcdos-device-v1', realm.id, clients['arcdos-android'], user.id, evidence, credential.id].join('\n');
  await nativeContext.addCookies([{ name: nativeCookie.name, value: evidence + '.' + hmac(payload),
    domain: '127.0.0.1', path: '/', secure: true, httpOnly: true, sameSite: 'Lax' }]);
  const native = await login(nativeContext, 'US', false, { client: 'arcdos-android' });
  assert.equal(claims(native.refresh_token).typ, 'Offline');
  assert.equal(claims(native.refresh_token).exp, shortened);
  assert.equal(claims(native.access_token).exp, shortened);
  const refresh = token => form({ grant_type: 'refresh_token', client_id: 'arcdos-android', refresh_token: token });
  const refreshed = await request(metadata.token_endpoint, refresh(native.refresh_token));
  assert.equal(claims(refreshed.refresh_token).arcdos_mfa_deadline, shortened);
  assert.equal(claims(refreshed.refresh_token).exp, shortened);
  assert.equal(claims(refreshed.access_token).exp, shortened);
  await new Promise(resolve => setTimeout(resolve, (shortened + 1 - clock()) * 1000));
  const expired = await request(metadata.token_endpoint, refresh(refreshed.refresh_token), 400);
  assert.equal(expired.error, 'invalid_grant');
  await login(nativeContext, 'US', true, { client: 'arcdos-android', finishOtp: false });
  await adminWrite('/users', { username: 'fixture-enrollment', enabled: true, firstName: 'Synthetic',
    lastName: 'Enrollment', email: 'enrollment@example.test', emailVerified: true,
    credentials: [{ type: 'password', value: password, temporary: false }] });
  const enrollmentBrowser = await newBrowser();
  const enrolled = await login(enrollmentBrowser, 'NL', true, { enroll: true });
  assert.ok(claims(enrolled.refresh_token).arcdos_mfa_deadline > clock());
  assert.deepEqual(await cookies(enrollmentBrowser), []);
  console.log('Passed OTP enrollment, remembered OTP, country changes, unverifiable and missing proof, invalid OTP, independent browsers, and Android offline refresh expiry.');
} finally {
  await browser?.close();
  await request(adminRealm, { method: 'DELETE', headers }, 204);
}
