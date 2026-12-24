import assert from 'node:assert/strict';
import test from 'node:test';
import { parseMarkdown, resolveMarkdownHref } from './markdown.ts';

test('parseMarkdown parses headings, nested task lists, tables, code blocks, alerts and inline styles', () => {
  const input = [
    '# Handoff · zu-term',
    '',
    'Actualizado: **2026-11-30** · *Rama* `main` · ~~viejo~~ · [Guía](docs/REMOTE.md)',
    '',
    '> [!IMPORTANT]',
    '> Nunca hagas push sin permiso.',
    '',
    '## Estado',
    '',
    '- [x] Hecho (`f23caf2`)',
    '  - [x] Subtarea completada',
    '  - [ ] Subtarea pendiente',
    '- [ ] Pendiente con https://example.com',
    '',
    '| Archivo | Uso |',
    '| :--- | ---: |',
    '| `files.rs` | Backend |',
    '',
    '```rust',
    'fn main() { println!("hola"); }',
    '```',
    '',
    '---',
    '',
    '1. Primero',
    '2. Segundo',
  ].join('\n');

  const blocks = parseMarkdown(input);
  assert.equal(blocks[0]?.kind, 'heading');
  if (blocks[0]?.kind === 'heading') {
    assert.equal(blocks[0].level, 1);
  }

  assert.equal(blocks[1]?.kind, 'paragraph');
  if (blocks[1]?.kind === 'paragraph') {
    assert.ok(blocks[1].inlines.some((n) => n.kind === 'strong' && n.text === '2026-11-30'));
    assert.ok(blocks[1].inlines.some((n) => n.kind === 'em' && n.text === 'Rama'));
    assert.ok(blocks[1].inlines.some((n) => n.kind === 'code' && n.text === 'main'));
    assert.ok(blocks[1].inlines.some((n) => n.kind === 'del' && n.text === 'viejo'));
    assert.ok(
      blocks[1].inlines.some(
        (n) => n.kind === 'link' && n.label === 'Guía' && n.href === 'docs/REMOTE.md',
      ),
    );
  }

  assert.equal(blocks[2]?.kind, 'blockquote');
  if (blocks[2]?.kind === 'blockquote') {
    assert.equal(blocks[2].alert, 'important');
  }

  const listBlock = blocks.find((b) => b.kind === 'list' && !b.ordered);
  assert.ok(listBlock && listBlock.kind === 'list');
  assert.equal(listBlock.items.length, 2);
  assert.equal(listBlock.items[0]?.checked, true);
  assert.equal(listBlock.items[0]?.children.length, 2);
  assert.equal(listBlock.items[0]?.children[0]?.checked, true);
  assert.equal(listBlock.items[0]?.children[1]?.checked, false);
  assert.equal(listBlock.items[1]?.checked, false);
  assert.ok(
    listBlock.items[1]?.inlines.some((n) => n.kind === 'link' && n.href === 'https://example.com'),
  );

  const tableBlock = blocks.find((b) => b.kind === 'table');
  assert.ok(tableBlock && tableBlock.kind === 'table');
  assert.deepEqual(tableBlock.alignments, ['left', 'right']);
  assert.equal(tableBlock.rows.length, 1);

  const codeBlock = blocks.find((b) => b.kind === 'code');
  assert.ok(codeBlock && codeBlock.kind === 'code');
  assert.equal(codeBlock.language, 'rust');
  assert.match(codeBlock.code, /println!/);

  assert.ok(blocks.some((b) => b.kind === 'hr'));
  const ordered = blocks.find((b) => b.kind === 'list' && b.ordered);
  assert.ok(ordered && ordered.kind === 'list' && ordered.items.length === 2);
});

test('resolveMarkdownHref handles external links, relative paths, anchors and blocks unsafe schemes', () => {
  assert.deepEqual(resolveMarkdownHref('https://example.com/a', '/repo/.handoff.md'), {
    kind: 'external',
    url: 'https://example.com/a',
  });
  assert.deepEqual(resolveMarkdownHref('docs/REMOTE.md#seguridad', '/repo/.handoff.md'), {
    kind: 'file',
    path: '/repo/docs/REMOTE.md',
  });
  assert.deepEqual(resolveMarkdownHref('../README.md', '/repo/docs/REMOTE.md'), {
    kind: 'file',
    path: '/repo/README.md',
  });
  assert.equal(resolveMarkdownHref('javascript:alert(1)', '/repo/.handoff.md'), null);
  assert.equal(resolveMarkdownHref('data:text/html,<script>', '/repo/.handoff.md'), null);
  assert.equal(resolveMarkdownHref('#local-section', '/repo/.handoff.md'), null);
});
