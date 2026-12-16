'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { collectMappings, mappingRows, connectionDefaults, diagnosticField } = require('../src/admin.js');

const amount = { name: 'Amount EUR', data_type: 'decimal', format: '2', required: true };
const memo = { name: 'reference', data_type: 'string', format: '', required: false };
const total = { ...amount, name: 'total' };
const config = {
  fields: [amount, memo],
  mappings: [
    { source: amount.name, ...total },
    { source: amount.name, ...total, name: 'original' },
  ],
};

test('reopening a validation-only source does not invent an output column', () => {
  const rows = mappingRows(config);
  assert.equal(rows[2].target, null);
  const result = collectMappings(rows);
  assert.deepEqual(result, { ...config, errors: [] });
});

test('rejects repeated sources with conflicting definitions and duplicate columns', () => {
  const result = collectMappings([
    { field: amount, target: total },
    { field: { ...amount, required: false }, target: total },
  ]);
  assert.deepEqual(
    result.errors.map((error) => [error.index, error.key]),
    [
      [1, 'source'],
      [1, 'column'],
    ],
  );
});

test('requires a target, a SQL identifier and valid type-specific settings', () => {
  assert.equal(collectMappings([{ field: memo, target: { name: '' } }]).errors[0].key, 'column');
  const result = collectMappings([
    { field: { ...amount, format: '19' }, target: { name: 'bad column', data_type: 'date', format: '' } },
  ]);
  assert.deepEqual(
    result.errors.map((error) => error.key),
    ['input_format', 'column', 'output_format'],
  );
});

test('matches server byte and column limits without rejecting Unicode keys', () => {
  const rows = Array.from({ length: 129 }, (_, index) => ({
    field: { ...memo, name: 'ą'.repeat(64) },
    target: { ...total, name: 'column_' + index },
  }));
  assert.deepEqual(
    collectMappings(rows).errors.map((error) => error.index),
    [128],
  );
  rows[0].field.name += 'ł';
  assert.equal(collectMappings(rows).errors[0].key, 'source');
});

test('prototype names are ordinary field labels but never types or provider settings', () => {
  for (const name of ['__proto__', 'constructor', 'prototype', 'toString', 'hasOwnProperty']) {
    const field = { ...memo, name };
    const target = { ...total, name };
    const result = collectMappings([{ field, target }]);
    assert.deepEqual(result, { fields: [field], mappings: [{ source: name, ...target }], errors: [] });
    const invalid = collectMappings([
      { field: { ...field, data_type: name }, target: { ...target, data_type: name } },
    ]);
    assert.deepEqual(
      invalid.errors.map((error) => error.key),
      ['input_type', 'output_type'],
    );
    assert.equal(connectionDefaults(name), null);
  }
  assert.equal(connectionDefaults('ollama').api_key_env, '');
});

test('target metadata cannot override the source or introduce prototype properties', () => {
  const extra = JSON.parse('{"__proto__":{"unexpected":true},"constructor":"extra","source":"wrong"}');
  const result = collectMappings([{ field: { ...memo, ...extra }, target: { ...total, ...extra } }]);
  assert.deepEqual(result.fields, [memo]);
  assert.deepEqual(result.mappings, [{ source: memo.name, ...total }]);
  assert.equal(Object.prototype.unexpected, undefined);
});

test('repeated inputs agree on every part of the validation rule', () => {
  for (const change of [{ format: '4' }, { required: false }, { data_type: 'string' }]) {
    const rows = mappingRows(config);
    rows[1].field = { ...amount, ...change };
    assert.deepEqual(
      collectMappings(rows).errors.map((error) => error.key),
      ['source'],
    );
  }
});

test('history matches only configured names and distinguishes the two sides', () => {
  const rows = mappingRows(config);
  assert.deepEqual(diagnosticField('Inbound field "reference": required value is missing or null', rows), {
    index: 2,
    key: 'source',
  });
  assert.deepEqual(
    diagnosticField('Destination column "original": expected Decimal with the configured format', rows),
    { index: 1, key: 'column' },
  );
  assert.equal(diagnosticField('Inbound field "removed": expected String', rows), null);
  assert.equal(diagnosticField('Connection failed', rows), null);
  assert.equal(diagnosticField(undefined, rows), null);
});

test('an uploaded file and the editor save the same script text', () => {
  const script = 'def transform(value):\n    return value\n';
  const uploaded = collectMappings([{ field: amount, target: total, script }]);
  const typed = collectMappings([{ field: amount, target: total, script }]);
  assert.deepEqual(uploaded.mappings, typed.mappings);
  assert.equal(uploaded.mappings[0].script, script);
  assert.deepEqual(uploaded.errors, []);
});

test('a blank script leaves the saved mapping unchanged', () => {
  for (const script of ['', '   ', '\n']) {
    const result = collectMappings([{ field: amount, target: total, script }]);
    assert.deepEqual(result, {
      fields: [amount],
      mappings: [{ source: amount.name, ...total }],
      errors: [],
    });
  }
});

test('reopening a mapped field keeps its one script', () => {
  const script = 'def transform(value):\n    return value + 1\n';
  const saved = {
    fields: [amount],
    mappings: [{ source: amount.name, ...total, script }],
  };
  const result = collectMappings(mappingRows(saved));
  assert.equal(result.mappings[0].script, script);
  assert.deepEqual(result.errors, []);
  assert.deepEqual(
    diagnosticField('Mapping script "Amount EUR" for "total": RuntimeError: bad cell', mappingRows(saved)),
    { index: 0, key: 'script' },
  );
});

test('a script must define transform and stay within 16 KB', () => {
  const missing = collectMappings([{ field: amount, target: total, script: 'print(1)\n' }]);
  assert.equal(missing.errors[0].key, 'script');
  const huge = collectMappings([{ field: amount, target: total, script: 'def transform(value):\n    return value\n' + ' '.repeat(17000) }]);
  assert.equal(huge.errors[0].key, 'script');
});
