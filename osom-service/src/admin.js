'use strict';

const identifier = /^[a-zA-Z_][a-zA-Z0-9_]{0,62}$/;
const reserved = ['admin', 'api', 'healthz', 'readyz', 'assets', 'favicon', 'metrics'];
const formats = { date: '%Y-%m-%d', datetime: '%Y-%m-%d %H:%M:%S', decimal: '0–18' };
const types = ['string', 'integer', 'decimal', 'boolean', 'date', 'datetime', 'json'];

function mappingRows(config) {
  return config.fields.flatMap((field) => {
    const targets = config.mappings.filter((mapping) => mapping.source === field.name);
    return (targets.length ? targets : [null]).map((target) => ({ field, target }));
  });
}

function collectMappings(rows) {
  const sources = new Map();
  const columns = new Set();
  const mappings = [];
  const errors = [];
  rows.forEach(({ field, target }, index) => {
    const fail = (key, message) => errors.push({ index, key, message });
    function validateFormat(definition, key) {
      const { data_type: type, format } = definition;
      if (type === 'decimal' && format && (!/^\+?\d+$/.test(format) || Number(format) > 18))
        fail(key, 'Use 0–18 decimal places or leave blank.');
      if (['date', 'datetime'].includes(type) && !format.includes('%'))
        fail(key, 'Supply a complete format such as ' + formats[type] + '.');
    }
    if (!field.name.trim() || new TextEncoder().encode(field.name).length > 128)
      fail('source', 'Enter a source name of 1–128 bytes.');
    validateFormat(field, 'input_format');
    const prior = sources.get(field.name);
    if (prior && ['data_type', 'format', 'required'].some((key) => prior[key] !== field[key]))
      fail('source', 'Match the type, format and requirement of the earlier source.');
    sources.set(field.name, field);
    if (sources.size > 128) fail('source', 'Use up to 128 distinct sources.');
    if (!target?.name?.trim()) return;
    if (!identifier.test(target.name))
      fail('column', 'Use a SQL name like invoice_id (up to 63 characters).');
    else if (columns.has(target.name)) fail('column', 'This column already has a source.');
    columns.add(target.name);
    validateFormat(target, 'output_format');
    mappings.push({ source: field.name, ...target });
    if (mappings.length > 128) fail('column', 'Use up to 128 output columns.');
  });
  if (!mappings.length)
    errors.push({ index: 0, key: 'column', message: 'Map at least one field to a column.' });
  return { fields: [...sources.values()], mappings, errors };
}

if (typeof module !== 'undefined') module.exports = { mappingRows, collectMappings };
else startConsole();

function startConsole() {
  const byId = (id) => document.getElementById(id);
  const editor = byId('endpoint-form');
  const connection = byId('provider-form');
  const rows = byId('field-rows');
  const control = (form, name) => form.elements.namedItem(name);
  const input = (name) => control(editor, name);
  const value = (name) => input(name).value.trim();
  const fieldControl = (row, key) => row.querySelector('[data-key="' + key + '"]');
  let token = '';
  let endpoints = [];
  let providers = [];
  let selected = null;
  let jobs = [];
  let events = [];
  let sequence = 0;
  let pending = false;
  let dirty = false;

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
  function fill(form, values) {
    for (const [key, setting] of Object.entries(values)) {
      const node = control(form, key);
      if (!node) continue;
      if (node.type === 'checkbox') node.checked = setting;
      else node.value = setting ?? '';
    }
  }
  function clearErrors(form) {
    form.querySelectorAll('.field-error').forEach((node) => node.remove());
    form.querySelectorAll('[aria-invalid]').forEach((node) => {
      node.removeAttribute('aria-invalid');
      node.removeAttribute('aria-describedby');
    });
    const summary = form.querySelector('.errors');
    summary.hidden = true;
    summary.replaceChildren();
  }
  let errorNumber = 0;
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
      summary.append(button(label + ' · ' + reason, () => node.focus(), 'link'));
    }
    if (focus) summary.focus();
    return true;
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
    document.querySelectorAll('.tab').forEach((node) => (node.hidden = node.id !== name));
    document
      .querySelectorAll('[data-tab]')
      .forEach((node) => node.setAttribute('aria-current', node.dataset.tab === name ? 'page' : 'false'));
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
  document.querySelectorAll('[data-tab]').forEach(
    (node) =>
      (node.onclick = () => {
        const target = node.dataset.tab;
        if (!byId(target).hidden) return;
        if (!discard()) return;
        dirty = false;
        connection.hidden = true;
        if (target === 'history') return showHistory();
        tab(target);
        if (target === 'endpoints') openEndpoint(selected || endpoints[0]);
      }),
  );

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
    document.querySelectorAll('.remote').forEach((node) => (node.hidden = local));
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
    if (entry) mappingRows(config).forEach(({ field, target }) => addRow(field, target));
    else addRow();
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

  function addRow(field = {}, target = {}) {
    const row = element('div', null, 'mapping');
    const sides = [
      ['input', 'source', 'Source field', field],
      ['output', 'column', 'Column', target || {}],
    ];
    for (const [prefix, key, title, definition] of sides) {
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
      types.forEach((option) => type.add(new Option(option, option)));
      type.value = definition.data_type ?? 'string';
      add('Type', prefix + '_type', type);
      const format = element('input');
      format.value = definition.format ?? '';
      add('Format', prefix + '_format', format);
      const required = element('input');
      required.type = 'checkbox';
      required.checked = definition.required ?? true;
      add('Required', prefix + '_required', required);
      row.append(side);
    }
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
    if (!target?.name) {
      const column = fieldControl(row, 'column');
      function seedTarget() {
        if (!column.value.trim()) return;
        for (const key of ['type', 'format', 'required']) {
          const property = key === 'required' ? 'checked' : 'value';
          fieldControl(row, 'output_' + key)[property] = fieldControl(row, 'input_' + key)[property];
        }
        column.removeEventListener('input', seedTarget);
      }
      column.addEventListener('input', seedTarget);
    }
    row.append(remove, element('small', '', 'mapping-state'));
    rows.append(row);
    return row;
  }
  function updateRows() {
    let mapped = 0;
    [...rows.children].forEach((row, index) => {
      const hasColumn = !!fieldControl(row, 'column').value.trim();
      if (hasColumn) mapped++;
      row.querySelector('.mapping-state').textContent = hasColumn ? 'Mapped' : 'Validation only';
      row.querySelector('.remove').setAttribute('aria-label', 'Remove row ' + (index + 1));
      row.querySelector('.remove').title = 'Remove row ' + (index + 1);
      row.querySelectorAll('.side').forEach((side, sideIndex) => {
        side.setAttribute('role', 'group');
        side.setAttribute('aria-label', 'Row ' + (index + 1) + (sideIndex ? ' destination' : ' input'));
        const type = side.querySelector('select');
        const format = side.querySelector('input[data-key$="_format"]');
        const inactive = !!sideIndex && !hasColumn;
        type.disabled = side.querySelector('[type=checkbox]').disabled = inactive;
        format.disabled = inactive || !formats[type.value];
        format.placeholder = formats[type.value] || '—';
      });
    });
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
      const key = event.target.dataset.key;
      if (key.endsWith('_type')) {
        const format = fieldControl(event.target.closest('.mapping'), key.replace('_type', '_format'));
        format.value = event.target.value === 'decimal' ? '' : formats[event.target.value] || '';
      }
      updateRows();
    }
    if (!byId('endpoint-errors').hidden) readEndpoint(false);
  };
  function readEndpoint(focus = true) {
    const errors = [];
    const name = value('name');
    const issue = (key, label, reason) => errors.push([input(key), label, reason]);
    if (!identifier.test(name) || reserved.includes(name))
      issue('name', 'Endpoint', 'Use a non-reserved name like invoices_1 (up to 63 characters).');
    else if (!selected && endpoints.some((entry) => entry.config.name === name))
      issue('name', 'Endpoint', 'This endpoint exists. Select it to edit or use another name.');
    const definitions = [...rows.children].map((row) => {
      function readSide(key, prefix) {
        const format = fieldControl(row, prefix + '_format');
        return {
          name: fieldControl(row, key).value,
          data_type: fieldControl(row, prefix + '_type').value,
          format: format.disabled ? '' : format.value,
          required: fieldControl(row, prefix + '_required').checked,
        };
      }
      return { field: readSide('source', 'input'), target: readSide('column', 'output') };
    });
    const mapping = collectMappings(definitions);
    for (const { index, key, message } of mapping.errors)
      errors.push([fieldControl(rows.children[index], key), 'Row ' + (index + 1), message]);
    if (!value('database')) issue('database', 'Database', 'Enter a file path or database name.');
    if (!identifier.test(value('table')) || value('table').startsWith('_osom'))
      issue('table', 'Table', 'Use a SQL name up to 63 characters outside the _osom prefix.');
    const remote = value('engine') !== 'sqlite';
    if (remote) {
      if (!value('host')) issue('host', 'Server', 'Enter the server address.');
      if (!value('username')) issue('username', 'Username', 'Enter a database user.');
      if (!input('port').validity.valid) issue('port', 'Port', 'Use 0–65535 or leave blank.');
    }
    // These are environment variable names. Only the server resolves credentials.
    const callerTokenVariable = value('token_env');
    const databasePasswordVariable = value('password_env');
    if (callerTokenVariable && !identifier.test(callerTokenVariable))
      issue('token_env', 'Caller token', 'Enter a variable name, never the secret.');
    if (remote && databasePasswordVariable && !identifier.test(databasePasswordVariable))
      issue('password_env', 'Database access', 'Enter a variable name, never the secret.');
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
      destination: {
        engine: value('engine'),
        host: value('host'),
        port: Number(value('port') || 0),
        database: input('database').value,
        table: value('table'),
        username: input('username').value,
        password_env: databasePasswordVariable,
        create_table: input('create_table').checked,
      },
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

  const defaults = {
    openai: ['https://api.openai.com/v1', 'OPENAI_API_KEY'],
    anthropic: ['https://api.anthropic.com/v1', 'ANTHROPIC_API_KEY'],
    gemini: ['https://generativelanguage.googleapis.com/v1beta', 'GEMINI_API_KEY'],
    ollama: ['http://127.0.0.1:11434', ''],
    openai_compatible: ['http://127.0.0.1:1234/v1', ''],
  };
  function editProvider(provider) {
    if (!discard()) return;
    dirty = false;
    connection.reset();
    clearErrors(connection);
    connection.hidden = false;
    control(connection, 'name').readOnly = !!provider;
    fill(connection, provider || { base_url: defaults.openai[0], api_key_env: defaults.openai[1] });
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
    const [base_url, api_key_env] = defaults[event.target.value];
    fill(connection, { base_url, api_key_env });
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
    if ((provider.api_key_env || defaults[provider.kind][1]) && !identifier.test(provider.api_key_env))
      errors.push([control(connection, 'api_key_env'), 'API key', 'Enter the environment variable name.']);
    if (showErrors(connection, errors)) return;
    run(async () => {
      await api('providers/' + encodeURIComponent(provider.name), 'PUT', provider);
      dirty = false;
      connection.hidden = true;
      if (await reload()) notice('Connection saved.');
    })();
  };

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
    const activity = byId('event-list');
    list.replaceChildren();
    activity.replaceChildren();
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
    for (const job of visible) {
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
      if (job.state === 'failed') {
        const detail = failures.get(job.id);
        const issue = element('div', null, 'problem');
        issue.append(element('strong', job.error || 'Request failed'));
        if (detail && detail !== job.error) issue.append(element('p', detail));
        const actions = element('div', null, 'actions');
        const endpoint = endpoints.find((entry) => entry.config.name === job.endpoint);
        if (endpoint && ['rejected', 'direct', 'llm'].includes(job.route)) {
          actions.append(
            button('Review mapping', () => {
              tab('endpoints');
              byId('find').value = '';
              openEndpoint(endpoint);
              byId('mapping-heading').focus();
            }),
          );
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
        item.append(issue);
      }
      list.append(item);
    }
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
