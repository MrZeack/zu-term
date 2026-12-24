// Settings of the optional model that reviews agent commands (SystemOne API).
// The token never comes back from the backend: an empty field keeps it.

export const STATUS_EVENT = 'zu-term://classifier-status';

export type ClassifierProvider = 'workers-ai' | 'systemone';

export interface ClassifierStatus {
  configured: boolean;
  enabled: boolean;
  active: boolean;
  provider: ClassifierProvider | '';
  accountId: string;
  url: string;
  model: string;
  label: string;
  dailyLimit: number;
  hasToken: boolean;
  lastError: string | null;
}

export const DEFAULT_DAILY_LIMIT = 1000;

export const DEFAULT_CLASSIFIER_STATUS: ClassifierStatus = {
  configured: false,
  enabled: false,
  active: false,
  provider: '',
  accountId: '',
  url: '',
  model: '',
  label: '',
  dailyLimit: DEFAULT_DAILY_LIMIT,
  hasToken: false,
  lastError: null,
};

export type PresetId = 'cloudflare' | 'amd' | 'ollama' | 'jev' | 'custom';

export interface Preset {
  id: PresetId;
  label: string;
  provider: ClassifierProvider;
  url?: string;
  model?: string;
  hint: string;
}

export const PRESETS: readonly Preset[] = [
  {
    id: 'cloudflare',
    label: 'Cloudflare Workers AI',
    provider: 'workers-ai',
    model: 'clef',
    hint: 'Cuota gratuita diaria. Cloudflare declara cero retención de datos para Clef.',
  },
  {
    id: 'amd',
    label: 'AMD Radeon Cloud',
    provider: 'systemone',
    url: 'https://developer.amd.com.cn/radeon/api/v1/systemone',
    model: 'Clef',
    hint: 'Créditos gratuitos diarios (key rc-…). Servicio en China; retención no documentada.',
  },
  {
    id: 'ollama',
    label: 'Ollama local',
    provider: 'systemone',
    url: 'http://localhost:11434/v1/systemone',
    model: 'clef',
    hint: 'Nada sale de este equipo. Requiere `ollama pull clef` (≈17 GB).',
  },
  {
    id: 'jev',
    label: 'TypeSafe Jev',
    provider: 'systemone',
    url: 'https://api.typesafe.ai/v1/systemone',
    model: 'jev-latest',
    hint: 'De pago por token. Retención no documentada.',
  },
  {
    id: 'custom',
    label: 'Otro endpoint SystemOne',
    provider: 'systemone',
    hint: 'HTTPS, o HTTP solo a localhost.',
  },
];

export interface ClassifierForm {
  enabled: boolean;
  presetId: PresetId;
  accountId: string;
  url: string;
  model: string;
  token: string;
  dailyLimit: number;
}

export interface ClassifierInput {
  enabled: boolean;
  provider: ClassifierProvider;
  accountId: string | null;
  url: string | null;
  model: string | null;
  token: string | null;
  dailyLimit: number;
}

export function presetById(id: PresetId): Preset {
  return PRESETS.find((preset) => preset.id === id) ?? PRESETS[0]!;
}

function presetForStatus(status: ClassifierStatus): PresetId {
  if (!status.configured || status.provider === 'workers-ai') return 'cloudflare';
  return PRESETS.find((preset) => preset.url && preset.url === status.url)?.id ?? 'custom';
}

export function formFromStatus(status: ClassifierStatus): ClassifierForm {
  const presetId = presetForStatus(status);
  return {
    // A first save is meant to turn the reviewer on.
    enabled: status.configured ? status.enabled : true,
    presetId,
    accountId: status.accountId,
    url: status.url,
    model: status.model || presetById(presetId).model || '',
    token: '',
    dailyLimit: status.dailyLimit,
  };
}

export function applyPreset(form: ClassifierForm, id: PresetId): ClassifierForm {
  const preset = presetById(id);
  return {
    ...form,
    presetId: id,
    url: preset.url ?? form.url,
    model: preset.model ?? form.model,
  };
}

const orNull = (value: string) => value.trim() || null;

export function inputFromForm(form: ClassifierForm): ClassifierInput {
  const preset = presetById(form.presetId);
  const workers = preset.provider === 'workers-ai';
  return {
    enabled: form.enabled,
    provider: preset.provider,
    accountId: workers ? orNull(form.accountId) : null,
    url: workers ? null : orNull(form.url),
    model: orNull(form.model),
    token: orNull(form.token),
    dailyLimit: form.dailyLimit,
  };
}

export interface ClassifierIndicator {
  tone: 'ok' | 'warning' | 'muted';
  label: string;
  tooltip: string;
}

export function classifierIndicator(status: ClassifierStatus): ClassifierIndicator {
  if (!status.configured) {
    return {
      tone: 'muted',
      label: 'VIGILANTE',
      tooltip: 'Configurar un modelo que revise los comandos de los agentes.',
    };
  }
  if (!status.enabled) {
    return {
      tone: 'muted',
      label: 'VIGILANTE · apagado',
      tooltip:
        'El modelo está configurado pero apagado; solo aplican las reglas. Clic para editar.',
    };
  }
  const name = status.label || status.model;
  if (status.lastError || !status.active) {
    return {
      tone: 'warning',
      label: `VIGILANTE · ${name}`,
      tooltip: `El modelo no está respondiendo: ${status.lastError ?? 'inactivo'}. Clic para revisar.`,
    };
  }
  return {
    tone: 'ok',
    label: `VIGILANTE · ${name}`,
    tooltip: `${name} revisa los comandos de los agentes (solo puede subir el riesgo). Clic para editar.`,
  };
}
