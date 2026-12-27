import assert from "node:assert/strict";
import { test } from "node:test";
import { bundle, evaluate } from "./support/load.mjs";
import { configuration } from "./support/fake-vscode.mjs";

const compiled = await bundle("client.ts", ["vscode-languageclient/node"]);

function client({ trusted = true, now = () => 0, baseLanguageClient } = {}) {
  const clock = { now };
  const FakeDate = class extends Date { static now() { return clock.now(); } };
  const LanguageClient = baseLanguageClient ?? class {};
  return evaluate(compiled, {
    vscode: { workspace: { isTrusted: trusted } },
    modules: { "vscode-languageclient/node": { LanguageClient } },
    globals: { Date: FakeDate },
  });
}

test("native execution permission comes from VS Code trust, not workspace settings", () => {
  for (const isTrusted of [false, true]) {
    const options = client({ trusted: isTrusted }).getInitializationOptions(configuration({ values: { nativeExecutionAllowed: !isTrusted } }));
    assert.equal(options.nativeExecutionAllowed, isTrusted);
  }
});

test("initialization options forward every setting group the server reads", () => {
  const values = { environment: { policy: "login-shell", loginShell: "/bin/zsh" }, unsafeFixes: { enable: true }, fixAll: { enable: false }, lint: { enable: true }, format: { enable: true }, codeAction: { disableRuleComment: { enable: false } }, inlayHints: { enable: false }, server: { completion: { maxItems: 5 } } };
  const options = client().getInitializationOptions(configuration({ values }));
  assert.deepEqual(Object.keys(options).sort(), ["codeAction", "environment", "fixAll", "format", "inlayHints", "lint", "nativeExecutionAllowed", "server", "tracing", "unsafeFixes"]);
  for (const [key, value] of Object.entries(values)) {
    const actual = options[key] && typeof options[key] === "object" ? { ...options[key] } : options[key];
    assert.deepEqual(actual, value, key);
  }
});

test("format options only forward finalNewline when explicitly configured", () => {
  const { getFormatOptions, getInitializationOptions } = client();
  const format = config => {
    const result = getFormatOptions(configuration(config));
    return result === undefined ? undefined : { ...result };
  };

  assert.equal(format({}), undefined, "unset format settings stay undefined");
  assert.deepEqual(
    format({
      values: { format: { enable: true, finalNewline: false } },
      defaults: { "format.finalNewline": false },
    }),
    { enable: true },
    "untouched default finalNewline is omitted so .shucked.toml can win",
  );
  assert.deepEqual(
    format({
      values: { format: { enable: true, finalNewline: true }, "format.finalNewline": true },
      defaults: { "format.finalNewline": false },
    }),
    { enable: true, finalNewline: true },
    "explicit workspace finalNewline is forwarded",
  );
  assert.deepEqual(
    format({
      values: { format: { enable: true, finalNewline: false }, "format.finalNewline": false },
      defaults: { "format.finalNewline": false },
    }),
    { enable: true, finalNewline: false },
    "explicit false finalNewline overrides project config",
  );
  assert.deepEqual(
    format({
      global: { "format.finalNewline": true },
      defaults: { "format.finalNewline": false },
    }),
    { finalNewline: true },
    "explicit user-level finalNewline is forwarded",
  );
  assert.deepEqual(
    { ...getInitializationOptions(configuration({ global: { "format.finalNewline": true } })).format },
    { finalNewline: true },
  );
});

test("server log settings reach the server as tracing options", () => {
  const { getTracingOptions, getInitializationOptions } = client();
  // Objects come from the extension's VM realm, so compare plain copies.
  const tracing = values => ({ ...getTracingOptions(configuration({ values })) });
  assert.deepEqual(tracing({}), {}, "unset settings keep the server defaults");
  assert.deepEqual(tracing({ "trace.logLevel": "trace", "trace.logFile": " /tmp/shucked.log " }), { logLevel: "trace", logFile: "/tmp/shucked.log" });
  assert.deepEqual(tracing({ "trace.logLevel": "verbose", "trace.logFile": "" }), {}, "unknown levels and empty paths are not forwarded");
  assert.deepEqual({ ...getInitializationOptions(configuration({ values: { "trace.logLevel": "debug" } })).tracing }, { logLevel: "debug" });
});

test("five crashes within three minutes are a crash loop", () => {
  let now = 0;
  const tracker = new (client({ now: () => now }).CrashTracker)();
  for (let crash = 1; crash <= 4; crash++) {
    now += 10_000;
    assert.deepEqual({ ...tracker.recordCrash() }, { isCrashLoop: false, crashCount: crash });
  }
  now += 10_000;
  assert.deepEqual({ ...tracker.recordCrash() }, { isCrashLoop: true, crashCount: 5 });
});

test("crashes outside the rolling window are forgotten", () => {
  let now = 0;
  const tracker = new (client({ now: () => now }).CrashTracker)();
  for (let crash = 0; crash < 4; crash++) { tracker.recordCrash(); }
  now += 3 * 60 * 1000;
  assert.deepEqual({ ...tracker.recordCrash() }, { isCrashLoop: false, crashCount: 1 });
});

test("resetting the tracker starts a fresh window", () => {
  const tracker = new (client().CrashTracker)();
  for (let crash = 0; crash < 4; crash++) { tracker.recordCrash(); }
  tracker.reset();
  assert.equal(tracker.recordCrash().crashCount, 1);
});

test("formatting request failures suppress VS Code notifications while logging to output", () => {
  const calls = [];
  class FakeLanguageClient {
    handleFailedRequest(type, token, error, defaultValue, showNotification = true, throwOnCancel = false) {
      calls.push({ method: type.method, error, defaultValue, showNotification, throwOnCancel });
      return defaultValue;
    }
  }
  const { ShuckedLanguageClient } = client({ baseLanguageClient: FakeLanguageClient });
  const instance = new ShuckedLanguageClient();
  const parseError = new Error("parse error at line 2, column 1: expected 'fi'");

  for (const method of [
    "textDocument/formatting",
    "textDocument/rangeFormatting",
    "textDocument/rangesFormatting",
    "textDocument/onTypeFormatting",
  ]) {
    assert.equal(instance.handleFailedRequest({ method }, undefined, parseError, null), null);
  }
  assert.equal(instance.handleFailedRequest({ method: "textDocument/hover" }, undefined, parseError, null), null);
  assert.equal(instance.handleFailedRequest({ method: "textDocument/hover" }, undefined, parseError, null, false), null);

  assert.deepEqual(
    calls.map(entry => [entry.method, entry.showNotification]),
    [
      ["textDocument/formatting", false],
      ["textDocument/rangeFormatting", false],
      ["textDocument/rangesFormatting", false],
      ["textDocument/onTypeFormatting", false],
      ["textDocument/hover", true],
      ["textDocument/hover", false],
    ],
  );
});
