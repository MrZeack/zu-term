import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { STATUS_EVENT, type ClassifierInput, type ClassifierStatus } from './classifier.ts';

export const classifierClient = {
  status: () => invoke<ClassifierStatus>('classifier_status'),
  configure: (input: ClassifierInput) =>
    invoke<ClassifierStatus>('classifier_configure', { input }),
  setEnabled: (enabled: boolean) => invoke<ClassifierStatus>('classifier_set_enabled', { enabled }),
  test: () => invoke<string>('classifier_test'),
  onStatus: (handler: (status: ClassifierStatus) => void) =>
    listen<ClassifierStatus>(STATUS_EVENT, (event) => handler(event.payload)),
};
