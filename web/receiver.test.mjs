// SPDX-License-Identifier: GPL-3.0-or-later
import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import * as codec from "./pkg/byakko_web.js";
import { DeviceExecutor } from "./executor.mjs";
import { createRuntime } from "./runtime.mjs";
import { ReceiverDevice, TestStore } from "./test-device.mjs";

await codec.default({ module_or_path: await readFile(new URL("./pkg/byakko_web_bg.wasm", import.meta.url)) });
const receiverLimits = JSON.parse(codec.receiver_limits());

function harness() {
  const device = new ReceiverDevice();
  const store = new TestStore(device.calls);
  const executor = new DeviceExecutor(device, codec.BrowserOperation, store,
    async ms => device.calls.push({ kind: "wait", ms }), codec);
  const session = new codec.BrowserSession();
  async function send(input) {
    let result = JSON.parse(session.dispatch(JSON.stringify(input)));
    while (result.command) result = JSON.parse(session.accept(JSON.stringify(await executor.run(result.command))));
    return result;
  }
  async function close() { await executor.close(); session.free(); }
  return { device, store, executor, session, send, close };
}

const sends = device => device.calls.filter(call => call.kind === "send").map(call => call.report[0]);

test("receiver identity and feature reads use one bounded selected-keyboard relay exchange", async () => {
  const h = harness();
  try {
    await h.executor.verifyReceiver();
    assert.deepEqual(sends(h.device), [0xf7, 0xf6, 0x8f, 0xf7, 0xfc]);
    h.device.calls.length = 0;
    await h.send({ type: "connect" });
    const result = await h.send({ type: "read", feature: "lighting" });
    assert.equal(result.outcome.kind, "lightingLoaded");
    assert.deepEqual(sends(h.device), [0xf7, 0xf6, 0x87, 0xf7, 0xfc]);
    assert.deepEqual(h.device.calls.filter(call => call.kind === "wait").map(call => call.ms), [10, 30, 100, 10, 10]);
    assert.equal(h.device.calls.filter(call => call.kind === "receive").length, 3);
  } finally { await h.close(); }
});

test("receiver keymap read returns raw pages only after each fresh relay reply", async () => {
  const h = harness();
  try {
    await h.executor.verifyReceiver();
    await h.send({ type: "connect" });
    h.device.calls.length = 0;
    const result = await h.send({ type: "read", feature: "keymap" });
    assert.equal(result.outcome.kind, "loaded");
    const opcodes = sends(h.device);
    assert.equal(opcodes.filter(opcode => opcode === 0x89).length, 8);
    assert.equal(opcodes.filter(opcode => opcode === 0x90).length, 8);
    assert.equal(opcodes.filter(opcode => opcode === 0xfc).length, 18);
    assert.equal(h.device.calls.filter(call => call.kind === "receive").length, 54);
    assert.deepEqual(JSON.parse(h.session.view()).keymap.baseline.bindings.base["slot-009"], { Key: 4 });
  } finally { await h.close(); }
});

test("pending, sleeping and malformed receiver status reject before keyboard command", async () => {
  for (const [change, diagnostic] of [
    [device => { device.pending = true; }, /unread reply/],
    [device => { device.online = false; }, /asleep or disconnected/],
    [device => { device.statusFlag = 2; }, /Invalid receiver status flag/],
  ]) {
    const h = harness();
    try {
      change(h.device);
      await assert.rejects(h.executor.verifyReceiver(), diagnostic);
      assert.deepEqual(sends(h.device), [0xf7]);
    } finally { await h.close(); }
  }
});

test("receiver polling remains bounded when command or reply never becomes ready", async () => {
  const command = harness();
  try {
    command.device.ready = false;
    await assert.rejects(command.executor.verifyReceiver(), /did not become ready/);
    assert.deepEqual(sends(command.device), Array(receiverLimits.max_polls).fill(0xf7));
    assert.equal(command.device.calls.filter(call => call.kind === "wait" && call.ms === receiverLimits.poll_interval_ms).length, receiverLimits.max_polls - 1);
  } finally { await command.close(); }

  const reply = harness();
  try {
    reply.device.showReply = false;
    await assert.rejects(reply.executor.verifyReceiver(), /did not return a reply/);
    assert.deepEqual(sends(reply.device), [0xf7, 0xf6, 0x8f, ...Array(receiverLimits.max_polls).fill(0xf7)]);
    assert.equal(reply.device.calls.filter(call => call.kind === "wait" && call.ms === receiverLimits.poll_interval_ms).length, receiverLimits.max_polls);
  } finally { await reply.close(); }
});

test("receiver reply on sixth poll releases one logical reply without resending the command", async () => {
  const h = harness();
  try {
    h.device.replyReadyOnPoll = 6;
    await h.executor.verifyReceiver();
    assert.deepEqual(sends(h.device), [0xf7, 0xf6, 0x8f, ...Array(6).fill(0xf7), 0xfc]);
    assert.equal(h.device.calls.filter(call => call.kind === "wait" && call.ms === receiverLimits.poll_interval_ms).length, 6);
    assert.equal(h.device.calls.filter(call => call.kind === "receive").length, 8);
  } finally { await h.close(); }
});

test("wrong board identity fails closed before feature loading", async () => {
  const h = harness();
  try {
    h.device.boardId = 0x0960;
    await assert.rejects(h.executor.verifyReceiver(), /Unsupported keyboard board ID: 0960/);
    assert.deepEqual(sends(h.device), [0xf7, 0xf6, 0x8f, 0xf7, 0xfc]);
  } finally { await h.close(); }
});

test("receiver lighting save keeps backup and pacing, with no reply fetch after SET", async () => {
  const h = harness();
  try {
    await h.executor.verifyReceiver();
    await h.send({ type: "connect" });
    await h.send({ type: "read", feature: "lighting" });
    await h.send({ type: "edit", feature: "lighting", change: { Color: { Rgb: [1, 2, 3] } } });
    h.device.calls.length = 0;
    const result = await h.send({ type: "apply", feature: "lighting" });
    assert.equal(result.outcome.kind, "lightingSaved");
    assert.equal(h.device.calls[0].kind, "backup");
    assert.deepEqual(sends(h.device), [0xf7, 0xf6, 0x07]);
    assert.equal(h.device.calls.filter(call => call.kind === "receive").length, 1);
    assert.deepEqual(h.device.calls.filter(call => call.kind === "wait").map(call => call.ms), [10, 500]);
    assert.deepEqual([...h.device.keyboard.lighting.slice(5, 8)], [1, 2, 3]);
  } finally { await h.close(); }
});

test("receiver status failure before a setter retains the draft without attempting the setter", async () => {
  const h = harness();
  try {
    await h.executor.verifyReceiver();
    await h.send({ type: "connect" });
    await h.send({ type: "read", feature: "lighting" });
    await h.send({ type: "edit", feature: "lighting", change: { Color: { Rgb: [1, 2, 3] } } });
    h.device.calls.length = 0;
    h.device.pending = true;
    const result = await h.send({ type: "apply", feature: "lighting" });
    assert.equal(result.outcome.kind, "failed");
    assert.equal(h.device.calls[0].kind, "backup");
    assert.deepEqual(sends(h.device), [0xf7]);
    assert.equal(JSON.parse(h.session.view()).lighting.editor.dirty, true);
  } finally { await h.close(); }
});

test("disconnect after receiver selection does not report an unsubmitted setter", async () => {
  const h = harness();
  try {
    await h.executor.verifyReceiver();
    await h.send({ type: "connect" });
    await h.send({ type: "read", feature: "lighting" });
    await h.send({ type: "edit", feature: "lighting", change: { Color: { Rgb: [1, 2, 3] } } });
    h.device.calls.length = 0;

    const originalSend = h.device.sendFeatureReport.bind(h.device);
    let disconnected;
    h.device.sendFeatureReport = (id, data) => {
      const sent = originalSend(id, data);
      if (data[0] !== 0xf6) return sent;
      return {
        then(resolve, reject) {
          sent.then(() => {
            resolve();
            // The F6 send has completed; retire the executor before the write resumes.
            queueMicrotask(() => { disconnected = h.executor.close(); });
          }, reject);
        },
      };
    };

    const result = await h.send({ type: "apply", feature: "lighting" });
    await disconnected;
    assert.equal(result.outcome.kind, "failed");
    assert.equal(h.device.calls[0].kind, "backup");
    assert.deepEqual(sends(h.device), [0xf7, 0xf6]);
    assert.equal(h.device.calls.filter(call => call.kind === "wait" && call.ms === 1000).length, 0);
    const editor = JSON.parse(h.session.view()).lighting.editor;
    assert.equal(editor.status.Unverified.problem.Apply.recovery, "NotAttempted");
    assert.equal(editor.dirty, true);
  } finally { await h.close(); }
});

test("failed receiver identity leaves the browser disconnected with a useful status", async () => {
  for (const [change, diagnostic] of [
    [device => { device.online = false; }, /Press a key/],
    [device => { device.boardId = 0x0960; }, /Unsupported keyboard board ID: 0960/],
  ]) {
    const device = new ReceiverDevice(), hid = new EventTarget();
    change(device);
    hid.requestDevice = async () => [device];
    const runtime = createRuntime({ codec, hid, storage: new TestStore(), now: () => 0,
      wait: async () => {}, prepareHost: async () => { throw Error("capture started"); },
      win: globalThis, changed: () => {}, isEditing: () => false,
      connected: () => assert.fail("unsupported receiver connected"), disconnected: () => {},
    });
    try {
      await runtime.connect();
      assert.equal(runtime.connection.device, null);
      assert.equal(runtime.hostModesAvailable, false);
      assert.equal(runtime.notice.error, true);
      assert.match(runtime.notice.message, diagnostic);
      assert.equal(sends(device).filter(opcode => opcode === 0x80).length, 0);
    } finally { await runtime.destroy(); }
  }
});

async function receiverHost(modeId) {
  const device = new ReceiverDevice(), storage = new TestStore(device.calls), hid = new EventTarget();
  hid.requestDevice = async () => [device];
  let frame;
  const before = device.keyboard.lighting.slice();
  const runtime = createRuntime({ codec, hid, storage, now: () => 0,
    wait: async ms => device.calls.push({ kind: "wait", ms }),
    prepareHost: async () => ({
      label: "Simulated capture", start(receive) { frame = receive; }, async stop() {},
    }),
    win: globalThis, changed: () => {}, isEditing: () => false,
    connected: () => {}, disconnected: () => {},
  });
  await runtime.connect();
  assert.equal(runtime.hostModesAvailable, true);
  assert.match(runtime.connection.notificationStatus, /unverified/);
  await runtime.intent({ type: "cancelCatalog" });
  await runtime.intent({ type: "read", feature: "settings" });
  const mode = runtime.view.lighting.capabilities.host_modes.find(mode => mode.id === modeId);
  device.calls.length = 0;
  await runtime.startHost(mode, mode.parameters?.default ?? null);
  assert.equal(runtime.host.phase, "Active", runtime.host.problem);
  assert.equal(device.calls[0].kind, "backup");
  assert.deepEqual(sends(device), [0xf7, 0xf6, 7, 0xf7, 0xf6, 0x87, 0xf7, 0xfc]);
  device.calls.length = 0;
  return { device, runtime, frame, before, mode };
}

test("receiver Follow relays length and payload in order, then verifies original lighting", async () => {
  for (const id of ["screen-average", "music-follow-2", "music-follow-3"]) {
    const { device, runtime, frame, before, mode } = await receiverHost(id);
    try {
      const music = id !== "screen-average";
      if (music) {
        await runtime.updateHost({ ...mode.parameters.default, brightness: 2 });
        assert.deepEqual(sends(device), [0xf7, 0xf6, 7]);
        assert.equal(device.keyboard.lighting[3], 2);
        device.calls.length = 0;
      }
      const bands = Array.from({ length: 32 }, (_, index) => index % 16);
      frame(music ? { Bands: bands } : { Rgb: [1, 2, 3] });
      await runtime.stopHost();
      assert.equal(runtime.host.problem, null);
      assert.equal(runtime.view.host.phase, "Idle");
      assert.deepEqual(device.keyboard.lighting, before);
      const timeline = device.calls.map(call => call.report?.[0] ?? call.ms ?? call.kind);
      assert.deepEqual(timeline.slice(0, 11), [
        0xf7, 10, "receive", 0xf6, 0xfe, 10,
        0xf7, 10, "receive", 0xf6, music ? 0x0d : 0x0e,
      ]);
      assert.deepEqual(device.calls[4].report, [0xfe, music ? 16 : 8, ...Array(62).fill(0)]);
      const pairs = [0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe];
      assert.deepEqual(device.calls[10].report, music
        ? [0x0d, ...pairs, ...pairs, ...bands.slice(16), ...Array(31).fill(0)]
        : [0x0e, 1, 2, 3, 0, 0, 0, 0xeb, ...Array(56).fill(0)]);
      assert.equal(device.calls[11].kind, "backup");
      assert.deepEqual(sends(device).slice(6), [0xf7, 0xf6, 7, 0xf7, 0xf6, 0x87, 0xf7, 0xfc]);
    } finally { await runtime.destroy(); }
  }
});

test("receiver Follow stops on a failed length or payload without resending and restores", async () => {
  for (const opcode of [0xfe, 0x0e]) {
    const { device, runtime, frame, before } = await receiverHost("screen-average");
    device.keyboard.beforeSend = async report => {
      if (report[0] === opcode) throw Error("Injected receiver frame failure");
    };
    try {
      frame({ Rgb: [1, 2, 3] });
      // Simulated waits only queue microtasks. The failed frame must stop
      // and restore the keyboard without a manual stop request.
      await new Promise(resolve => setImmediate(resolve));
      assert.match(runtime.host.problem, /Injected receiver frame failure/);
      assert.match(runtime.notice.message, /Onboard lighting restored/);
      assert.equal(runtime.view.host.phase, "Idle");
      assert.deepEqual(device.keyboard.lighting, before);
      assert.deepEqual(sends(device).filter(byte => byte === 0xfe || byte === 0x0e),
        opcode === 0xfe ? [0xfe] : [0xfe, 0x0e]);
      assert.equal(sends(device).filter(byte => byte === 0x87).length, 1);
    } finally { await runtime.destroy(); }
  }
});

test("receiver disappearance between length and payload keeps restoration unverified", async () => {
  const { device, runtime, frame } = await receiverHost("screen-average");
  device.keyboard.beforeSend = async report => {
    if (report[0] === 0xfe) device.online = false;
  };
  try {
    frame({ Rgb: [1, 2, 3] });
    await runtime.stopHost();
    assert.deepEqual(sends(device), [0xf7, 0xf6, 0xfe, 0xf7, 0xf7]);
    assert.equal(runtime.view.host.phase, "Idle");
    assert.equal(runtime.view.lighting.editor.status.Unverified.problem.Apply.recovery, "Unverified");
    assert.equal(runtime.notice.error, true);
    assert.match(runtime.notice.message, /Restoration unverified. Read Lighting/);
  } finally { await runtime.destroy(); }
});

test("receiver stream failure and mismatched restore readback both reach the host form", async () => {
  const { device, runtime, frame } = await receiverHost("music-follow-2");
  device.keyboard.beforeSend = report => {
    if (report[0] === 0x0d) throw Error("Injected music frame failure");
  };
  device.keyboard.beforeReceive = request => {
    if (request[0] === 0x87) device.keyboard.lighting[3] = 1;
  };
  try {
    frame({ Bands: Array(32).fill(4) });
    await runtime.stopHost();
    assert.equal(runtime.view.lighting.editor.status.Unverified.problem.Apply.recovery, "Failed");
    assert.match(runtime.host.problem, /Injected music frame failure/);
    assert.match(runtime.host.problem, /readback mismatch/);
    assert.match(runtime.notice.message, /Restoration failed. Read Lighting/);
    assert.equal(sends(device).filter(opcode => opcode === 0x07).length, 1);
  } finally { await runtime.destroy(); }
});
