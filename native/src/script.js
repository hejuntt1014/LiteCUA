// The functions a script can call. Everything reaches the desktop through host(),
// which checks each request and sends it like a normal LiteCUA action.
(host, code) => {
  const call = (op, args) => {
    const reply = JSON.parse(host(JSON.stringify({ op, ...args })));
    if (reply.ok === false) {
      const e = new Error(reply.message || reply.code || 'failed');
      e.code = reply.code;
      e.result = reply;
      throw e;
    }
    return reply;
  };
  const show = (v) => (typeof v === 'string' ? v : JSON.stringify(v) ?? String(v));
  const clean = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined));
  const act = (step) => call('act', { step: clean(step) });
  // A point is (x, y), an [x, y] pair, a row from find(), or an exact name.
  const aim = (action) => (a, b, c) => {
    if (typeof a === 'string') return act({ action, label: a, role: b, wait_ms: c });
    const [x, y] = Array.isArray(a) ? a : a && typeof a === 'object' ? a.center : [a, b];
    return act({ action, x: Math.round(x), y: Math.round(y) });
  };
  const names = {
    act,
    click: aim('click'),
    doubleClick: aim('double_click'),
    rightClick: aim('right_click'),
    hover: aim('hover'),
    press: (label, role, wait_ms) => act({ action: 'invoke', label, role, wait_ms }),
    fill: (label, text, role = 'Edit') => act({ action: 'type', label, text, role }),
    type: (text) => act({ action: 'type', text, via: 'message' }),
    key: (key, repeat) => act({ action: 'key', key, repeat }),
    drag: (path) => act({ action: 'drag', path }),
    scroll: (x, y, steps) => act({ action: 'scroll', x: Math.round(x), y: Math.round(y), steps }),
    wait: (label, { role, ms, gone } = {}) => act({ action: 'wait', label, role, wait_ms: ms, gone }),
    sleep: (ms) => void call('sleep', { ms }),
    read: (label, role) => call('read', clean({ label, role })).text,
    find: (name, role) => {
      const exact = typeof name === 'string';
      const reply = call('find', clean({ name: exact ? name : undefined, role }));
      const rows = reply.rows.filter((r) => name === undefined || (exact ? r.label === name : new RegExp(name.source, name.flags.replace('g', '')).test(r.label)));
      rows.truncated = reply.truncated;
      return rows;
    },
    print: (...v) => void call('print', { text: v.map(show).join(' ') }),
  };
  try {
    const value = new Function(...Object.keys(names), '"use strict";' + code)(...Object.values(names));
    return JSON.stringify({ ok: true, value: value === undefined ? null : value });
  } catch (e) {
    const line = /<input>:(\d+)/.exec((e && e.stack) || '');
    return JSON.stringify({
      ok: false,
      message: e instanceof Error ? `${e.name}: ${e.message}` : show(e),
      cause: e && e.code,
      detail: e && e.result,
      line: line ? Number(line[1]) - 2 : undefined,
    });
  }
};
