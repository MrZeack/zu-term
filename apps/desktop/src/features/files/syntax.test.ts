import assert from 'node:assert/strict';
import test from 'node:test';
import {
  formatFileSize,
  isMarkdownFile,
  languageFromFileName,
  tokenizeCodeLine,
} from './syntax.ts';

test('isMarkdownFile and languageFromFileName detect common file types', () => {
  assert.equal(isMarkdownFile('.handoff.md'), true);
  assert.equal(isMarkdownFile('README.MD'), true);
  assert.equal(isMarkdownFile('notes.markdown'), true);
  assert.equal(isMarkdownFile('main.rs'), false);

  assert.equal(languageFromFileName('App.vue'), 'typescript');
  assert.equal(languageFromFileName('files.rs'), 'rust');
  assert.equal(languageFromFileName('package.json'), 'json');
  assert.equal(languageFromFileName('docker-compose.yml'), 'yaml');
  assert.equal(languageFromFileName('Makefile'), 'shell');
  assert.equal(languageFromFileName('notes.txt'), 'plain');
});

test('tokenizeCodeLine classifies comments, strings, keywords and numbers without losing characters', () => {
  const tsLine = 'export const count = 42; // total "items"';
  const tokens = tokenizeCodeLine(tsLine, 'typescript');
  assert.equal(tokens.map((t) => t.text).join(''), tsLine);
  assert.ok(tokens.some((t) => t.kind === 'keyword' && t.text === 'export'));
  assert.ok(tokens.some((t) => t.kind === 'number' && t.text === '42'));
  assert.ok(tokens.some((t) => t.kind === 'comment' && t.text.includes('// total')));

  const jsonLine = '  "version": "0.1.21",';
  const jsonTokens = tokenizeCodeLine(jsonLine, 'json');
  assert.equal(jsonTokens.map((t) => t.text).join(''), jsonLine);
  assert.ok(jsonTokens.some((t) => t.kind === 'property' && t.text === '"version"'));
  assert.ok(jsonTokens.some((t) => t.kind === 'string' && t.text === '"0.1.21"'));
});

test('formatFileSize formats human readable byte counts', () => {
  assert.equal(formatFileSize(0), '0 B');
  assert.equal(formatFileSize(512), '512 B');
  assert.equal(formatFileSize(2048), '2.0 KB');
  assert.equal(formatFileSize(1024 * 1024 * 1.5), '1.5 MB');
});
