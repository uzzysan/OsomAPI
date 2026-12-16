'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { collectMappings, mappingRows } = require('../src/admin.js');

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
