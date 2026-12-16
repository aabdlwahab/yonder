'use strict';

const DISPATCH_PREFIX = 'Dispatch, for you: ';
const HOME_HINT = 'Ask what’s running, pass a message to a thread, or approve a command.';
const EARLIER_LIMIT = 5;
const CALLS_LIMIT = 3;
const REFRESH_MS = 20000;
// A thread that's working is checked this often while it's open.
const THREAD_REFRESH_MS = 5000;
// Idle threads updated this recently are shown as just finished.
const RECENT_SECONDS = 3600;
const DEFAULT_KINDS = { approval: true, done: true, stopped: true };
// Speaker loudness (RMS) above which Dispatch counts as speaking, held through
// the gaps between words so the orb doesn't flicker.
const SPEAKING_RMS = 0.012;
const SPEAKING_HOLD_MS = 600;

const byId = (id) => document.getElementById(id);
const page = {
  body: document.body,
  hub: byId('hub'),
  hubName: byId('hub-name'),
  timer: byId('timer'),
  notice: byId('notice'),
  pairForm: byId('pair-form'),
  code: byId('code'),
  pairHost: byId('pair-host'),
  talk: byId('talk'),
  status: byId('status'),
  caption: byId('caption'),
  play: byId('play'),
  waiting: byId('group-waiting'),
  running: byId('group-running'),
  earlier: byId('group-earlier'),
  calls: byId('group-calls'),
  showCalls: byId('show-calls'),
  showAll: byId('show-all'),
  threadsCount: byId('threads-count'),
  threadsEmpty: byId('threads-empty'),
  log: byId('log'),
  mute: byId('mute'),
  end: byId('end'),
  back: byId('back'),
  threadTitle: byId('thread-title'),
  threadMeta: byId('thread-meta'),
  messages: byId('messages'),
  threadTalk: byId('thread-talk'),
  threadTalkLabel: byId('thread-talk-label'),
  speaker: byId('speaker'),
  alertsOpen: byId('alerts-open'),
  notifyBanner: byId('notify-banner'),
  notifyOn: byId('notify-on'),
  notifyLater: byId('notify-later'),
  done: byId('group-done'),
  approval: byId('approval'),
  approvalTitle: byId('approval-title'),
  approvalCommand: byId('approval-command'),
  approvalWhere: byId('approval-where'),
  approvalError: byId('approval-error'),
  approvalReject: byId('approval-reject'),
  approvalApprove: byId('approval-approve'),
  replyForm: byId('reply-form'),
  replyLabel: byId('reply-label'),
  replyText: byId('reply-text'),
  replySend: byId('reply-send'),
  replyNote: byId('reply-note'),
  alertsBack: byId('alerts-back'),
  alertsTitle: byId('alerts-title'),
  alertsStatus: byId('alerts-status'),
  alertsSwitches: [...document.querySelectorAll('#alerts .switch')],
  alertsOn: byId('alerts-on'),
  alertsTest: byId('alerts-test'),
  alertsOff: byId('alerts-off'),
  alertsNote: byId('alerts-note'),
  explain: byId('explain'),
  explainTitle: byId('explain-title'),
  explainThread: byId('explain-thread'),
  explainClose: byId('explain-close'),
  explainBody: byId('explain-body'),
  explainChips: byId('explain-chips'),
  explainForm: byId('explain-form'),
  explainText: byId('explain-text'),
  explainSend: byId('explain-send'),
  explainNote: byId('explain-note'),
  explainSpeaker: byId('explain-speaker'),
};
const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
const state = {
  view: 'loading',
  threads: [],
  catalog: new Map(),
  total: 0,
  showAll: false,
  conversations: [],
  conversationTotal: 0,
  conversationIds: new Map(),
  showAllCalls: false,
  call: null,
  historyRequest: null,
  thread: null,
  threadRefresh: null,
  push: { started: false, supported: false, registration: null, subscription: null, key: null },
};
const entryKeys = new WeakMap();
// A thread a notification asked to open, kept until the phone is paired.
let pendingThread = new URLSearchParams(location.search).get('thread');
const idleLevel = (seconds) => 0.15 + 0.05 * Math.sin(seconds * 0.8);
const orb = createOrb(byId('orb-canvas'), page.talk);

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function setView(view) {
  state.view = view;
  page.body.dataset.view = view;
  // During a call the orb only shows the voice; it isn't a control.
  page.talk.tabIndex = view === 'call' ? -1 : 0;
  page.talk.setAttribute('aria-label', view === 'call' ? 'Dispatch' : 'Talk to Dispatch');
  orb.setVisible(view === 'home' || view === 'call');
}

function showNotice(message, error = false) {
  page.notice.textContent = message || '';
  page.notice.hidden = !message;
  page.notice.toggleAttribute('data-error', Boolean(message) && error);
}

function setStatus(text) {
  page.status.textContent = text;
}

function setCaption(text, role) {
  page.caption.textContent = text;
  if (role) page.caption.dataset.role = role;
  else delete page.caption.dataset.role;
}

function agentName(agent = '') {
  const [base, account] = agent.split('@');
  const name = { 'claude-acp': 'Claude', 'codex-acp': 'Codex' }[base] || base;
  return account ? `${name} (${account})` : name;
}

function describeThread(thread) {
  return [thread.machine, agentName(thread.agent)].filter(Boolean).join(' · ');
}

function stateLabel(value) {
  return { waiting: 'Needs approval', running: 'Running', idle: 'Idle', inactive: 'Idle' }[value] || value;
}

function age(updatedAt) {
  const seconds = Math.max(0, Date.now() / 1000 - updatedAt);
  if (seconds < 60) return 'now';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h`;
  return `${Math.floor(seconds / 86400)} d`;
}

function threadTitle(id) {
  return state.catalog.get(id)?.title || 'the thread';
}

function tail(text, chars) {
  return text.length <= chars ? text : `…${text.slice(-chars).trimStart()}`;
}

// Per-phone choices. Storage can be unavailable; the defaults then apply.
function readSetting(name, fallback) {
  try {
    const value = localStorage.getItem(`dispatch.${name}`);
    return value === null ? fallback : JSON.parse(value);
  } catch {
    return fallback;
  }
}

function writeSetting(name, value) {
  try {
    localStorage.setItem(`dispatch.${name}`, JSON.stringify(value));
  } catch (error) {
    console.debug('Dispatch settings', error);
  }
}

async function post(path, body) {
  const response = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (response.status === 401) {
    showPairing();
    throw Error('Pair this phone with the hub again.');
  }
  if (!response.ok) throw Error((await response.text()) || 'The hub refused that.');
  return response.json();
}

function icon(parts) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  for (const [tag, attributes] of parts) {
    const part = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [name, value] of Object.entries(attributes)) part.setAttribute(name, value);
    svg.append(part);
  }
  return svg;
}

// The orb: a WebGL sphere of flowing light, recolored and sped up by the
// voice it shows. Without WebGL the CSS gradient behind the canvas stays.
function createOrb(canvas, button) {
  const palettes = {
    idle: { deep: '#0e1838', mid: '#2f4aa8', accent: '#5b78d6', light: '#c9d6ff' },
    listening: { deep: '#13235a', mid: '#4a6fd6', accent: '#8fb0f2', light: '#f2efe6' },
    speaking: { deep: '#5c2c06', mid: '#f2a33c', accent: '#ffc46b', light: '#ffe7b8' },
  };
  const rgb = (hex) => [1, 3, 5].map((index) => parseInt(hex.slice(index, index + 2), 16) / 255);
  const toColors = (palette) => Object.fromEntries(Object.entries(palette).map(([key, hex]) => [key, rgb(hex)]));
  const paletteFor = (mode) => {
    if (mode === 'speaking') return palettes.speaking;
    if (mode === 'listening' || mode === 'muted') return palettes.listening;
    return palettes.idle;
  };
  const coolHalo = button.querySelector('.orb-halo.cool');
  const warmHalo = button.querySelector('.orb-halo.warm');
  const body = button.querySelector('.orb-body');
  const dot = button.querySelector('.orb-dot');
  const colors = toColors(palettes.idle);
  let target = toColors(palettes.idle);
  let mode = 'idle';
  let levelSource = idleLevel;
  let level = 0;
  let warmth = 0;
  let phase = 7;
  let previous = 0;
  let frame = 0;
  let visible = false;
  const renderer = createRenderer(canvas, () => {
    if (reducedMotion.matches && visible) frame = requestAnimationFrame(render);
  });
  // The gradient behind the canvas is only a fallback; at the canvas's soft
  // edge it would show as a ring.
  if (renderer) body.dataset.webgl = '';

  function render(now) {
    const seconds = previous ? Math.min(0.1, (now - previous) / 1000) : 0;
    previous = now;
    const wanted = Math.min(1, Math.max(0, levelSource(now / 1000) || 0));
    // Rise quickly with the voice, settle slowly, so the orb moves smoothly.
    level += (wanted - level) * (wanted > level ? 0.25 : 0.08);
    warmth += ((mode === 'speaking' ? 1 : 0) - warmth) * 0.06;
    for (const key of Object.keys(colors)) {
      for (let channel = 0; channel < 3; channel += 1) {
        colors[key][channel] += (target[key][channel] - colors[key][channel]) * 0.06;
      }
    }
    phase += seconds * (0.1 + 0.25 * level);
    if (renderer) renderer.draw(phase, level, colors);
    if (!reducedMotion.matches) {
      body.style.transform = `scale(${(1 + 0.05 * level).toFixed(4)})`;
      coolHalo.style.opacity = ((1 - warmth) * (0.4 + 0.6 * level)).toFixed(3);
      warmHalo.style.opacity = (warmth * (0.5 + 0.5 * level)).toFixed(3);
      dot.style.transform = mode === 'speaking' ? `scale(${(1 + 0.35 * level).toFixed(3)})` : '';
    }
  }

  function loop(now) {
    render(now);
    frame = requestAnimationFrame(loop);
  }

  function schedule() {
    cancelAnimationFrame(frame);
    previous = 0;
    if (!visible || document.hidden) return;
    if (reducedMotion.matches) {
      for (const key of Object.keys(colors)) colors[key] = [...target[key]];
      warmth = mode === 'speaking' ? 1 : 0;
      level = 0.3;
      body.style.transform = '';
      dot.style.transform = '';
      coolHalo.style.opacity = String((1 - warmth) * 0.6);
      warmHalo.style.opacity = String(warmth * 0.8);
      frame = requestAnimationFrame(render);
    } else {
      frame = requestAnimationFrame(loop);
    }
  }

  document.addEventListener('visibilitychange', schedule);
  reducedMotion.addEventListener('change', schedule);
  return {
    setMode(next, source) {
      mode = next;
      button.dataset.mode = next;
      target = toColors(paletteFor(next));
      levelSource = source;
      if (reducedMotion.matches) schedule();
    },
    setVisible(next) {
      if (next === visible) return;
      visible = next;
      schedule();
    },
  };
}

function createRenderer(canvas, onResize) {
  const gl = canvas.getContext('webgl', { alpha: true, premultipliedAlpha: true, antialias: true });
  if (!gl) return null;
  const fragmentSource = `
    #ifdef GL_FRAGMENT_PRECISION_HIGH
    precision highp float;
    #else
    precision mediump float;
    #endif
    uniform vec2 uRes;
    uniform float uTime;
    uniform float uLevel;
    uniform vec3 uDeep;
    uniform vec3 uMid;
    uniform vec3 uAccent;
    uniform vec3 uLight;
    float hash(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
    float noise(vec2 p) {
      vec2 i = floor(p); vec2 f = fract(p); vec2 u = f * f * (3.0 - 2.0 * f);
      return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x), u.y);
    }
    float fbm(vec2 p) {
      float value = 0.0; float amplitude = 0.5; mat2 turn = mat2(1.6, 1.2, -1.2, 1.6);
      for (int i = 0; i < 4; i++) { value += amplitude * noise(p); p = turn * p; amplitude *= 0.5; }
      return value;
    }
    void main() {
      vec2 uv = (gl_FragCoord.xy * 2.0 - uRes) / uRes.y;
      float r = length(uv);
      float edge = 1.0 - smoothstep(0.975, 1.0, r);
      if (edge <= 0.0) { gl_FragColor = vec4(0.0); return; }
      float z = sqrt(max(0.0, 1.0 - r * r));
      vec2 p = uv * (0.95 / (0.45 + z));
      float t = uTime;
      vec2 q = vec2(fbm(p + vec2(0.0, t)), fbm(p + vec2(5.2, 1.3) - vec2(t * 0.7, 0.0)));
      vec2 w = vec2(fbm(p + 2.2 * q + vec2(1.7, 9.2) + vec2(t * 0.9, 0.0)), fbm(p + 2.2 * q + vec2(8.3, 2.8) - vec2(0.0, t * 0.8)));
      float f = fbm(p + 2.2 * w);
      vec3 color = mix(uDeep, uMid, smoothstep(0.15, 0.65, f));
      color = mix(color, uAccent, smoothstep(0.35, 0.85, q.x) * 0.6);
      color = mix(color, uLight, smoothstep(0.45, 0.9, f * 0.7 + length(w) * 0.45) * (0.65 + 0.35 * uLevel));
      color *= mix(0.72, 1.06, z) * (0.92 + 0.16 * uLevel);
      color += uMid * 0.12 * pow(1.0 - z, 2.5);
      float highlight = pow(max(0.0, 1.0 - length(uv - vec2(-0.38, 0.42)) * 1.7), 3.0);
      color += vec3(highlight * 0.22);
      gl_FragColor = vec4(color * edge, edge);
    }
  `;
  const compile = (type, source) => {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    return gl.getShaderParameter(shader, gl.COMPILE_STATUS) ? shader : null;
  };
  const vertex = compile(gl.VERTEX_SHADER, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
  const fragment = compile(gl.FRAGMENT_SHADER, fragmentSource);
  if (!vertex || !fragment) return null;
  const program = gl.createProgram();
  gl.attachShader(program, vertex);
  gl.attachShader(program, fragment);
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, -1, 1, 1, -1, 1, 1]), gl.STATIC_DRAW);
  const position = gl.getAttribLocation(program, 'aPos');
  gl.enableVertexAttribArray(position);
  gl.vertexAttribPointer(position, 2, gl.FLOAT, false, 0, 0);
  const uniform = (name) => gl.getUniformLocation(program, name);
  const uniforms = {
    resolution: uniform('uRes'),
    time: uniform('uTime'),
    level: uniform('uLevel'),
    deep: uniform('uDeep'),
    mid: uniform('uMid'),
    accent: uniform('uAccent'),
    light: uniform('uLight'),
  };
  let lost = false;
  canvas.addEventListener('webglcontextlost', (event) => {
    event.preventDefault();
    lost = true;
    canvas.hidden = true;
  });
  const resize = () => {
    const scale = Math.min(window.devicePixelRatio || 1, 2);
    const size = Math.max(1, Math.round(canvas.clientWidth * scale));
    if (canvas.width === size) return;
    canvas.width = size;
    canvas.height = size;
    gl.viewport(0, 0, size, size);
    gl.uniform2f(uniforms.resolution, size, size);
    onResize();
  };
  resize();
  if (window.ResizeObserver) new ResizeObserver(resize).observe(canvas);
  return {
    draw(time, level, colors) {
      if (lost) return;
      gl.uniform1f(uniforms.time, time);
      gl.uniform1f(uniforms.level, level);
      gl.uniform3fv(uniforms.deep, colors.deep);
      gl.uniform3fv(uniforms.mid, colors.mid);
      gl.uniform3fv(uniforms.accent, colors.accent);
      gl.uniform3fv(uniforms.light, colors.light);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLES, 0, 6);
    },
  };
}

function createMeter(context, stream) {
  try {
    const analyser = context.createAnalyser();
    analyser.fftSize = 512;
    context.createMediaStreamSource(stream).connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    return () => {
      analyser.getFloatTimeDomainData(samples);
      let sum = 0;
      for (let index = 0; index < samples.length; index += 1) sum += samples[index] * samples[index];
      return Math.sqrt(sum / samples.length);
    };
  } catch (error) {
    console.debug('Dispatch audio meter unavailable', error);
    return () => 0;
  }
}

// Speech RMS sits low on a linear scale; a square root spreads it out.
const levelFromRms = (rms) => Math.min(1, Math.sqrt(rms) * 1.6);

// Threads

async function loadSessions() {
  try {
    const response = await fetch('/dispatch/sessions', { cache: 'no-store' });
    if (response.status === 401) {
      showPairing();
      return;
    }
    if (!response.ok) throw Error('The hub didn’t send its threads. Try again in a moment.');
    const catalog = await response.json();
    state.threads = catalog.sessions;
    state.total = catalog.total;
    state.catalog = new Map(catalog.sessions.map((thread) => [thread.id, thread]));
    state.conversations = catalog.conversations || [];
    state.conversationTotal = catalog.conversationTotal || state.conversations.length;
    state.conversationIds = new Map(state.conversations.map((conversation) => [conversation.id, conversation]));
    page.hub.dataset.state = 'ok';
    renderThreads();
    updateBadge(state.threads.filter((thread) => thread.state === 'waiting').length);
    if (state.view === 'loading' || state.view === 'pair') {
      setView('home');
      showNotice('');
      setupPush();
      openPendingThread();
    }
  } catch (error) {
    page.hub.dataset.state = 'error';
    if (state.view === 'loading') setView('home');
    const unreachable = error instanceof TypeError || !error.message;
    showNotice(unreachable ? 'The hub can’t be reached. Check that Tailscale is on.' : error.message, true);
  }
}

function renderThreads() {
  const waiting = [];
  const running = [];
  const done = [];
  const earlier = [];
  const now = Date.now() / 1000;
  for (const thread of state.threads) {
    if (thread.state === 'waiting') waiting.push(thread);
    else if (thread.state === 'running') running.push(thread);
    else if (now - thread.updatedAt < RECENT_SECONDS) done.push(thread);
    else earlier.push(thread);
  }
  fillGroup(page.waiting, waiting);
  fillGroup(page.running, running);
  fillGroup(page.done, done);
  const shown = state.showAll ? earlier : earlier.slice(0, EARLIER_LIMIT);
  fillGroup(page.earlier, shown);
  const more = shown.length < earlier.length || state.total > state.threads.length;
  page.showAll.hidden = state.showAll || !more;
  page.showAll.textContent = `Show all ${state.total} threads`;
  page.threadsCount.hidden = !(state.showAll && state.total > state.threads.length);
  page.threadsCount.textContent = `Showing the ${state.threads.length} most recent of ${state.total} threads`;
  page.threadsEmpty.hidden = state.threads.length > 0 || state.conversations.length > 0;
  const calls = state.showAllCalls ? state.conversations : state.conversations.slice(0, CALLS_LIMIT);
  page.calls.hidden = calls.length === 0;
  page.calls.querySelector('ul').replaceChildren(...calls.map(createCallRow));
  page.showCalls.hidden = state.showAllCalls || state.conversations.length <= CALLS_LIMIT;
  page.showCalls.textContent = `Show all ${state.conversationTotal} conversations`;
}

function duration(seconds) {
  const minutes = Math.round(seconds / 60);
  return minutes < 1 ? 'under a minute' : `${minutes} min`;
}

function startedAt(seconds) {
  const date = new Date(seconds * 1000);
  const time = date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  if (date.toDateString() === new Date().toDateString()) return `Today ${time}`;
  return `${date.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' })} ${time}`;
}

function createCallRow(conversation) {
  const item = element('li');
  const button = element('button', 'row call-row');
  button.type = 'button';
  const voice = conversation.kind === 'voice';
  const explains = conversation.kind === 'explain' && conversation.explains;
  const text = element('span', 'row-text');
  const kind = voice ? `Call · ${duration(conversation.updatedAt - conversation.createdAt)}` : explains ? 'Explained in Arabic' : 'Typed question';
  const title = element('span', 'row-title', conversation.title || (voice ? 'Voice call' : 'Typed question'));
  title.dir = 'auto';
  text.append(
    title,
    element('span', 'row-meta', [kind, conversation.summary].filter(Boolean).join(' · ')),
  );
  let symbol;
  if (explains) {
    symbol = element('img', 'row-icon face');
    symbol.src = '/dispatch/shaabenhali.png';
    symbol.alt = '';
  } else {
    symbol = voice
      ? icon([['rect', { x: 9, y: 3, width: 6, height: 11, rx: 3 }], ['path', { d: 'M5 11a7 7 0 0 0 14 0M12 18v3' }]])
      : icon([['path', { d: 'M4 5h16v11H8l-4 4z' }]]);
    symbol.classList.add('row-icon');
  }
  button.append(symbol, text, element('span', 'row-age', age(conversation.createdAt)));
  button.addEventListener('click', () => {
    if (!explains) {
      showThread(conversation.id);
      return;
    }
    showThread(conversation.explains);
    openExplain(conversation.id, conversation.explains);
  });
  item.append(button);
  return item;
}

function fillGroup(group, threads) {
  group.hidden = threads.length === 0;
  group.querySelector('ul').replaceChildren(...threads.map(createRow));
}

function createRow(thread) {
  const item = element('li');
  const button = element('button', 'row');
  button.type = 'button';
  button.dataset.state = thread.state;
  const text = element('span', 'row-text');
  text.append(
    element('span', 'row-title', thread.title || 'Untitled thread'),
    element('span', 'row-meta', describeThread(thread)),
  );
  const end = thread.state === 'waiting'
    ? element('span', 'pill', 'Approval')
    : element('span', 'row-age', age(thread.updatedAt));
  button.append(element('span', 'row-dot'), text, end);
  button.addEventListener('click', () => showThread(thread.id));
  item.append(button);
  return item;
}

async function showThread(id, { push = true } = {}) {
  leaveThread();
  if (push) history.pushState({ thread: id }, '');
  state.thread = id;
  setView('thread');
  const thread = state.catalog.get(id);
  const conversation = state.conversationIds.get(id);
  page.threadTitle.textContent = thread?.title || conversation?.title || 'Loading thread…';
  if (conversation) renderConversationMeta(conversation);
  else renderThreadMeta(thread);
  page.messages.replaceChildren();
  page.approval.hidden = true;
  page.replyForm.hidden = true;
  page.replyNote.textContent = '';
  updateThreadTalk();
  page.threadTitle.focus();
  await loadThread(id, true);
}

// Fetches an open thread and shows it, again every few seconds while it works.
async function loadThread(id, initial) {
  state.historyRequest?.abort();
  clearTimeout(state.threadRefresh);
  const request = new AbortController();
  state.historyRequest = request;
  const conversation = state.conversationIds.get(id);
  try {
    const response = await fetch(`/dispatch/sessions/${encodeURIComponent(id)}`, { signal: request.signal, cache: 'no-store' });
    if (response.status === 401) {
      showPairing();
      return;
    }
    if (!response.ok) throw Error('This thread isn’t available on the hub.');
    const data = await response.json();
    if (request.signal.aborted || state.thread !== id) return;
    const thread = state.catalog.get(id);
    const title = data.title || thread?.title || 'Untitled thread';
    page.threadTitle.textContent = title;
    if (!conversation) {
      renderThreadMeta({
        machine: data.machine || thread?.machine,
        agent: data.agent || thread?.agent,
        state: data.state || thread?.state,
      });
    }
    const list = page.messages;
    const followLatest = initial ? !conversation : list.scrollHeight - list.scrollTop - list.clientHeight < 40;
    renderMessages(data.entries || [], Boolean(conversation), !initial && !followLatest);
    renderApproval(id, data);
    page.replyForm.hidden = Boolean(conversation);
    page.replyLabel.textContent = `Reply to ${title}`;
    page.replyText.placeholder = 'Reply to this thread…';
    if (initial || followLatest) list.scrollTop = followLatest ? list.scrollHeight : 0;
    if (data.state === 'running' || data.state === 'waiting') scheduleThreadRefresh(id, THREAD_REFRESH_MS);
  } catch (error) {
    if (!request.signal.aborted && initial) page.messages.replaceChildren(element('p', 'muted', error.message));
  }
}

function scheduleThreadRefresh(id, delay) {
  clearTimeout(state.threadRefresh);
  state.threadRefresh = setTimeout(() => {
    if (state.view === 'thread' && state.thread === id && !document.hidden) loadThread(id, false);
  }, delay);
}

function leaveThread() {
  state.historyRequest?.abort();
  clearTimeout(state.threadRefresh);
  state.thread = null;
}

function renderApproval(id, data) {
  const pending = data.pendingApproval;
  page.approval.hidden = !pending;
  if (!pending) return;
  const agent = agentName(data.agent || state.catalog.get(id)?.agent || '') || 'The agent';
  page.approvalTitle.textContent = pending.command ? `${agent} wants to run` : pending.title || 'Waiting for your approval';
  page.approvalCommand.textContent = pending.command || pending.question || '';
  const where = data.machine ? `On ${data.machine}` : '';
  page.approvalWhere.textContent = pending.commandTruncated ? `${where} · shortened here; the agent runs all of it` : where;
  page.approval.dataset.session = id;
  page.approval.dataset.approvalId = pending.approvalId;
  page.approvalError.hidden = true;
}

async function answerApproval(decision) {
  const id = page.approval.dataset.session;
  const approvalId = page.approval.dataset.approvalId;
  if (!id || !approvalId) return;
  page.approvalApprove.disabled = true;
  page.approvalReject.disabled = true;
  try {
    await post(`/dispatch/sessions/${encodeURIComponent(id)}/approval`, { approvalId, decision });
    page.approval.hidden = true;
    page.replyNote.textContent = decision === 'approve' ? 'Approved once. The agent carries on.' : 'Rejected. The agent won’t run it.';
    loadSessions();
    scheduleThreadRefresh(id, 1500);
  } catch (error) {
    page.approvalError.textContent = error.message;
    page.approvalError.hidden = false;
  } finally {
    page.approvalApprove.disabled = false;
    page.approvalReject.disabled = false;
  }
}

async function sendReply() {
  const id = state.thread;
  const text = page.replyText.value.trim();
  if (!id || !text) return;
  page.replySend.disabled = true;
  page.replyNote.textContent = 'Sending…';
  try {
    const result = await post(`/dispatch/sessions/${encodeURIComponent(id)}/reply`, { text });
    page.replyText.value = '';
    fitReplyBox();
    const sent = createMessage({ role: 'user', text });
    sent.dataset.pending = '';
    page.messages.append(sent);
    page.messages.scrollTop = page.messages.scrollHeight;
    page.replyNote.textContent = {
      queued: 'Queued. It goes out when the agent’s current turn ends.',
      sent: 'Sent. The agent is working on it.',
    }[result.status] || result.note || 'It goes out as soon as the agent is ready.';
    scheduleThreadRefresh(id, 3000);
  } catch (error) {
    page.replyNote.textContent = error.message;
  } finally {
    page.replySend.disabled = false;
  }
}

function fitReplyBox() {
  const box = page.replyText;
  box.style.height = 'auto';
  box.style.height = `${Math.min(box.scrollHeight, 140)}px`;
}

function openPendingThread() {
  if (!pendingThread) return;
  const id = pendingThread;
  pendingThread = null;
  history.replaceState(null, '', location.pathname);
  showThread(id);
}

// Notifications

function updateBadge(count) {
  if (!('setAppBadge' in navigator)) return;
  const update = count > 0 ? navigator.setAppBadge(count) : navigator.clearAppBadge();
  update.catch((error) => console.debug('Dispatch badge', error));
}

function bytesFromBase64Url(text) {
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(text.length / 4) * 4, '=');
  return Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
}

// Push works in the Home Screen app on iPhones, not in Safari tabs.
async function setupPush() {
  if (state.push.started) return;
  state.push.started = true;
  state.push.supported = 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
  if (state.push.supported) {
    try {
      state.push.registration = await navigator.serviceWorker.register('/dispatch/sw.js', { scope: '/dispatch' });
      state.push.subscription = await state.push.registration.pushManager.getSubscription();
      // Tell the hub again, in case it lost this phone or its choices changed.
      if (state.push.subscription && Notification.permission === 'granted') await saveSubscription();
    } catch (error) {
      console.warn('Dispatch notifications', error);
    }
    try {
      const response = await fetch('/dispatch/push/key', { cache: 'no-store' });
      if (response.ok) state.push.key = (await response.json()).key;
    } catch (error) {
      console.debug('Dispatch push key', error);
    }
  }
  renderPush();
}

function saveSubscription() {
  return post('/dispatch/push/subscribe', {
    subscription: state.push.subscription.toJSON(),
    kinds: readSetting('kinds', DEFAULT_KINDS),
  });
}

function notificationsOn() {
  return Boolean(state.push.subscription) && state.push.supported && Notification.permission === 'granted';
}

async function turnOnNotifications(button) {
  if (!state.push.supported) {
    showAlerts();
    return;
  }
  button.disabled = true;
  try {
    // iPhones only ask from a tap, so nothing may be awaited before this.
    const permission = await Notification.requestPermission();
    if (permission !== 'granted') throw Error('Notifications are off for Dispatch. Turn them on in Settings → Notifications → Dispatch.');
    if (!state.push.registration) {
      state.push.registration = await navigator.serviceWorker.register('/dispatch/sw.js', { scope: '/dispatch' });
    }
    const registration = await navigator.serviceWorker.ready;
    if (!state.push.key) {
      const response = await fetch('/dispatch/push/key', { cache: 'no-store' });
      if (!response.ok) throw Error((await response.text()) || 'The hub has no notification key.');
      state.push.key = (await response.json()).key;
    }
    state.push.subscription = await registration.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: bytesFromBase64Url(state.push.key),
    });
    await saveSubscription();
    showNotice('Notifications are on.');
  } catch (error) {
    showNotice(error.message || 'Notifications couldn’t be turned on.', true);
  } finally {
    button.disabled = false;
    renderPush();
  }
}

async function turnOffNotifications() {
  const subscription = state.push.subscription;
  if (!subscription) return;
  page.alertsOff.disabled = true;
  try {
    const endpoint = subscription.endpoint;
    await subscription.unsubscribe();
    state.push.subscription = null;
    await post('/dispatch/push/unsubscribe', { endpoint });
    showNotice('Notifications are off on this phone.');
  } catch (error) {
    showNotice(error.message, true);
  } finally {
    page.alertsOff.disabled = false;
    renderPush();
  }
}

async function sendTestNotification() {
  if (!state.push.subscription) return;
  page.alertsTest.disabled = true;
  try {
    await post('/dispatch/push/test', { endpoint: state.push.subscription.endpoint });
    showNotice('Sent. It should arrive in a few seconds.');
  } catch (error) {
    showNotice(error.message, true);
  } finally {
    page.alertsTest.disabled = false;
  }
}

async function toggleKind(button) {
  const kinds = { ...DEFAULT_KINDS, ...readSetting('kinds', DEFAULT_KINDS) };
  kinds[button.dataset.kind] = !kinds[button.dataset.kind];
  writeSetting('kinds', kinds);
  renderPush();
  if (!notificationsOn()) return;
  try {
    await saveSubscription();
  } catch (error) {
    showNotice(error.message, true);
  }
}

function renderPush() {
  const { supported } = state.push;
  const permission = supported ? Notification.permission : 'unsupported';
  const on = notificationsOn();
  page.notifyBanner.hidden = !state.push.started || !supported || on || permission === 'denied' || readSetting('bannerDismissed', false);
  page.alertsStatus.textContent = on
    ? 'On for this phone'
    : !supported ? 'Not available here'
    : permission === 'denied' ? 'Blocked in Settings'
    : 'Off';
  page.alertsStatus.toggleAttribute('data-on', on);
  page.alertsOn.hidden = on || !supported || permission === 'denied';
  page.alertsTest.hidden = !on;
  page.alertsOff.hidden = !on;
  const kinds = { ...DEFAULT_KINDS, ...readSetting('kinds', DEFAULT_KINDS) };
  for (const button of page.alertsSwitches) {
    button.setAttribute('aria-checked', String(Boolean(kinds[button.dataset.kind])));
    button.disabled = !supported;
  }
  page.alertsNote.textContent = !supported
    ? 'Notifications only work in the Home Screen app. In Safari, tap Share → Add to Home Screen, then open Dispatch from there.'
    : permission === 'denied'
      ? 'Notifications are blocked. Turn them on in Settings → Notifications → Dispatch.'
      : 'The hub sends these through Apple’s push service. They’re encrypted on the hub, so only this phone can read the thread names and lines in them.';
}

function showAlerts({ push = true } = {}) {
  leaveThread();
  if (push) history.pushState({ alerts: true }, '');
  setView('alerts');
  renderPush();
  page.alertsTitle.focus();
}

function renderThreadMeta(thread) {
  if (!thread) {
    page.threadMeta.replaceChildren();
    return;
  }
  const status = element('span', 'tag', stateLabel(thread.state));
  status.dataset.state = thread.state;
  page.threadMeta.replaceChildren(
    element('span', 'tag', thread.machine),
    element('span', 'tag', agentName(thread.agent)),
    status,
  );
}

function renderConversationMeta(conversation) {
  const voice = conversation.kind === 'voice';
  const tags = [element('span', 'tag', voice ? 'Voice call' : 'Typed question'), element('span', 'tag', startedAt(conversation.createdAt))];
  if (voice) tags.push(element('span', 'tag', duration(conversation.updatedAt - conversation.createdAt)));
  page.threadMeta.replaceChildren(...tags);
}

function renderMessages(entries, conversation, preservePosition) {
  const list = page.messages;
  if (!entries.length) {
    list.replaceChildren(element('p', 'muted', 'Nothing is saved for this thread yet.'));
    return;
  }

  // Keep unchanged rows mounted so open details, selections and code scroll
  // positions survive when new messages arrive or old ones leave the window.
  const existing = new Map();
  for (const row of list.children) {
    const key = entryKeys.get(row);
    if (key === undefined) continue;
    if (!existing.has(key)) existing.set(key, []);
    existing.get(key).push(row);
  }
  const rows = entries.map((entry) => {
    const key = JSON.stringify(entry);
    const row = existing.get(key)?.shift() || createEntry(entry, conversation);
    entryKeys.set(row, key);
    return row;
  });
  // شعبنهالي explains the newest output, so its button follows the replies.
  if (!conversation && entries.some((entry) => entry.role === 'assistant')) rows.push(explainRow);
  const retained = new Set(rows);
  let anchor;
  let anchorTop;
  if (preservePosition) {
    const viewport = list.getBoundingClientRect();
    anchor = [...list.children].find((row) => {
      if (!retained.has(row)) return false;
      const bounds = row.getBoundingClientRect();
      return bounds.bottom > viewport.top && bounds.top < viewport.bottom;
    });
    anchorTop = anchor?.getBoundingClientRect().top;
  }

  for (const row of [...list.children]) {
    if (!retained.has(row)) row.remove();
  }
  let next = list.firstElementChild;
  for (const row of rows) {
    if (row === next) next = next.nextElementSibling;
    else list.insertBefore(row, next);
  }
  if (anchor) list.scrollTop += anchor.getBoundingClientRect().top - anchorTop;
}

function createEntry(entry, conversation) {
  if (entry.type === 'tool') return createStep(entry);
  if (entry.role === 'thought') return createNotes(entry, conversation ? 'Codex’s notes' : 'Thinking');
  return createMessage(entry, conversation);
}

const stepIcons = {
  read: [['path', { d: 'M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z' }], ['circle', { cx: 12, cy: 12, r: 3 }]],
  search: [['circle', { cx: 11, cy: 11, r: 7 }], ['path', { d: 'M20 20l-3.5-3.5' }]],
  execute: [['path', { d: 'M4 17l6-5-6-5M12 19h8' }]],
  edit: [['path', { d: 'M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z' }]],
  other: [['path', { d: 'M5 12h14M12 5l7 7-7 7' }]],
};

// A tool call, shown like an agent's step: what it did, and on tap what it
// read or printed.
function createStep({ title, kind, status, text }) {
  const step = element('details', 'step');
  step.dataset.kind = kind || 'other';
  if (status) step.dataset.status = status;
  const summary = element('summary');
  const symbol = icon(stepIcons[kind] || stepIcons.other);
  symbol.classList.add('step-icon');
  summary.append(symbol, element('span', 'step-title', title || 'Tool call'));
  if (status === 'failed') summary.append(element('span', 'step-status', 'Failed'));
  step.append(summary);
  if (text && text.trim()) step.append(element('pre', 'step-body', text.trim()));
  else step.dataset.empty = '';
  return step;
}

function createNotes({ text, html }, label) {
  const notes = element('details', 'notes');
  notes.append(element('summary', null, label), formatText(text, html));
  return notes;
}

function createMessage({ role, text, agent, html }, conversation = false) {
  const viaDispatch = role === 'user' && text.startsWith(DISPATCH_PREFIX);
  const message = element('div', 'message');
  message.dataset.role = role;
  if (viaDispatch) message.dataset.via = 'dispatch';
  const assistant = conversation ? 'Dispatch' : agentName(agent) || 'Agent';
  const who = role === 'user' ? (viaDispatch ? 'You, via Dispatch' : 'You') : assistant;
  message.append(
    element('span', 'message-who', who),
    formatText(viaDispatch ? text.slice(DISPATCH_PREFIX.length) : text, role === 'assistant' ? html : null),
  );
  return message;
}

function formatText(text, html) {
  const block = element('div', 'message-text');
  if (typeof html !== 'string') {
    block.dataset.plain = '';
    block.textContent = text;
    return block;
  }

  // The history endpoint renders Markdown with raw HTML escaped.
  block.innerHTML = html;
  for (const code of block.querySelectorAll('pre')) code.tabIndex = 0;
  for (const table of block.querySelectorAll('table')) {
    const scroll = element('div', 'message-table');
    scroll.tabIndex = 0;
    scroll.setAttribute('role', 'region');
    scroll.setAttribute('aria-label', 'Table');
    table.before(scroll);
    scroll.append(table);
  }
  return block;
}

// شعبنهالي: explains a thread's latest output in Egyptian Arabic. The hub
// saves each explanation as a conversation; its steps carry a diagram that
// plays at reading speed, or in time with the voice when اسمع is on.
const EXPLAIN_REFRESH_MS = 1500;
// Reading mode: how long a step stays up per word, and the pause after it.
const READ_WORD_MS = 320;
const READ_PAUSE_MS = 1500;
// After the phone plays "اشرحلي" into the call, what the mic hears for this
// long is still that clip.
const NARRATION_START_MS = 2500;
const explainState = {
  id: null,
  thread: null,
  request: null,
  refresh: null,
  voice: null,
  sawScene: false,
};
const explainKeys = new WeakMap();
// A run of English words. Sentence punctuation after it stays outside, so
// it lands at the Arabic end of the run.
const LATIN_WORD = '[A-Za-z](?:[\\w.\\-/:+#@]*[\\w/#@+])?';
const LATIN_RUN = new RegExp(`(${LATIN_WORD}(?:[ ]+${LATIN_WORD})*)`);
const scenePlayers = new WeakMap();

// Latin words inside Arabic text keep their own direction, so their
// punctuation stays put. Code and links are left alone.
function isolateLatin(root) {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => (node.parentElement?.closest('code, pre, a, .lt') || !/[A-Za-z]/.test(node.data)
      ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  for (const node of nodes) {
    const parts = node.data.split(LATIN_RUN);
    if (parts.length < 2) continue;
    const fragment = document.createDocumentFragment();
    parts.forEach((part, index) => {
      if (!part) return;
      if (index % 2) {
        const span = element('span', 'lt', part);
        span.dir = 'ltr';
        fragment.append(span);
      } else fragment.append(part);
    });
    node.replaceWith(fragment);
  }
  return root;
}

function createExplainButton() {
  const row = element('div', 'explain-row');
  const button = element('button', 'explain-btn');
  button.type = 'button';
  button.lang = 'ar';
  const face = element('img', 'face');
  face.src = '/dispatch/shaabenhali.png';
  face.alt = '';
  button.append(face, element('span', null, 'شعبنهالي'));
  button.setAttribute('aria-label', 'شعبنهالي: اشرح آخر رد بالعربي');
  const depth = element('select', 'lesson-depth');
  depth.setAttribute('aria-label', 'مستوى الشرح');
  for (const [value, label] of [['quick', 'Quick'], ['detailed', 'Detailed'], ['deep', 'Deep dive']]) {
    depth.add(new Option(label, value, value === 'detailed', value === 'detailed'));
  }
  button.addEventListener('click', () => startExplain(button, depth.value));
  row.append(button, depth);
  return row;
}
const explainRow = createExplainButton();

async function startExplain(button, depth) {
  const thread = state.thread;
  if (!thread) return;
  button.disabled = true;
  page.replyNote.textContent = '';
  try {
    const data = await post(`/dispatch/sessions/${encodeURIComponent(thread)}/explain`, { depth });
    openExplain(data.conversation, thread);
  } catch (error) {
    page.replyNote.textContent = error.message;
  } finally {
    button.disabled = false;
  }
}

function openExplain(id, thread, { push = true } = {}) {
  if (explainState.id && explainState.id !== id) closeExplain();
  explainState.id = id;
  explainState.thread = thread;
  explainState.sawScene = false;
  if (push) history.pushState({ thread, explain: id }, '');
  const title = state.catalog.get(thread)?.title || page.threadTitle.textContent || '';
  page.explainThread.textContent = title;
  page.explainBody.replaceChildren(createThinking());
  page.explainNote.textContent = '';
  page.explain.hidden = false;
  page.body.dataset.explain = '';
  page.explainTitle.focus();
  loadExplain(id, true);
}

function closeExplain() {
  stopExplainVoice();
  for (const node of page.explainBody.querySelectorAll('.scene')) scenePlayers.get(node)?.stop();
  explainState.request?.abort();
  clearTimeout(explainState.refresh);
  explainState.id = null;
  page.explain.hidden = true;
  delete page.body.dataset.explain;
}

async function loadExplain(id, initial) {
  explainState.request?.abort();
  clearTimeout(explainState.refresh);
  const request = new AbortController();
  explainState.request = request;
  try {
    const response = await fetch(`/dispatch/sessions/${encodeURIComponent(id)}`, { signal: request.signal, cache: 'no-store' });
    if (response.status === 401) {
      showPairing();
      return;
    }
    if (!response.ok) throw Error('الشرح ده مش موجود على الـ hub.');
    const data = await response.json();
    if (request.signal.aborted || explainState.id !== id) return;
    const body = page.explainBody;
    const nearBottom = body.scrollHeight - body.scrollTop - body.clientHeight < 60;
    const working = data.state === 'running';
    const newScene = renderExplain(data.entries || [], working);
    // A new explanation starts at its opening question; anything else follows the end.
    if (newScene) newScene.scrollIntoView({ block: 'start' });
    else if (initial || nearBottom) body.scrollTop = body.scrollHeight;
    const sending = (data.entries || []).some((entry) => entry.proposal?.status === 'sending');
    if (working || sending) {
      explainState.refresh = setTimeout(() => {
        if (explainState.id === id && !document.hidden) loadExplain(id, false);
      }, EXPLAIN_REFRESH_MS);
    }
  } catch (error) {
    if (!request.signal.aborted && initial) page.explainBody.replaceChildren(element('p', 'explain-error', error.message));
  }
}

function renderExplain(entries, working) {
  const body = page.explainBody;
  const existing = new Map();
  for (const row of body.children) {
    const key = explainKeys.get(row);
    if (key !== undefined) existing.set(key, row);
  }
  // The newest status row while شعبنهالي works, shown on the thinking line.
  const progress = entries.filter((entry) => entry.progress).at(-1)?.progress;
  const shown = entries.filter((entry) => {
    if (entry.progress) return false;
    if (entry.scene || entry.proposal) return true;
    if (entry.type === 'message') return entry.role === 'user' || entry.role === 'assistant';
    // Only failures among the other steps are worth the room.
    return entry.type === 'tool' && entry.status === 'failed' && !entry.title?.startsWith('Retried');
  });
  const newestScene = shown.filter((entry) => entry.scene).at(-1);
  let added = null;
  const rows = shown.map((entry) => {
    const isNewest = entry === newestScene;
    if (!working && entry.scene?.pending) {
      entry = { ...entry, scene: { ...entry.scene, pending: false, interrupted: true } };
    }
    const key = entry.scene?.lessonId || JSON.stringify(entry);
    let row = existing.get(key);
    if (row && entry.scene?.lessonId) scenePlayers.get(row)?.extend(entry.scene);
    if (!row) {
      row = createExplainEntry(entry);
      if (isNewest) {
        added = row;
        // Play a new explanation on its own; older ones wait for a tap.
        if (!explainState.sawScene && !scenePlayers.get(row)?.restored) scenePlayers.get(row)?.play();
      }
    }
    explainKeys.set(row, key);
    return row;
  });
  if (newestScene) explainState.sawScene = true;
  if (working) {
    const row = existing.get('thinking') || createThinking();
    updateThinking(row, progress && !progress.done ? progress : null);
    rows.push(row);
  }
  else if (!shown.length) rows.push(element('p', 'explain-error', 'شعبنهالي مرجعش بحاجة. جرب تاني.'));
  const retained = new Set(rows);
  for (const row of [...body.children]) {
    if (!retained.has(row)) {
      scenePlayers.get(row)?.stop();
      row.remove();
    }
  }
  let next = body.firstElementChild;
  for (const row of rows) {
    if (row === next) next = next.nextElementSibling;
    else body.insertBefore(row, next);
  }
  return added;
}

function createThinking() {
  const row = element('div', 'explain-thinking');
  explainKeys.set(row, 'thinking');
  const face = element('img', 'face');
  face.src = '/dispatch/shaabenhali.png';
  face.alt = '';
  const stage = element('span', 'thinking-stage', 'شعبنهالي بيفكّر');
  stage.dir = 'auto';
  const seconds = element('span', 'thinking-seconds');
  seconds.dir = 'ltr';
  row.append(face, stage, element('span', 'thinking-dots'), seconds);
  // Count the seconds while the row is on screen.
  let shown = false;
  const tick = () => {
    if (row.isConnected) shown = true;
    else if (shown) return;
    const started = Number(row.dataset.started || 0);
    seconds.textContent = started ? `${Math.max(0, Math.round((Date.now() - started) / 1000))}s` : '';
    setTimeout(tick, 1000);
  };
  setTimeout(tick, 0);
  return row;
}

// Shows what شعبنهالي is doing right now on the thinking line.
function updateThinking(row, progress) {
  const stage = row.querySelector('.thinking-stage');
  const text = progress?.text || 'شعبنهالي بيفكّر';
  if (stage.textContent !== text) {
    stage.textContent = text;
    isolateLatin(stage);
    if (!reducedMotion.matches) stage.animate([{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1, transform: 'none' }], { duration: 250 });
  }
  if (progress?.started) row.dataset.started = String(progress.started);
}

function createExplainEntry(entry) {
  if (entry.scene) return createScene(entry.scene);
  if (entry.proposal) return createProposal(entry.proposal);
  if (entry.type === 'tool') return element('p', 'explain-error', entry.title || 'حصلت مشكلة.');
  const message = element('div', 'explain-message');
  message.dataset.role = entry.role;
  const text = element('div', 'explain-text');
  text.dir = 'auto';
  if (entry.role === 'assistant' && typeof entry.html === 'string') {
    text.innerHTML = entry.html;
    for (const code of text.querySelectorAll('pre')) code.tabIndex = 0;
  } else {
    text.textContent = entry.text;
  }
  isolateLatin(text);
  message.append(text);
  return message;
}

// Prepared messages for the thread: nothing goes out until the user taps Send.
function createProposal(proposal) {
  const card = element('div', 'proposal');
  card.dataset.status = proposal.status;
  const heading = {
    ready: 'جاهز يتبعت للـ thread بالإنجليزي:',
    sending: 'بيتبعت للـ thread…',
    sent: 'اتبعت للـ thread:',
    dismissed: 'اتلغى:',
  }[proposal.status] || 'رسالة للـ thread:';
  const label = isolateLatin(element('p', 'proposal-k', heading));
  const quote = element('blockquote', 'proposal-text', proposal.text);
  quote.dir = 'ltr';
  quote.lang = 'en';
  card.append(label, quote);
  if (proposal.status !== 'ready') return card;

  const actions = element('div', 'proposal-actions');
  const send = element('button', 'primary', 'ابعت');
  const edit = element('button', 'secondary', 'عدّل');
  const drop = element('button', 'link', 'مش دلوقتي');
  for (const button of [send, edit, drop]) button.type = 'button';
  let editor = null;
  const answer = async (sendIt) => {
    for (const button of [send, edit, drop]) button.disabled = true;
    page.explainNote.textContent = '';
    try {
      const body = { send: sendIt };
      if (editor) body.text = editor.value;
      await post(`/dispatch/conversations/${encodeURIComponent(explainState.id)}/proposals/${encodeURIComponent(proposal.id)}`, body);
    } catch (error) {
      page.explainNote.textContent = error.message;
    } finally {
      for (const button of [send, edit, drop]) button.disabled = false;
      if (explainState.id) loadExplain(explainState.id, false);
    }
  };
  send.addEventListener('click', () => answer(true));
  drop.addEventListener('click', () => answer(false));
  edit.addEventListener('click', () => {
    if (editor) return;
    editor = element('textarea', 'proposal-editor');
    editor.dir = 'ltr';
    editor.lang = 'en';
    editor.rows = 4;
    editor.maxLength = 4000;
    editor.value = proposal.text;
    editor.setAttribute('aria-label', 'Message for the thread');
    quote.replaceWith(editor);
    edit.hidden = true;
    editor.focus();
  });
  actions.append(send, edit, drop);
  card.append(actions);
  return card;
}

// Arabic words compared loosely: no diacritics or punctuation, one form of
// alef, yeh and teh marbuta.
function normalizeWord(word) {
  return word
    .toLowerCase()
    .replace(/[ً-ٰٟـ]/g, '')
    .replace(/[أإآٱ]/g, 'ا')
    .replace(/ى/g, 'ي')
    .replace(/ة/g, 'ه')
    .replace(/[^\p{L}\p{N}]/gu, '');
}

function sameWord(a, b) {
  if (a === b) return true;
  return a.length > 3 && b.length > 3 && (a.startsWith(b) || b.startsWith(a));
}

// Follows the voice through the steps: each spoken word is matched to the
// next few words of the script, so a skipped or extra word doesn't lose it.
function createNarrator(steps, onWord) {
  const script = [];
  steps.forEach((step, beat) => {
    step.say.split(/\s+/).forEach((raw, word) => {
      const token = normalizeWord(raw);
      if (token) script.push({ token, beat, word });
    });
  });
  let position = 0;
  let pending = '';
  const match = (raw) => {
    const token = normalizeWord(raw);
    if (!token) return;
    for (let index = position; index < Math.min(script.length, position + 8); index += 1) {
      if (sameWord(script[index].token, token)) {
        position = index + 1;
        onWord(script[index].beat, script[index].word, position >= script.length);
        return;
      }
    }
  };
  return {
    feed(text) {
      pending += text;
      const words = pending.split(/\s+/);
      pending = words.pop();
      words.forEach(match);
    },
    flush() {
      if (pending) match(pending);
      pending = '';
    },
    reset() {
      position = 0;
      pending = '';
    },
  };
}

// The diagram under an explanation. Parts are HTML boxes placed by hand;
// lanes, lifelines, arrows and messages are drawn in SVG behind them, so
// every piece can animate in time with the voice.
const SVG_NS = 'http://www.w3.org/2000/svg';
const DIAGRAM = { pad: 12, gap: 10, noteRoom: 10, figure: 42, actorColumn: 84 };
const SETTLE_MS = 3400;
// Colors for ideas, so a part and the words about it share one color.
const IDEA_COLORS = {
  blue: '#58C4DD', teal: '#5CD0B3', green: '#83C167', yellow: '#E8C547',
  orange: '#F0883E', red: '#FC6255', pink: '#D147BD', purple: '#9A72AC',
};
const MOST_ZOOM = 1.8;

function formatNumber(value, decimals) {
  return value.toLocaleString('en-US', { minimumFractionDigits: decimals ? 1 : 0, maximumFractionDigits: decimals ? 1 : 0 });
}

function svgNode(tag, attrs = {}, className) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
  if (className) node.setAttribute('class', className);
  return node;
}

// Links are {from, to, label, style}, or [from, to] in older explanations.
const linkFrom = (link) => (Array.isArray(link) ? link[0] : link.from);
const linkTo = (link) => (Array.isArray(link) ? link[1] : link.to);
const linkLabel = (link) => (Array.isArray(link) ? null : link.label || null);
const linkStyle = (link) => (Array.isArray(link) ? 'solid' : link.style || 'solid');

// The parts a step talks about.
function mentions(step) {
  const ids = [...(step.focus || []), ...Object.keys(step.mark || {}), ...(step.move || [])];
  if (step.note) ids.push(step.note.part);
  for (const message of step.messages || []) ids.push(message.from, message.to);
  ids.push(...(step.zoom || []));
  if (step.morph) ids.push(step.morph.from, step.morph.to);
  if (step.count) ids.push(step.count.part);
  ids.push(...Object.keys(step.values || {}));
  return ids;
}

function settleMs(step) {
  return Math.max(SETTLE_MS, 400 + 900 * (step?.messages?.length || 0) + 900);
}

// Each part's row: below every part that links to it. Parts in a loop keep
// their place in the list.
function ranks(scene) {
  const index = new Map(scene.parts.map((part, at) => [part.id, at]));
  const rank = scene.parts.map(() => 0);
  for (let pass = 0; pass < scene.parts.length; pass += 1) {
    let changed = false;
    for (const link of scene.links || []) {
      const from = index.get(linkFrom(link));
      const to = index.get(linkTo(link));
      if (from === undefined || to === undefined) continue;
      if (rank[from] + 1 > rank[to] && rank[from] + 1 < scene.parts.length) {
        rank[to] = rank[from] + 1;
        changed = true;
      }
    }
    if (!changed) break;
  }
  return rank;
}

const pt = (x, y) => ({ x, y });
const centerOf = (rect) => pt(rect.x + rect.w / 2, rect.y + rect.h / 2);

function cubicPoints(a, c1, c2, b) {
  const points = [];
  for (let step = 0; step <= 24; step += 1) {
    const t = step / 24;
    const u = 1 - t;
    points.push(pt(
      u * u * u * a.x + 3 * u * u * t * c1.x + 3 * u * t * t * c2.x + t * t * t * b.x,
      u * u * u * a.y + 3 * u * u * t * c1.y + 3 * u * t * t * c2.y + t * t * t * b.y,
    ));
  }
  return points;
}

// A curved arrow: down into a box below, sideways to one on the same row,
// and around the outside back up to an earlier one.
function route(a, b, spread, width) {
  const bottom = (rect) => rect.y + rect.h;
  const right = (rect) => rect.x + rect.w;
  if (b.y >= bottom(a) - 2) {
    const start = pt(a.x + a.w / 2 + spread, bottom(a));
    const end = pt(b.x + b.w / 2 + spread * 0.3, b.y - 2);
    const reach = (end.y - start.y) / 2;
    return cubicPoints(start, pt(start.x, start.y + reach), pt(end.x, end.y - reach), end);
  }
  if (a.y >= bottom(b) - 2) {
    const roomRight = width - Math.max(right(a), right(b));
    const roomLeft = Math.min(a.x, b.x);
    if (roomRight >= roomLeft) {
      const side = Math.max(right(a), right(b)) + Math.min(Math.max(roomRight - 4, 8), 34);
      const start = pt(right(a), a.y + a.h / 2);
      const end = pt(right(b) + 2, b.y + b.h / 2);
      return cubicPoints(start, pt(side, start.y), pt(side, end.y), end);
    }
    const side = Math.min(a.x, b.x) - Math.min(Math.max(roomLeft - 4, 8), 34);
    const start = pt(a.x, a.y + a.h / 2);
    const end = pt(b.x - 2, b.y + b.h / 2);
    return cubicPoints(start, pt(side, start.y), pt(side, end.y), end);
  }
  if (b.x >= right(a)) {
    const start = pt(right(a), a.y + a.h / 2);
    const end = pt(b.x - 2, b.y + b.h / 2);
    const reach = (end.x - start.x) / 2;
    return cubicPoints(start, pt(start.x + reach, start.y), pt(end.x - reach, end.y), end);
  }
  const start = pt(a.x, a.y + a.h / 2);
  const end = pt(right(b) + 2, b.y + b.h / 2);
  const reach = (start.x - end.x) / 2;
  return cubicPoints(start, pt(start.x - reach, start.y), pt(end.x + reach, end.y), end);
}

const pathData = (points) => points.map((point, at) => `${at ? 'L' : 'M'}${point.x.toFixed(1)} ${point.y.toFixed(1)}`).join('');

function polyLength(points) {
  let total = 0;
  for (let at = 1; at < points.length; at += 1) total += Math.hypot(points[at].x - points[at - 1].x, points[at].y - points[at - 1].y);
  return total;
}

function pointAlong(points, fraction) {
  const target = polyLength(points) * Math.min(Math.max(fraction, 0), 1);
  let walked = 0;
  for (let at = 1; at < points.length; at += 1) {
    const a = points[at - 1];
    const b = points[at];
    const segment = Math.hypot(b.x - a.x, b.y - a.y);
    if (walked + segment >= target) {
      const t = segment ? (target - walked) / segment : 0;
      return pt(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
    }
    walked += segment;
  }
  return points[points.length - 1];
}

function arrowheadPath(tip, from, size, open) {
  const angle = Math.atan2(tip.y - from.y, tip.x - from.x);
  const wing = (turn) => pt(tip.x - size * Math.cos(angle + turn), tip.y - size * Math.sin(angle + turn));
  const [a, b] = [wing(0.45), wing(-0.45)];
  return open
    ? `M${a.x} ${a.y}L${tip.x} ${tip.y}L${b.x} ${b.y}`
    : `M${tip.x} ${tip.y}L${a.x} ${a.y}L${b.x} ${b.y}Z`;
}

const easeInOut = (t) => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);

// Runs `frame(t)` from 0 to 1 over `duration`, after `delay`.
function tween(duration, delay, frame) {
  let stopped = false;
  const start = performance.now() + delay;
  const tick = (now) => {
    if (stopped) return;
    const t = Math.min(Math.max((now - start) / duration, 0), 1);
    frame(t);
    if (t < 1) requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return () => { stopped = true; };
}

// A canvas object's outline in canvas units around `center`, and whether it
// is closed. Text has none.
function canvasOutline(part, center) {
  const [cx, cy] = center;
  const [width, height] = part.size || [0, 0];
  const ring = (rx, ry, count) => Array.from({ length: count }, (_, at) => {
    const angle = (at / count) * Math.PI * 2;
    return [cx + rx * Math.cos(angle), cy + ry * Math.sin(angle)];
  });
  const [ax, ay] = part.at || [0, 0];
  const moved = (points) => points.map(([x, y]) => [x - ax + cx, y - ay + cy]);
  switch (part.draw) {
    case 'circle': { const r = width > 0 ? width / 2 : 0.6; return { points: ring(r, r, 64), closed: true }; }
    case 'dot': return { points: ring(0.09, 0.09, 24), closed: true };
    case 'box': {
      const w = width > 0 ? width : 2;
      const h = height > 0 ? height : 1;
      const corners = [[cx - w / 2, cy + h / 2], [cx + w / 2, cy + h / 2], [cx + w / 2, cy - h / 2], [cx - w / 2, cy - h / 2]];
      const points = [];
      for (let side = 0; side < 4; side += 1) {
        const [a, b] = [corners[side], corners[(side + 1) % 4]];
        for (let step = 0; step < 16; step += 1) points.push([a[0] + ((b[0] - a[0]) * step) / 16, a[1] + ((b[1] - a[1]) * step) / 16]);
      }
      return { points, closed: true };
    }
    case 'line':
    case 'arrow': {
      const start = part.at || [0, 0];
      const end = part.to || [start[0] + 2, start[1]];
      return { points: moved([start, end]), closed: false };
    }
    case 'curve': return (part.points || []).length >= 2 ? { points: moved(part.points), closed: false } : null;
    default: return null;
  }
}

// The same path as evenly spaced points, so two outlines can blend.
function resamplePath(points, count, closed) {
  const path = closed && points.length ? [...points, points[0]] : points;
  if (path.length < 2) return Array.from({ length: count }, () => path[0] || pt(0, 0));
  return Array.from({ length: count }, (_, at) => pointAlong(path, at / Math.max(count - 1, 1)));
}

function trimPath(points, fraction) {
  if (fraction >= 1) return points;
  const target = polyLength(points) * Math.max(fraction, 0);
  const out = [points[0]];
  let walked = 0;
  for (let at = 1; at < points.length; at += 1) {
    const [a, b] = [points[at - 1], points[at]];
    const segment = Math.hypot(b.x - a.x, b.y - a.y);
    if (walked + segment >= target) {
      const t = segment ? (target - walked) / segment : 0;
      out.push(pt(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
      return out;
    }
    walked += segment;
    out.push(b);
  }
  return out;
}

// The round step (1, 2, 2.5 or 5 times a power of ten) at or above `raw`.
function niceStep(raw) {
  if (!(raw > 0) || !Number.isFinite(raw)) return 1;
  const power = 10 ** Math.floor(Math.log10(raw));
  return [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].map((factor) => factor * power).find((step) => step >= raw - 1e-9) ?? 10 * power;
}

// A curve resampled to evenly spaced points along its own x range, so two
// curves can blend point by point.
function resample(points, count) {
  if (!points?.length) return [];
  const [first, last] = [points[0], points[points.length - 1]];
  return Array.from({ length: count }, (_, at) => {
    const x = first[0] + ((last[0] - first[0]) * at) / Math.max(count - 1, 1);
    let after = points.findIndex((point) => point[0] >= x);
    if (after < 0) after = points.length - 1;
    const [a, b] = [points[Math.max(after - 1, 0)], points[after]];
    const t = b[0] > a[0] ? (x - a[0]) / (b[0] - a[0]) : 0;
    return [x, a[1] + (b[1] - a[1]) * t];
  });
}

function partShape(scene, part) {
  switch (scene.kind) {
    case 'usecase': return part.shape === 'actor' ? 'actor' : 'ellipse';
    case 'sequence': return part.shape === 'actor' ? 'actor' : 'box';
    case 'state': return 'pill';
    case 'class': return 'class';
    case 'layers': return 'layer';
    case 'steps': return 'step';
    case 'chart': return 'bar';
    case 'code': return 'code';
    case 'git': return 'commit';
    case 'journey': return 'layer';
    case 'timeline': return 'span';
    case 'tree': return 'layer';
    case 'checklist': return 'check';
    case 'data': return 'field';
    case 'stack': return 'frame';
    case 'plot': return 'legend';
    case 'canvas': return 'object';
    case 'files': return 'file';
    default: return 'box';
  }
}

function actorFigure() {
  const figure = svgNode('svg', { viewBox: '0 0 30 42', width: 30, height: 42, 'aria-hidden': 'true' }, 'actor-figure');
  figure.append(
    svgNode('circle', { cx: 15, cy: 8, r: 7 }),
    svgNode('path', { d: 'M15 15V30M4 21L15 19L26 21M6 40L15 30L24 40' }, 'actor-body'),
  );
  return figure;
}

function createPart(part, shape) {
  const node = element('div', `part part--${shape}`);
  node.dataset.part = part.id;
  if (IDEA_COLORS[part.color]) {
    node.style.setProperty('--idea', IDEA_COLORS[part.color]);
    node.dataset.idea = part.color;
  }
  if (shape === 'field' || shape === 'legend') {
    if (shape === 'legend') node.append(element('span', 'legend-swatch'));
    const key = element('span', 'part-label', part.label);
    key.dir = shape === 'field' ? 'ltr' : 'auto';
    if (shape === 'legend') isolateLatin(key);
    node.append(key);
    if (shape === 'field') {
      const value = element('span', 'field-value', part.term || '');
      value.dir = 'ltr';
      node.append(value);
    }
    const note = element('span', 'part-note');
    note.hidden = true;
    node.append(note);
    return node;
  }
  if (shape === 'frame') {
    const name = element('span', 'part-label', part.label);
    name.dir = 'ltr';
    node.append(name);
    if (part.term) {
      const where = element('span', 'part-term', part.term);
      where.dir = 'ltr';
      node.append(where);
    }
    const note = element('span', 'part-note');
    note.hidden = true;
    node.append(note);
    return node;
  }
  if (shape === 'code') {
    const number = element('span', 'code-number', part.line ? String(part.line) : '');
    const code = element('span', 'part-label', part.label);
    code.dir = 'ltr';
    node.append(number, code);
    const note = element('span', 'part-note');
    note.hidden = true;
    node.append(note);
    return node;
  }
  if (shape === 'check') {
    const box = svgNode('svg', { viewBox: '0 0 18 18', width: 18, height: 18, 'aria-hidden': 'true' }, 'check-box');
    box.append(svgNode('rect', { x: 1, y: 1, width: 16, height: 16, rx: 4 }), svgNode('path', { d: 'M4.5 9.5L7.5 12.5L13.5 5.5' }, 'check-tick'), svgNode('path', { d: 'M5 5L13 13M13 5L5 13' }, 'check-cross'));
    node.append(box);
  }
  if (shape === 'commit') node.append(element('span', 'commit-dot'));
  if (shape === 'bar' || shape === 'span') {
    const name = element('div', 'bar-name');
    const label = isolateLatin(element('span', 'part-label', part.label));
    label.dir = 'auto';
    name.append(label);
    if (part.term) {
      const term = element('span', 'part-term', part.term);
      term.dir = 'auto';
      name.append(term);
    }
    const track = element('div', shape === 'span' ? 'span-track' : 'bar-track');
    if (shape === 'span') track.append(element('div', 'span-bar'), element('span', 'span-number'));
    else track.append(element('div', 'bar-fill'), element('span', 'bar-number'));
    node.append(name, track);
    return node;
  }
  if (shape === 'actor') node.append(actorFigure());
  if (shape === 'class' && part.term) {
    const name = element('span', 'part-name', part.term);
    name.dir = 'ltr';
    node.append(name, isolateLatin(element('span', 'part-sub', part.label)));
  } else {
    const label = element('span', 'part-label', part.label);
    label.dir = shape === 'file' ? 'ltr' : 'auto';
    if (shape !== 'file') isolateLatin(label);
    node.append(label);
    if (part.term && shape !== 'file') {
      const term = element('span', 'part-term', part.term);
      term.dir = 'ltr';
      node.append(term);
    }
  }
  if (shape === 'class' && part.fields?.length) {
    const fields = element('div', 'part-fields');
    fields.dir = 'ltr';
    for (const field of part.fields) fields.append(element('span', null, field));
    node.append(fields);
  }
  if (shape === 'file' && part.term) {
    const badge = element('span', 'part-badge', part.term);
    badge.dir = 'ltr';
    const change = part.term.toLowerCase();
    badge.dataset.change = /add|new|creat/.test(change) ? 'added' : /delet|remov/.test(change) ? 'deleted' : 'changed';
    node.append(badge);
  }
  if (shape === 'check') {
    const text = element('div', 'check-text');
    text.append(...node.querySelectorAll(':scope > .part-label, :scope > .part-term'));
    node.append(text);
  }
  const note = element('span', 'part-note');
  note.dir = 'auto';
  note.hidden = true;
  node.append(note);
  return node;
}

function createDiagram(scene) {
  const stage = element('div', 'scene-stage');
  stage.dataset.kind = scene.kind;
  const back = svgNode('svg', { 'aria-hidden': 'true' }, 'scene-back');
  const labels = element('div', 'scene-labels');
  const fx = svgNode('svg', { 'aria-hidden': 'true' }, 'scene-fx');
  // Everything moves together under the camera.
  const world = element('div', 'scene-world');
  const index = new Map(scene.parts.map((part, at) => [part.id, at]));
  const shapes = scene.parts.map((part) => partShape(scene, part));
  const nodes = scene.parts.map((part, at) => createPart(part, shapes[at]));
  world.append(back, labels, ...nodes, fx);
  stage.append(world);

  // Morphs: the part another turns into waits unseen until then; the old
  // part is gone after.
  const morphInto = scene.parts.map(() => null);
  const goneAt = scene.parts.map(() => null);
  scene.steps.forEach((step, at) => {
    if (!step.morph) return;
    const from = index.get(step.morph.from);
    const to = index.get(step.morph.to);
    if (from === undefined || to === undefined || from === to) return;
    morphInto[to] = { step: at, from };
    if (goneAt[from] === null) goneAt[from] = at;
  });
  scene.steps.forEach((step, at) => {
    for (const id of step.fade || []) {
      const part = index.get(id);
      if (part !== undefined && goneAt[part] === null) goneAt[part] = at;
    }
  });
  const fadesAt = (part) => scene.steps.findIndex((step) => (step.fade || []).includes(scene.parts[part].id));
  const gone = (part, step) => goneAt[part] !== null && goneAt[part] <= step;
  const unborn = (part, step) => morphInto[part] !== null && step < morphInto[part].step;
  const valueAt = (part, step) => {
    for (let at = Math.min(step, scene.steps.length - 1); at >= 0; at -= 1) {
      const value = scene.steps[at].values?.[scene.parts[part].id];
      if (value !== undefined) return value;
    }
    return scene.parts[part].value || 0;
  };
  const allValues = [...scene.parts.map((part) => part.value || 0), ...scene.steps.flatMap((step) => Object.values(step.values || {}))];
  const most = Math.max(...allValues, Number.EPSILON);
  const decimals = allValues.some((value) => value % 1 !== 0);

  // When each part first shows up, and its place among the parts that show
  // up with it, so they pop in one after another.
  // In these kinds the whole picture matters from the start; only a part a
  // morph brings in waits for its step.
  const whole = ['code', 'checklist', 'tree', 'journey', 'timeline', 'data', 'stack'].includes(scene.kind);
  const morphTargets = scene.steps.map((step) => step.morph?.to).filter(Boolean);
  const first = scene.parts.map((part) => {
    if (whole && !morphTargets.includes(part.id)) return null;
    const at = scene.steps.findIndex((step) => mentions(step).includes(part.id));
    return at < 0 ? null : at;
  });
  const counts = new Map();
  // A stack builds up from the bottom: the entry point first.
  const stagger = first.map((step, at) => {
    if (scene.kind === 'stack') return (first.length - 1 - at) * 2;
    const count = counts.get(step) || 0;
    counts.set(step, count + 1);
    return count;
  });
  const visibleAt = (part, step) => first[part] === null || first[part] <= step;
  const appearsAt = (part, step) => (first[part] === null ? step === 0 : first[part] === step);

  let layout = null;
  let laidOutWidth = 0;
  let current = 0;
  let stops = [];
  const stopAll = () => {
    stops.forEach((stop) => stop());
    stops = [];
    fx.replaceChildren();
    labels.querySelectorAll('.carry-tag').forEach((tag) => tag.remove());
  };

  const measure = (node, width) => {
    node.style.width = `${width}px`;
    return { w: width, h: node.offsetHeight };
  };
  const place = (at, x, y, size) => ({ part: at, x, y, w: size.w, h: size.h });

  function rowsLayout(width, widest) {
    const rank = ranks(scene);
    const rows = [];
    rank.forEach((row, at) => (rows[row] ||= []).push(at));
    const labelled = (scene.links || []).some((link) => linkLabel(link));
    const rowGap = labelled ? 54 : 40;
    const boxes = [];
    const start = scene.kind === 'state';
    let y = DIAGRAM.pad + DIAGRAM.noteRoom + (start ? 26 : 0);
    for (const row of rows.filter(Boolean)) {
      const count = row.length;
      const boxWidth = Math.min(widest, (width - DIAGRAM.pad * 2 - (count - 1) * DIAGRAM.gap) / count);
      const sizes = row.map((at) => measure(nodes[at], boxWidth));
      const height = Math.max(...sizes.map((size) => size.h));
      const total = count * boxWidth + (count - 1) * DIAGRAM.gap;
      const right = width / 2 + total / 2;
      row.forEach((at, column) => {
        const x = right - (column + 1) * boxWidth - column * DIAGRAM.gap;
        boxes[at] = place(at, x, y + (height - sizes[column].h) / 2, sizes[column]);
      });
      y += height + rowGap;
    }
    const firstRow = rows.find(Boolean);
    const startDot = start && firstRow ? pt(boxes[firstRow[0]].x + boxes[firstRow[0]].w / 2, DIAGRAM.pad + 6) : null;
    return { boxes, height: y - rowGap + DIAGRAM.pad, start: startDot };
  }

  function swimlaneLayout(width) {
    const groups = scene.groups || [];
    const laneCount = Math.max(groups.length, 1);
    const laneWidth = (width - DIAGRAM.pad * 2) / laneCount;
    const laneOf = scene.parts.map((part) => Math.max(0, groups.findIndex((group) => group.id === part.group)));
    const rank = ranks(scene);
    const order = scene.parts.map((_, at) => at).sort((a, b) => rank[a] - rank[b] || a - b);
    const row = [];
    const taken = new Set();
    for (const at of order) {
      let placed = 0;
      for (const link of scene.links || []) {
        if (index.get(linkTo(link)) !== at) continue;
        const from = index.get(linkFrom(link));
        if (row[from] !== undefined) placed = Math.max(placed, row[from] + 1);
      }
      while (taken.has(`${laneOf[at]}:${placed}`)) placed += 1;
      taken.add(`${laneOf[at]}:${placed}`);
      row[at] = placed;
    }
    const sizes = nodes.map((node) => measure(node, laneWidth - 14));
    const heights = [];
    row.forEach((r, at) => { heights[r] = Math.max(heights[r] || 0, sizes[at].h); });
    const header = 30;
    const tops = [];
    let y = DIAGRAM.pad + header + DIAGRAM.noteRoom + 6;
    for (let r = 0; r < heights.length; r += 1) {
      tops[r] = y;
      y += (heights[r] || 0) + 30;
    }
    const bottom = y - 30 + DIAGRAM.pad;
    const laneX = (lane) => width - DIAGRAM.pad - (lane + 1) * laneWidth;
    const boxes = scene.parts.map((_, at) => place(at, laneX(laneOf[at]) + 7, tops[row[at]] + (heights[row[at]] - sizes[at].h) / 2, sizes[at]));
    const lanes = groups.map((group, lane) => ({ x: laneX(lane), y: DIAGRAM.pad, w: laneWidth, h: bottom - DIAGRAM.pad, label: group.label, header }));
    return { boxes, lanes, height: bottom + DIAGRAM.pad };
  }

  function sequenceLayout(width) {
    const count = Math.max(scene.parts.length, 1);
    const column = (width - DIAGRAM.pad * 2) / count;
    const center = (at) => width - DIAGRAM.pad - column * (at + 0.5);
    const headerWidth = Math.min(column - 8, 170);
    const top = DIAGRAM.pad + DIAGRAM.noteRoom;
    const sizes = nodes.map((node) => measure(node, headerWidth));
    const header = Math.max(...sizes.map((size) => size.h));
    const boxes = sizes.map((size, at) => place(at, center(at) - headerWidth / 2, shapes[at] === 'actor' ? top : top + header - size.h, size));
    let y = top + header + 18;
    const messages = [];
    scene.steps.forEach((step, stepIndex) => {
      (step.messages || []).forEach((message, order) => {
        const from = index.get(message.from);
        const to = index.get(message.to);
        if (from === undefined || to === undefined) return;
        const x1 = center(from);
        const x2 = center(to);
        const self = from === to;
        const outward = x1 - 40 >= DIAGRAM.pad ? -1 : 1;
        const labelWidth = self ? Math.min(Math.max(column, 90), 160) : Math.min(Math.max(Math.abs(x1 - x2) - 10, 90), width - DIAGRAM.pad * 2);
        const label = element('div', 'message-label', message.text);
        label.dir = 'auto';
        if (!/[֐-ࣿ]/.test(message.text)) label.classList.add('code');
        label.style.width = `${labelWidth}px`;
        labels.append(label);
        const labelHeight = label.offsetHeight;
        const middle = self ? x1 + outward * (labelWidth / 2 + 30) : (x1 + x2) / 2;
        const left = Math.min(Math.max(middle - labelWidth / 2, DIAGRAM.pad), width - DIAGRAM.pad - labelWidth);
        const arrowY = y + labelHeight + 5;
        const side = x1 + outward * 26;
        const points = self
          ? [pt(x1, arrowY - 8), pt(side, arrowY - 8), pt(side, arrowY + 8), pt(x1, arrowY + 8)]
          : [pt(x1, arrowY), pt(x2, arrowY)];
        messages.push({ step: stepIndex, order, points, label, labelRect: { x: left, y, w: labelWidth }, reply: !!message.reply, self });
        y += labelHeight + (self ? 30 : 20);
      });
    });
    const bottom = y + 6;
    const lifelines = scene.parts.map((_, at) => ({ part: at, x: center(at), top: top + header + 2, bottom }));
    return { boxes, messages, lifelines, height: bottom + DIAGRAM.pad };
  }

  function usecaseLayout(width) {
    const actors = scene.parts.map((_, at) => at).filter((at) => shapes[at] === 'actor');
    const cases = scene.parts.map((_, at) => at).filter((at) => shapes[at] !== 'actor');
    const right = actors.filter((_, order) => order % 2 === 0);
    const left = actors.filter((_, order) => order % 2 === 1);
    const leftEdge = DIAGRAM.pad + (left.length ? DIAGRAM.actorColumn : 0);
    const rightEdge = width - DIAGRAM.pad - DIAGRAM.actorColumn;
    const system = scene.groups?.[0]?.label || null;
    let y = DIAGRAM.pad + DIAGRAM.noteRoom + (system ? 22 : 0);
    const ellipseWidth = Math.min(Math.max(rightEdge - leftEdge - 24, 100), 260);
    const middle = (leftEdge + rightEdge) / 2;
    const isCase = (id) => cases.some((at) => scene.parts[at].id === id);
    const caseGap = (scene.links || []).some((link) => isCase(linkFrom(link)) && isCase(linkTo(link))) ? 30 : 12;
    const boxes = [];
    for (const at of cases) {
      const size = measure(nodes[at], ellipseWidth);
      boxes[at] = place(at, middle - ellipseWidth / 2, y, size);
      y += size.h + caseGap;
    }
    const boundaryBottom = y - caseGap + 10;
    let bottom = boundaryBottom;
    for (const [column, x] of [[right, width - DIAGRAM.pad - DIAGRAM.actorColumn + 4], [left, DIAGRAM.pad + 4]]) {
      const wanted = column.map((at, order) => {
        const linked = (scene.links || []).flatMap((link) => {
          const other = index.get(linkFrom(link)) === at ? linkTo(link) : index.get(linkTo(link)) === at ? linkFrom(link) : null;
          const box = other === null ? null : boxes[index.get(other)];
          return box ? [box.y + box.h / 2] : [];
        });
        const size = measure(nodes[at], DIAGRAM.actorColumn - 8);
        const top = linked.length ? linked.reduce((a, b) => a + b, 0) / linked.length - DIAGRAM.figure * 0.55 : DIAGRAM.pad + order * 80;
        return { at, size, top };
      }).sort((a, b) => a.top - b.top);
      let free = DIAGRAM.pad;
      for (const { at, size, top } of wanted) {
        const placedTop = Math.max(top, free);
        free = placedTop + size.h + 12;
        bottom = Math.max(bottom, placedTop + size.h);
        boxes[at] = place(at, x, placedTop, size);
      }
    }
    return {
      boxes,
      boundary: { x: leftEdge, y: DIAGRAM.pad, w: rightEdge - leftEdge, h: boundaryBottom - DIAGRAM.pad, label: system },
      height: bottom + DIAGRAM.pad,
    };
  }


  const BRANCH_COLORS = [IDEA_COLORS.blue, IDEA_COLORS.green, IDEA_COLORS.orange, IDEA_COLORS.purple];
  const branchOf = scene.parts.map((part) => Math.max(0, (scene.groups || []).findIndex((group) => group.id === part.group)));

  function codeLayout(width) {
    const top = DIAGRAM.pad + DIAGRAM.noteRoom + 6;
    const boxes = [];
    let row = 0;
    scene.parts.forEach((part, at) => {
      const morph = morphInto[at];
      const y = morph && morph.from < at && boxes[morph.from] ? boxes[morph.from].y : top + (row++) * 22;
      boxes[at] = place(at, DIAGRAM.pad, y, measure(nodes[at], width - DIAGRAM.pad * 2));
    });
    const bottom = top + row * 22;
    return { boxes, panel: { x: DIAGRAM.pad, y: top - 6, w: width - DIAGRAM.pad * 2, h: bottom - top + 12, gutter: scene.kind === 'code' }, height: bottom + 6 + DIAGRAM.pad };
  }

  function curveColor(at) {
    const order = ['blue', 'orange', 'green', 'purple', 'pink', 'teal'];
    return IDEA_COLORS[scene.parts[at].color] || IDEA_COLORS[order[at % order.length]];
  }

  function plotLayout(width) {
    const all = scene.parts.flatMap((part) => part.points || []);
    let [xLow, xHigh] = [Math.min(...all.map((point) => point[0])), Math.max(...all.map((point) => point[0]))];
    let [yLow, yHigh] = [Math.min(...all.map((point) => point[1])), Math.max(...all.map((point) => point[1]))];
    if (!Number.isFinite(xLow) || xHigh <= xLow) [xLow, xHigh] = [0, 1];
    if (!Number.isFinite(yLow) || yHigh <= yLow) [yLow, yHigh] = [0, 1];
    if (yLow > 0) yLow = 0;
    const yStep = niceStep(((yHigh - yLow) * 1.05) / 4);
    const yTicks = Math.max(Math.ceil((yHigh * 1.02 - yLow) / yStep), 1);
    yHigh = yLow + yStep * yTicks;
    const rect = { x: DIAGRAM.pad + 40, y: DIAGRAM.pad + DIAGRAM.noteRoom + 16, w: width - DIAGRAM.pad * 2 - 48, h: Math.min(Math.max(width * 0.45, 140), 220) };
    let y = rect.y + rect.h + 46;
    let right = width - DIAGRAM.pad;
    const boxes = [];
    nodes.forEach((node, at) => {
      node.style.width = 'auto';
      const size = { w: node.offsetWidth + 2, h: node.offsetHeight };
      if (right - size.w < DIAGRAM.pad) { right = width - DIAGRAM.pad; y += 26; }
      boxes[at] = place(at, right - size.w, y, size);
      right -= size.w + 10;
    });
    return { boxes, plot: { rect, x: [xLow, xHigh], y: [yLow, yHigh], yTicks }, height: y + 22 + DIAGRAM.pad };
  }

  function gitLayout(width) {
    const branches = Math.max((scene.groups || []).length, 1);
    const column = (branch) => width - DIAGRAM.pad - 10 - branch * 24;
    const rank = ranks(scene);
    const order = scene.parts.map((_, at) => at).sort((a, b) => rank[a] - rank[b] || a - b);
    const tags = [];
    let tagRight = width - DIAGRAM.pad;
    (scene.groups || []).forEach((group, branch) => {
      const tag = element('div', 'branch-tag', group.label);
      tag.style.setProperty('--branch', BRANCH_COLORS[branch % 4]);
      labels.append(tag);
      tag.style.left = `${tagRight - tag.offsetWidth}px`;
      tag.style.top = `${DIAGRAM.pad}px`;
      tagRight -= tag.offsetWidth + 6;
      tags.push(tag);
    });
    let y = DIAGRAM.pad + 18 + DIAGRAM.noteRoom + 8;
    const textWidth = column(branches - 1) - 16 - DIAGRAM.pad;
    const boxes = [];
    for (const at of order) {
      nodes[at].style.paddingRight = `${width - DIAGRAM.pad * 2 - textWidth}px`;
      nodes[at].style.setProperty('--branch', BRANCH_COLORS[branchOf[at] % 4]);
      const size = measure(nodes[at], width - DIAGRAM.pad * 2);
      nodes[at].style.setProperty('--dot-x', `${column(branchOf[at]) - DIAGRAM.pad}px`);
      boxes[at] = place(at, DIAGRAM.pad, y, size);
      y += size.h + 6;
    }
    const center = (box) => pt(column(branchOf[box.part]), box.y + box.h / 2);
    const branchLines = (scene.groups || []).map((_, branch) => {
      const rows = boxes.filter((box) => box && branchOf[box.part] === branch).map((box) => box.y + box.h / 2);
      return rows.length ? { x: column(branch), top: Math.min(...rows), bottom: Math.max(...rows), color: BRANCH_COLORS[branch % 4] } : null;
    }).filter(Boolean);
    const edges = (scene.links || []).flatMap((link) => {
      const a = boxes[index.get(linkFrom(link))];
      const b = boxes[index.get(linkTo(link))];
      if (!a || !b) return [];
      const [p, q] = [center(a), center(b)];
      const reach = (q.y - p.y) / 2;
      const points = Math.abs(p.x - q.x) < 1 ? [p, q] : cubicPoints(p, pt(p.x, p.y + reach), pt(q.x, q.y - reach), q);
      return [{ from: a.part, to: b.part, points, label: null, style: 'solid', arrow: false, color: BRANCH_COLORS[branchOf[a.part] % 4] }];
    });
    return { boxes, edges, branchLines, height: y - 6 + DIAGRAM.pad };
  }

  function journeyLayout(width) {
    const track = width - DIAGRAM.pad - 12;
    let y = DIAGRAM.pad + DIAGRAM.noteRoom;
    const boxes = nodes.map((node, at) => {
      const box = place(at, DIAGRAM.pad, y, measure(node, track - 26 - DIAGRAM.pad));
      y += box.h + 22;
      return box;
    });
    return { boxes, track, height: y - 22 + DIAGRAM.pad };
  }

  function timelineBounds() {
    const starts = scene.parts.map((part) => part.start).filter((value) => value !== undefined);
    const ends = [...scene.parts.map((part) => part.end).filter((value) => value !== undefined), ...scene.steps.flatMap((step) => Object.values(step.values || {}))];
    const firstTime = Math.min(...starts);
    const lastTime = Math.max(...ends);
    return Number.isFinite(firstTime) && Number.isFinite(lastTime) && lastTime > firstTime ? [firstTime, lastTime] : [0, 1];
  }

  function timelineLayout(width) {
    const result = stackLayout(width, 6);
    const axisY = result.height - DIAGRAM.pad + 8;
    const [firstTime, lastTime] = timelineBounds();
    const left = DIAGRAM.pad;
    const right = DIAGRAM.pad + (width - DIAGRAM.pad * 2) * 0.64 - 8;
    const fraction = firstTime % 1 !== 0 || lastTime % 1 !== 0;
    const ticks = [0, 1, 2, 3, 4].map((tick) => {
      const time = firstTime + ((lastTime - firstTime) * tick) / 4;
      return { x: right - ((right - left) * tick) / 4, text: formatNumber(time, fraction) };
    });
    return { ...result, axis: { left, right, y: axisY, ticks }, height: axisY + 22 + DIAGRAM.pad };
  }

  function treeLayout(width) {
    const parent = scene.parts.map(() => null);
    for (const link of scene.links || []) {
      const from = index.get(linkFrom(link));
      const to = index.get(linkTo(link));
      if (from !== undefined && to !== undefined && from !== to && parent[to] === null) parent[to] = from;
    }
    const order = [];
    const depth = scene.parts.map(() => 0);
    const visit = (part, level) => {
      if (order.includes(part) || level > 8) return;
      order.push(part);
      depth[part] = level;
      parent.forEach((of, child) => { if (of === part) visit(child, level + 1); });
    };
    parent.forEach((of, part) => { if (of === null) visit(part, 0); });
    scene.parts.forEach((_, part) => visit(part, 0));
    const indent = 22;
    let y = DIAGRAM.pad + DIAGRAM.noteRoom;
    const boxes = [];
    for (const part of order) {
      const inset = Math.min(depth[part], 5) * indent;
      boxes[part] = place(part, DIAGRAM.pad, y, measure(nodes[part], width - DIAGRAM.pad * 2 - inset));
      y += boxes[part].h + 6;
    }
    const edges = parent.flatMap((from, child) => {
      if (from === null) return [];
      const a = boxes[from];
      const b = boxes[child];
      const x = a.x + a.w - indent / 2;
      return [{ from, to: child, points: [pt(x, a.y + a.h), pt(x, b.y + b.h / 2), pt(b.x + b.w, b.y + b.h / 2)], label: null, style: 'solid', arrow: false }];
    });
    return { boxes, edges, height: y - 6 + DIAGRAM.pad };
  }

  function stackLayout(width, gap) {
    let y = DIAGRAM.pad + DIAGRAM.noteRoom;
    const boxes = nodes.map((node, at) => {
      const box = place(at, DIAGRAM.pad, y, measure(node, width - DIAGRAM.pad * 2));
      y += box.h + gap;
      return box;
    });
    return { boxes, height: y - gap + DIAGRAM.pad };
  }

  function stepsLayout(width) {
    const rail = width - DIAGRAM.pad - 9;
    let y = DIAGRAM.pad + DIAGRAM.noteRoom;
    const boxes = nodes.map((node, at) => {
      const box = place(at, DIAGRAM.pad, y, measure(node, rail - 18 - DIAGRAM.pad));
      y += box.h + DIAGRAM.gap;
      return box;
    });
    return { boxes, rail, height: y - DIAGRAM.gap + DIAGRAM.pad };
  }

  function compareLayout(width) {
    const column = (width - DIAGRAM.pad * 2 - 30) / 2;
    const top = DIAGRAM.pad + 22 + DIAGRAM.noteRoom;
    const boxes = [];
    let bottom = top;
    let firstHeight = 0;
    // Before on the right, where reading starts; after on the left.
    for (const [side, x] of [['before', width - DIAGRAM.pad - column], ['after', DIAGRAM.pad]]) {
      let y = top;
      scene.parts.forEach((part, at) => {
        if (part.side !== side) return;
        const size = measure(nodes[at], column);
        if (y === top) firstHeight = Math.max(firstHeight, size.h);
        boxes[at] = place(at, x, y, size);
        y += size.h + DIAGRAM.gap;
      });
      bottom = Math.max(bottom, y - DIAGRAM.gap);
    }
    return {
      boxes,
      headings: [
        { x: width - DIAGRAM.pad - column, y: DIAGRAM.pad, w: column, text: 'قبل' },
        { x: DIAGRAM.pad, y: DIAGRAM.pad, w: column, text: 'بعد' },
      ],
      compareArrow: pt(width / 2, top + firstHeight / 2),
      height: bottom + DIAGRAM.pad,
    };
  }

  // Where a line toward `toward` leaves a part.
  function anchor(box, toward) {
    const center = centerOf(box);
    if (shapes[box.part] === 'actor') {
      const body = pt(center.x, box.y + DIAGRAM.figure * 0.55);
      return pt(body.x + (toward.x >= body.x ? 13 : -13), body.y);
    }
    if (shapes[box.part] === 'ellipse') {
      const rx = box.w / 2;
      const ry = box.h / 2;
      const dx = toward.x - center.x;
      const dy = toward.y - center.y;
      const scale = Math.min(1 / Math.max(Math.sqrt((dx / rx) ** 2 + (dy / ry) ** 2), 1e-6), 1);
      return pt(center.x + dx * scale, center.y + dy * scale);
    }
    return center;
  }

  function linkEdges(boxes, width) {
    const downward = new Map();
    const below = (a, b) => b.y >= a.y + a.h - 2;
    for (const link of scene.links || []) {
      const a = boxes[index.get(linkFrom(link))];
      const b = boxes[index.get(linkTo(link))];
      if (a && b && below(a, b)) downward.set(a.part, { taken: 0, count: (downward.get(a.part)?.count || 0) + 1 });
    }
    return (scene.links || []).flatMap((link) => {
      const a = boxes[index.get(linkFrom(link))];
      const b = boxes[index.get(linkTo(link))];
      if (!a || !b) return [];
      const usecase = scene.kind === 'usecase';
      let points;
      if (usecase || a === b) {
        points = [anchor(a, centerOf(b)), anchor(b, centerOf(a))];
      } else {
        let spread = 0;
        const out = downward.get(a.part);
        if (out && below(a, b)) {
          spread = Math.min(Math.max((out.taken - (out.count - 1) / 2) * 16, -a.w / 3), a.w / 3);
          out.taken += 1;
        }
        points = route(a, b, spread, width);
      }
      const actor = shapes[a.part] === 'actor' || shapes[b.part] === 'actor';
      return [{ from: a.part, to: b.part, points, label: linkLabel(link), style: linkStyle(link), arrow: !(usecase && actor) }];
    });
  }

  // Lays everything out at the stage's width and draws what sits behind the
  // parts. States are applied by `show`.
  function relayout() {
    const width = stage.clientWidth;
    if (!width) return false;
    laidOutWidth = width;
    stopAll();
    labels.replaceChildren();
    back.replaceChildren();
    let result;
    switch (scene.kind) {
      case 'flow': result = rowsLayout(width, 240); break;
      case 'class': result = rowsLayout(width, 250); break;
      case 'state': result = rowsLayout(width, 210); break;
      case 'swimlane': result = swimlaneLayout(width); break;
      case 'sequence': result = sequenceLayout(width); break;
      case 'usecase': result = usecaseLayout(width); break;
      case 'layers': result = stackLayout(width, 8); break;
      case 'files': result = stackLayout(width, 6); break;
      case 'chart': result = stackLayout(width, 4); break;
      case 'code': result = codeLayout(width); break;
      case 'data': result = codeLayout(width); break;
      case 'stack': result = stackLayout(width, 5); break;
      case 'plot': result = plotLayout(width); break;
      case 'canvas': {
        const rect = { x: DIAGRAM.pad, y: DIAGRAM.pad, w: width - DIAGRAM.pad * 2, h: ((width - DIAGRAM.pad * 2) * 9) / 16 };
        result = { boxes: [], stage: fitStage(rect), height: rect.y + rect.h + DIAGRAM.pad };
        break;
      }
      case 'git': result = gitLayout(width); break;
      case 'journey': result = journeyLayout(width); break;
      case 'timeline': result = timelineLayout(width); break;
      case 'tree': result = treeLayout(width); break;
      case 'checklist': result = stackLayout(width, 6); break;
      case 'steps': result = stepsLayout(width); break;
      case 'compare': result = compareLayout(width); break;
      default: result = { boxes: [], height: 0 };
    }
    stage.style.height = `${result.height}px`;
    world.style.height = `${result.height}px`;
    back.setAttribute('viewBox', `0 0 ${width} ${result.height}`);
    fx.setAttribute('viewBox', `0 0 ${width} ${result.height}`);
    result.boxes.forEach((box, at) => {
      if (!box) return;
      nodes[at].style.left = `${box.x}px`;
      nodes[at].style.top = `${box.y}px`;
      nodes[at].style.width = `${box.w}px`;
      if (shapes[at] === 'legend') nodes[at].style.setProperty('--curve', curveColor(at));
    });
    (result.lanes || []).forEach((lane, at) => {
      back.append(svgNode('rect', { x: lane.x, y: lane.y, width: lane.w, height: lane.h }, at % 2 ? 'lane' : 'lane lane-shade'));
      back.append(svgNode('rect', { x: lane.x + 1, y: lane.y, width: lane.w - 2, height: lane.header, rx: 6 }, 'lane-head'));
      if (at > 0) back.append(svgNode('line', { x1: lane.x + lane.w, y1: lane.y, x2: lane.x + lane.w, y2: lane.y + lane.h }, 'lane-line'));
      const heading = element('div', 'lane-label', lane.label);
      heading.dir = 'auto';
      Object.assign(heading.style, { left: `${lane.x}px`, top: `${lane.y}px`, width: `${lane.w}px`, lineHeight: `${lane.header}px` });
      isolateLatin(heading);
      labels.append(heading);
    });
    if (result.panel) {
      const { x, y, w, h, gutter } = result.panel;
      back.append(svgNode('rect', { x, y, width: w, height: h, rx: 8 }, 'code-panel'));
      if (gutter) back.append(svgNode('rect', { x, y, width: 34, height: h, rx: 8 }, 'code-gutter'));
    }
    let curves = null;
    if (result.plot) {
      const { rect, x: [xLow, xHigh], y: [yLow, yHigh], yTicks } = result.plot;
      const at = ([x, y]) => pt(rect.x + ((x - xLow) / (xHigh - xLow)) * rect.w, rect.y + rect.h - ((y - yLow) / (yHigh - yLow)) * rect.h);
      back.append(svgNode('path', { d: `M${rect.x} ${rect.y}L${rect.x} ${rect.y + rect.h}L${rect.x + rect.w} ${rect.y + rect.h}` }, 'plot-axis'));
      const fraction = (low, high) => low % 1 !== 0 || high % 1 !== 0 || high - low < 4;
      for (let tick = 0; tick <= 4; tick += 1) {
        const share = tick / 4;
        const gx = rect.x + rect.w * share;
        const xLabel = element('div', 'axis-label', formatNumber(xLow + (xHigh - xLow) * share, fraction(xLow, xHigh)));
        Object.assign(xLabel.style, { left: `${gx - 24}px`, top: `${rect.y + rect.h + 4}px` });
        labels.append(xLabel);
      }
      for (let tick = 0; tick <= yTicks; tick += 1) {
        const share = tick / yTicks;
        const gy = rect.y + rect.h - rect.h * share;
        if (tick) back.append(svgNode('line', { x1: rect.x, y1: gy, x2: rect.x + rect.w, y2: gy }, 'plot-grid'));
        const yLabel = element('div', 'axis-label plot-y', formatNumber(yLow + (yHigh - yLow) * share, fraction(yLow, yHigh)));
        Object.assign(yLabel.style, { left: `${rect.x - 44}px`, top: `${gy - 8}px`, width: '38px', textAlign: 'right' });
        labels.append(yLabel);
      }
      if (scene.axes?.x) {
        const name = element('div', 'axis-name', scene.axes.x);
        name.dir = 'auto';
        Object.assign(name.style, { left: `${rect.x}px`, top: `${rect.y + rect.h + 20}px`, width: `${rect.w}px`, textAlign: 'right' });
        labels.append(name);
      }
      if (scene.axes?.y) {
        const name = element('div', 'axis-name', scene.axes.y);
        name.dir = 'auto';
        Object.assign(name.style, { left: `${rect.x - 36}px`, top: `${rect.y - 18}px` });
        labels.append(name);
      }
      curves = scene.parts.map((part, index) => {
        if ((part.points || []).length < 2) return null;
        const path = svgNode('path', {}, 'plot-curve');
        path.style.stroke = curveColor(index);
        back.append(path);
        return { path, points: resample(part.points, 48), at };
      });
    }
    if (result.track !== undefined) {
      const centers = result.boxes.map((box) => box.y + box.h / 2);
      back.append(svgNode('line', { x1: result.track, y1: centers[0], x2: result.track, y2: centers[centers.length - 1] }, 'track'));
      result.boxes.forEach((box) => {
        const y = box.y + box.h / 2;
        back.append(svgNode('line', { x1: box.x + box.w, y1: y, x2: result.track - 6, y2: y }, 'track-tick'));
      });
    }
    for (const line of result.branchLines || []) {
      back.append(svgNode('line', { x1: line.x, y1: line.top, x2: line.x, y2: line.bottom, stroke: line.color }, 'branch-line'));
    }
    if (result.axis) {
      const { left, right, y, ticks } = result.axis;
      back.append(svgNode('line', { x1: left, y1: y, x2: right, y2: y }, 'axis'));
      for (const tick of ticks) {
        back.append(svgNode('line', { x1: tick.x, y1: y - 3, x2: tick.x, y2: y + 3 }, 'axis'));
        const label = element('div', 'axis-label', tick.text);
        Object.assign(label.style, { left: `${tick.x - 24}px`, top: `${y + 4}px` });
        labels.append(label);
      }
    }
    if (result.boundary) {
      const box = result.boundary;
      back.append(svgNode('rect', { x: box.x, y: box.y, width: box.w, height: box.h, rx: 12 }, 'boundary'));
      if (box.label) {
        const heading = element('div', 'boundary-label', box.label);
        heading.dir = 'auto';
        Object.assign(heading.style, { left: `${box.x + 8}px`, top: `${box.y + 4}px`, width: `${box.w - 16}px` });
        labels.append(heading);
      }
    }
    const lifelines = (result.lifelines || []).map((line) => {
      const node = svgNode('line', { x1: line.x, y1: line.top, x2: line.x, y2: line.bottom }, 'lifeline');
      back.append(node);
      return { ...line, node };
    });
    for (const heading of result.headings || []) {
      const node = element('div', 'compare-heading', heading.text);
      Object.assign(node.style, { left: `${heading.x}px`, top: `${heading.y}px`, width: `${heading.w}px` });
      labels.append(node);
    }
    let compareArrow = null;
    if (result.compareArrow) {
      const { x, y } = result.compareArrow;
      compareArrow = svgNode('g', {}, 'compare-arrow');
      compareArrow.append(svgNode('path', { d: `M${x + 9} ${y}L${x - 9} ${y}` }), svgNode('path', { d: arrowheadPath(pt(x - 10, y), pt(x + 9, y), 7) }, 'head'));
      back.append(compareArrow);
    }
    let start = null;
    if (result.start) {
      const target = result.boxes.filter(Boolean).reduce((a, b) => (b.y < a.y ? b : a));
      start = svgNode('g', {}, 'start-dot');
      start.append(
        svgNode('circle', { cx: result.start.x, cy: result.start.y, r: 6 }),
        svgNode('path', { d: `M${result.start.x} ${result.start.y + 6}L${result.start.x} ${target.y - 2}` }, 'edge-line'),
        svgNode('path', { d: arrowheadPath(pt(result.start.x, target.y - 2), result.start, 7) }, 'edge-head'),
      );
      back.append(start);
    }
    const edges = (result.edges || linkEdges(result.boxes, width)).map((edge) => {
      const group = svgNode('g', {}, `edge edge--${edge.style}${edge.color ? ' edge--branch' : ''}`);
      const line = svgNode('path', { d: pathData(edge.points) }, 'edge-line');
      if (edge.color) line.style.stroke = edge.color;
      group.append(line);
      let head = null;
      const tip = edge.points[edge.points.length - 1];
      const before = edge.points[Math.max(edge.points.length - 3, 0)];
      if (edge.style === 'has') {
        const startPoint = edge.points[0];
        const next = edge.points[Math.min(3, edge.points.length - 1)];
        const angle = Math.atan2(next.y - startPoint.y, next.x - startPoint.x);
        const along = (distance, turn, reach) => pt(
          startPoint.x + distance * Math.cos(angle) + reach * Math.cos(angle + turn),
          startPoint.y + distance * Math.sin(angle) + reach * Math.sin(angle + turn),
        );
        const diamond = [startPoint, along(6, 1.5708, 4.5), along(12, 0, 0), along(6, -1.5708, 4.5)];
        group.append(svgNode('path', { d: `${pathData(diamond)}Z` }, 'edge-diamond'));
        head = svgNode('path', { d: arrowheadPath(tip, before, 7, true) }, 'edge-head open');
      } else if (edge.arrow) {
        const extends_ = edge.style === 'extends';
        head = svgNode('path', { d: arrowheadPath(tip, before, extends_ ? 11 : 7, edge.style === 'dashed') }, `edge-head${extends_ ? ' hollow' : ''}${edge.style === 'dashed' ? ' open' : ''}`);
      }
      if (head) group.append(head);
      back.append(group);
      let label = null;
      if (edge.label) {
        const middle = pointAlong(edge.points, 0.5);
        label = element('div', 'edge-label', edge.label);
        label.dir = 'auto';
        labels.append(label);
        label.style.left = `${middle.x - label.offsetWidth / 2}px`;
        label.style.top = `${middle.y - label.offsetHeight / 2}px`;
      }
      return { ...edge, group, line, head, label, length: polyLength(edge.points) };
    });
    const messages = (result.messages || []).map((message) => {
      const group = svgNode('g', {}, `message${message.reply ? ' reply' : ''}`);
      const line = svgNode('path', { d: pathData(message.points) }, 'message-line');
      const tip = message.points[message.points.length - 1];
      const before = message.points[message.points.length - 2];
      const head = svgNode('path', { d: arrowheadPath(tip, before, 7, message.reply) }, `message-head${message.reply ? ' open' : ''}`);
      group.append(line, head);
      back.append(group);
      Object.assign(message.label.style, { left: `${message.labelRect.x}px`, top: `${message.labelRect.y}px` });
      return { ...message, group, line, head };
    });
    let rail = null;
    if (result.rail !== undefined) {
      const centers = result.boxes.map((box) => box.y + box.h / 2);
      const top = centers[0];
      const bottom = centers[centers.length - 1];
      const base = svgNode('line', { x1: result.rail, y1: top, x2: result.rail, y2: bottom }, 'rail');
      const fill = svgNode('line', { x1: result.rail, y1: top, x2: result.rail, y2: top }, 'rail-fill');
      const dots = centers.map((y) => svgNode('circle', { cx: result.rail, cy: y, r: 5 }, 'rail-dot'));
      back.append(base, fill, ...dots);
      rail = { x: result.rail, centers, fill, dots, filled: top };
    }
    let trackDots = null;
    if (result.track !== undefined) {
      trackDots = result.boxes.map((box) => {
        const dot = svgNode('circle', { cx: result.track, cy: box.y + box.h / 2, r: 5 }, 'track-dot');
        back.append(dot);
        return dot;
      });
    }
    let objects = null;
    if (result.stage) {
      objects = scene.parts.map(() => {
        const group = svgNode('g', {}, 'canvas-object');
        const outline = svgNode('path', {}, 'canvas-outline');
        const head = svgNode('path', {}, 'canvas-head');
        const words = svgNode('text', { 'text-anchor': 'middle', 'dominant-baseline': 'central' }, 'canvas-words');
        group.append(outline, head, words);
        back.append(group);
        return { group, outline, head, words };
      });
    }
    layout = { ...result, edges, messages, lifelines, compareArrow, start, rail, trackDots, curves, objects };
    return true;
  }

  const stageAt = ([x, y]) => pt(
    layout.stage.rect.x + layout.stage.rect.w / 2 + (x - layout.stage.center[0]) * layout.stage.unit,
    layout.stage.rect.y + layout.stage.rect.h / 2 - (y - layout.stage.center[1]) * layout.stage.unit,
  );

  // A stage that zooms to what the scene draws, at any step, so a few
  // objects fill the view instead of sitting small in a corner.
  function fitStage(rect) {
    const low = [Infinity, Infinity];
    const high = [-Infinity, -Infinity];
    const include = ([x, y]) => {
      low[0] = Math.min(low[0], x); low[1] = Math.min(low[1], y);
      high[0] = Math.max(high[0], x); high[1] = Math.max(high[1], y);
    };
    scene.parts.forEach((part, at) => {
      for (let step = -1; step < scene.steps.length; step += 1) {
        const center = canvasCenter(at, step);
        const shape = canvasOutline(part, center);
        if (shape) shape.points.forEach(include);
        else {
          const height = part.size?.[1] || 0.45;
          const half = Math.max((part.label || '').length * height * 0.28, 0.6);
          include([center[0] - half, center[1] - height]);
          include([center[0] + half, center[1] + height]);
        }
      }
    });
    const whole = rect.w / 16;
    if (low[0] > high[0]) return { rect, unit: whole, center: [0, 0] };
    const width = high[0] - low[0] + 1.6;
    const height = high[1] - low[1] + 1.4;
    const unit = Math.min(Math.max(Math.min(rect.w / width, rect.h / height), whole), whole * 2.2);
    return { rect, unit, center: [(low[0] + high[0]) / 2, (low[1] + high[1]) / 2] };
  }
  const canvasCenter = (part, step) => {
    const id = scene.parts[part].id;
    for (let at = Math.min(step, scene.steps.length - 1); at >= 0; at -= 1) {
      const place = scene.steps[at].shift?.[id];
      if (place) return place;
    }
    return scene.parts[part].at || [0, 0];
  };
  const canvasBox = (part, step) => {
    const center = canvasCenter(part, step);
    const shape = canvasOutline(scene.parts[part], center);
    const points = shape ? shape.points.map(stageAt) : (() => {
      const middle = stageAt(center);
      const half = layout.stage.unit * 0.9;
      return [pt(middle.x - half * 2, middle.y - half / 2), pt(middle.x + half * 2, middle.y + half / 2)];
    })();
    const xs = points.map((point) => point.x);
    const ys = points.map((point) => point.y);
    return { part, x: Math.min(...xs), y: Math.min(...ys), w: Math.max(Math.max(...xs) - Math.min(...xs), 1), h: Math.max(Math.max(...ys) - Math.min(...ys), 1) };
  };

  // The canvas at `elapsed` ms into step `index`: objects draw themselves
  // in, glide where shifted, morph outline into outline and swell when named.
  function drawCanvas(index, elapsed) {
    const step = scene.steps[index];
    const named = mentions(step);
    const marks = {};
    scene.steps.slice(0, index + 1).forEach((past) => Object.assign(marks, past.mark || {}));
    const ramp = (delay, duration) => Math.min(Math.max((elapsed - delay) / duration, 0), 1);
    const glide = easeInOut(ramp(200, 900));
    const colorOf = (part) => {
      const mark = marks[scene.parts[part].id];
      if (mark === 'problem') return 'var(--danger-text)';
      if (mark === 'good') return 'var(--ok)';
      if (mark === 'new') return '#6f86d6';
      return IDEA_COLORS[scene.parts[part].color] || 'var(--text)';
    };
    const centerNow = (part) => {
      const before = index > 0 ? canvasCenter(part, index - 1) : canvasCenter(part, -1);
      const after = canvasCenter(part, index);
      return [before[0] + (after[0] - before[0]) * glide, before[1] + (after[1] - before[1]) * glide];
    };
    scene.parts.forEach((part, at) => {
      const object = layout.objects[at];
      let alpha = 1;
      const hide = () => { object.group.style.display = 'none'; };
      if (unborn(at, index)) return hide();
      if (gone(at, index)) {
        if (fadesAt(at) === index) alpha = 1 - (1 - (1 - ramp(200, 700)) ** 3);
        else return hide();
      }
      const morph = morphInto[at] && morphInto[at].step === index ? morphInto[at].from : null;
      if (morph === null && !visibleAt(at, index)) return hide();
      object.group.style.display = '';
      const fresh = morph === null && appearsAt(at, index);
      const drawn = fresh ? easeInOut(ramp(120 + stagger[at] * 90, 900)) : 1;
      const focus = named.includes(part.id) && morph === null;
      const swell = focus ? 1 + 0.12 * Math.sin(Math.PI * ramp(300, 600)) : 1;
      const morphT = easeInOut(ramp(250, 1000));
      const center = centerNow(at);
      const middle = stageAt(center);
      const about = (point) => pt(middle.x + (point.x - middle.x) * swell, middle.y + (point.y - middle.y) * swell);
      const color = colorOf(at);
      object.group.style.color = morph !== null && morphT < 0.5 ? colorOf(morph) : color;
      object.group.style.opacity = alpha;
      const shape = canvasOutline(part, center);
      let pathPoints = null;
      if (shape) {
        let points = resamplePath(shape.points.map(stageAt).map(about), 96, shape.closed);
        if (morph !== null) {
          const old = canvasOutline(scene.parts[morph], canvasCenter(morph, index - 1));
          if (old) {
            const from = resamplePath(old.points.map(stageAt), 96, old.closed);
            points = from.map((a, i) => pt(a.x + (points[i].x - a.x) * morphT, a.y + (points[i].y - a.y) * morphT));
          }
        }
        pathPoints = points;
        const visible = trimPath(points, drawn);
        object.outline.setAttribute('d', pathData(visible) + (shape.closed && drawn >= 1 ? 'Z' : ''));
        const fill = shape.closed ? Math.min(Math.max((drawn - 0.6) / 0.4, 0), 1) : 0;
        object.outline.style.fillOpacity = part.draw === 'dot' ? fill : fill * 0.18;
        object.outline.style.fill = shape.closed ? 'currentColor' : 'none';
        object.outline.style.strokeWidth = focus ? 3.2 : 2.4;
        if (part.draw === 'arrow' && visible.length > 1 && drawn > 0.2) {
          const tip = visible[visible.length - 1];
          const before = visible[Math.max(visible.length - 4, 0)];
          object.head.setAttribute('d', arrowheadPath(tip, before, 11));
        } else {
          object.head.removeAttribute('d');
        }
      } else {
        object.outline.removeAttribute('d');
        object.head.removeAttribute('d');
      }
      let words = part.label || '';
      for (let back = index; back >= 0; back -= 1) {
        const count = scene.steps[back].count;
        if (count && count.part === part.id) {
          const rolled = back === index ? 1 - (1 - ramp(400, 1300)) ** 3 : 1;
          const fraction = count.from % 1 !== 0 || count.to % 1 !== 0;
          words = formatNumber(count.from + (count.to - count.from) * rolled, fraction) + (count.unit ? ` ${count.unit}` : '');
          break;
        }
      }
      const isText = !part.draw || part.draw === 'text';
      let size = Math.min(Math.max((isText ? (part.size?.[1] || 0.45) : 0.34) * layout.stage.unit * swell, 10), 40);
      let labelAt = middle;
      if (['line', 'arrow', 'curve'].includes(part.draw) && pathPoints) {
        const halfway = pointAlong(pathPoints, 0.5);
        labelAt = pt(halfway.x, halfway.y - size * 1.2);
      } else if (part.draw === 'dot') {
        labelAt = pt(middle.x, middle.y - size * 1.3);
      }
      object.words.textContent = words;
      object.words.setAttribute('x', labelAt.x);
      object.words.setAttribute('y', labelAt.y);
      object.words.style.fontSize = `${size}px`;
      const room = (part.draw === 'box' ? (part.size?.[0] || 2) * 0.88 : part.draw === 'circle' ? (part.size?.[0] || 1.2) * 0.8 : 15) * layout.stage.unit * swell;
      if (words && object.words.getComputedTextLength && object.words.getComputedTextLength() > room) {
        size = Math.max((size * room) / object.words.getComputedTextLength(), 7);
        object.words.style.fontSize = `${size}px`;
      }
      object.words.style.fill = isText ? 'currentColor' : 'var(--text)';
      const textAlpha = morph !== null ? Math.min(Math.max((morphT - 0.5) * 2, 0), 1) : isText ? drawn : Math.min(Math.max((drawn - 0.5) / 0.5, 0), 1);
      object.words.style.opacity = textAlpha;
    });
  }

  // Where the camera looks at a step: the zoom's parts filling the view,
  // or the whole diagram.
  function camera(step) {
    const stepIndex = scene.steps.indexOf(step);
    const boxes = (step?.zoom || [])
      .map((id) => (layout.stage && index.get(id) !== undefined ? canvasBox(index.get(id), stepIndex) : layout.boxes[index.get(id)]))
      .filter(Boolean);
    if (!boxes.length) return 'none';
    const left = Math.min(...boxes.map((box) => box.x));
    const top = Math.min(...boxes.map((box) => box.y));
    const right = Math.max(...boxes.map((box) => box.x + box.w));
    const bottom = Math.max(...boxes.map((box) => box.y + box.h));
    const width = laidOutWidth;
    const height = layout.height;
    const scale = Math.min(Math.max(Math.min(width / (right - left + 44), height / (bottom - top + 44)), 1), MOST_ZOOM);
    const x = Math.min(Math.max(width / 2 - ((left + right) / 2) * scale, width - width * scale), 0);
    const y = Math.min(Math.max(height / 2 - ((top + bottom) / 2) * scale, height - height * scale), 0);
    return `translate(${x}px, ${y}px) scale(${scale})`;
  }

  // The caption's words that name a part with an idea color, for the
  // caption to color them the same.
  function wordColors(step, words) {
    const named = mentions(scene.steps[step] || {});
    const parts = scene.parts
      .map((part, at) => ({ part, at }))
      .filter(({ part, at }) => IDEA_COLORS[part.color] && !gone(at, step))
      .sort((a, b) => Number(!named.includes(a.part.id)) - Number(!named.includes(b.part.id)));
    const names = [];
    for (const { part } of parts) {
      for (const word of `${part.label} ${part.term || ''}`.split(/\s+/)) {
        const name = normalizeWord(word);
        if ([...name].length > 2) names.push([name, IDEA_COLORS[part.color]]);
      }
    }
    return words.map((word) => {
      const token = normalizeWord(word);
      const match = names.find(([name]) => name === token || (token.startsWith('ال') && token.slice(2) === name));
      return match ? match[1] : null;
    });
  }

  // The dot that carries something along a link, twice, then rests.
  function runDot(points, carry) {
    const trail = [6, 5, 4, 3, 2, 1].map((at) => svgNode('circle', { r: 5 - at * 0.6, opacity: 0.45 - at * 0.06 }, 'dot-trail'));
    const glow = svgNode('circle', { r: 10 }, 'dot-glow');
    const dot = svgNode('circle', { r: 5.5 }, 'dot');
    fx.append(...trail, glow, dot);
    let tag = null;
    if (carry) {
      tag = element('div', 'carry-tag', carry);
      tag.dir = 'auto';
      labels.append(tag);
    }
    const set = (node, point) => { node.setAttribute('cx', point.x); node.setAttribute('cy', point.y); };
    const lap = 1300;
    stops.push(tween(lap * 2, 900, (t) => {
      const laps = t * 2;
      const along = laps >= 2 ? 1 : easeInOut(laps % 1);
      trail.forEach((node, at) => set(node, pointAlong(points, Math.max(along - (6 - at) * 0.03, 0))));
      set(glow, pointAlong(points, along));
      set(dot, pointAlong(points, along));
      if (tag) {
        const at = pointAlong(points, along);
        tag.style.left = `${at.x - tag.offsetWidth - 12}px`;
        tag.style.top = `${at.y - 10}px`;
      }
      if (t >= 1) {
        trail.forEach((node) => node.remove());
        glow.remove();
        dot.animate([{ opacity: 1, r: '5.5px' }, { opacity: 0, r: '12px' }], { duration: 400, fill: 'forwards' });
        tag?.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 400, delay: 400, fill: 'forwards' });
      }
    }));
  }

  function show(index, animate) {
    current = index;
    if (!layout && !relayout()) return;
    stopAll();
    const motion = animate && !reducedMotion.matches;
    const step = scene.steps[index];
    const marks = {};
    const notes = {};
    const noteStep = {};
    const counts = {};
    scene.steps.slice(0, index + 1).forEach((past, at) => {
      Object.assign(marks, past.mark || {});
      if (past.note) { notes[past.note.part] = past.note.text; noteStep[past.note.part] = at; delete counts[past.note.part]; }
      if (past.count) {
        const { part, from, to, unit } = past.count;
        const fraction = from % 1 !== 0 || to % 1 !== 0;
        const text = (value) => `${formatNumber(value, fraction)}${unit ? ` ${unit}` : ''}`;
        counts[part] = { step: at, from, to, text };
        notes[part] = text(to);
        noteStep[part] = at;
      }
    });
    const focus = new Set(mentions(step));
    // Cancel everything first: a morph animates two parts at once.
    nodes.forEach((node) => node.getAnimations({ subtree: true }).forEach((animation) => animation.cancel()));
    scene.parts.forEach((part, at) => {
      const node = nodes[at];
      node.dataset.mark = marks[part.id] || 'plain';
      const morphingAway = motion && goneAt[at] === index;
      node.classList.toggle('hidden', unborn(at, index) || (gone(at, index) && !morphingAway));
      node.classList.toggle('waiting', !visibleAt(at, index));
      node.classList.toggle('focus', focus.has(part.id));
      node.classList.remove('pulse');
      if (motion && focus.has(part.id)) {
        void node.offsetWidth;
        node.classList.add('pulse');
      }
      const morph = morphInto[at];
      if (motion && morph && morph.step === index && layout.boxes[morph.from] && layout.boxes[at]) {
        // Slide and resize from the old part to this one while the names
        // cross-fade.
        const from = layout.boxes[morph.from];
        const to = layout.boxes[at];
        const there = `translate(${from.x - to.x}px, ${from.y - to.y}px) scale(${from.w / to.w}, ${from.h / to.h})`;
        const back = `translate(${to.x - from.x}px, ${to.y - from.y}px) scale(${to.w / from.w}, ${to.h / from.h})`;
        const timing = { duration: 950, delay: 250, easing: 'cubic-bezier(.65, 0, .35, 1)', fill: 'both' };
        node.style.transformOrigin = '0 0';
        nodes[morph.from].style.transformOrigin = '0 0';
        node.animate([{ transform: there, opacity: 0 }, { opacity: 1, offset: 0.35 }, { transform: 'none', opacity: 1 }], timing);
        nodes[morph.from].animate([{ transform: 'none', opacity: 1 }, { opacity: 1, offset: 0.4 }, { transform: back, opacity: 0 }], timing);
      } else if (motion && appearsAt(at, index)) {
        // The name writes itself in, in its reading direction.
        node.querySelectorAll('.part-label, .part-name, .part-sub, .part-term').forEach((label) => {
          const ltr = label.dir === 'ltr' || !/[\u0590-\u08ff]/.test(label.textContent);
          label.animate([{ clipPath: ltr ? 'inset(0 100% 0 0)' : 'inset(0 0 0 100%)' }, { clipPath: 'inset(0 0 0 0)' }], {
            duration: 700, delay: (first[at] === null ? 160 : 220) + stagger[at] * 90, easing: 'ease-out', fill: 'backwards',
          });
        });
        node.animate([
          { opacity: 0.22, transform: 'translateY(8px) scale(.9)' },
          { opacity: 1, transform: 'none' },
        ], { duration: 420, delay: (first[at] === null ? 60 : 120) + stagger[at] * 90, easing: 'cubic-bezier(.34, 1.56, .64, 1)', fill: 'backwards' });
      }
      const note = node.querySelector('.part-note');
      if (note) {
        note.hidden = !notes[part.id];
        note.textContent = notes[part.id] || '';
        const count = counts[part.id];
        if (count && counts[part.id].step === index && motion) {
          // The number rolls from where it was to where it ends up.
          stops.push(tween(1300, 450, (t) => {
            const eased = 1 - (1 - t) ** 3;
            note.textContent = count.text(count.from + (count.to - count.from) * eased);
          }));
        }
        if (motion && notes[part.id] && noteStep[part.id] === index) {
          note.animate([{ transform: 'scale(0)', opacity: 0 }, { transform: 'scale(1)', opacity: 1 }], { duration: 420, delay: 450, easing: 'cubic-bezier(.34, 1.56, .64, 1)', fill: 'backwards' });
        }
      }
      if (shapes[at] === 'span') {
        const [firstTime, lastTime] = timelineBounds();
        const span = lastTime - firstTime || 1;
        const endAt = (stepAt) => {
          for (let earlier = Math.min(stepAt, scene.steps.length - 1); earlier >= 0; earlier -= 1) {
            const value = scene.steps[earlier].values?.[part.id];
            if (value !== undefined) return value;
          }
          return part.end ?? part.start ?? firstTime;
        };
        const start = part.start ?? firstTime;
        const bar = node.querySelector('.span-bar');
        const number = node.querySelector('.span-number');
        const now = endAt(index);
        const before = motion ? (index > 0 && first[at] !== index ? endAt(index - 1) : start) : now;
        const fraction = start % 1 !== 0 || now % 1 !== 0;
        stops.push(tween(motion ? 1000 : 1, motion ? 250 : 0, (t) => {
          const end = before + (now - before) * easeInOut(t);
          bar.style.insetInlineStart = `${((start - firstTime) / span) * 100}%`;
          bar.style.width = `${Math.max(((end - start) / span) * 100, 0.8)}%`;
          number.style.insetInlineStart = `calc(${((end - firstTime) / span) * 100}% + 4px)`;
          number.textContent = formatNumber(end - start, fraction);
        }));
      }
      if (shapes[at] === 'check') {
        const box = node.querySelector('.check-box');
        box.dataset.state = marks[part.id] || 'plain';
        if (motion && step.mark?.[part.id]) {
          box.querySelectorAll('.check-tick, .check-cross').forEach((path) => {
            path.animate([{ strokeDashoffset: 24 }, { strokeDashoffset: 0 }], { duration: 450, delay: 300, easing: 'ease-out', fill: 'backwards' });
          });
        }
      }
      if (layout.trackDots) {
        const dot = layout.trackDots[at];
        dot.dataset.mark = marks[part.id] || (visibleAt(at, index) ? 'seen' : 'plain');
      }
      if (shapes[at] === 'bar') {
        const fill = node.querySelector('.bar-fill');
        const number = node.querySelector('.bar-number');
        const now = valueAt(at, index);
        const before = motion ? (visibleAt(at, index - 1) && index > 0 ? valueAt(at, index - 1) : 0) : now;
        stops.push(tween(motion ? 1000 : 1, motion ? 250 : 0, (t) => {
          const value = before + (now - before) * easeInOut(t);
          fill.style.width = `calc(${value / most} * (100% - 52px))`;
          number.textContent = formatNumber(value, decimals);
        }));
      }
    });
    const moveFrom = step.move ? scene.parts.findIndex((part) => part.id === step.move[0]) : -1;
    const moveTo = step.move ? scene.parts.findIndex((part) => part.id === step.move[1]) : -1;
    world.style.transition = motion ? 'transform .8s cubic-bezier(.65, 0, .35, 1)' : 'none';
    world.style.transform = camera(step);
    for (const edge of layout.edges) {
      const visible = [edge.from, edge.to].every((part) => visibleAt(part, index) && !gone(part, index) && !unborn(part, index));
      const fresh = appearsAt(edge.from, index) || appearsAt(edge.to, index);
      edge.group.style.display = visible ? '' : 'none';
      if (edge.label) edge.label.style.display = visible ? '' : 'none';
      edge.group.classList.toggle('moving', (edge.from === moveFrom && edge.to === moveTo) || (edge.from === moveTo && edge.to === moveFrom));
      edge.group.getAnimations({ subtree: true }).forEach((animation) => animation.cancel());
      if (!visible || !motion || !fresh) continue;
      if (edge.style === 'dashed') {
        edge.line.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 520, delay: 420, fill: 'backwards' });
      } else {
        edge.line.animate([{ strokeDasharray: `${edge.length}`, strokeDashoffset: `${edge.length}` }, { strokeDasharray: `${edge.length}`, strokeDashoffset: '0' }], { duration: 520, delay: 420, easing: 'cubic-bezier(.45, 0, .55, 1)', fill: 'backwards' });
      }
      edge.group.querySelectorAll('.edge-head, .edge-diamond').forEach((head) => head.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 160, delay: 900, fill: 'backwards' }));
      edge.label?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 260, delay: 820, fill: 'backwards' });
    }
    for (const line of layout.lifelines) {
      line.node.classList.toggle('waiting', !visibleAt(line.part, index));
    }
    for (const message of layout.messages) {
      const visible = message.step <= index;
      const now = message.step === index;
      message.group.style.display = visible ? '' : 'none';
      message.label.style.display = visible ? '' : 'none';
      message.group.classList.toggle('now', now);
      message.label.classList.toggle('now', now);
      [message.line, message.head, message.label].forEach((node) => node.getAnimations().forEach((animation) => animation.cancel()));
      if (!visible || !now || !motion) continue;
      const delay = 250 + message.order * 900;
      if (message.self) {
        message.line.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 560, delay, fill: 'backwards' });
      } else {
        const [a, b] = message.points;
        message.line.animate([{ transform: `translateX(${a.x}px) scaleX(0) translateX(${-a.x}px)` }, { transform: `translateX(${a.x}px) scaleX(1) translateX(${-a.x}px)` }], { duration: 560, delay, easing: 'cubic-bezier(.45, 0, .55, 1)', fill: 'backwards' });
        message.head.animate([{ transform: `translateX(${a.x - b.x}px)`, opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 560, delay, easing: 'cubic-bezier(.45, 0, .55, 1)', fill: 'backwards' });
      }
      message.label.animate([{ opacity: 0, transform: 'translateY(5px)' }, { opacity: 1, transform: 'none' }], { duration: 300, delay: delay + 300, fill: 'backwards' });
    }
    if (layout.compareArrow) {
      const after = scene.parts.some((part, at) => part.side === 'after' && visibleAt(at, index));
      layout.compareArrow.classList.toggle('waiting', !after);
    }
    if (layout.rail) {
      const rail = layout.rail;
      const reached = (at) => Math.max(rail.centers[0], ...rail.centers.filter((_, part) => first[part] !== null && first[part] <= at));
      const target = reached(index);
      const from = motion ? (index ? reached(index - 1) : rail.centers[0]) : target;
      stops.push(tween(motion ? 700 : 1, motion ? 200 : 0, (t) => rail.fill.setAttribute('y2', from + (target - from) * easeInOut(t))));
      rail.dots.forEach((dot, at) => {
        dot.dataset.mark = marks[scene.parts[at].id] || (visibleAt(at, index) && first[at] !== null ? 'seen' : 'plain');
      });
    }
    if (layout.objects) {
      const begin = performance.now();
      const until = motion ? settleMs(step) : 0;
      let stopped = false;
      const frame = () => {
        if (stopped) return;
        const elapsed = motion ? performance.now() - begin : 1e9;
        drawCanvas(index, elapsed);
        if (elapsed < until) requestAnimationFrame(frame);
      };
      frame();
      stops.push(() => { stopped = true; });
    }
    if (layout.curves) {
      const named = mentions(step);
      layout.curves.forEach((curve, at) => {
        if (!curve) return;
        const hidden = gone(at, index) || unborn(at, index) || !visibleAt(at, index);
        curve.path.style.display = hidden ? 'none' : '';
        curve.path.getAnimations().forEach((animation) => animation.cancel());
        if (hidden) return;
        curve.path.classList.toggle('focus', named.includes(scene.parts[at].id));
        const mark = marks[scene.parts[at].id];
        curve.path.style.stroke = mark === 'problem' ? 'var(--danger-text)' : mark === 'good' ? 'var(--ok)' : curveColor(at);
        const morph = morphInto[at];
        const toPoints = curve.points.map(curve.at);
        if (motion && morph && morph.step === index && layout.curves[morph.from]) {
          const fromPoints = layout.curves[morph.from].points;
          stops.push(tween(1000, 250, (t) => {
            const eased = easeInOut(t);
            curve.path.setAttribute('d', pathData(curve.points.map((point, i) => curve.at([
              fromPoints[i][0] + (point[0] - fromPoints[i][0]) * eased,
              fromPoints[i][1] + (point[1] - fromPoints[i][1]) * eased,
            ]))));
          }));
          return;
        }
        curve.path.setAttribute('d', pathData(toPoints));
        if (motion && appearsAt(at, index)) {
          const length = polyLength(toPoints);
          curve.path.animate([{ strokeDasharray: `${length}`, strokeDashoffset: `${length}` }, { strokeDasharray: `${length}`, strokeDashoffset: '0' }], { duration: 1100, delay: 200, easing: 'cubic-bezier(.45, 0, .55, 1)', fill: 'backwards' });
        }
      });
    }
    // A part marked a problem in this step shakes as it turns red.
    if (motion) {
      for (const [id, mark] of Object.entries(step.mark || {})) {
        const node = nodes[scene.parts.findIndex((part) => part.id === id)];
        if (mark !== 'problem' || !node) continue;
        node.animate(
          [0, -4, 4, -3, 3, -2, 2, 0].map((x) => ({ transform: `translateX(${x}px)` })),
          { duration: 650, delay: 250, easing: 'ease-out', composite: 'add' },
        );
      }
    }
    if (motion && moveFrom >= 0 && moveTo >= 0) {
      const edge = layout.edges.find((candidate) => (candidate.from === moveFrom && candidate.to === moveTo) || (candidate.from === moveTo && candidate.to === moveFrom));
      const onCanvas = layout.stage ? (() => {
        const target = canvasOutline(scene.parts[moveTo], canvasCenter(moveTo, index));
        if (target && !target.closed) return target.points.map(stageAt);
        return [stageAt(canvasCenter(moveFrom, index)), stageAt(canvasCenter(moveTo, index))];
      })() : null;
      const onTrack = onCanvas || layout.track !== undefined
        ? onCanvas || [pt(layout.track, centerOf(layout.boxes[moveFrom]).y), pt(layout.track, centerOf(layout.boxes[moveTo]).y)]
        : null;
      const points = onTrack || (edge
        ? (edge.from === moveFrom ? edge.points : [...edge.points].reverse())
        : [centerOf(layout.boxes[moveFrom]), centerOf(layout.boxes[moveTo])]);
      runDot(points, step.carry);
    }
  }

  if ('ResizeObserver' in window) {
    new ResizeObserver(() => {
      if (stage.clientWidth && Math.abs(stage.clientWidth - laidOutWidth) > 1 && relayout()) show(current, false);
    }).observe(stage);
  }
  return { stage, show, wordColors, stop: stopAll };
}

const playerIcons = {
  previous: [['path', { d: 'M7 6v12M18 6l-8 6 8 6z' }]],
  next: [['path', { d: 'M17 6v12M6 6l8 6-8 6z' }]],
  play: [['path', { d: 'M8 5.5v13l10.5-6.5z' }]],
  pause: [['path', { d: 'M8 5.5v13M16 5.5v13' }]],
};

function createIllustration(art) {
  const stage = element('div', 'scene-stage');
  stage.dataset.kind = 'illustration';
  const svg = svgNode('svg', { viewBox: '0 0 320 180', role: 'img', 'aria-label': art.alt });
  stage.append(svg);
  const paint = (color) => /^#[0-9a-f]{6}$/i.test(color) ? color : 'none';
  const layers = art.layers.map((layer) => {
    const group = svgNode('g');
    for (const path of layer.paths) {
      const d = path.points.map((p, i) => {
        const command = i === 0 ? 'M' : p.length === 2 ? 'L' : p.length === 4 ? 'Q' : 'C';
        return command + p.join(' ');
      }).join(' ') + (path.fill ? ' Z' : '');
      group.append(svgNode('path', {
        d, fill: paint(path.fill), stroke: paint(path.stroke), 'stroke-width': path.width ?? 1,
      }));
    }
    svg.append(group);
    return group;
  });
  let cancel;
  function show(index, animate) {
    cancel?.();
    const draw = (t) => {
      const mix = (a, b) => a + (b - a) * easeInOut(t);
      art.layers.forEach(({ origin = [0, 0], frames = [] }, at) => {
        const pose = (step) => frames[Math.min(Math.max(0, step), frames.length - 1)] || {};
        const from = pose(index - 1);
        const to = pose(index);
        const x = origin[0] + mix(from.offset?.[0] ?? 0, to.offset?.[0] ?? 0);
        const y = origin[1] + mix(from.offset?.[1] ?? 0, to.offset?.[1] ?? 0);
        const rotation = mix(from.rotation ?? 0, to.rotation ?? 0);
        const scale = mix(from.scale ?? 1, to.scale ?? 1);
        const group = layers[at];
        group.setAttribute('transform', `translate(${x} ${y}) rotate(${rotation}) scale(${scale}) translate(${-origin[0]} ${-origin[1]})`);
        group.setAttribute('opacity', mix(from.opacity ?? 1, to.opacity ?? 1));
      });
    };
    const motion = index > 0 && animate && !reducedMotion.matches;
    draw(motion ? 0 : 1);
    if (motion) cancel = tween(800, 0, draw);
  }
  return { stage, show, stop: () => cancel?.(), wordColors: () => [] };
}

function createVisual(scene) {
  if (scene.kind === 'none') return null;
  if (scene.kind === 'illustration') return createIllustration(scene.illustration);
  return createDiagram(scene);
}

function sceneThumbnail(scene, jump) {
  const button = element('button', 'scene-choice');
  button.type = 'button';
  button.setAttribute('aria-label', scene.summary);
  const preview = element('div', 'scene-preview');
  preview.setAttribute('aria-hidden', 'true');
  const visual = createVisual(scene);
  if (visual) {
    preview.append(visual.stage);
    const fit = () => {
      if (!preview.clientWidth) return;
      visual.show(scene.steps.length - 1, false);
      const scale = Math.min(preview.clientWidth / 320, 44 / Math.max(1, visual.stage.offsetHeight));
      visual.stage.style.transform = `translate(-50%, -50%) scale(${scale})`;
    };
    if ('ResizeObserver' in window) new ResizeObserver(fit).observe(preview);
    else requestAnimationFrame(fit);
  }
  button.append(preview, isolateLatin(element('span', 'scene-title', scene.summary)));
  button.addEventListener('click', jump);
  return button;
}

function createScene(saved) {
  const scenes = saved.scenes?.length ? [...saved.scenes] : [saved];
  const timeline = scenes.flatMap((item, scene) => item.steps.map((_, local) => ({ scene, local })));
  const scene = { summary: saved.summary, steps: scenes.flatMap((item) => item.steps) };
  const block = element('section', 'scene');
  block.setAttribute('aria-label', 'الشرح');
  const summary = element('div', 'scene-summary');
  summary.append(element('span', 'scene-k', 'الشرح'), isolateLatin(element('p', null, scene.summary)));
  block.append(summary);

  const visuals = scenes.map(createVisual);
  const positionKey = saved.lessonId && `yonder:lesson:${explainState.id}:${saved.lessonId}`;
  let restored = 0;
  try { if (positionKey) restored = Number(localStorage.getItem(positionKey)) || 0; } catch {}
  let chapters = saved.chapters?.length ? saved.chapters : [{ title: saved.summary, start: 0 }];
  let pending = Boolean(saved.pending);
  const list = element('nav', 'lesson-chapters');
  list.setAttribute('aria-label', 'فصول الشرح');
  const strip = element('nav', 'scene-choices');
  strip.setAttribute('aria-label', 'مشاهد الشرح');
  const tools = element('div', 'lesson-tools');
  const action = (label, container, callback) => {
    const node = element('button', 'lesson-action', label);
    node.type = 'button';
    node.addEventListener('click', callback);
    container.append(node);
    return node;
  };
  const expand = action('ملء الشاشة', tools, () => {
    const expanded = block.toggleAttribute('data-expanded');
    expand.textContent = expanded ? 'رجوع' : 'ملء الشاشة';
    expand.setAttribute('aria-pressed', String(expanded));
    if (!expanded) block.scrollIntoView?.({ block: 'start' });
  });
  block.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && block.hasAttribute('data-expanded')) {
      event.stopPropagation();
      expand.click();
    }
  });
  let zoom = 1;
  function scale(value) {
    zoom = Math.max(1, Math.min(value, 3));
    viewport.style.setProperty('--lesson-zoom', zoom);
    reset.textContent = Math.round(zoom * 100) + '%';
    smaller.disabled = zoom === 1;
    larger.disabled = zoom === 3;
  }
  const smaller = action('−', tools, () => scale(zoom - 0.25));
  const reset = action('100%', tools, () => scale(1));
  const larger = action('+', tools, () => scale(zoom + 0.25));
  smaller.setAttribute('aria-label', 'تصغير');
  larger.setAttribute('aria-label', 'تكبير');
  const chapterAt = (visual) => chapters.findLastIndex(c => c.start != null && c.start <= visual);
  const stepAt = (visual) => timeline.findIndex(t => t.scene === visual);
  const contents = action('كل الفصول', tools, () => {
    list.hidden = !list.hidden;
    contents.setAttribute('aria-expanded', String(!list.hidden));
    contents.textContent = list.hidden ? 'كل الفصول' : 'اخفي الفصول';
  });
  contents.hidden = chapters.length <= 3;
  let selected = -1;
  function updateNavigation(current) {
    const chapter = chapterAt(current);
    if (chapter !== selected) {
      selected = chapter;
      if (chapters.length > 1) {
        summary.querySelector('.scene-k').textContent = `الفصل ${chapter + 1} من ${chapters.length}`;
        const question = summary.querySelector('p');
        question.textContent = chapters[chapter].question || chapters[chapter].title;
        isolateLatin(question);
      }
      list.hidden = chapters.length < 2 || (chapters.length > 3 && contents.getAttribute('aria-expanded') !== 'true');
      list.replaceChildren();
      chapters.forEach(({ title, start }, index) => {
        const row = action(`${index + 1} · ${title}`, list, () => {
          if (chapters.length > 3) contents.click();
          player.jump(stepAt(start));
        });
        row.disabled = start == null;
        if (row.disabled) row.append(document.createTextNode(pending ? ' …' : ' —'));
        row.setAttribute('aria-current', String(index === chapter));
        isolateLatin(row);
      });
      const start = chapters[chapter].start;
      const end = chapters[chapter + 1]?.start ?? scenes.length;
      strip.hidden = end - start < 2;
      strip.replaceChildren(...scenes.slice(start, end).map((visual, i) =>
        sceneThumbnail(visual, () => player.jump(stepAt(start + i)))));
      const first = stepAt(start);
      const last = end === scenes.length ? timeline.length : stepAt(end);
      dots.replaceChildren(...timeline.slice(first, last).map(() => element('i')));
      dots.dataset.first = first;
      [...dots.children].forEach((dot, at) => {
        dot.className = first + at === player.index ? 'on' : first + at < player.index ? 'done' : '';
      });
    }
    [...strip.children].forEach((choice, i) => {
      choice.setAttribute('aria-pressed', String(chapters[chapter].start + i === current));
    });
  }
  if (chapters.length > 1) block.append(list);
  if (scenes.length > 1) block.append(strip);
  block.append(tools);
  if (chapters.length > 3) tools.after(list);
  let active = -1;
  const viewport = element('div', 'scene-viewport');
  block.append(viewport);
  scale(1);
  const caption = element('p', 'scene-caption');
  caption.setAttribute('aria-live', 'polite');
  block.append(caption);

  const controls = element('div', 'scene-player');
  controls.dir = 'ltr';
  const button = (label, parts, className) => {
    const node = element('button', className);
    node.type = 'button';
    node.setAttribute('aria-label', label);
    node.append(icon(parts));
    return node;
  };
  const previous = button('اللي فات', playerIcons.previous, 'player-button');
  const toggle = button('شغّل', playerIcons.play, 'player-button player-main');
  const next = button('اللي بعده', playerIcons.next, 'player-button');
  const dots = element('div', 'player-dots');
  dots.setAttribute('aria-hidden', 'true');

  const listen = element('button', 'listen-button');
  listen.type = 'button';
  listen.lang = 'ar';
  listen.setAttribute('aria-pressed', 'false');
  listen.append(element('span', 'listen-bars'), element('span', 'listen-label', 'اسمع'));
  controls.append(previous, toggle, next, dots, listen);
  block.append(controls);
  const questions = element('div', 'lesson-questions');
  for (const label of ['اشرح أكتر', 'اديني مثال', 'بسطهالي', 'وريني الكود', 'ليه؟']) {
    action(label, questions, () => {
      player.setPlaying(false);
      if (player.mode === 'voice') stopExplainVoice();
      if (block.hasAttribute('data-expanded')) expand.click();
      const current = timeline[player.index].scene;
      askExplainer(`${label} — ${chapters[chapterAt(current)].title} (${scenes[current].summary})`, true);
    });
  }
  const notice = element('p', 'lesson-notice', 'الشرح وقف قبل ما كل الفصول تجهز');
  block.append(questions, notice);
  function availability(data) {
    pending = Boolean(data.pending);
    listen.disabled = pending;
    for (const button of questions.children) button.disabled = pending;
    notice.hidden = !data.interrupted;
  }
  availability(saved);
  const player = {
    scene,
    restored: restored > 0,
    index: Math.min(Math.max(0, Math.floor(restored)), timeline.length - 1),
    extend(data) {
      if (!pending || data.scenes.length < scenes.length ||
          (data.scenes.length === scenes.length && data.pending)) return;
      for (const visual of data.scenes.slice(scenes.length)) {
        const index = scenes.length;
        timeline.push(...visual.steps.map((_, local) => ({ scene: index, local })));
        scenes.push(visual);
        scene.steps.push(...visual.steps);
        visuals.push(createVisual(visual));
      }
      chapters = data.chapters;
      availability(data);
      selected = -1;
      updateNavigation(timeline[this.index].scene);
      next.disabled = this.index === scene.steps.length - 1;
      if (this.waiting && this.playing) {
        this.waiting = false;
        if (!next.disabled) this.show(this.index + 1);
        else if (!pending) this.setPlaying(false);
      }
    },
    playing: false,
    mode: 'read',
    timer: null,
    words: [],
    holding: false,
    show(index, { animate = true } = {}) {
      this.index = Math.max(0, Math.min(index, scene.steps.length - 1));
      const step = scene.steps[this.index];
      const { scene: current, local } = timeline[this.index];
      const diagram = visuals[current];
      if (current !== active) {
        visuals[active]?.stop();
        active = current;
        viewport.hidden = !diagram;
        viewport.replaceChildren(...(diagram ? [diagram.stage] : []));
        updateNavigation(current);
        viewport.scrollTop = viewport.scrollLeft = 0;
      }
      try { if (positionKey) localStorage.setItem(positionKey, String(this.index)); } catch {}
      diagram?.show(local, animate);
      caption.replaceChildren();
      const words = step.say.split(/\s+/);
      const colors = diagram ? diagram.wordColors(local, words) : [];
      this.words = words.map((word, index, all) => {
        const span = element('span', 'word', word);
        if (colors[index]) {
          span.classList.add('idea');
          span.style.setProperty('--idea', colors[index]);
        }
        if (/[A-Za-z]/.test(word)) isolateLatin(span);
        if (this.mode === 'read') span.classList.add('said');
        caption.append(span);
        if (index < all.length - 1) caption.append(' ');
        return span;
      });
      [...dots.children].forEach((dot, at) => {
        const index = at + Number(dots.dataset.first);
        dot.className = index === this.index ? 'on' : index < this.index ? 'done' : '';
      });
      previous.disabled = this.index === 0;
      next.disabled = this.index === scene.steps.length - 1;
      this.schedule();
    },
    jump(index) {
      if (this.mode === 'voice') stopExplainVoice();
      this.setPlaying(false);
      this.show(index);
    },
    // Reading mode moves on by itself; with the voice on, the voice does.
    schedule() {
      clearTimeout(this.timer);
      if (!this.playing || this.mode !== 'read') return;
      const wait = Math.max(3000, this.words.length * READ_WORD_MS + READ_PAUSE_MS, settleMs(scene.steps[this.index]));
      this.timer = setTimeout(() => {
        if (this.index < scene.steps.length - 1) this.show(this.index + 1);
        else if (pending) this.waiting = true;
        else this.setPlaying(false);
      }, wait);
    },
    setPlaying(on) {
      this.waiting = false;
      this.playing = on;
      toggle.replaceChildren(icon(on ? playerIcons.pause : playerIcons.play));
      toggle.setAttribute('aria-label', on ? 'وقّف' : 'شغّل');
      block.toggleAttribute('data-playing', on);
      this.schedule();
    },
    play() {
      if (!pending && this.index === scene.steps.length - 1 && !this.playing) this.show(0, { animate: false });
      this.setPlaying(true);
      if (this.mode === 'read') this.show(this.index);
    },
    stop() {
      clearTimeout(this.timer);
      this.playing = false;
      visuals[active]?.stop();
      if (this.mode === 'voice') stopExplainVoice();
    },
    // The voice reached this word: show its step and light up the words.
    spoken(beat, word, finished) {
      if (this.mode !== 'voice') return;
      this.holding = false;
      block.removeAttribute('data-hold');
      // The first word replays the step's animations, which ran silently
      // while the voice connected.
      if (beat !== this.index || !this.heard) {
        this.heard = true;
        this.show(beat);
      }
      this.words.forEach((span, index) => {
        span.classList.toggle('said', index < word);
        span.classList.toggle('now', index === word);
      });
      if (finished) {
        setTimeout(() => {
          this.words.forEach((span) => { span.classList.remove('now'); span.classList.add('said'); });
          block.setAttribute('data-done', '');
        }, 700);
      }
    },
    hold() {
      this.holding = true;
      block.setAttribute('data-hold', '');
    },
    enterVoice() {
      this.mode = 'voice';
      this.setPlaying(false);
      block.setAttribute('data-voice', 'connecting');
      block.removeAttribute('data-done');
      listen.setAttribute('aria-pressed', 'true');
      this.heard = false;
      this.show(this.index, { animate: false });
      this.words.forEach((span) => span.classList.remove('said'));
    },
    voiceLive() {
      block.setAttribute('data-voice', 'live');
    },
    leaveVoice() {
      this.mode = 'read';
      block.removeAttribute('data-voice');
      block.removeAttribute('data-hold');
      listen.setAttribute('aria-pressed', 'false');
      this.words.forEach((span) => { span.classList.remove('now'); span.classList.add('said'); });
    },
  };

  toggle.addEventListener('click', () => {
    if (player.mode === 'voice') return;
    if (player.playing) player.setPlaying(false);
    else player.play();
  });
  previous.addEventListener('click', () => player.jump(player.index - 1));
  next.addEventListener('click', () => player.jump(player.index + 1));
  viewport.addEventListener('click', () => {
    if (player.mode === 'read') {
      if (player.playing) player.setPlaying(false);
      else player.play();
    }
  });
  listen.addEventListener('click', () => {
    if (player.mode === 'voice') stopExplainVoice();
    else startExplainVoice(player);
  });
  scenePlayers.set(block, player);
  requestAnimationFrame(() => player.show(player.index));
  return block;
}

// Match explain_ui::narration_events. Each append permits 500 tokens,
// so bound the entire input text by UTF-8 bytes, including the instructions.
function sendNarration(channel, steps) {
  const encoder = new TextEncoder();
  const buffer = new Uint8Array(480);
  const header = 'THE EXPLANATION. When asked to explain, read the text below and all its continuations in order, word for word, as one flowing Egyptian Arabic passage. Never announce parts or add words.\n';
  let remaining = header + steps.map((step) => step.say).join(' ');
  while (remaining.length) {
    const { read } = encoder.encodeInto(remaining, buffer);
    let end = read;
    if (read < remaining.length) {
      const prefix = remaining.slice(0, read);
      end = Math.max(prefix.lastIndexOf(' '), prefix.lastIndexOf('\n')) + 1 || read;
    }
    channel.send(JSON.stringify({
      type: 'session.context.append',
      content: [{ type: 'input_text', text: remaining.slice(0, end) }],
    }));
    remaining = remaining.slice(end);
  }
}

// اسمع: a voice call on this explanation. The phone gives the voice the
// steps, plays "اشرحلي" into the call, and follows the words it speaks.
async function startExplainVoice(player) {
  stopExplainVoice();
  if (state.call) {
    page.explainNote.textContent = 'اقفل مكالمة Dispatch الأول.';
    return;
  }
  const conversation = explainState.id;
  const voice = { player, conversation, stopped: false, startedAt: 0 };
  explainState.voice = voice;
  page.explainNote.textContent = '';
  player.enterVoice();
  try {
    if (!navigator.mediaDevices?.getUserMedia) throw Error('افتح Dispatch من عنوان الـ HTTPS عشان الميكروفون يشتغل.');
    const AudioContext = window.AudioContext || window.webkitAudioContext;
    voice.audio = new AudioContext();
    voice.audio.resume().catch(() => {});
    page.explainSpeaker.play().catch(() => {});
    const startClip = fetch('/dispatch/explain-start.m4a').then((response) => response.arrayBuffer());
    voice.mic = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
    if (voice.stopped) return;
    // The voice hears the mic mixed with the start clip; the mic stays
    // silent until the clip has played.
    const outgoing = voice.audio.createMediaStreamDestination();
    voice.micGain = voice.audio.createGain();
    voice.micGain.gain.value = 0;
    voice.audio.createMediaStreamSource(voice.mic).connect(voice.micGain).connect(outgoing);
    voice.outgoing = outgoing;
    const peer = new RTCPeerConnection();
    voice.peer = peer;
    for (const track of outgoing.stream.getAudioTracks()) peer.addTrack(track, outgoing.stream);
    const channel = peer.createDataChannel('oai-events');
    voice.channel = channel;
    const start = player.index;
    const steps = player.scene.steps.slice(start);
    voice.narrator = createNarrator(steps, (beat, word, finished) => player.spoken(start + beat, word, finished));
    channel.addEventListener('message', (event) => explainVoiceEvent(voice, event.data));
    channel.addEventListener('open', async () => {
      if (voice.stopped) return;
      try {
        sendNarration(channel, steps);
      } catch (error) {
        stopExplainVoice(error.message);
        return;
      }
      try {
        const clip = await voice.audio.decodeAudioData(await startClip);
        if (voice.stopped) return;
        const source = voice.audio.createBufferSource();
        source.buffer = clip;
        source.connect(outgoing);
        voice.startedAt = performance.now();
        source.start(voice.audio.currentTime + 0.3);
        setTimeout(() => {
          if (!voice.stopped) voice.micGain.gain.value = 1;
        }, 300 + clip.duration * 1000 + 400);
      } catch (error) {
        console.debug('شعبنهالي start clip', error);
        voice.micGain.gain.value = 1;
      }
    });
    peer.addEventListener('track', (event) => {
      const stream = event.streams[0] || new MediaStream([event.track]);
      page.explainSpeaker.srcObject = stream;
      page.explainSpeaker.play().catch(() => {
        page.explainNote.textContent = 'المتصفح منع الصوت. دوس على اسمع تاني.';
      });
    });
    peer.addEventListener('connectionstatechange', () => {
      if (['failed', 'closed'].includes(peer.connectionState) && !voice.stopped) stopExplainVoice('الصوت فصل.');
    });
    await peer.setLocalDescription(await peer.createOffer());
    await waitForCandidates(peer);
    if (voice.stopped) return;
    const socket = new WebSocket(`${location.origin.replace(/^http/, 'ws')}/dispatch/call`);
    voice.socket = socket;
    socket.addEventListener('open', () => socket.send(JSON.stringify({ sdp: peer.localDescription.sdp, explain: conversation })));
    socket.addEventListener('message', async (event) => {
      let data;
      try { data = JSON.parse(event.data); } catch { return; }
      if (data.type === 'answer') {
        await peer.setRemoteDescription({ type: 'answer', sdp: data.sdp });
        player.voiceLive();
      } else if (data.type === 'error') {
        stopExplainVoice(data.message);
      } else if (data.type === 'closed' || data.type === 'idle') {
        stopExplainVoice();
      }
    });
    socket.addEventListener('close', () => {
      if (!voice.stopped) stopExplainVoice();
    });
  } catch (error) {
    stopExplainVoice(error.name === 'NotAllowedError' ? 'محتاج إذن الميكروفون عشان تسمع وتسأل بصوتك.' : error.message);
  }
}

function explainVoiceEvent(voice, raw) {
  let data;
  try { data = JSON.parse(raw); } catch { return; }
  if (voice.stopped) return;
  switch (data.type) {
    case 'output_transcript.added':
      voice.narrator.feed(data.item?.text || '');
      break;
    case 'turn.done':
      if (data.turn?.role === 'assistant') voice.narrator.flush();
      break;
    case 'input_transcript.added':
      // The start clip is heard as the user; after it, the user is talking.
      if (voice.startedAt && performance.now() - voice.startedAt > NARRATION_START_MS) voice.player.hold();
      break;
    case 'error':
      console.debug('شعبنهالي voice', data.error);
      break;
    default:
      break;
  }
}

function stopExplainVoice(message) {
  const voice = explainState.voice;
  if (!voice) return;
  explainState.voice = null;
  voice.stopped = true;
  try { voice.socket?.close(); } catch {}
  try { voice.peer?.close(); } catch {}
  voice.mic?.getTracks().forEach((track) => track.stop());
  voice.audio?.close().catch(() => {});
  page.explainSpeaker.srcObject = null;
  voice.player.leaveVoice();
  if (message) page.explainNote.textContent = message;
}

async function askExplainer(text, keepDraft = false) {
  const question = text.trim();
  if (!question || !explainState.id) return;
  page.explainSend.disabled = true;
  page.explainNote.textContent = '';
  try {
    await post(`/dispatch/conversations/${encodeURIComponent(explainState.id)}/ask`, { text: question });
    if (!keepDraft) page.explainText.value = '';
    fitExplainBox();
    loadExplain(explainState.id, false);
    requestAnimationFrame(() => { page.explainBody.scrollTop = page.explainBody.scrollHeight; });
  } catch (error) {
    page.explainNote.textContent = error.message;
  } finally {
    page.explainSend.disabled = false;
  }
}

function fitExplainBox() {
  const box = page.explainText;
  box.style.height = 'auto';
  box.style.height = `${Math.min(box.scrollHeight, 140)}px`;
}

function showPairing() {
  endCall(null);
  setView('pair');
}

// Calls

function waitForCandidates(peer) {
  if (peer.iceGatheringState === 'complete') return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      peer.removeEventListener('icegatheringstatechange', changed);
      resolve();
    };
    const changed = () => {
      if (peer.iceGatheringState === 'complete') done();
    };
    const timer = setTimeout(done, 2000);
    peer.addEventListener('icegatheringstatechange', changed);
  });
}

async function startCall() {
  if (state.call) return;
  const call = {
    approvals: new Set(),
    lastLoud: -Infinity,
    micLevel: 0,
    speakerLevel: 0,
    muted: false,
    speaking: false,
    connected: false,
    captionRole: null,
    captionText: '',
  };
  state.call = call;
  keepScreenOn(call);
  page.log.replaceChildren();
  page.body.removeAttribute('data-compact');
  showNotice('');
  setCaption('', null);
  setView('call');
  updateCallStatus(call);
  updateThreadTalk();
  try {
    if (!navigator.mediaDevices?.getUserMedia) {
      throw Error('Open Dispatch at its HTTPS address to use the microphone.');
    }
    // Created during the tap, so phones allow the audio meters to run.
    const AudioContext = window.AudioContext || window.webkitAudioContext;
    call.audio = new AudioContext();
    call.audio.resume().catch((error) => console.debug('Dispatch audio resume', error));
    const mic = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
    if (state.call !== call) {
      mic.getTracks().forEach((track) => track.stop());
      return;
    }
    call.mic = mic;
    call.micMeter = createMeter(call.audio, mic);
    const peer = new RTCPeerConnection();
    call.peer = peer;
    for (const track of mic.getAudioTracks()) {
      track.enabled = false;
      peer.addTrack(track, mic);
    }
    peer.createDataChannel('oai-events');
    peer.addEventListener('track', (event) => {
      if (state.call !== call || event.track.kind !== 'audio') return;
      const stream = event.streams[0] || new MediaStream([event.track]);
      page.speaker.srcObject = stream;
      page.speaker.play().catch(() => {
        if (state.call === call) page.play.hidden = false;
      });
      call.speakerMeter = createMeter(call.audio, stream);
    });
    peer.addEventListener('connectionstatechange', () => {
      if (state.call !== call) return;
      if (peer.connectionState === 'connected') {
        call.connected = true;
        for (const track of mic.getAudioTracks()) track.enabled = !call.muted;
        if (!call.startedAt) {
          call.startedAt = Date.now();
          call.timer = setInterval(updateTimer, 1000);
          updateTimer();
        }
        updateCallStatus(call);
      } else if (peer.connectionState === 'disconnected') {
        setStatus('Reconnecting…');
      } else if (peer.connectionState === 'failed') {
        endCall('The voice connection failed. Tap the orb to try again.', true);
      }
    });
    await peer.setLocalDescription(await peer.createOffer());
    await waitForCandidates(peer);
    if (state.call !== call) return;
    const socket = new WebSocket(`wss://${location.host}/dispatch/call`);
    call.socket = socket;
    socket.addEventListener('open', () => {
      if (state.call === call) socket.send(JSON.stringify({ sdp: peer.localDescription.sdp }));
    });
    socket.addEventListener('message', (event) => {
      handleUpdate(call, event.data).catch((error) => {
        if (state.call === call) endCall(`The call couldn’t connect. ${error.message}`, true);
      });
    });
    socket.addEventListener('close', (event) => {
      if (state.call !== call) return;
      if (event.wasClean) endCall('Call ended.');
      else if (call.leftPage) endCall('The call ended because the screen locked or you left Safari. Tap the orb to call again.', true);
      else endCall('The connection to the hub dropped. Tap the orb to call again.', true);
    });
    call.sampler = setInterval(() => sampleLevels(call), 50);
  } catch (error) {
    if (state.call !== call) return;
    const message = error.name === 'NotAllowedError'
      ? 'Allow microphone access in your browser, then tap the orb again.'
      : error.message;
    endCall(message, true);
  }
}

// A web page doesn't keep the phone awake. When Auto-Lock turns the screen
// off, Safari suspends the page and its connection, ending the call.
function keepScreenOn(call) {
  if (!navigator.wakeLock || document.hidden || (call.wakeLock && !call.wakeLock.released)) return;
  navigator.wakeLock.request('screen')
    .then((lock) => {
      if (state.call === call) call.wakeLock = lock;
      else lock.release().catch((error) => console.debug('Dispatch screen lock release', error));
    })
    .catch((error) => console.debug('Dispatch could not keep the screen on', error));
}

function sampleLevels(call) {
  if (state.call !== call) return;
  const now = performance.now();
  const speakerRms = call.speakerMeter ? call.speakerMeter() : 0;
  if (speakerRms > SPEAKING_RMS) call.lastLoud = now;
  call.speakerLevel = levelFromRms(speakerRms);
  call.micLevel = call.muted || !call.micMeter ? 0 : levelFromRms(call.micMeter());
  const speaking = now - call.lastLoud < SPEAKING_HOLD_MS;
  if (speaking !== call.speaking) {
    call.speaking = speaking;
    updateCallStatus(call);
  }
}

function updateCallStatus(call) {
  if (state.call !== call) return;
  let mode = 'listening';
  let label = 'Listening';
  if (!call.connected) {
    mode = 'connecting';
    label = 'Connecting…';
  } else if (call.speaking) {
    mode = 'speaking';
    label = 'Speaking';
  } else if (call.muted) {
    mode = 'muted';
    label = 'Muted';
  }
  if (mode === call.mode) return;
  call.mode = mode;
  setStatus(label);
  const source = {
    connecting: (seconds) => 0.3 + 0.15 * Math.sin(seconds * 3),
    speaking: () => call.speakerLevel,
    muted: () => 0.05,
    listening: () => call.micLevel,
  }[mode];
  orb.setMode(mode, source);
}

async function handleUpdate(call, data) {
  if (state.call !== call) return;
  let update;
  try {
    update = JSON.parse(data);
  } catch (error) {
    console.debug('Dispatch sent an unreadable update', error);
    return;
  }
  switch (update.type) {
    case 'answer':
      await call.peer.setRemoteDescription({ type: 'answer', sdp: update.sdp });
      break;
    case 'caption':
      showLiveCaption(call, update.role, update.delta);
      break;
    case 'transcript':
      addTranscript(call, update.role, update.text);
      break;
    case 'tool':
      addToolChip(update);
      break;
    case 'approval':
      addApproval(call, update);
      break;
    case 'answered':
      if (update.answer === 'approved once') addChip('Approved once');
      else addChip('Rejected', 'rejected');
      break;
    case 'openThread':
      showThread(update.id);
      break;
    case 'idle':
      endCall('The call ended after two quiet minutes.');
      break;
    case 'closed':
      endCall(update.reason ? `The voice session closed: ${update.reason}` : 'The voice session closed. Tap the orb to call again.', true);
      break;
    case 'error':
      endCall(update.message || 'Dispatch ran into a problem.', true);
      break;
  }
}

function showLiveCaption(call, role, delta) {
  if (typeof delta !== 'string') return;
  if (call.captionRole !== role) {
    call.captionRole = role;
    call.captionText = '';
  }
  call.captionText += delta;
  setCaption(tail(call.captionText, 160), role);
}

function addTranscript(call, role, text) {
  if (typeof text !== 'string' || !text.trim()) return;
  if (call.captionRole === role) {
    call.captionRole = null;
    call.captionText = '';
    setCaption('', null);
  }
  appendLog(element('p', role === 'user' ? 'bubble' : 'said', text.trim()));
}

function addToolChip(update) {
  const title = threadTitle(update.sessionId);
  if (update.name === 'tell_session') {
    addChip(update.status === 'queued' ? `Queued for ${title}` : `Passed your message to ${title}`);
  } else if (update.name === 'ask_session') {
    addChip(update.status === 'answered' ? `${title} answered` : `Asked ${title}`);
  } else if (update.name === 'start_session' && update.status === 'started') {
    addChip(`Started a thread on ${update.machine}`);
  } else if (update.name === 'start_session' && update.status === 'starting') {
    addChip(`Starting a thread on ${update.machine}`);
  }
}

function addChip(text, kind) {
  const chip = element('p', 'chip', text);
  if (kind) chip.dataset.kind = kind;
  appendLog(chip);
}

function addApproval(call, update) {
  const command = update.command || update.question || 'a command';
  const key = `${update.sessionId}\n${command}`;
  if (call.approvals.has(key)) return;
  call.approvals.add(key);
  const thread = state.catalog.get(update.sessionId);
  const head = element('div', 'approval-head');
  head.append(
    element('span', 'pill', 'Waiting for approval'),
    element('span', 'approval-where', thread ? describeThread(thread) : ''),
  );
  const hint = element('p', 'hint');
  hint.append(
    icon([['rect', { x: 9, y: 3, width: 6, height: 11, rx: 3 }], ['path', { d: 'M5 11a7 7 0 0 0 14 0M12 18v3' }]]),
    document.createTextNode('Say “approve” to allow it once'),
  );
  const card = element('div', 'approval');
  card.append(head, element('p', 'approval-title', thread?.title || 'A thread'), element('code', null, command), hint);
  appendLog(card);
}

function appendLog(node) {
  page.log.append(node);
  // The orb stays large until the transcript needs the room.
  page.body.toggleAttribute('data-compact', page.log.childElementCount >= 3);
  requestAnimationFrame(() => { page.log.scrollTop = page.log.scrollHeight; });
}

function formatDuration(milliseconds) {
  const seconds = Math.floor(milliseconds / 1000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

function updateTimer() {
  const call = state.call;
  page.timer.textContent = call?.startedAt ? formatDuration(Date.now() - call.startedAt) : '0:00';
  updateThreadTalk();
}

function updateThreadTalk() {
  page.threadTalk.toggleAttribute('data-call', Boolean(state.call));
  page.threadTalkLabel.textContent = state.call ? `Back to call · ${page.timer.textContent}` : 'Talk to Dispatch';
}

function endCall(message, error = false) {
  const call = state.call;
  if (call) {
    state.call = null;
    clearInterval(call.timer);
    clearInterval(call.sampler);
    call.socket?.close();
    call.peer?.close();
    call.mic?.getTracks().forEach((track) => track.stop());
    call.audio?.close().catch((closeError) => console.debug('Dispatch audio close', closeError));
    call.wakeLock?.release().catch((releaseError) => console.debug('Dispatch screen lock release', releaseError));
    page.speaker.srcObject = null;
    page.play.hidden = true;
    page.mute.setAttribute('aria-pressed', 'false');
    page.mute.setAttribute('aria-label', 'Mute');
    page.log.replaceChildren();
    page.body.removeAttribute('data-compact');
    page.timer.textContent = '0:00';
    setStatus('Tap to talk');
    setCaption(HOME_HINT, null);
    orb.setMode('idle', idleLevel);
    updateThreadTalk();
    if (state.view === 'call') {
      setView('home');
      loadSessions();
    }
  }
  showNotice(message || '', error);
}

// Controls

page.pairForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const button = page.pairForm.querySelector('button');
  button.disabled = true;
  try {
    const response = await fetch('/dispatch/pair', { method: 'POST', body: page.code.value.trim() });
    if (!response.ok) throw Error((await response.text()) || 'Pairing failed.');
    page.code.value = '';
    showNotice('');
    await loadSessions();
  } catch (error) {
    const unreachable = error instanceof TypeError || !error.message;
    showNotice(unreachable ? 'The hub can’t be reached. Check that Tailscale is on.' : error.message, true);
  } finally {
    button.disabled = false;
  }
});

page.talk.addEventListener('click', () => {
  if (state.view === 'home' && !state.call) startCall();
});

page.mute.addEventListener('click', () => {
  const call = state.call;
  if (!call) return;
  call.muted = !call.muted;
  page.mute.setAttribute('aria-pressed', String(call.muted));
  page.mute.setAttribute('aria-label', call.muted ? 'Unmute' : 'Mute');
  if (call.connected) call.mic?.getAudioTracks().forEach((track) => { track.enabled = !call.muted; });
  updateCallStatus(call);
});

page.end.addEventListener('click', () => endCall('Call ended.'));

page.play.addEventListener('click', () => {
  page.speaker.play()
    .then(() => { page.play.hidden = true; })
    .catch(() => showNotice('The browser blocked the speaker. Try again.', true));
});

page.showAll.addEventListener('click', () => {
  state.showAll = true;
  renderThreads();
});

page.showCalls.addEventListener('click', () => {
  state.showAllCalls = true;
  renderThreads();
});

page.back.addEventListener('click', () => history.back());

page.threadTalk.addEventListener('click', () => {
  // Leaving the thread returns to the call, or starts one within this tap.
  history.back();
  if (!state.call) startCall();
});

window.addEventListener('popstate', (event) => {
  const explain = event.state?.explain;
  if (explain) {
    if (state.thread !== event.state.thread) showThread(event.state.thread, { push: false });
    openExplain(explain, event.state.thread, { push: false });
    return;
  }
  if (explainState.id) {
    closeExplain();
    if (event.state?.thread && event.state.thread === state.thread) {
      loadThread(state.thread, false);
      return;
    }
  }
  if (event.state?.thread) {
    showThread(event.state.thread, { push: false });
    return;
  }
  if (event.state?.alerts) {
    showAlerts({ push: false });
    return;
  }
  leaveThread();
  if (state.view === 'pair' || state.view === 'loading') return;
  setView(state.call ? 'call' : 'home');
  if (!state.call) loadSessions();
});

document.addEventListener('visibilitychange', () => {
  const call = state.call;
  if (call && document.hidden) call.leftPage = true;
  // The screen lock is released whenever the page is hidden; take it again.
  if (call && !document.hidden) keepScreenOn(call);
  if (!document.hidden && state.view === 'home') loadSessions();
  if (!document.hidden && state.view === 'thread' && state.thread) loadThread(state.thread, false);
  if (!document.hidden && explainState.id) loadExplain(explainState.id, false);
});

window.addEventListener('pagehide', () => {
  endCall(null);
  stopExplainVoice();
});

page.explainClose.addEventListener('click', () => history.back());
page.explainForm.addEventListener('submit', (event) => {
  event.preventDefault();
  askExplainer(page.explainText.value);
});
page.explainText.addEventListener('input', fitExplainBox);
page.explainText.addEventListener('keydown', (event) => {
  if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && matchMedia('(hover: hover)').matches) {
    event.preventDefault();
    askExplainer(page.explainText.value);
  }
});
for (const chip of page.explainChips.querySelectorAll('button')) {
  chip.addEventListener('click', () => askExplainer(chip.textContent));
}
page.explain.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') history.back();
});

page.alertsOpen.addEventListener('click', () => showAlerts());
page.alertsBack.addEventListener('click', () => history.back());
page.notifyOn.addEventListener('click', () => turnOnNotifications(page.notifyOn));
page.notifyLater.addEventListener('click', () => {
  writeSetting('bannerDismissed', true);
  renderPush();
});
page.alertsOn.addEventListener('click', () => turnOnNotifications(page.alertsOn));
page.alertsOff.addEventListener('click', turnOffNotifications);
page.alertsTest.addEventListener('click', sendTestNotification);
for (const button of page.alertsSwitches) button.addEventListener('click', () => toggleKind(button));
page.approvalApprove.addEventListener('click', () => answerApproval('approve'));
page.approvalReject.addEventListener('click', () => answerApproval('reject'));
page.replyForm.addEventListener('submit', (event) => {
  event.preventDefault();
  sendReply();
});
page.replyText.addEventListener('input', fitReplyBox);

// Tapping a notification while Dispatch is open lands here.
navigator.serviceWorker?.addEventListener('message', (event) => {
  if (event.data?.type !== 'open') return;
  const id = new URL(event.data.url, location.origin).searchParams.get('thread');
  if (!id) return;
  if (state.view === 'pair' || state.view === 'loading') pendingThread = id;
  else showThread(id);
});

setInterval(() => {
  if (state.view === 'home' && !document.hidden) loadSessions();
}, REFRESH_MS);

page.hubName.textContent = location.hostname.split('.')[0];
page.pairHost.textContent = location.hostname;
setCaption(HOME_HINT, null);
loadSessions();
