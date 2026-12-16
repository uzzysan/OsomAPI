'use strict';

// Mapping contract shared with the Node regression tests.
const identifier = /^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/;
const reserved = new Set(['admin', 'api', 'healthz', 'readyz', 'assets', 'favicon', 'metrics']);
const formats = new Map([
  ['date', '%Y-%m-%d'],
  ['datetime', '%Y-%m-%d %H:%M:%S'],
  ['decimal', '0–18'],
]);
const types = new Set(['string', 'integer', 'decimal', 'boolean', 'date', 'datetime', 'json']);
const providerDefaults = new Map([
  ['openai', ['https://api.openai.com/v1', 'OPENAI_API_KEY']],
  ['anthropic', ['https://api.anthropic.com/v1', 'ANTHROPIC_API_KEY']],
  ['gemini', ['https://generativelanguage.googleapis.com/v1beta', 'GEMINI_API_KEY']],
  ['ollama', ['http://127.0.0.1:11434', '']],
  ['openai_compatible', ['http://127.0.0.1:1234/v1', '']],
]);

/** @typedef {{name:string, data_type:string, format:string, required:boolean}} Field */
/** @typedef {Field & {source:string, script?:string}} Column */
/** @typedef {{field:Field, target:Field|null, script:string}} MappingRow */

/** @param {unknown} value */
function scriptText(value) {
  if (typeof value !== 'string' || !value.trim()) return '';
  return value;
}

/** @param {string} script */
function hasTransform(script) {
  for (const line of script.split('\n')) {
    if (/^def\s+transform\s*\(/.test(line.trim())) return true;
  }
  return false;
}

/** @param {string} kind */
function connectionDefaults(kind) {
  const settings = providerDefaults.get(kind);
  if (!settings) return null;
  const [base_url, api_key_env] = settings;
  return { base_url, api_key_env };
}

/** @param {{fields:Field[], mappings:Column[]}} config */
function mappingRows(config) {
  const rows = [];
  for (const field of config.fields) {
    const targets = config.mappings.filter((mapping) => mapping.source === field.name);
    if (!targets.length) rows.push({ field, target: null, script: '' });
    for (const target of targets) rows.push({ field, target, script: scriptText(target.script) });
  }
  return rows;
}

/** @param {Field} definition */
function formatProblem(definition) {
  const { data_type: type, format } = definition;
  if (!types.has(type)) return 'Select a supported type.';
  if (type === 'decimal' && format && (!/^\+?\d+$/.test(format) || Number(format) > 18))
    return 'Use 0–18 decimal places or leave blank.';
  if ((type === 'date' || type === 'datetime') && !format.includes('%'))
    return 'Supply a complete format such as ' + formats.get(type) + '.';
  return '';
}

/**
 * @param {Field} first
 * @param {Field} next
 */
function sameDefinition(first, next) {
  return (
    first.data_type === next.data_type && first.format === next.format && first.required === next.required
  );
}

/** @param {Field} field */
function fieldSpec({ name, data_type, format, required }) {
  return { name, data_type, format, required };
}

/** @param {MappingRow[]} rows */
function collectMappings(rows) {
  const sources = new Map();
  const columns = new Set();
  const mappings = [];
  const errors = [];
  for (const [index, { field, target, script }] of rows.entries()) {
    const fail = (key, message) => errors.push({ index, key, message });
    if (!field.name.trim() || new TextEncoder().encode(field.name).length > 128)
      fail('source', 'Enter a source name of 1–128 bytes.');
    const inputProblem = formatProblem(field);
    if (inputProblem) fail(types.has(field.data_type) ? 'input_format' : 'input_type', inputProblem);
    const prior = sources.get(field.name);
    if (prior && !sameDefinition(prior, field))
      fail('source', 'Match the type, format and requirement of the earlier source.');
    if (!prior) sources.set(field.name, fieldSpec(field));
    if (sources.size > 128) fail('source', 'Use up to 128 distinct sources.');
    const source = scriptText(script);
    if (!target?.name?.trim()) {
      if (source) fail('column', 'Enter a column for this script, or clear the script.');
      continue;
    }
    if (!identifier.test(target.name))
      fail('column', 'Use a SQL name like invoice_id (up to 63 characters).');
    else if (columns.has(target.name)) fail('column', 'This column already has a source.');
    columns.add(target.name);
    const outputProblem = formatProblem(target);
    if (outputProblem) fail(types.has(target.data_type) ? 'output_format' : 'output_type', outputProblem);
    const mapping = { source: field.name, ...fieldSpec(target) };
    if (source) {
      if (new TextEncoder().encode(source).length > 16384) fail('script', 'Keep the script within 16 KB.');
      else if (!hasTransform(source))
        fail('script', 'Define transform(value) and return the new cell value.');
      else mapping.script = source;
    }
    mappings.push(mapping);
    if (mappings.length > 128) fail('column', 'Use up to 128 output columns.');
  }
  if (!mappings.length)
    errors.push({ index: 0, key: 'column', message: 'Map at least one field to a column.' });
  return { fields: [...sources.values()], mappings, errors };
}

// Match only a configured label, never a selector from an event or a historic row number.
/**
 * @param {string} detail
 * @param {MappingRow[]} definitions
 */
function diagnosticField(detail, definitions) {
  if (typeof detail !== 'string') return null;
  for (const [index, { field, target }] of definitions.entries()) {
    if (
      target?.name &&
      detail.startsWith(
        'Mapping script ' + JSON.stringify(field.name) + ' for ' + JSON.stringify(target.name) + ': ',
      )
    )
      return { index, key: 'script' };
    if (detail.startsWith('Inbound field ' + JSON.stringify(field.name) + ': '))
      return { index, key: 'source' };
    if (target?.name && detail.startsWith('Destination column ' + JSON.stringify(target.name) + ': '))
      return { index, key: 'column' };
  }
  return null;
}

// Shared DOM helpers. Labels and server messages are always plain text.
const byId = (id) => document.getElementById(id);
const control = (form, name) => form.elements.namedItem(name);
function fieldControl(row, key) {
  return Array.from(row.querySelectorAll('[data-key]')).find((node) => node.dataset.key === key);
}
function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function button(text, action, className = 'secondary') {
  const node = element('button', text, className);
  node.type = 'button';
  node.addEventListener('click', action);
  return node;
}
function notice(message = '', error = false) {
  byId('notice').className = error ? 'error' : 'success';
  byId('notice').textContent = message;
  if (error) byId('notice').scrollIntoView({ block: 'nearest' });
}
function fill(form, values) {
  const settings = new Map(Object.entries(values));
  for (const node of form.elements) {
    if (!node.name || !settings.has(node.name)) continue;
    const setting = settings.get(node.name);
    if (node.type === 'checkbox') node.checked = setting;
    else node.value = setting ?? '';
  }
}
function clearErrors(form) {
  for (const node of form.querySelectorAll('.field-error')) node.remove();
  for (const node of form.querySelectorAll('[aria-invalid]')) {
    node.removeAttribute('aria-invalid');
    node.removeAttribute('aria-describedby');
  }
  const summary = form.querySelector('.errors');
  summary.hidden = true;
  summary.replaceChildren();
}
let errorNumber = 0;
let transformIds = 0;
function applyMode(row) {
  const selected = row.querySelector('[data-mode]:checked');
  const mode = selected ? selected.dataset.mode : 'editor';
  for (const pane of row.querySelectorAll('.script-pane')) pane.hidden = pane.dataset.pane !== mode;
}
function focusControl(node) {
  const row = node.closest('.mapping');
  if (row && node.dataset.key === 'script') {
    const editorMode = row.querySelector('[data-mode="editor"]');
    if (editorMode) editorMode.checked = true;
    applyMode(row);
  }
  node.focus();
}
function showErrors(form, errors, focus = true) {
  clearErrors(form);
  if (!errors.length) return false;
  const summary = form.querySelector('.errors');
  summary.hidden = false;
  summary.append(element('strong', 'Check the following before saving'));
  for (const [node, label, reason] of errors) {
    const detail = element('small', reason, 'field-error');
    detail.id = 'error-' + ++errorNumber;
    node.closest('details')?.setAttribute('open', '');
    node.setAttribute('aria-invalid', 'true');
    node.setAttribute('aria-describedby', detail.id);
    node.after(detail);
    summary.append(button(label + ' · ' + reason, () => focusControl(node), 'link'));
  }
  if (focus) summary.focus();
  return true;
}
function createSide(prefix, key, title, definition) {
  const side = element('div', null, 'side');
  function add(label, key, node) {
    node.dataset.key = key;
    const wrapper = element('label', label);
    wrapper.append(node);
    side.append(wrapper);
  }
  const name = element('input');
  name.value = definition.name ?? '';
  name.placeholder = prefix === 'input' ? 'e.g. invoiceId' : 'Validation only';
  add(title, key, name);
  const type = element('select');
  for (const option of types) type.add(new Option(option, option));
  type.value = definition.data_type ?? 'string';
  add('Type', prefix + '_type', type);
  const format = element('input');
  format.value = definition.format ?? '';
  add('Format', prefix + '_format', format);
  const required = element('input');
  required.type = 'checkbox';
  required.checked = definition.required ?? true;
  add('Required', prefix + '_required', required);
  return side;
}
function createTransform(script) {
  const box = element('div', null, 'transform');
  box.setAttribute('role', 'group');
  const modeName = 'script-mode-' + ++transformIds;
  const modes = element('div', null, 'script-modes');
  function mode(value, label) {
    const input = element('input');
    input.type = 'radio';
    input.name = modeName;
    input.value = value;
    input.dataset.mode = value;
    input.checked = value === 'editor';
    const wrapper = element('label', label, 'check');
    wrapper.prepend(input);
    return wrapper;
  }
  modes.append(mode('file', 'Plik'), mode('editor', 'Edytor'));
  const filePane = element('div', null, 'script-pane');
  filePane.dataset.pane = 'file';
  filePane.hidden = true;
  const file = element('input');
  file.type = 'file';
  file.accept = '.py,text/x-python';
  file.dataset.key = 'script-file';
  const fileLabel = element('label', 'Plik .py');
  fileLabel.append(file);
  filePane.append(fileLabel);
  const editorPane = element('div', null, 'script-pane');
  editorPane.dataset.pane = 'editor';
  const hint = element('div', null, 'script-hint');
  hint.id = modeName + '-hint';
  hint.append(
    element(
      'p',
      'value to aktualna wartość komórki wejściowej. return zastępuje wartość kolumny wyjściowej.',
    ),
    element(
      'p',
      'Liczba całkowita zostaje liczbą, prawda i fałsz zostają prawdą i fałszem, a kwota, data i zwykły tekst zostają tekstem. Puste pole, które nie jest wymagane, to null. Typ json przekazuje wartość tak, jak przyszła. Nie wypisuj wyniku.',
    ),
    element('pre', 'def transform(value):\n    return value', 'script-example'),
    element('p', 'Jedna komórka ma 2 sekundy, a wynik może mieć do 64 KB.'),
  );
  const area = element('textarea');
  area.className = 'script-editor';
  area.dataset.key = 'script';
  area.spellcheck = false;
  area.value = script || '';
  area.rows = 8;
  area.setAttribute('aria-label', 'Python transform');
  area.setAttribute('aria-describedby', hint.id);
  editorPane.append(hint, area);
  box.append(element('span', 'Script', 'script-title'), modes, filePane, editorPane);
  return box;
}
function seedNewColumn(row) {
  const column = fieldControl(row, 'column');
  function copySource() {
    if (!column.value.trim()) return;
    fieldControl(row, 'output_type').value = fieldControl(row, 'input_type').value;
    fieldControl(row, 'output_format').value = fieldControl(row, 'input_format').value;
    fieldControl(row, 'output_required').checked = fieldControl(row, 'input_required').checked;
    column.removeEventListener('input', copySource);
  }
  column.addEventListener('input', copySource);
}
function readMappingRow(row) {
  function readSide(key, prefix) {
    const format = fieldControl(row, prefix + '_format');
    return {
      name: fieldControl(row, key).value,
      data_type: fieldControl(row, prefix + '_type').value,
      format: format.disabled ? '' : format.value,
      required: fieldControl(row, prefix + '_required').checked,
    };
  }
  return {
    field: readSide('source', 'input'),
    target: readSide('column', 'output'),
    script: fieldControl(row, 'script').value,
  };
}
// Authentication, navigation and request state.
function startConsole() {
  const editor = byId('endpoint-form');
  const connection = byId('provider-form');
  const rows = byId('field-rows');
  const input = (name) => control(editor, name);
  const value = (name) => input(name).value.trim();
  let token = '';
  let endpoints = [];
  let providers = [];
  let selected = null;
  let jobs = [];
  let events = [];
  let sequence = 0;
  let pending = false;
  let dirty = false;

  async function api(path, method = 'GET', body) {
    const response = await fetch('/api/' + path, {
      method,
      redirect: 'error',
      signal: AbortSignal.timeout(20000),
      headers: { Authorization: 'Bearer ' + token, ...(body ? { 'Content-Type': 'application/json' } : {}) },
      body: JSON.stringify(body),
    });
    if (response.status === 401) throw new Error('Access denied. Check the admin token.');
    if (!response.ok) {
      const problem = await response.json().catch(() => null);
      throw new Error(problem?.error || 'Request failed (HTTP ' + response.status + ').');
    }
    return [204, 202].includes(response.status) ? null : response.json();
  }
  function run(action) {
    return async (event) => {
      event?.preventDefault();
      if (pending) return;
      pending = true;
      const session = sequence;
      notice('Working…');
      const container = token ? byId('console') : byId('login');
      container.inert = true;
      byId('menu').inert = true;
      try {
        await action();
        if (byId('notice').textContent === 'Working…') notice();
      } catch (error) {
        if (session === sequence) notice(error.message, true);
      } finally {
        container.inert = byId('menu').inert = pending = false;
      }
    };
  }
  function discard() {
    return !dirty || confirm('Discard unsaved changes?');
  }
  window.addEventListener('beforeunload', (event) => {
    if (dirty) {
      event.preventDefault();
      event.returnValue = true;
    }
  });
  function tab(name) {
    for (const node of document.querySelectorAll('.tab')) node.hidden = node.id !== name;
    for (const node of document.querySelectorAll('[data-tab]'))
      node.setAttribute('aria-current', node.dataset.tab === name ? 'page' : 'false');
    notice();
    window.scrollTo(0, 0);
  }
  function showHistory(name = '') {
    tab('history');
    byId('filter-state').value = '';
    jobs = [];
    events = [];
    renderHistory();
    run(() => refreshHistory(name))();
  }
  for (const node of document.querySelectorAll('[data-tab]'))
    node.onclick = () => {
      const target = node.dataset.tab;
      if (!byId(target).hidden) return;
      if (!discard()) return;
      dirty = false;
      connection.hidden = true;
      if (target === 'history') return showHistory();
      tab(target);
      if (target === 'endpoints') openEndpoint(selected || endpoints[0]);
    };

  async function reload() {
    const session = sequence;
    const result = await Promise.all([api('endpoints'), api('providers')]);
    if (session !== sequence) return false;
    [endpoints, providers] = result;
    input('provider').replaceChildren(new Option('None · reject unmatched input', ''));
    for (const provider of providers) input('provider').add(new Option(provider.name, provider.name));
    selected = endpoints.find((entry) => entry.config.name === selected?.config.name);
    renderProviders();
    return true;
  }
  byId('login-form').onsubmit = run(async () => {
    token = byId('admin-token').value;
    byId('admin-token').value = '';
    try {
      if (!(await reload())) return;
    } catch (error) {
      token = '';
      throw error;
    }
    byId('login').hidden = true;
    byId('console').hidden = byId('menu').hidden = byId('logout').hidden = false;
    tab('endpoints');
    openEndpoint(endpoints[0]);
    byId('new-endpoint').focus();
  });
  byId('logout').onclick = () => {
    if (!discard()) return;
    dirty = false;
    token = '';
    sequence++;
    byId('console').hidden = byId('menu').hidden = byId('logout').hidden = true;
    byId('login').hidden = false;
    byId('console').replaceChildren();
    byId('admin-token').value = '';
    location.reload();
  };

  // Endpoint selection and mapping controls.
  function renderEndpoints() {
    const list = byId('endpoint-list');
    const query = byId('find').value.trim().toLowerCase();
    list.replaceChildren();
    for (const entry of endpoints) {
      const config = entry.config;
      if (!config.name.toLowerCase().includes(query)) continue;
      const item = button(
        '',
        () => {
          if (!discard()) return;
          openEndpoint(entry);
          const heading = byId('endpoint-heading');
          heading.tabIndex = -1;
          heading.focus();
        },
        'endpoint',
      );
      item.setAttribute('aria-current', entry === selected ? 'true' : 'false');
      item.append(
        element('strong', '/' + config.name),
        element('span', config.enabled ? 'Enabled' : 'Disabled', config.enabled ? 'active' : 'inactive'),
        element('small', config.input_format.toUpperCase() + ' → ' + config.destination.table),
      );
      list.append(item);
    }
    if (!list.childElementCount)
      list.append(element('p', endpoints.length ? 'No names match this search.' : 'No endpoints yet.'));
  }
  byId('find').oninput = renderEndpoints;
  function updateDestination() {
    const local = value('engine') === 'sqlite';
    for (const node of document.querySelectorAll('.remote')) node.hidden = local;
    byId('db-label').textContent = local ? 'SQLite file' : 'Database';
  }
  function openEndpoint(entry, creating = false) {
    dirty = false;
    notice();
    selected = entry;
    editor.reset();
    clearErrors(editor);
    rows.replaceChildren();
    renderEndpoints();
    const welcome = byId('welcome');
    editor.hidden = !entry && !creating;
    welcome.hidden = !editor.hidden;
    if (editor.hidden) {
      welcome.replaceChildren(
        element('h1', 'Connect your first data source'),
        element(
          'p',
          'Choose JSON or CSV, map the incoming fields and select a database. No model connection is required.',
        ),
        button('＋ Add endpoint', () => openEndpoint(null, true), 'primary'),
      );
      return;
    }
    const config = entry?.config;
    byId('options').open = !!(config?.provider || config?.archive_raw);
    input('name').readOnly = !!entry;
    byId('delete-endpoint').hidden = byId('show-jobs').hidden = !entry;
    byId('version').textContent = entry ? 'Endpoint  /  Version ' + entry.version : 'Create endpoint';
    byId('endpoint-heading').textContent = entry ? 'POST /' + config.name : 'New endpoint';
    fill(
      editor,
      config
        ? { ...config, ...config.destination }
        : {
            enabled: true,
            engine: 'sqlite',
            database: 'data/results.db',
            table: 'records',
            raw_database: 'data/raw.db',
          },
    );
    if (entry) {
      for (const { field, target, script } of mappingRows(config)) addRow(field, target, script);
    } else addRow();
    updateDestination();
    updateRows();
    if (creating) input('name').focus();
  }
  byId('new-endpoint').onclick = () => {
    if (discard()) openEndpoint(null, true);
  };
  byId('cancel-endpoint').onclick = () => {
    if (discard()) openEndpoint(selected || endpoints[0]);
  };
  byId('show-jobs').onclick = () => {
    if (discard()) {
      dirty = false;
      showHistory(selected.config.name);
    }
  };
  byId('delete-endpoint').onclick = run(async () => {
    const name = selected.config.name;
    if (!confirm('Delete /' + name + ' and discard edits? Accepted jobs keep their settings.')) return;
    await api('endpoints/' + encodeURIComponent(name), 'DELETE');
    if (await reload()) {
      openEndpoint(endpoints[0]);
      notice('Deleted /' + name + '.');
    }
  });

  function addRow(field = {}, target = {}, script = '') {
    const row = element('div', null, 'mapping');
    row.append(
      createSide('input', 'source', 'Source field', field),
      createTransform(script),
      createSide('output', 'column', 'Column', target || {}),
    );
    const file = row.querySelector('[data-key="script-file"]');
    file.addEventListener('change', () => {
      const chosen = file.files && file.files[0];
      if (!chosen) return;
      const label = 'Row ' + ([...rows.children].indexOf(row) + 1);
      if (!chosen.name.toLowerCase().endsWith('.py')) {
        showErrors(editor, [[file, label, 'Choose a .py file.']], true);
        return;
      }
      if (chosen.size > 16384) {
        showErrors(editor, [[file, label, 'Keep the script within 16 KB.']], true);
        return;
      }
      const reader = new FileReader();
      reader.onload = () => {
        fieldControl(row, 'script').value = typeof reader.result === 'string' ? reader.result : '';
        const editorMode = row.querySelector('[data-mode="editor"]');
        if (editorMode) editorMode.checked = true;
        applyMode(row);
        dirty = true;
        clearErrors(editor);
        focusControl(fieldControl(row, 'script'));
      };
      reader.readAsText(chosen);
    });
    const remove = button(
      '×',
      () => {
        row.remove();
        if (!rows.childElementCount) addRow();
        dirty = true;
        clearErrors(editor);
        updateRows();
        byId('add-field').focus();
      },
      'remove',
    );
    // Seed a new target once. Clearing a saved column must never recreate it.
    if (!target?.name) seedNewColumn(row);
    row.append(remove, element('small', '', 'mapping-state'));
    rows.append(row);
    return row;
  }
  function updateRows() {
    let mapped = 0;
    for (const [index, row] of [...rows.children].entries()) {
      const hasColumn = !!fieldControl(row, 'column').value.trim();
      if (hasColumn) mapped++;
      row.querySelector('.mapping-state').textContent = hasColumn ? 'Mapped' : 'Validation only';
      const transform = row.querySelector('.transform');
      if (transform) transform.setAttribute('aria-label', 'Row ' + (index + 1) + ' script');
      row.querySelector('.remove').setAttribute('aria-label', 'Remove row ' + (index + 1));
      row.querySelector('.remove').title = 'Remove row ' + (index + 1);
      for (const [sideIndex, side] of [...row.querySelectorAll('.side')].entries()) {
        side.setAttribute('role', 'group');
        side.setAttribute('aria-label', 'Row ' + (index + 1) + (sideIndex ? ' destination' : ' input'));
        const type = side.querySelector('select');
        const format = side.querySelector('input[data-key$="_format"]');
        const inactive = !!sideIndex && !hasColumn;
        type.disabled = side.querySelector('[type=checkbox]').disabled = inactive;
        format.disabled = inactive || !formats.has(type.value);
        format.placeholder = formats.get(type.value) || '—';
      }
    }
    byId('counts').textContent =
      mapped + ' mapped · ' + (rows.childElementCount - mapped) + ' validation only';
  }
  byId('add-field').onclick = () => {
    const row = addRow();
    dirty = true;
    updateRows();
    fieldControl(row, 'source').focus();
  };
  editor.oninput = (event) => {
    dirty = true;
    if (event.target === input('engine')) updateDestination();
    if (rows.contains(event.target)) {
      if (event.target.dataset.mode) applyMode(event.target.closest('.mapping'));
      const key = event.target.dataset.key || '';
      if (key.endsWith('_type')) {
        const format = fieldControl(event.target.closest('.mapping'), key.replace('_type', '_format'));
        format.value = event.target.value === 'decimal' ? '' : formats.get(event.target.value) || '';
      }
      updateRows();
    }
    if (!byId('endpoint-errors').hidden) readEndpoint(false);
  };
  function readDestination(issue) {
    if (!value('database')) issue('database', 'Database', 'Enter a file path or database name.');
    if (!identifier.test(value('table')) || value('table').startsWith('_osom'))
      issue('table', 'Table', 'Use a SQL name up to 63 characters outside the _osom prefix.');
    const remote = value('engine') !== 'sqlite';
    if (remote) {
      if (!value('host')) issue('host', 'Server', 'Enter the server address.');
      if (!value('username')) issue('username', 'Username', 'Enter a database user.');
      if (!input('port').validity.valid) issue('port', 'Port', 'Use 0–65535 or leave blank.');
    }
    const databasePasswordVariable = value('password_env');
    if (remote && databasePasswordVariable && !identifier.test(databasePasswordVariable))
      issue('password_env', 'Database access', 'Enter a variable name, never the secret.');
    return {
      engine: value('engine'),
      host: value('host'),
      port: Number(value('port') || 0),
      database: input('database').value,
      table: value('table'),
      username: input('username').value,
      password_env: databasePasswordVariable,
      create_table: input('create_table').checked,
    };
  }
  function readEndpoint(focus = true) {
    const errors = [];
    const name = value('name');
    const issue = (key, label, reason) => errors.push([input(key), label, reason]);
    if (!identifier.test(name) || reserved.has(name))
      issue('name', 'Endpoint', 'Use a non-reserved name like invoices_1 (up to 63 characters).');
    else if (!selected && endpoints.some((entry) => entry.config.name === name))
      issue('name', 'Endpoint', 'This endpoint exists. Select it to edit or use another name.');
    const mapping = collectMappings([...rows.children].map(readMappingRow));
    for (const { index, key, message } of mapping.errors)
      errors.push([fieldControl(rows.children.item(index), key), 'Row ' + (index + 1), message]);
    const destination = readDestination(issue);
    const callerTokenVariable = value('token_env');
    if (callerTokenVariable && !identifier.test(callerTokenVariable))
      issue('token_env', 'Caller token', 'Enter a variable name, never the secret.');
    if (input('archive_raw').checked && !value('raw_database'))
      issue('raw_database', 'Archive', 'Enter a SQLite file path.');
    if (showErrors(editor, errors, focus)) return null;
    return {
      name,
      enabled: input('enabled').checked,
      input_format: value('input_format'),
      allow_extra_fields: input('allow_extra_fields').checked,
      token_env: callerTokenVariable,
      fields: mapping.fields,
      mappings: mapping.mappings,
      destination,
      provider: value('provider') || null,
      instructions: input('instructions').value,
      archive_raw: input('archive_raw').checked,
      raw_database: input('raw_database').value,
    };
  }
  editor.onsubmit = (event) => {
    event.preventDefault();
    const config = readEndpoint();
    if (!config) return;
    run(async () => {
      const path = 'endpoints/' + encodeURIComponent(config.name);
      const current = (await api('endpoints')).find((entry) => entry.config.name === config.name);
      if (current?.version !== selected?.version)
        throw new Error('This endpoint changed elsewhere. Reload to review it before saving.');
      const saved = await api(path, 'PUT', config);
      dirty = false;
      byId('find').value = '';
      if (!(await reload())) return;
      openEndpoint(endpoints.find((entry) => entry.config.name === config.name));
      notice('Saved /' + config.name + ' · Version ' + saved.version + ' applies to new requests.');
      window.scrollTo(0, 0);
    })();
  };

  // Fallback connections.
  function editProvider(provider) {
    if (!discard()) return;
    dirty = false;
    connection.reset();
    clearErrors(connection);
    connection.hidden = false;
    control(connection, 'name').readOnly = !!provider;
    fill(connection, provider || connectionDefaults('openai'));
    control(connection, provider ? 'model' : 'name').focus();
  }
  function renderProviders() {
    const list = byId('provider-list');
    list.replaceChildren();
    if (!providers.length)
      list.append(element('p', 'No connections. Direct mapping works without an LLM.', 'sheet'));
    for (const provider of providers) {
      const card = element('article', null, 'sheet');
      const actions = element('div', null, 'actions');
      actions.append(
        button('Edit', () => editProvider(provider)),
        button(
          'Delete',
          run(async () => {
            if (!discard() || !confirm('Delete connection ' + provider.name + '?')) return;
            await api('providers/' + encodeURIComponent(provider.name), 'DELETE');
            if (await reload()) {
              dirty = false;
              connection.hidden = true;
              notice('Connection deleted.');
            }
          }),
          'danger',
        ),
      );
      card.append(
        element('h2', provider.name),
        element('p', [provider.kind, provider.model, provider.base_url].join(' · ')),
        actions,
      );
      list.append(card);
    }
  }
  byId('new-provider').onclick = () => editProvider();
  byId('cancel-provider').onclick = () => {
    if (discard()) {
      connection.hidden = true;
      dirty = false;
      byId('new-provider').focus();
    }
  };
  connection.oninput = () => {
    dirty = true;
    clearErrors(connection);
  };
  control(connection, 'kind').onchange = (event) => {
    const settings = connectionDefaults(event.target.value);
    if (settings) fill(connection, settings);
  };
  connection.onsubmit = (event) => {
    event.preventDefault();
    const provider = Object.fromEntries(
      [...new FormData(connection)].map(([key, text]) => [key, text.trim()]),
    );
    const errors = [];
    const name = control(connection, 'name');
    if (!identifier.test(provider.name))
      errors.push([name, 'Name', 'Use a name like local_model (up to 63 characters).']);
    else if (!name.readOnly && providers.some((item) => item.name === provider.name))
      errors.push([name, 'Name', 'This connection exists. Choose Edit or enter another name.']);
    if (!provider.model) errors.push([control(connection, 'model'), 'Model', 'Enter a model name.']);
    const address = URL.canParse(provider.base_url) ? new URL(provider.base_url) : null;
    if (
      !address ||
      !['http:', 'https:'].includes(address.protocol) ||
      address.username ||
      address.password ||
      /[?#]/.test(provider.base_url)
    )
      errors.push([
        control(connection, 'base_url'),
        'URL',
        'Use HTTP(S) without credentials, query or fragment.',
      ]);
    const settings = connectionDefaults(provider.kind);
    if (!settings) errors.push([control(connection, 'kind'), 'Provider', 'Choose a supported provider.']);
    if ((provider.api_key_env || settings?.api_key_env) && !identifier.test(provider.api_key_env))
      errors.push([control(connection, 'api_key_env'), 'API key', 'Enter the environment variable name.']);
    if (showErrors(connection, errors)) return;
    run(async () => {
      await api('providers/' + encodeURIComponent(provider.name), 'PUT', provider);
      dirty = false;
      connection.hidden = true;
      if (await reload()) notice('Connection saved.');
    })();
  };

  // History and links back to the current endpoint.
  async function refreshHistory(name = byId('filter-name').value, background = false) {
    const session = sequence;
    const request = ++historyRequest;
    const result = await Promise.all([api('jobs'), api('events')]);
    if (request !== historyRequest) return;
    if (sequence !== session || byId('history').hidden) return;
    if (background && (pending || byId('job-list').contains(document.activeElement))) return;
    [jobs, events] = result;
    if (!background) {
      const names = new Set([
        name,
        ...endpoints.map((entry) => entry.config.name),
        ...jobs.map((job) => job.endpoint),
        ...events.map((event) => event.endpoint),
      ]);
      const filter = byId('filter-name');
      filter.replaceChildren(new Option('All endpoints', ''));
      for (const endpoint of [...names].filter(Boolean).sort())
        filter.add(new Option('/' + endpoint, endpoint));
      filter.value = name;
    }
    renderHistory();
  }
  function renderActivity(matches) {
    const activity = byId('event-list');
    activity.replaceChildren();
    const failures = new Map();
    for (const event of events) {
      if (event.action === 'failed' && !failures.has(event.job_id)) failures.set(event.job_id, event.detail);
      if (!matches(event)) continue;
      const item = element('div', null, 'event');
      item.append(
        element('time', event.created_at),
        element('strong', event.endpoint || 'System'),
        element('span', event.action.replaceAll('_', ' ')),
        element('span', event.detail),
      );
      activity.append(item);
    }
    if (!activity.childElementCount) activity.append(element('p', 'No activity for this selection.'));
    return failures;
  }
  function reviewMapping(endpoint, detail) {
    tab('endpoints');
    byId('find').value = '';
    openEndpoint(endpoint);
    const match = diagnosticField(detail, mappingRows(endpoint.config));
    const destination = match && fieldControl(rows.children.item(match.index), match.key);
    if (destination) focusControl(destination);
    else byId('mapping-heading').focus();
  }
  function failurePanel(job, detail) {
    const issue = element('div', null, 'problem');
    issue.append(element('strong', job.error || 'Request failed'));
    if (detail && detail !== job.error) issue.append(element('p', detail));
    const actions = element('div', null, 'actions');
    const endpoint = endpoints.find((entry) => entry.config.name === job.endpoint);
    if (endpoint && ['rejected', 'direct', 'llm'].includes(job.route)) {
      actions.append(button('Review mapping', () => reviewMapping(endpoint, detail)));
    }
    actions.append(
      button(
        'Retry original',
        run(async () => {
          await api('jobs/' + encodeURIComponent(job.id) + '/retry', 'POST');
          await refreshHistory();
          notice('Retry queued with the original settings.');
        }),
      ),
    );
    issue.append(actions);
    return issue;
  }
  function jobCard(job, detail) {
    const item = element('article', null, 'job sheet');
    const head = element('div', null, 'heading');
    head.append(element('h2', '/' + job.endpoint), element('strong', job.state, 'state ' + job.state));
    const meta = [
      job.created_at,
      job.route || 'Waiting for route',
      'Rows: ' + job.rows,
      'Attempts: ' + job.attempts,
    ];
    item.append(head, element('p', meta.join('  ·  ')), element('code', job.id));
    if (job.state === 'failed') item.append(failurePanel(job, detail));
    return item;
  }
  function renderHistory() {
    const name = byId('filter-name').value;
    const state = byId('filter-state').value;
    const matches = (job) => !name || job.endpoint === name;
    const visible = jobs.filter(
      (job) =>
        matches(job) &&
        (state === 'pending' ? !['failed', 'succeeded'].includes(job.state) : !state || job.state === state),
    );
    const list = byId('job-list');
    list.replaceChildren();
    byId('result-count').textContent = visible.length + ' of ' + jobs.length + ' requests';
    if (!visible.length)
      list.append(
        element(
          'p',
          jobs.length
            ? 'No requests match these filters.'
            : 'No requests yet. Send JSON or CSV to an enabled endpoint to see the result here.',
          'sheet',
        ),
      );
    const failures = renderActivity(matches);
    for (const job of visible) list.append(jobCard(job, failures.get(job.id)));
  }
  byId('filter-name').onchange = byId('filter-state').onchange = renderHistory;
  byId('refresh-history').onclick = run(() => refreshHistory());
  let historyRequest = 0;
  let polling = false;
  setInterval(async () => {
    if (!token || document.hidden || byId('history').hidden || pending || polling) return;
    polling = true;
    try {
      await refreshHistory(undefined, true);
    } catch {
      if (!byId('history').hidden) notice('History may be out of date. Refresh to reconnect.', true);
    } finally {
      polling = false;
    }
  }, 5000);
}
if (typeof module !== 'undefined')
  module.exports = { mappingRows, collectMappings, connectionDefaults, diagnosticField };
else startConsole();
