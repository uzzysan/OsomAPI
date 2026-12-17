'use strict';

// Mapping contract shared with the Node regression tests.
const identifier = /^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/;
const reserved = new Set(['admin', 'api', 'healthz', 'readyz', 'assets', 'favicon', 'metrics']);
const formats = new Map([
  ['date', '%Y-%m-%d'],
  ['datetime', '%Y-%m-%d %H:%M:%S'],
  ['decimal', '0–18']
]);
const types = new Set(['string', 'integer', 'decimal', 'boolean', 'date', 'datetime', 'json']);
const providerDefaults = new Map([
  ['openai', ['https://api.openai.com/v1', 'OPENAI_API_KEY']],
  ['anthropic', ['https://api.anthropic.com/v1', 'ANTHROPIC_API_KEY']],
  ['gemini', ['https://generativelanguage.googleapis.com/v1beta', 'GEMINI_API_KEY']],
  ['ollama', ['http://127.0.0.1:11434', '']],
  ['openai_compatible', ['http://127.0.0.1:1234/v1', '']]
]);

// Polish interface text, keyed by the English text it replaces. English is
// the source everywhere else; `t` returns a key unchanged when no entry exists.
const polish = dictionary();
function t(text) {
  return language === 'pl' && polish[text] ? polish[text] : text;
}
/** @param {string} text @param {...unknown} values */
function compose(text, ...values) {
  return t(text).replace(/\{(\d+)\}/g, (_, index) => String(values[index]));
}
const WORKING = 'Working…';

// A failed job carries a safe report; the server message is one of a fixed set.
const failureLabels = {
  content_type_mismatch: 'Wrong Content-Type',
  invalid_json: 'Invalid JSON',
  invalid_csv: 'Invalid CSV',
  duplicate_csv_header: 'Repeated CSV header',
  invalid_shape: 'Unexpected request shape',
  record_count: 'Wrong number of records',
  unexpected_fields: 'Unknown fields',
  field_invalid: 'Invalid field value',
  column_invalid: 'Invalid column value',
  script_failed: 'Transform script failed',
  llm_unavailable: 'Language model unreachable',
  llm_invalid_output: 'Language model returned unusable data',
  destination_unavailable: 'Database unreachable',
  archive_failed: 'Archive failed',
  internal_error: 'Processing error',
};
const failureReasons = {
  missing_required: 'A required value is missing',
  invalid_value: 'The value does not match the configured type and format',
};
function setLanguage(value) {
  language = value === 'pl' ? 'pl' : 'en';
}

/** @param {{code?: string, side?: string, field?: string, row?: number, reason?: string, names?: string[]}} failure */
function failureFacts(failure) {
  const facts = [];
  if (failure.field)
    facts.push((failure.side === 'column' ? t('Column') : t('Field')) + ': ' + failure.field);
  if (failure.row) facts.push(t('Row') + ': ' + failure.row);
  if (failureReasons[failure.reason])
    facts.push(t('Reason') + ': ' + t(failureReasons[failure.reason]));
  if (failure.names?.length) facts.push(t('Unknown fields') + ': ' + failure.names.join(', '));
  return facts;
}

// Settings are kept on this device only.
function stored(name, fallback) {
  try {
    return localStorage.getItem(name) ?? fallback;
  } catch {
    return fallback;
  }
}
function store(name, value) {
  try {
    localStorage.setItem(name, value);
  } catch {}
}
let language = stored('osom-language', 'en') === 'pl' ? 'pl' : 'en';

// Every static label in the served page is translated in place; dynamic text
// is rendered again through `t` whenever the language changes.
function translatePage() {
  const english = new Map(Object.entries(polish).map(([en, pl]) => [pl, en]));
  const convert = (text) => {
    const key = text.trim();
    if (!key) return text;
    const replacement = language === 'pl' ? polish[key] : english.get(key);
    return replacement ? text.replace(key, replacement) : text;
  };
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.parentElement?.closest('script, style, .script-layer')) continue;
    node.textContent = convert(node.textContent);
  }
  for (const node of document.querySelectorAll('[placeholder], [aria-label], [title]')) {
    for (const attribute of ['placeholder', 'aria-label', 'title'])
      if (node.hasAttribute(attribute)) node.setAttribute(attribute, convert(node.getAttribute(attribute)));
  }
  document.documentElement.lang = language;
}

// Auto follows the system until the user picks a scheme.
function applyTheme(value = stored('osom-theme', 'auto')) {
  const theme = value === 'light' || value === 'dark' ? value : 'auto';
  document.documentElement.dataset.theme = theme;
  byId('theme').value = theme;
  byId('theme-icon').textContent = { auto: '◐', light: '☀', dark: '☾' }[theme];
}

function labelPreferences() {
  const button = byId('language');
  button.textContent = language === 'pl' ? 'EN' : 'PL';
  button.title = language === 'pl' ? 'EN: Przełącz na angielski' : 'PL: Switch to Polish';
  button.setAttribute('aria-label', button.title);
  const theme = byId('theme');
  theme.title = `${t('Theme')}: ${theme.selectedOptions[0].textContent}`;
}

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
  if (!types.has(type)) return t('Select a supported type.');
  if (type === 'decimal' && format && (!/^\+?\d+$/.test(format) || Number(format) > 18))
    return t('Use 0–18 decimal places or leave blank.');
  if ((type === 'date' || type === 'datetime') && !format.includes('%'))
    return compose('Supply a complete format such as {0}.', formats.get(type));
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

/**
 * @param {MappingRow[]} rows
 * @param {{pythonTransforms?: boolean}} [options] Servers without Python refuse scripts.
 */
function collectMappings(rows, { pythonTransforms = true } = {}) {
  const sources = new Map();
  const columns = new Set();
  const mappings = [];
  const errors = [];
  for (const [index, { field, target, script }] of rows.entries()) {
    const fail = (key, message) => errors.push({ index, key, message });
    if (!field.name.trim() || new TextEncoder().encode(field.name).length > 128)
      fail('source', t('Enter a source name of 1–128 bytes.'));
    const inputProblem = formatProblem(field);
    if (inputProblem) fail(types.has(field.data_type) ? 'input_format' : 'input_type', inputProblem);
    const prior = sources.get(field.name);
    if (prior && !sameDefinition(prior, field))
      fail('source', t('Match the type, format and requirement of the earlier source.'));
    if (!prior) sources.set(field.name, fieldSpec(field));
    if (sources.size > 128) fail('source', t('Use up to 128 distinct sources.'));
    const source = scriptText(script);
    if (!target?.name?.trim()) {
      if (source) fail('column', t('Enter a column for this script, or clear the script.'));
      continue;
    }
    if (!identifier.test(target.name))
      fail('column', t('Use a SQL name like invoice_id (up to 63 characters).'));
    else if (columns.has(target.name)) fail('column', t('This column already has a source.'));
    columns.add(target.name);
    const outputProblem = formatProblem(target);
    if (outputProblem) fail(types.has(target.data_type) ? 'output_format' : 'output_type', outputProblem);
    const mapping = { source: field.name, ...fieldSpec(target) };
    if (source) {
      if (!pythonTransforms)
        fail('script', t('Python scripts are not run on this server. Clear the script to save.'));
      else if (new TextEncoder().encode(source).length > 16384)
        fail('script', t('Keep the script within 16 KB.'));
      else if (!hasTransform(source))
        fail('script', t('Define transform(value) and return the new cell value.'));
      else mapping.script = source;
    }
    mappings.push(mapping);
    if (mappings.length > 128) fail('column', t('Use up to 128 output columns.'));
  }
  if (!mappings.length)
    errors.push({ index: 0, key: 'column', message: t('Map at least one field to a column.') });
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
  byId('notice').dataset.message = message === WORKING ? 'working' : '';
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
  summary.append(element('strong', t('Check the following before saving')));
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
  name.placeholder = prefix === 'input' ? 'e.g. invoiceId' : t('Validation only');
  add(title, key, name);
  const type = element('select');
  for (const option of types) type.add(new Option(option, option));
  type.value = definition.data_type ?? 'string';
  add(t('Type'), prefix + '_type', type);
  const format = element('input');
  format.value = definition.format ?? '';
  add(t('Format'), prefix + '_format', format);
  const required = element('input');
  required.type = 'checkbox';
  required.checked = definition.required ?? true;
  add(t('Required'), prefix + '_required', required);
  return side;
}
const PYTHON_KEYWORDS = new Set(
  'and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield'.split(
    ' ',
  ),
);
const PYTHON_BUILTINS = new Set(
  'abs bool bytes dict float int isinstance len list max min print range repr round set str sum tuple type'.split(
    ' ',
  ),
);

/**
 * Splits Python source into tokens. Each token is `[kind, text]`, and the texts
 * joined in order give back the source exactly, so nothing is ever parsed as
 * markup. An unterminated string lasts to the end of the source.
 * @param {string} source
 * @returns {[string, string][]}
 */
function pythonTokens(source) {
  const tokens = [];
  let rest = source;
  while (rest) {
    const token = nextToken(rest);
    tokens.push([token[0], rest.slice(0, token[1])]);
    rest = rest.slice(token[1]);
  }
  return tokens;
}

/** @param {string} rest @returns {[string, number]} */
function nextToken(rest) {
  const lead = rest.match(/^[ \t\r\n]+/);
  if (lead) return ['text', lead[0].length];
  if (rest[0] === '#') {
    const end = rest.indexOf('\n');
    return ['comment', end < 0 ? rest.length : end];
  }
  const string = rest.match(/^([bBfFrRuU]{0,3})('''|"""|'|")/);
  if (string) {
    const opener = string[2];
    let end = rest.length;
    for (let at = string[0].length; at < rest.length; at += 1) {
      if (rest[at] !== opener[0]) continue;
      const escaped = rest.slice(0, at).match(/\\+$/);
      if (escaped && escaped[0].length % 2) continue;
      if (opener.length === 3 && !rest.startsWith(opener, at)) continue;
      end = at + opener.length;
      break;
    }
    return ['string', end];
  }
  const decorator = rest.match(/^@[A-Za-z_][\w.]*/);
  if (decorator) return ['decorator', decorator[0].length];
  const number = rest.match(/^(?:0[bBoOxX][0-9a-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?[jJ]?)/);
  if (number) return ['number', number[0].length];
  const word = rest.match(/^[A-Za-z_]\w*/);
  if (word) {
    if (PYTHON_KEYWORDS.has(word[0])) return ['keyword', word[0].length];
    if (PYTHON_BUILTINS.has(word[0])) return ['builtin', word[0].length];
    return ['name', word[0].length];
  }
  return ['text', 1];
}

function createTransform(script, pythonAvailable) {
  const box = element('div', null, 'transform');
  box.setAttribute('role', 'group');
  box.setAttribute('aria-label', t('Transform script (optional)'));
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
  modes.append(mode('file', t('File')), mode('editor', t('Editor')));
  const filePane = element('div', null, 'script-pane');
  filePane.dataset.pane = 'file';
  filePane.hidden = true;
  const file = element('input');
  file.type = 'file';
  file.accept = '.py,text/x-python';
  file.dataset.key = 'script-file';
  const fileLabel = element('label', t('Python file (.py)'));
  fileLabel.append(file);
  filePane.append(fileLabel);
  const editorPane = element('div', null, 'script-pane');
  editorPane.dataset.pane = 'editor';
  const hint = element('div', null, 'script-hint');
  hint.id = modeName + '-hint';
  if (pythonAvailable) {
    hint.append(
      element('p', t('value is the current value of the input cell. The returned value replaces the output column value.')),
      element(
        'p',
        t('Integers stay integers, booleans stay booleans, and amounts, dates and plain text stay text. An empty field that is not required is null. Type json passes the value as received. Do not print the result.'),
      ),
      element('pre', 'def transform(value):\n    return value', 'script-example'),
      element(
        'p',
        t('Limits per job: the script is at most 16,384 bytes, the interpreter has 15 seconds to start, each cell gets 2 seconds and its result may be at most 65,536 bytes.'),
      ),
    );
  } else {
    hint.append(
      element(
        'p',
        t('Python scripts are not run on this server. Clear the script to save; the value is copied unchanged.'),
        'script-unavailable',
      ),
    );
  }
  const area = element('textarea');
  area.className = 'script-editor';
  area.dataset.key = 'script';
  area.spellcheck = false;
  area.value = script || '';
  area.rows = 8;
  area.setAttribute('wrap', 'off');
  area.setAttribute('aria-label', t('Transform script (optional)'));
  area.setAttribute('aria-describedby', hint.id);
  const code = element('pre', null, 'script-code');
  code.setAttribute('aria-hidden', 'true');
  const layer = element('div', null, 'script-layer');
  layer.append(code, area);
  function paint() {
    const line = element('code');
    for (const [kind, text] of pythonTokens(area.value)) {
      line.append(kind === 'text' ? text : element('span', text, 'tok-' + kind));
    }
    line.append('\n');
    code.replaceChildren(line);
    code.scrollTop = area.scrollTop;
    code.scrollLeft = area.scrollLeft;
  }
  area.addEventListener('input', paint);
  area.addEventListener('scroll', () => {
    code.scrollTop = area.scrollTop;
    code.scrollLeft = area.scrollLeft;
  });
  paint();
  editorPane.append(hint, layer);
  box.append(element('span', t('Transform script (optional)'), 'script-title'), modes, filePane, editorPane);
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
  let pythonTransforms = false;

  // Language and theme are device settings; they never touch stored data.
  labelPreferences();
  byId('language').onclick = () => {
    language = language === 'pl' ? 'en' : 'pl';
    store('osom-language', language);
    translatePage();
    labelPreferences();
    renderEndpoints();
    updateRows();
    renderProviders();
    if (!byId('history').hidden) renderHistory();
  };
  byId('theme').onchange = (event) => {
    applyTheme(event.target.value);
    store('osom-theme', event.target.value);
    labelPreferences();
  };

  async function api(path, method = 'GET', body) {
    const response = await fetch('/api/' + path, {
      method,
      redirect: 'error',
      signal: AbortSignal.timeout(20000),
      headers: { Authorization: 'Bearer ' + token, ...(body ? { 'Content-Type': 'application/json' } : {}) },
      body: JSON.stringify(body),
    });
    if (response.status === 401) throw new Error(t('Access denied. Check the admin token.'));
    if (!response.ok) {
      const problem = await response.json().catch(() => null);
      throw new Error(problem?.error || compose('Request failed (HTTP {0}).', response.status));
    }
    return [204, 202].includes(response.status) ? null : response.json();
  }
  function run(action) {
    return async (event) => {
      event?.preventDefault();
      if (pending) return;
      pending = true;
      const session = sequence;
      notice(t('Working…'));
      const container = token ? byId('console') : byId('login');
      container.inert = true;
      byId('menu').inert = true;
      try {
        await action();
        if (byId('notice').dataset.message === 'working') notice();
      } catch (error) {
        if (session === sequence) notice(error.message, true);
      } finally {
        container.inert = byId('menu').inert = pending = false;
      }
    };
  }
  function discard() {
    return !dirty || confirm(t('Discard unsaved changes?'));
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
    // Python is assumed absent until the server says otherwise.
    const result = await Promise.all([api('endpoints'), api('providers'), api('capabilities')]);
    if (session !== sequence) return false;
    [endpoints, providers] = result;
    pythonTransforms = result[2]?.python_transforms === true;
    input('provider').replaceChildren(new Option(t('None · reject unmatched input'), ''));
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
      list.append(element('p', endpoints.length ? t('No names match this search.') : t('No endpoints yet.')));
  }
  byId('find').oninput = renderEndpoints;
  function updateDestination() {
    const local = value('engine') === 'sqlite';
    for (const node of document.querySelectorAll('.remote')) node.hidden = local;
    byId('db-label').textContent = local ? t('SQLite file') : t('Database');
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
        element('h1', t('Connect your first data source')),
        element(
          'p',
          t('Choose JSON or CSV, map the incoming fields and select a database. No model connection is required.'),
        ),
        button(t('＋ Add endpoint'), () => openEndpoint(null, true), 'primary'),
      );
      return;
    }
    const config = entry?.config;
    byId('options').open = !!(config?.provider || config?.archive_raw);
    input('name').readOnly = !!entry;
    byId('delete-endpoint').hidden = byId('show-jobs').hidden = !entry;
    byId('version').textContent = entry ? compose('Endpoint  /  Version {0}', entry.version) : t('Create endpoint');
    byId('endpoint-heading').textContent = entry ? 'POST /' + config.name : t('New endpoint');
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
    if (!confirm(compose('Delete /{0} and discard edits? Accepted jobs keep their settings.', name))) return;
    await api('endpoints/' + encodeURIComponent(name), 'DELETE');
    if (await reload()) {
      openEndpoint(endpoints[0]);
      notice(compose('Deleted /{0}.', name));
    }
  });

  function addRow(field = {}, target = {}, script = '') {
    const row = element('div', null, 'mapping');
    row.append(
      createSide('input', 'source', t('Source field'), field),
      createTransform(script, pythonTransforms),
      createSide('output', 'column', t('Column'), target || {}),
    );
    const file = row.querySelector('[data-key="script-file"]');
    file.addEventListener('change', () => {
      const chosen = file.files && file.files[0];
      if (!chosen) return;
      const label = compose('Row {0}', [...rows.children].indexOf(row) + 1);
      if (!chosen.name.toLowerCase().endsWith('.py')) {
        showErrors(editor, [[file, label, t('Choose a .py file.')]], true);
        return;
      }
      if (chosen.size > 16384) {
        showErrors(editor, [[file, label, t('Keep the script within 16 KB.')]], true);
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
      row.querySelector('.mapping-state').textContent = hasColumn ? t('Mapped') : t('Validation only');
      const transform = row.querySelector('.transform');
      if (transform) transform.setAttribute('aria-label', compose('Row {0} script', index + 1));
      row.querySelector('.remove').setAttribute('aria-label', compose('Remove row {0}', index + 1));
      row.querySelector('.remove').title = compose('Remove row {0}', index + 1);
      for (const [sideIndex, side] of [...row.querySelectorAll('.side')].entries()) {
        side.setAttribute('role', 'group');
        side.setAttribute('aria-label', compose('Row {0}', index + 1) + (sideIndex ? t(' destination') : t(' input')));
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
    if (!value('database')) issue('database', t('Database'), t('Enter a file path or database name.'));
    if (!identifier.test(value('table')) || value('table').startsWith('_osom'))
      issue('table', t('Table'), t('Use a SQL name up to 63 characters outside the _osom prefix.'));
    const remote = value('engine') !== 'sqlite';
    if (remote) {
      if (!value('host')) issue('host', t('Server'), t('Enter the server address.'));
      if (!value('username')) issue('username', t('Username'), t('Enter a database user.'));
      if (!input('port').validity.valid) issue('port', t('Port'), t('Use 0–65535 or leave blank.'));
    }
    const databasePasswordVariable = value('password_env');
    if (remote && databasePasswordVariable && !identifier.test(databasePasswordVariable))
      issue('password_env', t('Database access'), t('Enter a variable name, never the secret.'));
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
      issue('name', t('Endpoint'), t('Use a non-reserved name like invoices_1 (up to 63 characters).'));
    else if (!selected && endpoints.some((entry) => entry.config.name === name))
      issue('name', t('Endpoint'), t('This endpoint exists. Select it to edit or use another name.'));
    const mapping = collectMappings([...rows.children].map(readMappingRow), { pythonTransforms });
    for (const { index, key, message } of mapping.errors)
      errors.push([fieldControl(rows.children.item(index), key), compose('Row {0}', index + 1), message]);
    const destination = readDestination(issue);
    const callerTokenVariable = value('token_env');
    if (callerTokenVariable && !identifier.test(callerTokenVariable))
      issue('token_env', t('Caller token'), t('Enter a variable name, never the secret.'));
    if (input('archive_raw').checked && !value('raw_database'))
      issue('raw_database', t('Archive'), t('Enter a SQLite file path.'));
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
        throw new Error(t('This endpoint changed elsewhere. Reload to review it before saving.'));
      const saved = await api(path, 'PUT', config);
      dirty = false;
      byId('find').value = '';
      if (!(await reload())) return;
      openEndpoint(endpoints.find((entry) => entry.config.name === config.name));
      notice(compose('Saved /{0} · Version {1} applies to new requests.', config.name, saved.version));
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
      list.append(element('p', t('No connections. Direct mapping works without an LLM.'), 'sheet'));
    for (const provider of providers) {
      const card = element('article', null, 'sheet');
      const actions = element('div', null, 'actions');
      actions.append(
        button(t('Edit'), () => editProvider(provider)),
        button(
          t('Delete'),
          run(async () => {
            if (!discard() || !confirm(compose('Delete connection {0}?', provider.name))) return;
            await api('providers/' + encodeURIComponent(provider.name), 'DELETE');
            if (await reload()) {
              dirty = false;
              connection.hidden = true;
              notice(t('Connection deleted.'));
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
      errors.push([name, t('Name'), t('Use a name like local_model (up to 63 characters).')]);
    else if (!name.readOnly && providers.some((item) => item.name === provider.name))
      errors.push([name, t('Name'), t('This connection exists. Choose Edit or enter another name.')]);
    if (!provider.model) errors.push([control(connection, 'model'), t('Model'), t('Enter a model name.')]);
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
        t('Use HTTP(S) without credentials, query or fragment.'),
      ]);
    const settings = connectionDefaults(provider.kind);
    if (!settings) errors.push([control(connection, 'kind'), t('Provider'), t('Choose a supported provider.')]);
    if ((provider.api_key_env || settings?.api_key_env) && !identifier.test(provider.api_key_env))
      errors.push([control(connection, 'api_key_env'), t('API key'), t('Enter the environment variable name.')]);
    if (showErrors(connection, errors)) return;
    run(async () => {
      await api('providers/' + encodeURIComponent(provider.name), 'PUT', provider);
      dirty = false;
      connection.hidden = true;
      if (await reload()) notice(t('Connection saved.'));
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
      filter.replaceChildren(new Option(t('All endpoints'), ''));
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
        element('strong', event.endpoint || t('System')),
        element('span', event.action.replaceAll('_', ' ')),
        element('span', event.detail),
      );
      activity.append(item);
    }
    if (!activity.childElementCount) activity.append(element('p', t('No activity for this selection.')));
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
    issue.append(element('strong', job.error || t('Request failed')));
    const failure = job.failure;
    if (failure?.code) {
      const heading = element('p');
      heading.append(
        element(
          'span',
          t(failureLabels[failure.code] ?? failureLabels.internal_error),
          'failure-code',
        ),
        ' ' + t(failure.message ?? ''),
      );
      issue.append(heading);
      const facts = failureFacts(failure);
      if (facts.length) issue.append(element('p', facts.join('  ·  '), 'failure-facts'));
      issue.append(
        element(
          'p',
          t(
            failure.retryable
              ? 'Waiting or resubmitting the same request can succeed.'
              : 'Correct the request before sending it again.',
          ),
          'failure-hint',
        ),
      );
    }
    if (detail && detail !== job.error) issue.append(element('p', detail));
    const actions = element('div', null, 'actions');
    const endpoint = endpoints.find((entry) => entry.config.name === job.endpoint);
    if (endpoint && ['rejected', 'direct', 'llm'].includes(job.route)) {
      actions.append(button(t('Review mapping'), () => reviewMapping(endpoint, detail)));
    }
    actions.append(
      button(
        t('Retry original'),
        run(async () => {
          await api('jobs/' + encodeURIComponent(job.id) + '/retry', 'POST');
          await refreshHistory();
          notice(t('Retry queued with the original settings.'));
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
      job.route || t('Waiting for route'),
      t('Rows: ') + job.rows,
      t('Attempts: ') + job.attempts,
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
            ? t('No requests match these filters.')
            : t('No requests yet. Send JSON or CSV to an enabled endpoint to see the result here.'),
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
      if (!byId('history').hidden) notice(t('History may be out of date. Refresh to reconnect.'), true);
    } finally {
      polling = false;
    }
  }, 5000);
}
function dictionary() {
  return {
    'Select a supported type.': 'Wybierz obsługiwany typ.',
    'Use 0–18 decimal places or leave blank.': 'Użyj 0–18 miejsc po przecinku lub zostaw puste.',
    'Supply a complete format such as {0}.': 'Podaj pełny format, na przykład {0}.',
    'Enter a source name of 1–128 bytes.': 'Podaj nazwę źródła o długości 1–128 bajtów.',
    'Match the type, format and requirement of the earlier source.':
      'Dopasuj typ, format i wymagalność wcześniejszego źródła.',
    'Use up to 128 distinct sources.': 'Użyj maksymalnie 128 różnych źródeł.',
    'Enter a column for this script, or clear the script.': 'Podaj kolumnę dla tego skryptu lub wyczyść skrypt.',
    'Use a SQL name like invoice_id (up to 63 characters).':
      'Użyj nazwy SQL, np. invoice_id (do 63 znaków).',
    'This column already has a source.': 'Ta kolumna ma już źródło.',
    'Python scripts are not run on this server. Clear the script to save.':
      'Ten serwer nie uruchamia skryptów Pythona. Wyczyść skrypt, aby zapisać.',
    'Keep the script within 16 KB.': 'Skrypt może mieć maksymalnie 16 KB.',
    'Define transform(value) and return the new cell value.':
      'Zdefiniuj transform(value) i zwróć nową wartość komórki.',
    'Use up to 128 output columns.': 'Użyj maksymalnie 128 kolumn wyjściowych.',
    'Map at least one field to a column.': 'Zmapuj co najmniej jedno pole do kolumny.',
    'Check the following before saving': 'Popraw przed zapisaniem',
    'Transform script (optional)': 'Skrypt transformacji (opcjonalny)',
    'Python file (.py)': 'Plik Pythona (.py)',
    'value is the current value of the input cell. The returned value replaces the output column value.':
      'value to bieżąca wartość komórki wejściowej. Zwrócona wartość zastępuje wartość kolumny wyjściowej.',
    'Integers stay integers, booleans stay booleans, and amounts, dates and plain text stay text. An empty field that is not required is null. Type json passes the value as received. Do not print the result.':
      'Liczby całkowite zostają liczbami całkowitymi, prawda i fałsz zostają prawdą i fałszem, a kwoty, daty i zwykły tekst zostają tekstem. Puste pole niewymagane to null. Typ json przekazuje wartość bez zmian. Nie wypisuj wyniku.',
    'Limits per job: the script is at most 16,384 bytes, the interpreter has 15 seconds to start, each cell gets 2 seconds and its result may be at most 65,536 bytes.':
      'Limity na zadanie: skrypt do 16 384 bajtów, interpreter ma 15 sekund na start, każda komórka ma 2 sekundy, a jej wynik może mieć do 65 536 bajtów.',
    'Python scripts are not run on this server. Clear the script to save; the value is copied unchanged.':
      'Ten serwer nie uruchamia skryptów Pythona. Wyczyść skrypt, aby zapisać; wartość jest kopiowana bez zmian.',
    'Access denied. Check the admin token.': 'Brak dostępu. Sprawdź token administratora.',
    'Request failed (HTTP {0}).': 'Żądanie nie powiodło się (HTTP {0}).',
    'Working…': 'Pracuję…',
    'Discard unsaved changes?': 'Odrzucić niezapisane zmiany?',
    'None · reject unmatched input': 'Brak · odrzuć niedopasowane dane',
    'No names match this search.': 'Żadna nazwa nie pasuje do tego wyszukiwania.',
    'No endpoints yet.': 'Brak endpointów.',
    'Connect your first data source': 'Połącz pierwsze źródło danych',
    'Choose JSON or CSV, map the incoming fields and select a database. No model connection is required.':
      'Wybierz JSON lub CSV, zmapuj pola przychodzące i wskaż bazę danych. Połączenie z modelem nie jest wymagane.',
    'Endpoint  /  Version {0}': 'Endpoint  /  Wersja {0}',
    'Create endpoint': 'Nowy endpoint',
    'New endpoint': 'Nowy endpoint',
    'Delete /{0} and discard edits? Accepted jobs keep their settings.':
      'Usunąć /{0} i odrzucić zmiany? Przyjęte zadania zachowują swoje ustawienia.',
    'Deleted /{0}.': 'Usunięto /{0}.',
    'Row {0}': 'Wiersz {0}',
    'Row {0} script': 'Skrypt wiersza {0}',
    'Remove row {0}': 'Usuń wiersz {0}',
    ' destination': ' docelowa',
    ' input': ' wejściowa',
    'Choose a .py file.': 'Wybierz plik .py.',
    'Mapped': 'Zmapowano',
    'Validation only': 'Tylko walidacja',
    'SQLite file': 'Plik SQLite',
    'Enter a file path or database name.': 'Podaj ścieżkę pliku lub nazwę bazy danych.',
    'Use a SQL name up to 63 characters outside the _osom prefix.':
      'Użyj nazwy SQL do 63 znaków bez prefiksu _osom.',
    'Enter the server address.': 'Podaj adres serwera.',
    'Enter a database user.': 'Podaj użytkownika bazy danych.',
    'Use 0–65535 or leave blank.': 'Użyj 0–65535 lub zostaw puste.',
    'Enter a variable name, never the secret.': 'Podaj nazwę zmiennej, nigdy samego sekretu.',
    'Use a non-reserved name like invoices_1 (up to 63 characters).':
      'Użyj niezastrzeżonej nazwy, np. invoices_1 (do 63 znaków).',
    'This endpoint exists. Select it to edit or use another name.':
      'Taki endpoint istnieje. Wybierz go, aby edytować, lub użyj innej nazwy.',
    'Enter a SQLite file path.': 'Podaj ścieżkę pliku SQLite.',
    'This endpoint changed elsewhere. Reload to review it before saving.':
      'Ten endpoint zmieniono w innym miejscu. Wczytaj go ponownie przed zapisaniem.',
    'Saved /{0} · Version {1} applies to new requests.':
      'Zapisano /{0} · Wersja {1} obowiązuje dla nowych żądań.',
    'No connections. Direct mapping works without an LLM.':
      'Brak połączeń. Mapowanie bezpośrednie działa bez modelu językowego.',
    'Delete connection {0}?': 'Usunąć połączenie {0}?',
    'Connection deleted.': 'Usunięto połączenie.',
    'Use a name like local_model (up to 63 characters).': 'Użyj nazwy, np. local_model (do 63 znaków).',
    'This connection exists. Choose Edit or enter another name.':
      'Takie połączenie istnieje. Wybierz Edycja lub podaj inną nazwę.',
    'Enter a model name.': 'Podaj nazwę modelu.',
    'Use HTTP(S) without credentials, query or fragment.':
      'Użyj HTTP(S) bez danych logowania, zapytania i fragmentu.',
    'Choose a supported provider.': 'Wybierz obsługiwanego dostawcę.',
    'Enter the environment variable name.': 'Podaj nazwę zmiennej środowiskowej.',
    'Connection saved.': 'Zapisano połączenie.',
    'All endpoints': 'Wszystkie endpointy',
    'No activity for this selection.': 'Brak aktywności dla tego zaznaczenia.',
    'Request failed': 'Żądanie nie powiodło się',
    'Review mapping': 'Pokaż mapowanie',
    'Retry original': 'Powtórz oryginalne',
    'Retry queued with the original settings.': 'Zaplanowano ponowienie z oryginalnymi ustawieniami.',
    'Waiting for route': 'Oczekiwanie na trasę',
    'Rows: ': 'Wiersze: ',
    'Attempts: ': 'Próby: ',
    'No requests match these filters.': 'Żądania nie pasują do tych filtrów.',
    'No requests yet. Send JSON or CSV to an enabled endpoint to see the result here.':
      'Brak żądań. Wyślij JSON lub CSV do włączonego endpointu, aby zobaczyć tu wynik.',
    'History may be out of date. Refresh to reconnect.':
      'Historia może być nieaktualna. Odśwież, aby połączyć ponownie.',
    // Field and button labels.
    Type: 'Typ',
    Format: 'Format',
    Required: 'Wymagane',
    'Source field': 'Pole źródłowe',
    Column: 'Kolumna',
    Database: 'Baza danych',
    Server: 'Serwer',
    Username: 'Użytkownik',
    Port: 'Port',
    Endpoint: 'Endpoint',
    Table: 'Tabela',
    Archive: 'Archiwum',
    Name: 'Nazwa',
    Model: 'Model',
    Provider: 'Dostawca',
    'API key': 'Klucz API',
    Edit: 'Edycja',
    Delete: 'Usuń',
    System: 'System',
    'Database access': 'Dostęp do bazy',
    'Caller token': 'Token wywołującego',
    File: 'Plik',
    Editor: 'Edytor',
    Field: 'Pole',
    Row: 'Rekord',
    Reason: 'Powód',
    'Unknown fields': 'Nieznane pola',
    'A required value is missing': 'Brakuje wymaganej wartości',
    'The value does not match the configured type and format':
      'Wartość nie pasuje do skonfigurowanego typu i formatu',
    'Waiting or resubmitting the same request can succeed.':
      'Oczekiwanie lub ponowne wysłanie tego samego żądania może się powieść.',
    'Correct the request before sending it again.': 'Popraw żądanie przed ponownym wysłaniem.',
    // Failure labels.
    'Wrong Content-Type': 'Nieprawidłowy Content-Type',
    'Invalid JSON': 'Nieprawidłowy JSON',
    'Invalid CSV': 'Nieprawidłowy CSV',
    'Repeated CSV header': 'Powtórzony nagłówek CSV',
    'Unexpected request shape': 'Nieoczekiwany kształt żądania',
    'Wrong number of records': 'Nieprawidłowa liczba rekordów',
    'Invalid field value': 'Nieprawidłowa wartość pola',
    'Invalid column value': 'Nieprawidłowa wartość kolumny',
    'Transform script failed': 'Skrypt transformacji nie powiódł się',
    'Language model unreachable': 'Model językowy niedostępny',
    'Language model returned unusable data': 'Model językowy zwrócił nieprawidłowe dane',
    'Database unreachable': 'Baza danych niedostępna',
    'Archive failed': 'Archiwizacja nie powiodła się',
    'Processing error': 'Błąd przetwarzania',
    // Server messages.
    'The Content-Type header does not match the endpoint input format.':
      'Nagłówek Content-Type nie pasuje do formatu wejściowego endpointu.',
    'The request body is not valid JSON.': 'Treść żądania nie jest poprawnym JSON-em.',
    'The request body is not valid CSV.': 'Treść żądania nie jest poprawnym CSV.',
    'The CSV header row repeats a column name.': 'Wiersz nagłówka CSV powtarza nazwę kolumny.',
    'Send one object or an array of objects; every record must be an object.':
      'Wyślij jeden obiekt lub tablicę obiektów; każdy rekord musi być obiektem.',
    'Send between 1 and 10,000 records.': 'Wyślij od 1 do 10 000 rekordów.',
    'The request has fields the endpoint does not define. Remove them or allow extra fields.':
      'Żądanie zawiera pola, których endpoint nie definiuje. Usuń je lub zezwól na dodatkowe pola.',
    'An inbound value does not satisfy the configured field.':
      'Wartość wejściowa nie spełnia warunków skonfigurowanego pola.',
    'A mapped value does not satisfy the configured destination column.':
      'Zmapowana wartość nie spełnia warunków docelowej kolumny.',
    'The configured transform script failed, so the row was not written.':
      'Skonfigurowany skrypt transformacji nie powiódł się, więc wiersz nie został zapisany.',
    'The configured language model could not be reached.': 'Nie można połączyć się ze skonfigurowanym modelem językowym.',
    'The language model did not return data that matches the destination columns.':
      'Model językowy nie zwrócił danych pasujących do kolumn docelowych.',
    'The destination database could not be written. Mapped rows are kept for a retry.':
      'Nie udało się zapisać do bazy docelowej. Zmapowane wiersze czekają na ponowienie.',
    'The original request could not be archived. The input is kept for a retry.':
      'Nie udało się zarchiwizować oryginalnego żądania. Dane wejściowe czekają na ponowienie.',
    'The request could not be processed. Contact the operator.':
      'Nie udało się przetworzyć żądania. Skontaktuj się z operatorem.',
    // Static page text.
    Console: 'Konsola',
    Endpoints: 'Endpointy',
    'Attempt history': 'Historia prób',
    'LLM connections': 'Połączenia z modelami',
    'Lock console': 'Zablokuj konsolę',
    'Switch to Polish': 'Przełącz na polski',
    Language: 'Język',
    Theme: 'Motyw',
    Auto: 'Automatyczny',
    Light: 'Jasny',
    Dark: 'Ciemny',
    Administration: 'Administracja',
    'Open your console': 'Otwórz konsolę',
    'Manage incoming data, map fields to columns and investigate failed requests.':
      'Zarządzaj danymi przychodzącymi, mapuj pola na kolumny i badaj nieudane żądania.',
    'Admin token': 'Token administratora',
    'Use OSOM_ADMIN_TOKEN on this server. Reloading locks the console.':
      'Użyj OSOM_ADMIN_TOKEN z tego serwera. Odświeżenie blokuje konsolę.',
    'Open console →': 'Otwórz konsolę →',
    '＋ Add endpoint': '＋ Dodaj endpoint',
    'Find endpoint': 'Znajdź endpoint',
    'Search endpoints…': 'Szukaj endpointów…',
    'History ↗': 'Historia ↗',
    Cancel: 'Anuluj',
    'Save endpoint': 'Zapisz endpoint',
    'Endpoint name': 'Nazwa endpointu',
    Input: 'Wejście',
    'Caller token variable': 'Zmienna tokenu wywołującego',
    'Admin only': 'Tylko administrator',
    Enabled: 'Włączone',
    'Allow extra fields': 'Zezwól na dodatkowe pola',
    'Inbound fields → columns': 'Pola wejściowe → kolumny',
    'Leave a column blank to validate without writing. Map at least one column.':
      'Pusta kolumna oznacza samą walidację bez zapisu. Zmapuj co najmniej jedną kolumnę.',
    '＋ Add field': '＋ Dodaj pole',
    'Database destination': 'Docelowa baza danych',
    Engine: 'Silnik',
    'Default': 'Domyślny',
    'Password variable': 'Zmienna hasła',
    'Create table if missing': 'Utwórz tabelę, jeśli brak',
    'Fallback and archiving': 'Model zapasowy i archiwizacja',
    'Only unmatched input goes to the selected model. Use environment variable names for credentials.':
      'Tylko niedopasowane dane trafiają do wybranego modelu. Dane logowania podawaj jako nazwy zmiennych środowiskowych.',
    'LLM connection': 'Połączenie z modelem',
    'Extraction instructions': 'Instrukcje ekstrakcji',
    'Archive original request bytes': 'Archiwizuj oryginalne bajty żądania',
    'Archive SQLite file': 'Plik SQLite archiwum',
    'Delete endpoint': 'Usuń endpoint',
    '＋ Add connection': '＋ Dodaj połączenie',
    'Matching input goes directly to your database. Only unmatched input needs a fallback.':
      'Dopasowane dane trafiają od razu do Twojej bazy. Tylko niedopasowane potrzebują modelu zapasowego.',
    'Connection settings': 'Ustawienia połączenia',
    'Connection name': 'Nazwa połączenia',
    'Model available in your account': 'Model dostępny na Twoim koncie',
    'API key variable name': 'Nazwa zmiennej klucza API',
    'Base URL': 'Adres bazowy',
    'OsomAPI · Endpoint console': 'Konsola endpointów OsomAPI',
    'Save connection': 'Zapisz połączenie',
    Refresh: 'Odśwież',
    'Latest 200 requests and events · UTC. Retries reuse the original settings. Send a new request to use a changed mapping.':
      'Ostatnie 200 żądań i zdarzeń · UTC. Ponowienia używają oryginalnych ustawień. Wyślij nowe żądanie, aby użyć zmienionego mapowania.',
    'Request state': 'Stan żądania',
    'All states': 'Wszystkie stany',
    Failed: 'Nieudane',
    Succeeded: 'Udane',
    'In progress': 'W trakcie',
    'Activity log': 'Dziennik aktywności',
  };
}

if (typeof module !== 'undefined')
  module.exports = {
    mappingRows,
    collectMappings,
    connectionDefaults,
    diagnosticField,
    pythonTokens,
    failureFacts,
    polish,
    setLanguage,
  };
else {
  applyTheme();
  translatePage();
  startConsole();
}
