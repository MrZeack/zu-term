import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import {
  DEFAULT_CLASSIFIER_STATUS,
  STATUS_EVENT,
  applyPreset,
  classifierIndicator,
  formFromStatus,
  inputFromForm,
  type ClassifierStatus,
} from './classifier.ts';

function status(overrides: Partial<ClassifierStatus> = {}): ClassifierStatus {
  return { ...DEFAULT_CLASSIFIER_STATUS, ...overrides };
}

const AMD_URL = 'https://developer.amd.com.cn/radeon/api/v1/systemone';

test('el formulario reconoce el proveedor guardado y nunca trae el token', () => {
  const amd = formFromStatus(
    status({
      configured: true,
      enabled: true,
      provider: 'systemone',
      url: AMD_URL,
      model: 'Clef',
      hasToken: true,
      dailyLimit: 200,
    }),
  );
  assert.equal(amd.presetId, 'amd');
  assert.equal(amd.url, AMD_URL);
  assert.equal(amd.model, 'Clef');
  assert.equal(amd.token, '');
  assert.equal(amd.dailyLimit, 200);
  assert.equal(amd.enabled, true);
  const cloudflare = formFromStatus(
    status({ configured: true, provider: 'workers-ai', accountId: 'abc', model: 'clef-flash' }),
  );
  assert.equal(cloudflare.presetId, 'cloudflare');
  assert.equal(cloudflare.accountId, 'abc');
  assert.equal(cloudflare.model, 'clef-flash');
  const custom = formFromStatus(
    status({
      configured: true,
      provider: 'systemone',
      url: 'https://x.example/v1/systemone',
      model: 'm',
    }),
  );
  assert.equal(custom.presetId, 'custom');
  const fresh = formFromStatus(DEFAULT_CLASSIFIER_STATUS);
  assert.equal(fresh.enabled, true, 'saving a new provider turns it on');
  assert.equal(fresh.presetId, 'cloudflare');
  assert.equal(fresh.model, 'clef');
});

test('elegir un proveedor rellena URL y modelo; "otro" conserva lo escrito', () => {
  const form = formFromStatus(DEFAULT_CLASSIFIER_STATUS);
  const amd = applyPreset(form, 'amd');
  assert.equal(amd.url, AMD_URL);
  assert.equal(amd.model, 'Clef');
  const ollama = applyPreset(amd, 'ollama');
  assert.equal(ollama.url, 'http://localhost:11434/v1/systemone');
  const custom = applyPreset(ollama, 'custom');
  assert.equal(custom.url, ollama.url);
  assert.equal(custom.model, ollama.model);
  const cloudflare = applyPreset(custom, 'cloudflare');
  assert.equal(cloudflare.model, 'clef');
});

test('el envío lleva solo los campos del proveedor y un token vacío conserva el guardado', () => {
  const amd = { ...applyPreset(formFromStatus(DEFAULT_CLASSIFIER_STATUS), 'amd'), token: ' rc-1 ' };
  assert.deepEqual(inputFromForm(amd), {
    enabled: true,
    provider: 'systemone',
    accountId: null,
    url: AMD_URL,
    model: 'Clef',
    token: 'rc-1',
    dailyLimit: 1000,
  });
  const cloudflare = {
    ...formFromStatus(DEFAULT_CLASSIFIER_STATUS),
    accountId: ' acc ',
    token: '',
    dailyLimit: 50,
    enabled: false,
  };
  assert.deepEqual(inputFromForm(cloudflare), {
    enabled: false,
    provider: 'workers-ai',
    accountId: 'acc',
    url: null,
    model: 'clef',
    token: null,
    dailyLimit: 50,
  });
});

test('el indicador de la barra refleja apagado, activo y error', () => {
  assert.deepEqual(classifierIndicator(DEFAULT_CLASSIFIER_STATUS).tone, 'muted');
  assert.equal(classifierIndicator(DEFAULT_CLASSIFIER_STATUS).label, 'VIGILANTE');
  const active = classifierIndicator(
    status({ configured: true, enabled: true, active: true, label: 'Clef' }),
  );
  assert.equal(active.tone, 'ok');
  assert.equal(active.label, 'VIGILANTE · Clef');
  const off = classifierIndicator(status({ configured: true, enabled: false, label: 'Clef' }));
  assert.equal(off.tone, 'muted');
  assert.equal(off.label, 'VIGILANTE · apagado');
  const failing = classifierIndicator(
    status({ configured: true, enabled: true, active: true, label: 'Clef', lastError: 'HTTP 429' }),
  );
  assert.equal(failing.tone, 'warning');
  assert.match(failing.tooltip, /HTTP 429/);
});

test('la app abre el formulario desde la barra y desde Actividad, y escucha su estado', async () => {
  const read = (path: string) => readFile(new URL(path, import.meta.url), 'utf8');
  const [app, bar, activity, dialog, client] = await Promise.all([
    read('../../App.vue'),
    read('../status/StatusBar.vue'),
    read('../activity/ActivityDialog.vue'),
    read('./ClassifierDialog.vue'),
    read('./classifier-client.ts'),
  ]);
  assert.equal(STATUS_EVENT, 'zu-term://classifier-status');
  assert.match(bar, /emit\('openClassifier'\)/);
  assert.match(activity, /emit\('configure'\)/);
  assert.match(app, /<ClassifierDialog/);
  assert.match(app, /@open-classifier=/);
  assert.match(app, /classifierClient\.onStatus\(/);
  assert.match(dialog, /type="password"/);
  assert.match(dialog, /emit\('test'\)/);
  assert.match(dialog, /emit\('setEnabled'/);
  for (const command of [
    'classifier_status',
    'classifier_configure',
    'classifier_set_enabled',
    'classifier_test',
  ]) {
    assert.match(client, new RegExp(`'${command}'`));
  }
});
