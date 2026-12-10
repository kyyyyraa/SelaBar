use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Universal Node.js hook relay for Claude Code, OpenAI Codex CLI, and Antigravity (AGY).
/// Connects to `\\.\pipe\selabar-ai` (fallback `\\.\pipe\desknotch-ai`) and supports both:
///   - Binary Allow / Deny tool approvals
///   - Interactive multi-option choice cards (AskUserQuestion, ask_question, request_user_input)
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
    if (options.length > 0) {
      return {
        question: qText,
        header: asStr(q0.header || ''),
        options,
        multiSelect: !!(q0.is_multi_select || q0.multiSelect)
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
        multiSelect: !!(inputObj.multiSelect || inputObj.is_multi_select)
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
    const tc = p.toolCall && typeof p.toolCall === 'object' ? p.toolCall : {};
    const toolName = asStr(tc.name || p.tool_name || 'tool');
    const args = tc.args && typeof tc.args === 'object' ? tc.args : {};

    const qInfo = extractOptionsFromInput(toolName, args);
    if (qInfo) {
      return {
        v: 2,
        tool: 'antigravity',
        source: 'Antigravity',
        kind: 'question',
        event: ev,
        id: asStr(tc.id) || hashId(toolName + JSON.stringify(args)),
        title: truncate(qInfo.question, 220),
        detail: truncate(qInfo.header || (qInfo.options.length + ' pilihan tersedia'), 300),
        cwd,
        options: qInfo.options,
        multi_select: qInfo.multiSelect,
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
  const toolName = asStr(p.tool_name || (p.toolCall && p.toolCall.name) || '');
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
      id: hashId(agent + ':' + toolName + JSON.stringify(toolInput)),
      title: truncate(qInfo.question, 220),
      detail: truncate(qInfo.header || (qInfo.options.length + ' pilihan tersedia'), 300),
      cwd,
      options: qInfo.options,
      multi_select: qInfo.multiSelect,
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
    id: hashId(agent + ':' + toolName + detail),
    title: toolName || 'Permission Request',
    detail,
    cwd,
    options: [],
    wait: true,
    _meta: { agent, event, toolName, toolInput }
  };
}

function formatAgentReply(meta, reply) {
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
      return JSON.stringify({ decision: 'allow', reason: 'Allowed via SelaBar Notch' }) + '\n';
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
        else sock.end(line, () => finish(''));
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
      writeStdout(JSON.stringify({ decision: 'ask' }) + '\n');
    }
    process.exit(0);
    return;
  }
  relay(req);
});
"#;

/// OpenCode plugin supporting both tool approvals AND multi-option interactive questions on SelaBar Notch.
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

function askSelaBar(request) {
  return new Promise((resolve) => {
    let settled = false;
    let socket;
    let timer;
    const id = request.id;
    const untrack = () => {
      if (id && liveSockets.get(id) === finish) liveSockets.delete(id);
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
        if (id) liveSockets.set(id, finish);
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

function dismissRequest(id) {
  const finish = id ? liveSockets.get(id) : null;
  if (!finish) return false;
  finish(null);
  return true;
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
    title: String(q0.question || q0.header || "OpenCode Question").slice(0, 220),
    detail: String(q0.header || `${options.length} pilihan tersedia`).slice(0, 300),
    cwd: "",
    options,
    multi_select: !!q0.multiple,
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
      dismissRequest(String(properties.requestID || properties.id || ""));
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
            dismissRequest(String(props.requestID || props.id || ""));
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
      for (const id of [...liveSockets.keys()]) dismissRequest(id);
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

fn read_json_obj(path: &Path) -> serde_json::Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn write_json_pretty(path: &Path, obj: &serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(&Value::Object(obj.clone()))
        .map_err(|e| format!("json serialize: {e}"))?;
    fs::write(path, body).map_err(|e| format!("write {}: {e}", path.display()))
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
    let _ = fs::create_dir_all(&selabar_hook_dir);
    let _ = fs::create_dir_all(&desknotch_hook_dir);

    let hook_script_path = selabar_hook_dir.join("ai-hook.cjs");
    fs::write(&hook_script_path, UNIVERSAL_AI_HOOK_CJS)
        .map_err(|e| format!("Gagal menulis ai-hook.cjs: {e}"))?;
    let _ = fs::write(desknotch_hook_dir.join("ai-hook.cjs"), UNIVERSAL_AI_HOOK_CJS);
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
            let mut root = read_json_obj(&claude_path);
            let hooks = root.entry("hooks".to_string()).or_insert_with(|| json!({}));
            if let Some(hobj) = hooks.as_object_mut() {
                let cmd = format!("node \"{}\" --agent claude", hook_path_str);
                let perm = hobj
                    .entry("PermissionRequest".to_string())
                    .or_insert_with(|| json!([]));
                if let Some(arr) = perm.as_array_mut() {
                    upsert_hook_command(arr, None, &cmd, 120);
                }
                let pre = hobj.entry("PreToolUse".to_string()).or_insert_with(|| json!([]));
                if let Some(arr) = pre.as_array_mut() {
                    upsert_hook_command(arr, Some("AskUserQuestion"), &cmd, 120);
                }
            }
            write_json_pretty(&claude_path, &root)?;
        }
        AgentHookTarget::Codex => {
            let codex_path = home.join(".codex").join("hooks.json");
            let mut root = read_json_obj(&codex_path);
            root.entry("description".to_string())
                .or_insert_with(|| Value::String("SelaBar AI approval & choice relay".to_string()));
            let hooks = root.entry("hooks".to_string()).or_insert_with(|| json!({}));
            if let Some(hobj) = hooks.as_object_mut() {
                let cmd = format!("node \"{}\" --agent codex", hook_path_str);
                let perm = hobj
                    .entry("PermissionRequest".to_string())
                    .or_insert_with(|| json!([]));
                if let Some(arr) = perm.as_array_mut() {
                    upsert_hook_command(arr, None, &cmd, 120);
                }
                let pre = hobj.entry("PreToolUse".to_string()).or_insert_with(|| json!([]));
                if let Some(arr) = pre.as_array_mut() {
                    upsert_hook_command(arr, Some("request_user_input|ask_user|ask_question"), &cmd, 120);
                }
            }
            write_json_pretty(&codex_path, &root)?;
        }
        AgentHookTarget::OpenCode => {
            let plug_dir = home.join(".config").join("opencode").join("plugins");
            fs::create_dir_all(&plug_dir).map_err(|e| format!("mkdir opencode plugins: {e}"))?;
            fs::write(plug_dir.join("desknotch-approval.js"), OPENCODE_PLUGIN_JS)
                .map_err(|e| format!("write opencode plugin: {e}"))?;
        }
        AgentHookTarget::Agy => {
            let agy_cfg_dir = home.join(".gemini").join("config");
            let _ = fs::create_dir_all(&agy_cfg_dir);
            let agy_hooks_path = agy_cfg_dir.join("hooks.json");
            let mut root = read_json_obj(&agy_hooks_path);
            let cmd = format!("node \"{}\" --agent agy", hook_path_str);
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
                    ]
                }),
            );
            write_json_pretty(&agy_hooks_path, &root)?;
        }
        AgentHookTarget::ZCode => {
            let zcode_path = home.join(".zcode").join("cli").join("config.json");
            let mut root = read_json_obj(&zcode_path);
            let hooks = root.entry("hooks".to_string()).or_insert_with(|| json!({}));
            if let Some(hobj) = hooks.as_object_mut() {
                hobj.insert("enabled".to_string(), Value::Bool(true));
                let events = hobj.entry("events".to_string()).or_insert_with(|| json!({}));
                if let Some(ev_obj) = events.as_object_mut() {
                    let perm = ev_obj
                        .entry("PermissionRequest".to_string())
                        .or_insert_with(|| json!([]));
                    if let Some(arr) = perm.as_array_mut() {
                        upsert_zcode_hook(arr, &hook_path_str);
                    }
                }
            }
            write_json_pretty(&zcode_path, &root)?;
        }
    }
    Ok(format!("Hook Notch untuk {} aktif ✓", target.label()))
}

pub fn uninstall_agent_hook_in_home(home: &Path, target: AgentHookTarget) -> Result<String, String> {
    match target {
        AgentHookTarget::Claude => {
            let p = home.join(".claude").join("settings.json");
            if p.is_file() {
                let mut root = read_json_obj(&p);
                if let Some(hobj) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) {
                    for ev in ["PermissionRequest", "PreToolUse"] {
                        if let Some(arr) = hobj.get_mut(ev).and_then(|v| v.as_array_mut()) {
                            remove_hook_command(arr);
                        }
                    }
                }
                write_json_pretty(&p, &root)?;
            }
        }
        AgentHookTarget::Codex => {
            let p = home.join(".codex").join("hooks.json");
            if p.is_file() {
                let mut root = read_json_obj(&p);
                if let Some(hobj) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) {
                    for ev in ["PermissionRequest", "PreToolUse"] {
                        if let Some(arr) = hobj.get_mut(ev).and_then(|v| v.as_array_mut()) {
                            remove_hook_command(arr);
                        }
                    }
                }
                write_json_pretty(&p, &root)?;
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
                let mut root = read_json_obj(&p);
                root.remove("selabar-notch");
                write_json_pretty(&p, &root)?;
            }
        }
        AgentHookTarget::ZCode => {
            let p = home.join(".zcode").join("cli").join("config.json");
            if p.is_file() {
                let mut root = read_json_obj(&p);
                if let Some(ev_obj) = root
                    .get_mut("hooks")
                    .and_then(|h| h.get_mut("events"))
                    .and_then(|e| e.as_object_mut())
                {
                    if let Some(arr) = ev_obj
                        .get_mut("PermissionRequest")
                        .and_then(|v| v.as_array_mut())
                    {
                        remove_hook_command(arr);
                    }
                }
                write_json_pretty(&p, &root)?;
            }
        }
    }
    Ok(format!("Hook Notch untuk {} dimatikan.", target.label()))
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

    #[test]
    fn syncs_all_five_agent_hooks_individually_and_preserves_existing_entries() {
        let dir = std::env::temp_dir().join(format!("selabar-hooks-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::create_dir_all(dir.join(".codex")).unwrap();
        fs::create_dir_all(dir.join(".config").join("opencode")).unwrap();
        fs::create_dir_all(dir.join(".gemini").join("config")).unwrap();
        fs::create_dir_all(dir.join(".zcode").join("cli")).unwrap();

        // Pre-seed Claude & ZCode settings with existing entries we MUST preserve
        fs::write(
            dir.join(".claude").join("settings.json"),
            r#"{"env":{"FOO":"bar"},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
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

        let msg = sync_all_agent_hooks_in_home(&dir).expect("sync must succeed");
        assert!(msg.contains("Claude Code"));
        assert!(msg.contains("Codex"));
        assert!(msg.contains("OpenCode"));
        assert!(msg.contains("Antigravity"));
        assert!(msg.contains("ZCode"));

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

        // Verify ZCode config matches expected schema & preserves existing Orca hook + theme
        let z_json: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".zcode").join("cli").join("config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(z_json["theme"], "dark");
        let z_perms = z_json["hooks"]["events"]["PermissionRequest"].as_array().unwrap();
        assert_eq!(z_perms.len(), 2);
        assert_eq!(z_perms[1]["hooks"][0]["type"], "process");
        assert_eq!(z_perms[1]["hooks"][0]["command"], "node");
        assert_eq!(z_perms[1]["hooks"][0]["args"][1], "--agent");
        assert_eq!(z_perms[1]["hooks"][0]["args"][2], "zcode");

        // Uninstall ONLY ZCode & verify Orca hook + Claude hook remain untouched
        uninstall_agent_hook_in_home(&dir, AgentHookTarget::ZCode).unwrap();
        let st_after = inspect_agent_hooks_status_in_home(&dir);
        assert!(!st_after.zcode);
        assert!(st_after.claude);
        let z_after: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".zcode").join("cli").join("config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            z_after["hooks"]["events"]["PermissionRequest"].as_array().unwrap().len(),
            1
        );
        assert_eq!(z_after["hooks"]["events"]["PermissionRequest"][0]["hooks"][0]["command"], "orca");

        // Verify AGY hook ONLY matches ask_question so Turbo / Auto-Run mode is never hijacked
        let agy_json: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(".gemini").join("config").join("hooks.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            agy_json["selabar-notch"]["PreToolUse"][0]["matcher"],
            "ask_question"
        );

        // Verify OpenCode plugin has question.asked support
        let oc_js = fs::read_to_string(
            dir.join(".config")
                .join("opencode")
                .join("plugins")
                .join("desknotch-approval.js"),
        )
        .unwrap();
        assert!(oc_js.contains("question.asked"));

        let _ = fs::remove_dir_all(&dir);
    }
}
