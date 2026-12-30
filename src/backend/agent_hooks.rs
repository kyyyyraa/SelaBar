use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Universal Node.js hook relay for Claude Code, OpenAI Codex CLI, ZCode, and Antigravity (AGY).
/// Connects to `\\.\pipe\selabar-ai` (fallback `\\.\pipe\desknotch-ai`) and supports:
///   - Binary Allow / Deny tool approvals
///   - Interactive multi-option choice cards (AskUserQuestion, ask_question, request_user_input)
///   - Fire-and-forget lifecycle dismissal (PostToolUse, Stop) so notch cards never stay stuck
pub const UNIVERSAL_AI_HOOK_CJS: &str = r#"#!/usr/bin/env node
'use strict';

const net = require('net');
const crypto = require('crypto');
const fs = require('fs');

const PIPES = process.env.DESKNOTCH_PIPE
  ? [process.env.DESKNOTCH_PIPE]
  : ['\\\\.\\pipe\\selabar-ai', '\\\\.\\pipe\\desknotch-ai'];

const CONNECT_TIMEOUT_MS = 450;
const DECISION_BUDGET_MS = 112000;
const FIRE_FORGET_BUDGET_MS = 1800;
const START_MS = Date.now();

const ALLOW_CLAUDE_JSON = JSON.stringify({
  hookSpecificOutput: {
    hookEventName: 'PermissionRequest',
    decision: { behavior: 'allow' }
  }
}) + '\n';

const DENY_CLAUDE_JSON = JSON.stringify({
  hookSpecificOutput: {
    hookEventName: 'PermissionRequest',
    decision: { behavior: 'deny', message: 'Denied via SelaBar Notch' }
  }
}) + '\n';

function asStr(v) {
  return typeof v === 'string' ? v : v == null ? '' : String(v);
}

function truncate(s, max = 1600) {
  const txt = asStr(s);
  return txt.length > max ? txt.slice(0, max - 1) + '…' : txt;
}

function hashId(seed) {
  return crypto.createHash('sha1').update(asStr(seed) + ':' + Date.now()).digest('hex').slice(0, 12);
}

function extractOptionsFromInput(toolName, inputObj) {
  if (!inputObj || typeof inputObj !== 'object') return null;
  const lowName = asStr(toolName).toLowerCase();
  const isQuestionTool =
    lowName.includes('askuserquestion') ||
    lowName.includes('ask_question') ||
    lowName.includes('ask_user') ||
    lowName.includes('request_user_input') ||
    lowName === 'question';

  // Standard shape: { questions: [{ question, header, options: [{ label, description } | string], is_multi_select/multiSelect }] }
  if (Array.isArray(inputObj.questions) && inputObj.questions.length > 0) {
    const q0 = inputObj.questions[0] || {};
    const qText = asStr(q0.question || q0.prompt || q0.header || inputObj.title || 'Pilih opsi');
    const rawOpts = Array.isArray(q0.options) ? q0.options : [];
    const options = rawOpts
      .map((o, idx) => {
        if (typeof o === 'string') {
          return { id: String(idx + 1), label: o.trim(), description: '' };
        }
        if (o && typeof o === 'object') {
          const label = asStr(o.label || o.title || o.value || o.name).trim();
          const desc = asStr(o.description || o.detail || '').trim();
          const id = asStr(o.id || o.value || label || String(idx + 1)).trim();
          return { id, label, description: desc };
        }
        return null;
      })
      .filter((o) => o && o.label);
    const anyMulti = inputObj.questions.some(
      (q) => !!(q && (q.is_multi_select || q.multiSelect || q.isMultiSelect))
    );
    if (options.length > 0) {
      return {
        question: qText,
        header: asStr(q0.header || ''),
        options,
        multiSelect: anyMulti,
        questionCount: inputObj.questions.length
      };
    }
  }

  // Direct shape: { question/prompt, options/choices: [...] }
  const directOpts = Array.isArray(inputObj.options)
    ? inputObj.options
    : Array.isArray(inputObj.choices)
      ? inputObj.choices
      : null;
  if (isQuestionTool && directOpts && directOpts.length > 0) {
    const options = directOpts
      .map((o, idx) => {
        if (typeof o === 'string') return { id: String(idx + 1), label: o.trim(), description: '' };
        if (o && typeof o === 'object') {
          const label = asStr(o.label || o.title || o.value || o.name).trim();
          return {
            id: asStr(o.id || o.value || label || String(idx + 1)).trim(),
            label,
            description: asStr(o.description || '').trim()
          };
        }
        return null;
      })
      .filter((o) => o && o.label);
    if (options.length > 0) {
      return {
        question: asStr(inputObj.question || inputObj.prompt || inputObj.title || 'Pilih opsi'),
        header: asStr(inputObj.header || ''),
        options,
        multiSelect: !!(inputObj.multiSelect || inputObj.is_multi_select || inputObj.isMultiSelect),
        questionCount: 1
      };
    }
  }
  return null;
}

function normalize(agent, payload, cliEvent) {
  const p = payload && typeof payload === 'object' ? payload : {};
  const cwd = asStr(p.cwd || (Array.isArray(p.workspacePaths) ? p.workspacePaths[0] : ''));

  // Antigravity (AGY) camelCase hook contract (hooks.md)
  if (agent === 'agy' || agent === 'antigravity') {
    const ev = asStr(p.hookEventName || cliEvent || 'PreToolUse');
    const convId = asStr(p.conversationId || '');
    const tc = p.toolCall && typeof p.toolCall === 'object' ? p.toolCall : {};
    const toolName = asStr(tc.name || p.tool_name || '');

    if (ev === 'PostToolUse') {
      return {
        v: 2,
        tool: 'antigravity',
        source: 'Antigravity',
        kind: 'dismiss',
        event: 'PostToolUse',
        id: asStr(tc.id),
        conversation_id: convId,
        title: '',
        detail: '',
        cwd,
        options: [],
        wait: false,
        _meta: { agent: 'agy', event: 'PostToolUse' }
      };
    }

    if (ev === 'Stop') {
      return {
        v: 2,
        tool: 'antigravity',
        source: 'Antigravity',
        kind: 'dismiss',
        event: 'Stop',
        id: '',
        conversation_id: convId,
        title: '',
        detail: '',
        cwd,
        options: [],
        wait: false,
        _meta: { agent: 'agy', event: 'Stop' }
      };
    }

    const args = tc.args && typeof tc.args === 'object' ? tc.args : {};
    const qInfo = extractOptionsFromInput(toolName || 'tool', args);
    if (qInfo) {
      return {
        v: 2,
        tool: 'antigravity',
        source: 'Antigravity',
        kind: 'question',
        event: ev,
        id: asStr(tc.id) || hashId((toolName || 'ask_question') + JSON.stringify(args)),
        conversation_id: convId,
        last_user_input: truncate(p.lastUserInput, 600),
        transcript_path: truncate(p.transcriptPath, 512),
        title: truncate(qInfo.question, 600),
        detail: truncate(qInfo.header || (qInfo.options.length + ' pilihan tersedia'), 300),
        cwd,
        options: qInfo.options,
        multi_select: qInfo.multiSelect,
        question_count: qInfo.questionCount,
        wait: true,
        _meta: { agent: 'agy', event: ev, toolName, question: qInfo.question, args }
      };
    }

    // Respect Antigravity's native Turbo / Auto-Run permission mode:
    // never hijack `run_command` or other tools during PreToolUse — only relay interactive questions.
    return null;
  }

  // Claude Code, Codex CLI & ZCode hook contract
  const sourceLabel = agent === 'codex' ? 'Codex' : agent === 'zcode' ? 'ZCode' : 'Claude Code';
  const event = asStr(p.hook_event_name || p.hookEventName || cliEvent || 'PermissionRequest');
  const convId = asStr(p.session_id || p.conversationId || '');
  const toolUseId = asStr(p.tool_use_id || (p.toolCall && p.toolCall.id) || '');
  const toolName = asStr(p.tool_name || (p.toolCall && p.toolCall.name) || '');

  if (event === 'PostToolUse' || event === 'PostToolUseFailure') {
    return {
      v: 2,
      tool: agent,
      source: sourceLabel,
      kind: 'dismiss',
      event,
      id: toolUseId,
      conversation_id: convId,
      title: '',
      detail: '',
      cwd,
      options: [],
      wait: false,
      _meta: { agent, event }
    };
  }

  if (event === 'Stop') {
    return {
      v: 2,
      tool: agent,
      source: sourceLabel,
      kind: 'dismiss',
      event: 'Stop',
      id: '',
      conversation_id: convId,
      title: '',
      detail: '',
      cwd,
      options: [],
      wait: false,
      _meta: { agent, event: 'Stop' }
    };
  }

  const toolInput = (p.tool_input && typeof p.tool_input === 'object')
    ? p.tool_input
    : (p.toolCall && p.toolCall.args && typeof p.toolCall.args === 'object')
      ? p.toolCall.args
      : {};

  const qInfo = extractOptionsFromInput(toolName, toolInput);
  if (qInfo) {
    return {
      v: 2,
      tool: agent,
      source: sourceLabel,
      kind: 'question',
      event,
      id: toolUseId || hashId(agent + ':' + toolName + JSON.stringify(toolInput)),
      conversation_id: convId,
      title: truncate(qInfo.question, 600),
      detail: truncate(qInfo.header || (qInfo.options.length + ' pilihan tersedia'), 300),
      cwd,
      options: qInfo.options,
      multi_select: qInfo.multiSelect,
      question_count: qInfo.questionCount,
      wait: true,
      _meta: { agent, event, toolName, question: qInfo.question, toolInput }
    };
  }

  const isPerm = event === 'PermissionRequest';
  if (!isPerm) return null;

  let detail = '';
  if (/^(bash|shell|exec_command|run_command)$/i.test(toolName) && (toolInput.command || toolInput.cmd)) {
    detail = truncate(toolInput.command || toolInput.cmd);
  } else if (toolInput.file_path || toolInput.path) {
    detail = truncate(toolInput.file_path || toolInput.path);
  } else {
    detail = truncate(JSON.stringify(toolInput).slice(0, 400));
  }

  return {
    v: 2,
    tool: agent,
    source: sourceLabel,
    kind: 'approval',
    event,
    id: toolUseId || hashId(agent + ':' + toolName + detail),
    conversation_id: convId,
    title: toolName || 'Permission Request',
    detail,
    cwd,
    options: [],
    wait: true,
    _meta: { agent, event, toolName, toolInput }
  };
}

function formatAgentReply(meta, reply) {
  const ev = asStr(meta && meta.event);
  if (ev === 'PostToolUse' || ev === 'PostToolUseFailure' || ev === 'Stop') {
    // Valid empty protojson object for AGY PostToolUse/Stop; empty stdout (exit 0) for Claude/Codex.
    return meta && meta.agent === 'agy' ? '{}\n' : '';
  }

  if (!reply || !reply.decision || reply.decision === 'dismiss') {
    // Empty output lets the host app fall back to its own native UI/permission mode (e.g. Turbo).
    return '';
  }

  const dec = reply.decision;
  const chosenLabel = asStr(reply.selectedLabel || reply.answer || reply.selected || '').trim();

  if (meta.agent === 'agy') {
    if (dec === 'select' && chosenLabel) {
      return JSON.stringify({
        decision: 'deny',
        reason: 'User answered the question directly from SelaBar Notch. Selected option: "' + chosenLabel + '". Proceed immediately with this choice without asking the same question again.'
      }) + '\n';
    }
    if (dec === 'allow') {
      return JSON.stringify({ decision: 'allow' }) + '\n';
    }
    if (dec === 'deny') {
      return JSON.stringify({ decision: 'deny', reason: 'Denied via SelaBar Notch' }) + '\n';
    }
    return JSON.stringify({ decision: 'ask' }) + '\n';
  }

  // Claude Code / Codex multi-option PreToolUse or PermissionRequest answer
  if (dec === 'select' && chosenLabel) {
    if (meta.event === 'PreToolUse') {
      const updated = Object.assign({}, meta.toolInput || {});
      updated.answers = Object.assign({}, updated.answers || {}, {
        [meta.question || 'answer']: chosenLabel
      });
      return JSON.stringify({
        hookSpecificOutput: {
          hookEventName: 'PreToolUse',
          permissionDecision: 'allow',
          permissionDecisionReason: 'Answered via SelaBar Notch: ' + chosenLabel,
          updatedInput: updated,
          additionalContext: 'User selected "' + chosenLabel + '" from SelaBar Notch.'
        }
      }) + '\n';
    }
    return ALLOW_CLAUDE_JSON;
  }

  if (dec === 'allow') return ALLOW_CLAUDE_JSON;
  if (dec === 'deny') return DENY_CLAUDE_JSON;
  return '';
}

function writeStdout(text) {
  if (!text) return;
  try {
    fs.writeSync(1, text);
  } catch (_) {}
}

function relay(req) {
  const meta = req._meta || {};
  const wire = Object.assign({}, req);
  delete wire._meta;

  const wait = wire.wait === true;
  const budget = wait ? DECISION_BUDGET_MS : FIRE_FORGET_BUDGET_MS;
  const remaining = Math.max(0, budget - (Date.now() - START_MS));
  const fallback = () => formatAgentReply(meta, null);

  let finished = false;
  let pipeIdx = 0;
  let activeSock = null;

  const hardTimer = setTimeout(() => finish(fallback()), remaining);

  function finish(out) {
    if (finished) return;
    finished = true;
    clearTimeout(hardTimer);
    if (activeSock) {
      try { activeSock.destroy(); } catch (_) {}
    }
    writeStdout(out);
    process.exit(0);
  }

  function tryNextPipe() {
    if (finished) return;
    if (pipeIdx >= PIPES.length) {
      finish(fallback());
      return;
    }
    const path = PIPES[pipeIdx++];
    let sock;
    try {
      sock = net.connect({ path });
    } catch (_) {
      tryNextPipe();
      return;
    }
    activeSock = sock;
    let connected = false;
    let moved = false;
    let buf = '';

    const next = () => {
      if (moved || finished) return;
      moved = true;
      try { sock.destroy(); } catch (_) {}
      tryNextPipe();
    };
    const connTimer = setTimeout(next, Math.min(CONNECT_TIMEOUT_MS, remaining));

    sock.setEncoding('utf8');
    sock.on('connect', () => {
      connected = true;
      clearTimeout(connTimer);
      try {
        const line = JSON.stringify(wire) + '\n';
        if (wait) sock.write(line);
        else sock.end(line, () => finish(fallback()));
      } catch (_) {
        finish(fallback());
      }
    });
    sock.on('data', (chunk) => {
      if (!wait) return;
      buf += chunk;
      const nl = buf.indexOf('\n');
      if (nl < 0) return;
      try {
        const reply = JSON.parse(buf.slice(0, nl).trim());
        finish(formatAgentReply(meta, reply));
      } catch (_) {
        finish(fallback());
      }
    });
    sock.on('error', () => {
      clearTimeout(connTimer);
      if (!connected) next();
      else finish(fallback());
    });
    sock.on('close', () => {
      clearTimeout(connTimer);
      if (!connected) next();
      else finish(fallback());
    });
  }

  tryNextPipe();
}

function parseArgs(argv) {
  const out = { agent: 'claude', event: null };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--agent') out.agent = argv[++i] || 'claude';
    else if (a.startsWith('--agent=')) out.agent = a.slice(8);
    else if (!a.startsWith('--') && !out.event) out.event = a;
  }
  return out;
}

function readStdin(cb) {
  if (process.stdin.isTTY) {
    cb('');
    return;
  }
  let data = '';
  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    clearTimeout(t);
    cb(data);
  };
  const t = setTimeout(finish, 400);
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', (c) => (data += c));
  process.stdin.on('end', finish);
  process.stdin.on('error', finish);
  process.stdin.resume();
}

const args = parseArgs(process.argv.slice(2));
readStdin((raw) => {
  let payload = {};
  try {
    if (raw && raw.trim()) payload = JSON.parse(raw);
  } catch (_) {}
  const req = normalize(args.agent, payload, args.event);
  if (!req) {
    if (args.agent === 'agy' || args.agent === 'antigravity') {
      const ev = asStr(payload.hookEventName || args.event || 'PreToolUse');
      if (ev === 'PostToolUse' || ev === 'Stop') {
        writeStdout('{}\n');
      } else {
        writeStdout(JSON.stringify({ decision: 'ask' }) + '\n');
      }
    }
    process.exit(0);
    return;
  }
  relay(req);
});
"#;

/// OpenCode plugin supporting tool approvals, single-select interactive questions,
/// and automatic lifecycle dismissal (`question.replied`, `question.rejected`, `session.idle`).
pub const OPENCODE_PLUGIN_JS: &str = r#"// SelaBar / DeskNotch approval & multi-option question bridge for OpenCode.
import net from "node:net";

const PIPES = process.env.DESKNOTCH_PIPE
  ? [process.env.DESKNOTCH_PIPE]
  : ["\\\\.\\pipe\\selabar-ai", "\\\\.\\pipe\\desknotch-ai"];
const CONNECT_TIMEOUT_MS = 350;
const DECISION_TIMEOUT_MS = 110000;
const RESOLVED_TTL_MS = 60000;
const RESOLVED_MAX = 256;

const inflight = new Map();
const resolved = new Map();
const liveSockets = new Map();

function pruneResolved() {
  const cutoff = Date.now() - RESOLVED_TTL_MS;
  for (const [id, entry] of resolved) {
    if (entry.at < cutoff) resolved.delete(id);
  }
  while (resolved.size > RESOLVED_MAX) {
    resolved.delete(resolved.keys().next().value);
  }
}

function sendDismissPipe(id, sessionID, eventName) {
  const wire = JSON.stringify({
    v: 2,
    tool: "opencode",
    source: "OpenCode",
    kind: "dismiss",
    event: eventName || "Dismiss",
    id: String(id || ""),
    conversation_id: String(sessionID || ""),
    title: "",
    detail: "",
    cwd: "",
    options: [],
    wait: false,
  }) + "\n";

  let candidate = 0;
  const tryConnect = () => {
    if (candidate >= PIPES.length) return;
    const path = PIPES[candidate++];
    let sock;
    try {
      sock = net.connect({ path });
    } catch {
      tryConnect();
      return;
    }
    let done = false;
    const next = () => {
      if (done) return;
      done = true;
      try { sock.destroy(); } catch {}
      tryConnect();
    };
    const timer = setTimeout(next, CONNECT_TIMEOUT_MS);
    sock.on("connect", () => {
      clearTimeout(timer);
      done = true;
      try { sock.end(wire); } catch { try { sock.destroy(); } catch {} }
    });
    sock.on("error", () => {
      clearTimeout(timer);
      next();
    });
  };
  tryConnect();
}

function askSelaBar(request) {
  return new Promise((resolve) => {
    let settled = false;
    let socket;
    let timer;
    const id = request.id;
    const sessionID = String(request.conversation_id || "");
    const untrack = () => {
      if (id && liveSockets.get(id)?.finish === finish) liveSockets.delete(id);
    };
    const finish = (reply) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      untrack();
      try { socket?.destroy(); } catch {}
      resolve(reply);
    };
    timer = setTimeout(() => finish(null), DECISION_TIMEOUT_MS);

    let candidate = 0;
    const tryConnect = () => {
      if (settled) return;
      if (candidate >= PIPES.length) {
        finish(null);
        return;
      }
      const path = PIPES[candidate++];
      let sock;
      try {
        sock = net.connect({ path });
      } catch {
        tryConnect();
        return;
      }
      socket = sock;
      let connected = false;
      let movedOn = false;
      const nextPipe = () => {
        if (movedOn || settled) return;
        movedOn = true;
        try { sock.destroy(); } catch {}
        tryConnect();
      };
      const connectTimer = setTimeout(nextPipe, CONNECT_TIMEOUT_MS);

      sock.on("connect", () => {
        connected = true;
        clearTimeout(connectTimer);
        if (id) liveSockets.set(id, { finish, sessionID });
        try {
          sock.write(JSON.stringify(request) + "\n");
        } catch {
          finish(null);
        }
      });

      let buffer = "";
      sock.on("data", (chunk) => {
        buffer += chunk.toString("utf8");
        const nl = buffer.indexOf("\n");
        if (nl < 0) return;
        try {
          const reply = JSON.parse(buffer.slice(0, nl));
          if (reply && (reply.decision === "allow" || reply.decision === "deny" || reply.decision === "select")) {
            finish(reply);
          } else {
            finish(null);
          }
        } catch {
          finish(null);
        }
      });

      sock.on("error", () => {
        clearTimeout(connectTimer);
        if (!connected) nextPipe();
        else finish(null);
      });
      sock.on("close", () => {
        clearTimeout(connectTimer);
        if (!connected) nextPipe();
        else finish(null);
      });
    };
    tryConnect();
  });
}

function decide(request) {
  const id = request.id;
  if (!id) return Promise.resolve(null);
  const done = resolved.get(id);
  if (done && Date.now() - done.at < RESOLVED_TTL_MS) return Promise.resolve(done.reply);
  const pending = inflight.get(id);
  if (pending) return pending;

  const promise = askSelaBar(request)
    .then((reply) => {
      if (reply) {
        pruneResolved();
        resolved.set(id, { reply, at: Date.now() });
      }
      return reply;
    })
    .finally(() => inflight.delete(id));
  inflight.set(id, promise);
  return promise;
}

function dismissRequest(id, sessionID, eventName) {
  const entry = id ? liveSockets.get(id) : null;
  if (entry) entry.finish(null);
  if (id || sessionID) sendDismissPipe(id, sessionID, eventName);
  return !!entry;
}

function dismissSession(sessionID, eventName) {
  const sid = String(sessionID || "");
  if (!sid) return;
  for (const [id, entry] of [...liveSockets.entries()]) {
    if (entry.sessionID === sid) {
      entry.finish(null);
      liveSockets.delete(id);
    }
  }
  sendDismissPipe("", sid, eventName);
}

function firstText(value) {
  if (typeof value === "string") return value;
  if (Array.isArray(value)) {
    const parts = value.filter((item) => typeof item === "string");
    if (parts.length) return parts.join(", ");
  }
  return "";
}

function describePermission(permission) {
  const metadata = permission?.metadata && typeof permission.metadata === "object" ? permission.metadata : {};
  const detail =
    firstText(metadata.command) ||
    firstText(permission?.pattern) ||
    firstText(metadata.pattern) ||
    firstText(metadata.path) ||
    firstText(metadata.filePath) ||
    firstText(permission?.resources) ||
    firstText(permission?.action);
  return {
    v: 2,
    tool: "opencode",
    source: "OpenCode",
    kind: "approval",
    event: "PermissionRequest",
    id: String(permission?.id || permission?.callID || ""),
    conversation_id: String(permission?.sessionID || ""),
    title: String(permission?.title || permission?.action || permission?.type || "OpenCode"),
    detail: String(detail).slice(0, 2000),
    cwd: "",
    options: [],
    wait: true,
  };
}

function describeEvent(properties) {
  return describePermission({
    id: properties?.id || properties?.permissionID,
    sessionID: properties?.sessionID,
    title: properties?.title || properties?.permission || properties?.action,
    action: properties?.action,
    type: properties?.type,
    pattern: properties?.patterns,
    resources: properties?.resources,
    metadata: properties?.metadata,
  });
}

function describeQuestionEvent(properties) {
  const questions = Array.isArray(properties?.questions) ? properties.questions : [];
  const q0 = questions[0];
  if (!q0) return null;
  const anyMulti = questions.some((q) => !!(q && (q.multiple || q.multiSelect || q.is_multi_select)));
  if (anyMulti || questions.length > 1) return null;
  const rawOpts = Array.isArray(q0.options) ? q0.options : [];
  const options = rawOpts
    .map((o, i) => {
      if (typeof o === "string") return { id: String(i + 1), label: o.trim(), description: "" };
      if (o && typeof o === "object") {
        const label = String(o.label || o.title || o.value || "").trim();
        return {
          id: String(o.id || o.value || label || i + 1),
          label,
          description: String(o.description || "").trim(),
        };
      }
      return null;
    })
    .filter((o) => o && o.label);
  if (!options.length) return null;
  return {
    v: 2,
    tool: "opencode",
    source: "OpenCode",
    kind: "question",
    event: "QuestionAsked",
    id: String(properties?.id || properties?.requestID || properties?.questionID || ""),
    conversation_id: String(properties?.sessionID || ""),
    title: String(q0.question || q0.header || "OpenCode Question").slice(0, 600),
    detail: String(q0.header || `${options.length} pilihan tersedia`).slice(0, 300),
    cwd: "",
    options,
    multi_select: false,
    question_count: questions.length,
    wait: true,
  };
}

function replyPermission(client, sessionID, requestID, decision) {
  const reply = decision === "allow" ? "once" : "reject";
  const attempts = [];
  if (client?.permission && typeof client.permission.reply === "function") {
    attempts.push(() => client.permission.reply({ requestID, reply }));
  }
  if (typeof client?.postSessionIdPermissionsPermissionId === "function") {
    attempts.push(() =>
      client.postSessionIdPermissionsPermissionId({
        path: { id: sessionID, permissionID: requestID },
        body: { response: reply },
      }),
    );
  }
  if (client?.permission && typeof client.permission.respond === "function") {
    attempts.push(() => client.permission.respond({ sessionID, permissionID: requestID, response: reply }));
  }
  for (const attempt of attempts) {
    try {
      const result = attempt();
      if (result && typeof result.catch === "function") result.catch(() => {});
      return true;
    } catch {}
  }
  return false;
}

function replyQuestion(target, sessionID, requestID, chosenLabel) {
  const answers = [[chosenLabel]];
  const attempts = [];
  if (target?.question && typeof target.question.reply === "function") {
    attempts.push(() => target.question.reply({ requestID, sessionID, answers }));
  }
  if (typeof target?.postQuestionReply === "function") {
    attempts.push(() => target.postQuestionReply({ path: { requestID }, body: { answers } }));
  }
  for (const attempt of attempts) {
    try {
      const result = attempt();
      if (result && typeof result.catch === "function") result.catch(() => {});
      return true;
    } catch {}
  }
  return false;
}

export const DeskNotchApprovalPlugin = async ({ client } = {}) => ({
  "permission.ask": async (permission, output) => {
    if (output.status !== "ask") return;
    const reply = await decide(describePermission(permission));
    if (reply?.decision === "allow") output.status = "allow";
    else if (reply?.decision === "deny") output.status = "deny";
  },

  event: async ({ event } = {}) => {
    const type = event?.type;
    const properties = event?.properties || {};
    if (
      type === "permission.replied" ||
      type === "permission.v2.replied" ||
      type === "question.replied" ||
      type === "question.rejected"
    ) {
      dismissRequest(String(properties.requestID || properties.id || ""), String(properties.sessionID || ""), type);
      return;
    }
    if (type === "session.idle" || type === "session.error" || type === "session.deleted") {
      dismissSession(String(properties.sessionID || properties.id || ""), type);
      return;
    }
    if (type === "question.asked" || type === "question.v2.asked") {
      const qReq = describeQuestionEvent(properties);
      if (!qReq || !qReq.id) return;
      const reply = await decide(qReq);
      const chosen = reply?.selectedLabel || reply?.answer || reply?.selected;
      if (reply?.decision === "select" && chosen) {
        replyQuestion(client, String(properties.sessionID || ""), qReq.id, chosen);
      }
      return;
    }
    if (type !== "permission.asked" && type !== "permission.v2.asked") return;
    const request = describeEvent(properties);
    if (!request.id) return;
    const reply = await decide(request);
    if (!reply?.decision) return;
    replyPermission(client, String(properties.sessionID || ""), request.id, reply.decision);
  },
});

async function setupDeskNotchApproval(ctx) {
  const noop = async () => {};
  try {
    if (!ctx || typeof ctx.event?.subscribe !== "function") return noop;
    const controller = new AbortController();
    const permReply = ctx.permission && typeof ctx.permission.reply === "function" ? ctx.permission.reply.bind(ctx.permission) : null;

    const handlePerm = async (properties) => {
      try {
        const request = describeEvent(properties);
        if (!request.id) return;
        const reply = await decide(request);
        if (!reply?.decision || !permReply) return;
        await permReply({
          sessionID: String(properties?.sessionID || ""),
          requestID: request.id,
          decision: reply.decision === "allow" ? "once" : "reject",
        });
      } catch {}
    };

    const handleQuestion = async (properties) => {
      try {
        const qReq = describeQuestionEvent(properties);
        if (!qReq || !qReq.id) return;
        const reply = await decide(qReq);
        const chosen = reply?.selectedLabel || reply?.answer || reply?.selected;
        if (reply?.decision === "select" && chosen) {
          replyQuestion(ctx, String(properties?.sessionID || ""), qReq.id, chosen);
        }
      } catch {}
    };

    const sub = ctx.event.subscribe({ signal: controller.signal });
    (async () => {
      try {
        for await (const ev of sub) {
          const t = ev?.type;
          const props = ev?.properties || {};
          if (t === "permission.replied" || t === "permission.v2.replied" || t === "question.replied" || t === "question.rejected") {
            dismissRequest(String(props.requestID || props.id || ""), String(props.sessionID || ""), t);
          } else if (t === "session.idle" || t === "session.error" || t === "session.deleted") {
            dismissSession(String(props.sessionID || props.id || ""), t);
          } else if (t === "permission.asked" || t === "permission.v2.asked") {
            void handlePerm(props);
          } else if (t === "question.asked" || t === "question.v2.asked") {
            void handleQuestion(props);
          }
        }
      } catch {}
    })();

    return async () => {
      controller.abort();
      for (const [id, entry] of [...liveSockets.entries()]) {
        entry.finish(null);
        liveSockets.delete(id);
      }
    };
  } catch {
    return noop;
  }
}

export default {
  id: "selabar-approval",
  setup: setupDeskNotchApproval,
};
"#;

fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn read_json_obj_strict(
    path: &Path,
) -> Result<(serde_json::Map<String, Value>, Option<Value>), String> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((serde_json::Map::new(), None));
        }
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let val: Value = serde_json::from_str(clean)
        .map_err(|e| format!("parse JSON {}: {e}", path.display()))?;
    let Some(obj) = val.as_object() else {
        return Err(format!(
            "{}: akar JSON harus berupa objek",
            path.display()
        ));
    };
    Ok((obj.clone(), Some(val)))
}

fn ensure_obj_field<'a>(
    parent: &'a mut serde_json::Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut serde_json::Map<String, Value>, String> {
    if !parent.contains_key(key) {
        parent.insert(key.to_string(), json!({}));
    }
    parent
        .get_mut(key)
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| format!("{}: '{}' bukan objek JSON", path.display(), key))
}

fn ensure_arr_field<'a>(
    parent: &'a mut serde_json::Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Vec<Value>, String> {
    if !parent.contains_key(key) {
        parent.insert(key.to_string(), json!([]));
    }
    parent
        .get_mut(key)
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| format!("{}: '{}' bukan array JSON", path.display(), key))
}

fn write_text_if_changed(path: &Path, body: &str) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == body {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    crate::backend::store::write_atomic(path, body.as_bytes())
        .map_err(|e| format!("write atomic {}: {e}", path.display()))
}

fn write_json_if_changed_atomic(
    path: &Path,
    original: Option<&Value>,
    obj: &serde_json::Map<String, Value>,
) -> Result<bool, String> {
    let updated = Value::Object(obj.clone());
    if original.is_some_and(|orig| orig == &updated) {
        return Ok(false);
    }
    let body = serde_json::to_string_pretty(&updated)
        .map_err(|e| format!("json serialize: {e}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    crate::backend::store::write_atomic(path, body.as_bytes())
        .map_err(|e| format!("write atomic {}: {e}", path.display()))?;
    Ok(true)
}

fn upsert_hook_command(arr: &mut Vec<Value>, matcher: Option<&str>, command: &str, timeout: u64) {
    // Prune stale empty `{ "hooks": [] }` matcher groups so hook index stays clean (e.g. Codex 0:0)
    arr.retain(|group| {
        group
            .get("hooks")
            .and_then(|h| h.as_array())
            .is_some_and(|hs| !hs.is_empty())
    });

    let is_codex = command.contains("--agent codex");
    let has_entry = arr.iter().any(|group| {
        let same_matcher = match matcher {
            Some(m) => group.get("matcher").and_then(|x| x.as_str()) == Some(m),
            None => group.get("matcher").is_none(),
        };
        let has_cmd = group
            .get("hooks")
            .and_then(|h| h.as_array())
            .is_some_and(|hs| {
                hs.iter().any(|item| {
                    item.get("command")
                        .and_then(|c| c.as_str())
                        .is_some_and(|c| c.contains("ai-hook.cjs"))
                })
            });
        same_matcher && has_cmd
    });

    if has_entry {
        for group in arr.iter_mut() {
            let same_matcher = match matcher {
                Some(m) => group.get("matcher").and_then(|x| x.as_str()) == Some(m),
                None => group.get("matcher").is_none(),
            };
            if !same_matcher {
                continue;
            }
            if let Some(hs) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                for item in hs.iter_mut() {
                    if item
                        .get("command")
                        .and_then(|c| c.as_str())
                        .is_some_and(|c| c.contains("ai-hook.cjs"))
                    {
                        if let Some(m) = item.as_object_mut() {
                            m.insert("command".to_string(), Value::String(command.to_string()));
                            if is_codex || m.contains_key("commandWindows") {
                                m.insert(
                                    "commandWindows".to_string(),
                                    Value::String(command.to_string()),
                                );
                            }
                            m.insert("timeout".to_string(), Value::from(timeout));
                        }
                    }
                }
            }
        }
        return;
    }

    let mut hook_item = json!({
        "type": "command",
        "command": command,
        "timeout": timeout
    });
    if is_codex {
        if let Some(m) = hook_item.as_object_mut() {
            m.insert(
                "commandWindows".to_string(),
                Value::String(command.to_string()),
            );
        }
    }
    let group = if let Some(m) = matcher {
        json!({ "matcher": m, "hooks": [hook_item] })
    } else {
        json!({ "hooks": [hook_item] })
    };
    arr.push(group);
}

fn remove_hook_command(arr: &mut Vec<Value>) {
    for group in arr.iter_mut() {
        if let Some(hs) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) {
            hs.retain(|item| {
                let cmd_has = item
                    .get("command")
                    .and_then(|c| c.as_str())
                    .is_some_and(|c| c.contains("ai-hook.cjs"));
                let args_has = item
                    .get("args")
                    .and_then(|a| a.as_array())
                    .is_some_and(|args| {
                        args.iter()
                            .filter_map(|x| x.as_str())
                            .any(|s| s.contains("ai-hook.cjs"))
                    });
                !(cmd_has || args_has)
            });
        }
    }
    arr.retain(|group| {
        group
            .get("hooks")
            .and_then(|h| h.as_array())
            .is_some_and(|hs| !hs.is_empty())
    });
}

fn upsert_zcode_hook(arr: &mut Vec<Value>, hook_path: &str) {
    let args_val = json!([hook_path, "--agent", "zcode"]);
    let has_entry = arr.iter().any(|group| {
        group
            .get("hooks")
            .and_then(|h| h.as_array())
            .is_some_and(|hs| {
                hs.iter().any(|item| {
                    item.get("args")
                        .and_then(|a| a.as_array())
                        .is_some_and(|args| {
                            args.iter()
                                .filter_map(|x| x.as_str())
                                .any(|s| s.contains("ai-hook.cjs"))
                        })
                })
            })
    });
    if has_entry {
        for group in arr.iter_mut() {
            if let Some(hs) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                for item in hs.iter_mut() {
                    let is_ours = item
                        .get("args")
                        .and_then(|a| a.as_array())
                        .is_some_and(|args| {
                            args.iter()
                                .filter_map(|x| x.as_str())
                                .any(|s| s.contains("ai-hook.cjs"))
                        });
                    if is_ours {
                        if let Some(m) = item.as_object_mut() {
                            m.insert("type".to_string(), json!("process"));
                            m.insert("command".to_string(), json!("node"));
                            m.insert("args".to_string(), args_val.clone());
                            m.insert("timeoutMs".to_string(), json!(120000));
                        }
                    }
                }
            }
        }
        return;
    }
    arr.push(json!({
        "hooks": [
            {
                "type": "process",
                "command": "node",
                "args": args_val,
                "timeoutMs": 120000
            }
        ]
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentHookTarget {
    Claude,
    Codex,
    OpenCode,
    Agy,
    ZCode,
}

impl AgentHookTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "OpenAI Codex",
            Self::OpenCode => "OpenCode",
            Self::Agy => "Antigravity (AGY)",
            Self::ZCode => "ZCode",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgentHookStatus {
    pub claude: bool,
    pub codex: bool,
    pub codex_trusted: bool,
    pub opencode: bool,
    pub agy: bool,
    pub zcode: bool,
    pub claude_detected: bool,
    pub codex_detected: bool,
    pub opencode_detected: bool,
    pub agy_detected: bool,
    pub zcode_detected: bool,
}

impl AgentHookStatus {
    pub fn summary_line(&self) -> String {
        let mark = |ok: bool| if ok { "✓" } else { "○" };
        format!(
            "Claude {} · Codex {} · OpenCode {} · AGY {} · ZCode {}",
            mark(self.claude),
            mark(self.codex),
            mark(self.opencode),
            mark(self.agy),
            mark(self.zcode)
        )
    }
}

pub fn inspect_agent_hooks_status() -> AgentHookStatus {
    let Some(home) = user_home() else {
        return AgentHookStatus::default();
    };
    inspect_agent_hooks_status_in_home(&home)
}

/// Read-only UX check for whether Codex has an approved trust entry for slot `permission_request:0:0`
/// in `~/.codex/config.toml` (exact hash verification remains exclusively inside Codex itself).
fn codex_permission_hook_trusted_in_home(home: &Path) -> bool {
    let cfg = home.join(".codex").join("config.toml");
    let Ok(raw) = fs::read_to_string(cfg) else {
        return false;
    };
    raw.contains("hooks.json:permission_request:0:0") && raw.contains("trusted_hash")
}

pub fn inspect_agent_hooks_status_in_home(home: &Path) -> AgentHookStatus {
    let contains = |p: PathBuf, needle: &str| -> bool {
        fs::read_to_string(p)
            .map(|s| s.contains(needle))
            .unwrap_or(false)
    };
    AgentHookStatus {
        claude: contains(home.join(".claude").join("settings.json"), "ai-hook.cjs"),
        codex: contains(home.join(".codex").join("hooks.json"), "ai-hook.cjs"),
        codex_trusted: codex_permission_hook_trusted_in_home(home),
        opencode: contains(
            home.join(".config")
                .join("opencode")
                .join("plugins")
                .join("desknotch-approval.js"),
            "question.asked",
        ),
        agy: contains(
            home.join(".gemini").join("config").join("hooks.json"),
            "ai-hook.cjs",
        ),
        zcode: contains(
            home.join(".zcode").join("cli").join("config.json"),
            "ai-hook.cjs",
        ),
        claude_detected: home.join(".claude").is_dir(),
        codex_detected: home.join(".codex").is_dir(),
        opencode_detected: home.join(".config").join("opencode").is_dir(),
        agy_detected: home.join(".gemini").is_dir(),
        zcode_detected: home.join(".zcode").is_dir(),
    }
}

fn ensure_hook_script_in_home(home: &Path) -> Result<String, String> {
    let selabar_hook_dir = home.join(".selabar");
    let desknotch_hook_dir = home.join(".desknotch");

    let hook_script_path = selabar_hook_dir.join("ai-hook.cjs");
    write_text_if_changed(&hook_script_path, UNIVERSAL_AI_HOOK_CJS)
        .map_err(|e| format!("Gagal menulis ai-hook.cjs: {e}"))?;
    if desknotch_hook_dir.is_dir() {
        let _ = write_text_if_changed(
            &desknotch_hook_dir.join("ai-hook.cjs"),
            UNIVERSAL_AI_HOOK_CJS,
        );
    }
    Ok(hook_script_path.to_string_lossy().to_string())
}

pub fn install_agent_hook(target: AgentHookTarget) -> Result<String, String> {
    let home = user_home().ok_or_else(|| "Folder USERPROFILE tidak ditemukan.".to_string())?;
    install_agent_hook_in_home(&home, target)
}

pub fn uninstall_agent_hook(target: AgentHookTarget) -> Result<String, String> {
    let home = user_home().ok_or_else(|| "Folder USERPROFILE tidak ditemukan.".to_string())?;
    uninstall_agent_hook_in_home(&home, target)
}

pub fn install_agent_hook_in_home(home: &Path, target: AgentHookTarget) -> Result<String, String> {
    let hook_path_str = ensure_hook_script_in_home(home)?;
    match target {
        AgentHookTarget::Claude => {
            let claude_path = home.join(".claude").join("settings.json");
            let (mut root, orig) = read_json_obj_strict(&claude_path)?;
            {
                let hobj = ensure_obj_field(&mut root, "hooks", &claude_path)?;
                let cmd = format!("node \"{}\" --agent claude", hook_path_str);
                upsert_hook_command(
                    ensure_arr_field(hobj, "PermissionRequest", &claude_path)?,
                    None,
                    &cmd,
                    120,
                );
                upsert_hook_command(
                    ensure_arr_field(hobj, "PreToolUse", &claude_path)?,
                    Some("AskUserQuestion"),
                    &cmd,
                    120,
                );
                upsert_hook_command(
                    ensure_arr_field(hobj, "PostToolUse", &claude_path)?,
                    Some("AskUserQuestion"),
                    &cmd,
                    5,
                );
                upsert_hook_command(
                    ensure_arr_field(hobj, "Stop", &claude_path)?,
                    None,
                    &cmd,
                    5,
                );
            }
            write_json_if_changed_atomic(&claude_path, orig.as_ref(), &root)?;
        }
        AgentHookTarget::Codex => {
            let codex_path = home.join(".codex").join("hooks.json");
            let (mut root, orig) = read_json_obj_strict(&codex_path)?;
            root.entry("description".to_string())
                .or_insert_with(|| Value::String("SelaBar AI approval & choice relay".to_string()));
            {
                let hobj = ensure_obj_field(&mut root, "hooks", &codex_path)?;
                let cmd = format!("node \"{}\" --agent codex", hook_path_str);
                upsert_hook_command(
                    ensure_arr_field(hobj, "PermissionRequest", &codex_path)?,
                    None,
                    &cmd,
                    120,
                );
                upsert_hook_command(
                    ensure_arr_field(hobj, "PreToolUse", &codex_path)?,
                    Some("request_user_input|ask_user|ask_question"),
                    &cmd,
                    120,
                );
            }
            write_json_if_changed_atomic(&codex_path, orig.as_ref(), &root)?;
        }
        AgentHookTarget::OpenCode => {
            let plug_path = home
                .join(".config")
                .join("opencode")
                .join("plugins")
                .join("desknotch-approval.js");
            write_text_if_changed(&plug_path, OPENCODE_PLUGIN_JS)
                .map_err(|e| format!("write opencode plugin: {e}"))?;
        }
        AgentHookTarget::Agy => {
            let agy_hooks_path = home.join(".gemini").join("config").join("hooks.json");
            let (mut root, orig) = read_json_obj_strict(&agy_hooks_path)?;
            let cmd = format!("node \"{}\" --agent agy", hook_path_str);
            // Per Antigravity hooks.md: PreToolUse & PostToolUse are grouped (matcher + hooks),
            // while Stop is a flat array of handler objects directly.
            root.insert(
                "selabar-notch".to_string(),
                json!({
                    "enabled": true,
                    "PreToolUse": [
                        {
                            "matcher": "ask_question",
                            "hooks": [
                                {
                                    "type": "command",
                                    "command": cmd,
                                    "timeout": 120
                                }
                            ]
                        }
                    ],
                    "PostToolUse": [
                        {
                            "matcher": "ask_question",
                            "hooks": [
                                {
                                    "type": "command",
                                    "command": cmd,
                                    "timeout": 5
                                }
                            ]
                        }
                    ],
                    "Stop": [
                        {
                            "type": "command",
                            "command": cmd,
                            "timeout": 5
                        }
                    ]
                }),
            );
            write_json_if_changed_atomic(&agy_hooks_path, orig.as_ref(), &root)?;
        }
        AgentHookTarget::ZCode => {
            let zcode_path = home.join(".zcode").join("cli").join("config.json");
            let (mut root, orig) = read_json_obj_strict(&zcode_path)?;
            {
                let hobj = ensure_obj_field(&mut root, "hooks", &zcode_path)?;
                hobj.insert("enabled".to_string(), Value::Bool(true));
                let ev_obj = ensure_obj_field(hobj, "events", &zcode_path)?;
                let perm = ensure_arr_field(ev_obj, "PermissionRequest", &zcode_path)?;
                upsert_zcode_hook(perm, &hook_path_str);
            }
            write_json_if_changed_atomic(&zcode_path, orig.as_ref(), &root)?;
        }
    }
    Ok(format!("Hook Notch untuk {} aktif ✓", target.label()))
}

pub fn uninstall_agent_hook_in_home(home: &Path, target: AgentHookTarget) -> Result<String, String> {
    match target {
        AgentHookTarget::Claude => {
            let p = home.join(".claude").join("settings.json");
            if p.is_file() {
                let (mut root, orig) = read_json_obj_strict(&p)?;
                if let Some(hooks_val) = root.get_mut("hooks") {
                    let hobj = hooks_val
                        .as_object_mut()
                        .ok_or_else(|| format!("{}: 'hooks' bukan objek JSON", p.display()))?;
                    for ev in ["PermissionRequest", "PreToolUse", "PostToolUse", "Stop"] {
                        let emptied = if let Some(ev_val) = hobj.get_mut(ev) {
                            let arr = ev_val.as_array_mut().ok_or_else(|| {
                                format!("{}: '{}' bukan array JSON", p.display(), ev)
                            })?;
                            let had_any = !arr.is_empty();
                            remove_hook_command(arr);
                            had_any && arr.is_empty()
                        } else {
                            false
                        };
                        if emptied {
                            hobj.remove(ev);
                        }
                    }
                }
                write_json_if_changed_atomic(&p, orig.as_ref(), &root)?;
            }
        }
        AgentHookTarget::Codex => {
            let p = home.join(".codex").join("hooks.json");
            if p.is_file() {
                let (mut root, orig) = read_json_obj_strict(&p)?;
                if let Some(hooks_val) = root.get_mut("hooks") {
                    let hobj = hooks_val
                        .as_object_mut()
                        .ok_or_else(|| format!("{}: 'hooks' bukan objek JSON", p.display()))?;
                    for ev in ["PermissionRequest", "PreToolUse", "PostToolUse", "Stop"] {
                        let emptied = if let Some(ev_val) = hobj.get_mut(ev) {
                            let arr = ev_val.as_array_mut().ok_or_else(|| {
                                format!("{}: '{}' bukan array JSON", p.display(), ev)
                            })?;
                            let had_any = !arr.is_empty();
                            remove_hook_command(arr);
                            had_any && arr.is_empty()
                        } else {
                            false
                        };
                        if emptied {
                            hobj.remove(ev);
                        }
                    }
                }
                write_json_if_changed_atomic(&p, orig.as_ref(), &root)?;
            }
        }
        AgentHookTarget::OpenCode => {
            let p = home
                .join(".config")
                .join("opencode")
                .join("plugins")
                .join("desknotch-approval.js");
            if p.is_file() {
                fs::remove_file(&p).map_err(|e| format!("remove opencode plugin: {e}"))?;
            }
        }
        AgentHookTarget::Agy => {
            let p = home.join(".gemini").join("config").join("hooks.json");
            if p.is_file() {
                let (mut root, orig) = read_json_obj_strict(&p)?;
                root.remove("selabar-notch");
                write_json_if_changed_atomic(&p, orig.as_ref(), &root)?;
            }
        }
        AgentHookTarget::ZCode => {
            let p = home.join(".zcode").join("cli").join("config.json");
            if p.is_file() {
                let (mut root, orig) = read_json_obj_strict(&p)?;
                if let Some(hooks_val) = root.get_mut("hooks") {
                    let hobj = hooks_val
                        .as_object_mut()
                        .ok_or_else(|| format!("{}: 'hooks' bukan objek JSON", p.display()))?;
                    if let Some(ev_val) = hobj.get_mut("events") {
                        let ev_obj = ev_val.as_object_mut().ok_or_else(|| {
                            format!("{}: 'hooks.events' bukan objek JSON", p.display())
                        })?;
                        for ev in ["PermissionRequest", "PostToolUse", "Stop"] {
                            if let Some(v) = ev_obj.get_mut(ev) {
                                let arr = v.as_array_mut().ok_or_else(|| {
                                    format!("{}: 'hooks.events.{}' bukan array JSON", p.display(), ev)
                                })?;
                                remove_hook_command(arr);
                            }
                        }
                    }
                }
                write_json_if_changed_atomic(&p, orig.as_ref(), &root)?;
            }
        }
    }
    Ok(format!("Hook Notch untuk {} dimatikan.", target.label()))
}

#[derive(Debug, Clone, Default)]
pub struct HookUpgradeReport {
    pub upgraded: Vec<AgentHookTarget>,
    pub failed: Vec<(AgentHookTarget, String)>,
}

/// Automatically upgrades ONLY the hooks that the user already has enabled, without turning on
/// disabled agents and without modifying third-party hook entries. Each target is isolated so one
/// corrupt/unreadable config never stops other targets, and failures are logged.
pub fn upgrade_installed_agent_hooks() -> Result<HookUpgradeReport, String> {
    let home = user_home().ok_or_else(|| "Folder USERPROFILE tidak ditemukan.".to_string())?;
    Ok(upgrade_installed_agent_hooks_in_home(&home))
}

pub fn upgrade_installed_agent_hooks_in_home(home: &Path) -> HookUpgradeReport {
    let status = inspect_agent_hooks_status_in_home(home);
    let mut active = Vec::new();
    if status.claude {
        active.push(AgentHookTarget::Claude);
    }
    if status.codex {
        active.push(AgentHookTarget::Codex);
    }
    if status.opencode {
        active.push(AgentHookTarget::OpenCode);
    }
    if status.agy {
        active.push(AgentHookTarget::Agy);
    }
    if status.zcode {
        active.push(AgentHookTarget::ZCode);
    }

    let mut report = HookUpgradeReport::default();
    if active.is_empty() {
        if home.join(".selabar").join("ai-hook.cjs").is_file() {
            if let Err(e) = ensure_hook_script_in_home(home) {
                crate::backend::logfile::append(&format!(
                    "[hooks] auto-upgrade ai-hook.cjs gagal: {}",
                    e
                ));
            }
        }
        return report;
    }

    for target in active {
        match install_agent_hook_in_home(home, target) {
            Ok(_) => report.upgraded.push(target),
            Err(e) => {
                crate::backend::logfile::append(&format!(
                    "[hooks] auto-upgrade {} dilewati: {}",
                    target.label(),
                    e
                ));
                report.failed.push((target, e));
            }
        }
    }
    report
}

/// Installs & syncs SelaBar Notch Approval + Multi-Option Question hooks for all detected agents.
pub fn sync_all_agent_hooks() -> Result<String, String> {
    let home = user_home().ok_or_else(|| "Folder USERPROFILE tidak ditemukan.".to_string())?;
    sync_all_agent_hooks_in_home(&home)
}

pub fn sync_all_agent_hooks_in_home(home: &Path) -> Result<String, String> {
    let _ = ensure_hook_script_in_home(home)?;
    let status = inspect_agent_hooks_status_in_home(home);
    let mut synced = Vec::new();

    if status.claude_detected || home.join(".claude").join("settings.json").is_file() {
        install_agent_hook_in_home(home, AgentHookTarget::Claude)?;
        synced.push("Claude Code");
    }
    if status.codex_detected {
        install_agent_hook_in_home(home, AgentHookTarget::Codex)?;
        synced.push("Codex");
    }
    if status.opencode_detected {
        install_agent_hook_in_home(home, AgentHookTarget::OpenCode)?;
        synced.push("OpenCode");
    }
    if status.agy_detected {
        install_agent_hook_in_home(home, AgentHookTarget::Agy)?;
        synced.push("Antigravity (AGY)");
    }
    if status.zcode_detected {
        install_agent_hook_in_home(home, AgentHookTarget::ZCode)?;
        synced.push("ZCode");
    }

    if synced.is_empty() {
        Ok("Skrip hook ditulis, namun folder CLI agent belum terdeteksi.".to_string())
    } else {
        Ok(format!(
            "Hook Notch aktif & tersinkron: {} (izin + pilihan opsi).",
            synced.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let dir = std::env::temp_dir().join(format!(
                "{}-{}-{}",
                prefix,
                std::process::id(),
                COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn syncs_all_five_agent_hooks_individually_and_preserves_existing_entries() {
        let guard = TempDirGuard::new("selabar-hooks-test");
        let dir = guard.path();
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::create_dir_all(dir.join(".codex")).unwrap();
        fs::create_dir_all(dir.join(".config").join("opencode")).unwrap();
        fs::create_dir_all(dir.join(".gemini").join("config")).unwrap();
        fs::create_dir_all(dir.join(".zcode").join("cli")).unwrap();

        // Pre-seed Claude, AGY & ZCode settings with existing entries (non-alphabetical keys) we MUST preserve
        fs::write(
            dir.join(".claude").join("settings.json"),
            r#"{"z_custom":1,"env":{"FOO":"bar"},"a_custom":2,"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}],"Stop":[{"hooks":[{"type":"command","command":"echo other-stop"}]}]}}"#,
        )
        .unwrap();
        fs::write(
            dir.join(".gemini").join("config").join("hooks.json"),
            r#"{"z-third-party":{"PostToolUse":[{"matcher":"run_command","hooks":[{"type":"command","command":"echo lint"}]}]},"a-third-party":{"Stop":[{"type":"command","command":"echo keep"}]}}"#,
        )
        .unwrap();
        fs::write(
            dir.join(".zcode").join("cli").join("config.json"),
            r#"{"theme":"dark","hooks":{"enabled":true,"events":{"PermissionRequest":[{"hooks":[{"type":"process","command":"orca","args":["hook"]}]}]}}}"#,
        )
        .unwrap();
        // Pre-seed Codex hooks.json with a stale empty group and stale .desknotch commandWindows
        fs::write(
            dir.join(".codex").join("hooks.json"),
            r#"{"hooks":{"PermissionRequest":[{"hooks":[]},{"hooks":[{"type":"command","command":"node \"C:\\old\\.desknotch\\ai-hook.cjs\" --agent codex","commandWindows":"node \"C:\\old\\.desknotch\\ai-hook.cjs\" --agent codex","timeout":120}]}]}}"#,
        )
        .unwrap();

        let msg = sync_all_agent_hooks_in_home(dir).expect("sync must succeed");
        assert!(msg.contains("Claude Code"));
        assert!(msg.contains("Codex"));
        assert!(msg.contains("OpenCode"));
        assert!(msg.contains("Antigravity"));
        assert!(msg.contains("ZCode"));

        // Verify user key ordering is preserved (preserve_order)
        let cl_raw = fs::read_to_string(dir.join(".claude").join("settings.json")).unwrap();
        assert!(
            cl_raw.find("\"z_custom\"").unwrap() < cl_raw.find("\"a_custom\"").unwrap(),
            "user key order must be preserved"
        );
        let agy_raw =
            fs::read_to_string(dir.join(".gemini").join("config").join("hooks.json")).unwrap();
        assert!(
            agy_raw.find("\"z-third-party\"").unwrap()
                < agy_raw.find("\"a-third-party\"").unwrap(),
            "AGY hooks.json user key order must be preserved"
        );

        // Verify Codex empty `{ "hooks": [] }` was pruned so slot 0:0 holds SelaBar and commandWindows uses .selabar
        let cx_json: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".codex").join("hooks.json")).unwrap(),
        )
        .unwrap();
        let cx_perms = cx_json["hooks"]["PermissionRequest"].as_array().unwrap();
        assert_eq!(cx_perms.len(), 1);
        let cx_cmd = cx_perms[0]["hooks"][0]["command"].as_str().unwrap();
        let cx_win = cx_perms[0]["hooks"][0]["commandWindows"].as_str().unwrap();
        assert!(cx_cmd.contains(".selabar"));
        assert!(cx_win.contains(".selabar"));
        assert!(!cx_win.contains(".desknotch"));
        assert!(cx_json["hooks"].get("PostToolUse").is_none());
        assert!(cx_json["hooks"].get("Stop").is_none());

        // Verify Claude got PostToolUse (AskUserQuestion) & Stop while preserving third-party hooks
        let cl_json: Value = serde_json::from_str(&cl_raw).unwrap();
        assert_eq!(
            cl_json["hooks"]["PostToolUse"][0]["matcher"],
            "AskUserQuestion"
        );
        assert_eq!(cl_json["hooks"]["Stop"].as_array().unwrap().len(), 2);

        // Verify AGY hook has PreToolUse (ask_question), PostToolUse (ask_question), flat Stop,
        // and preserved third-party entries untouched
        let agy_json: Value = serde_json::from_str(&agy_raw).unwrap();
        assert!(agy_json.get("z-third-party").is_some());
        assert!(agy_json.get("a-third-party").is_some());
        assert_eq!(
            agy_json["selabar-notch"]["PreToolUse"][0]["matcher"],
            "ask_question"
        );
        assert_eq!(
            agy_json["selabar-notch"]["PostToolUse"][0]["matcher"],
            "ask_question"
        );
        assert_eq!(agy_json["selabar-notch"]["Stop"][0]["type"], "command");
        assert!(
            agy_json["selabar-notch"]["Stop"][0].get("matcher").is_none(),
            "AGY Stop hook must be flat handler array per hooks.md"
        );

        // Uninstall Claude & AGY: all new entries removed, third-party hooks preserved!
        uninstall_agent_hook_in_home(dir, AgentHookTarget::Claude).unwrap();
        let cl_after: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        assert!(cl_after["hooks"].get("PostToolUse").is_none());
        assert!(cl_after["hooks"].get("PreToolUse").is_none());
        assert!(cl_after["hooks"].get("PermissionRequest").is_none());
        assert_eq!(cl_after["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(
            cl_after["hooks"]["Stop"][0]["hooks"][0]["command"],
            "echo other-stop"
        );
        assert_eq!(
            cl_after["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "echo hi"
        );

        uninstall_agent_hook_in_home(dir, AgentHookTarget::Agy).unwrap();
        let agy_after: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".gemini").join("config").join("hooks.json")).unwrap(),
        )
        .unwrap();
        assert!(agy_after.get("selabar-notch").is_none());
        assert!(agy_after.get("z-third-party").is_some());
        assert!(agy_after.get("a-third-party").is_some());

        // Uninstall ZCode & verify Orca hook preserved
        uninstall_agent_hook_in_home(dir, AgentHookTarget::ZCode).unwrap();
        let z_after: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".zcode").join("cli").join("config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            z_after["hooks"]["events"]["PermissionRequest"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            z_after["hooks"]["events"]["PermissionRequest"][0]["hooks"][0]["command"],
            "orca"
        );

        // Verify OpenCode plugin has question.asked & session.idle support
        let oc_js = fs::read_to_string(
            dir.join(".config")
                .join("opencode")
                .join("plugins")
                .join("desknotch-approval.js"),
        )
        .unwrap();
        assert!(oc_js.contains("question.asked"));
        assert!(oc_js.contains("session.idle"));
    }

    #[test]
    fn startup_auto_upgrade_updates_only_active_hooks_and_keeps_third_party_entries() {
        let guard = TempDirGuard::new("selabar-hooks-upgrade");
        let dir = guard.path();
        fs::create_dir_all(dir.join(".gemini").join("config")).unwrap();
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::create_dir_all(dir.join(".selabar")).unwrap();

        fs::write(
            dir.join(".selabar").join("ai-hook.cjs"),
            "// old v0.4.1 hook script",
        )
        .unwrap();
        fs::write(
            dir.join(".gemini").join("config").join("hooks.json"),
            r#"{
              "keep-me": { "Stop": [{ "type": "command", "command": "echo keep" }] },
              "selabar-notch": {
                "enabled": true,
                "PreToolUse": [{ "matcher": "ask_question", "hooks": [{ "type": "command", "command": "node \"C:\\old\\.selabar\\ai-hook.cjs\" --agent agy", "timeout": 120 }] }]
              }
            }"#,
        )
        .unwrap();

        let report = upgrade_installed_agent_hooks_in_home(dir);
        assert_eq!(report.upgraded, vec![AgentHookTarget::Agy]);
        assert!(report.failed.is_empty());

        let agy_json: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".gemini").join("config").join("hooks.json")).unwrap(),
        )
        .unwrap();
        assert!(agy_json.get("keep-me").is_some());
        assert_eq!(
            agy_json["selabar-notch"]["PostToolUse"][0]["matcher"],
            "ask_question"
        );
        assert_eq!(agy_json["selabar-notch"]["Stop"][0]["type"], "command");

        let script = fs::read_to_string(dir.join(".selabar").join("ai-hook.cjs")).unwrap();
        assert!(script.contains("PostToolUse"));
        assert!(script.contains("last_user_input"));

        // Claude was NOT enabled previously, so upgrade MUST NOT enable it!
        assert!(!dir.join(".claude").join("settings.json").exists());
    }

    #[test]
    fn never_overwrites_corrupt_commented_empty_or_wrong_shape_configs_and_handles_bom() {
        let guard = TempDirGuard::new("selabar-hooks-safety");
        let dir = guard.path();
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::create_dir_all(dir.join(".codex")).unwrap();
        fs::create_dir_all(dir.join(".gemini").join("config")).unwrap();
        fs::create_dir_all(dir.join(".zcode").join("cli")).unwrap();

        let claude_path = dir.join(".claude").join("settings.json");
        let codex_path = dir.join(".codex").join("hooks.json");
        let agy_path = dir.join(".gemini").join("config").join("hooks.json");
        let zcode_path = dir.join(".zcode").join("cli").join("config.json");

        // 1) Corrupt JSON (contains ai-hook.cjs so upgrade picks it up)
        let corrupt = b"{\"env\":{\"KEY\":\"VAL\"},\"broken\": \"ai-hook.cjs\"";
        fs::write(&claude_path, corrupt).unwrap();
        assert!(install_agent_hook_in_home(dir, AgentHookTarget::Claude).is_err());
        assert_eq!(fs::read(&claude_path).unwrap(), corrupt);
        assert!(uninstall_agent_hook_in_home(dir, AgentHookTarget::Claude).is_err());
        assert_eq!(fs::read(&claude_path).unwrap(), corrupt);

        // 2) JSON with comments (JSONC)
        let commented = b"// user comment\n{\"hooks\":{},\"note\":\"ai-hook.cjs\"}\n";
        fs::write(&codex_path, commented).unwrap();
        assert!(install_agent_hook_in_home(dir, AgentHookTarget::Codex).is_err());
        assert_eq!(fs::read(&codex_path).unwrap(), commented);
        assert!(uninstall_agent_hook_in_home(dir, AgentHookTarget::Codex).is_err());
        assert_eq!(fs::read(&codex_path).unwrap(), commented);

        // 3) Empty file
        let empty = b"";
        fs::write(&agy_path, empty).unwrap();
        assert!(install_agent_hook_in_home(dir, AgentHookTarget::Agy).is_err());
        assert_eq!(fs::read(&agy_path).unwrap(), empty);
        assert!(uninstall_agent_hook_in_home(dir, AgentHookTarget::Agy).is_err());
        assert_eq!(fs::read(&agy_path).unwrap(), empty);

        // 4) Wrong-shaped field (`hooks` is an array, not an object)
        let wrong_shape = b"{\"theme\":\"dark\",\"hooks\":[\"ai-hook.cjs\"]}";
        fs::write(&zcode_path, wrong_shape).unwrap();
        assert!(install_agent_hook_in_home(dir, AgentHookTarget::ZCode).is_err());
        assert_eq!(fs::read(&zcode_path).unwrap(), wrong_shape);
        assert!(uninstall_agent_hook_in_home(dir, AgentHookTarget::ZCode).is_err());
        assert_eq!(fs::read(&zcode_path).unwrap(), wrong_shape);

        // 5) UTF-8 BOM on valid JSON: AGY succeeds cleanly AND resilient upgrade still upgrades AGY
        //    even though Claude (corrupt), Codex (commented), and ZCode (wrong shape) all fail!
        let bom_agy = "\u{FEFF}{\"user-hook\":{\"Stop\":[{\"type\":\"command\",\"command\":\"echo ok\"}]},\"selabar-notch\":{\"enabled\":true,\"PreToolUse\":[{\"matcher\":\"ask_question\",\"hooks\":[{\"type\":\"command\",\"command\":\"node \\\"C:\\\\old\\\\.selabar\\\\ai-hook.cjs\\\" --agent agy\",\"timeout\":120}]}]}}";
        fs::write(&agy_path, bom_agy.as_bytes()).unwrap();

        let report = upgrade_installed_agent_hooks_in_home(dir);
        assert_eq!(report.upgraded, vec![AgentHookTarget::Agy]);
        assert_eq!(report.failed.len(), 3);
        // Every failing file MUST remain byte-for-byte identical!
        assert_eq!(fs::read(&claude_path).unwrap(), corrupt);
        assert_eq!(fs::read(&codex_path).unwrap(), commented);
        assert_eq!(fs::read(&zcode_path).unwrap(), wrong_shape);

        // AGY BOM file upgraded cleanly and preserved user-hook
        let agy_upgraded: Value =
            serde_json::from_str(&fs::read_to_string(&agy_path).unwrap()).unwrap();
        assert!(agy_upgraded.get("user-hook").is_some());
        assert_eq!(
            agy_upgraded["selabar-notch"]["PostToolUse"][0]["matcher"],
            "ask_question"
        );

        // 6) Semantically equal JSON with compact formatting + BOM -> MUST NOT rewrite file!
        let compact_same = format!("\u{FEFF}{}", serde_json::to_string(&agy_upgraded).unwrap());
        fs::write(&agy_path, compact_same.as_bytes()).unwrap();
        let before_bytes = fs::read(&agy_path).unwrap();
        install_agent_hook_in_home(dir, AgentHookTarget::Agy).unwrap();
        assert_eq!(
            fs::read(&agy_path).unwrap(),
            before_bytes,
            "semantically equivalent JSON must not be rewritten"
        );
    }
}
