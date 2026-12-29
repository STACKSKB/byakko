// SPDX-License-Identifier: GPL-3.0-or-later
// Real DOM event handlers + real WASM, with deferred local effects and fake HID.
import * as codec from "./pkg/byakko_web.js";
import { createDiscardDialog } from "./discard-dialog.mjs";
import { mount } from "./app.mjs";
import { ReceiverDevice, TestDevice, TestStore } from "./test-device.mjs";
import { galleryTests } from "./lighting-gallery-tests.mjs";
import { BackupStore } from "./storage.mjs";
await codec.default();

const tick = () => new Promise(resolve => setTimeout(resolve, 0));
function assert(condition, message) { if (!condition) throw new Error(message); }
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return {promise, resolve, reject};
}
async function until(predicate) {
  const end = performance.now() + 4000;
  while (!predicate()) { assert(performance.now() < end, "Timed out waiting for UI state"); await tick(); }
}
function button(root, text) {
  const found = [...root.querySelectorAll("button")].find(element => element.textContent === text || element.textContent === `${text} •`);
  assert(found && !found.disabled, `Missing enabled button: ${text}`);
  return found;
}
function nameInput(root, value) {
  const input = root.querySelector('input[placeholder="Local macro name"]');
  assert(input, "Missing name field");
  if (value !== undefined) { input.value = value; input.dispatchEvent(new Event("input", {bubbles:true})); }
  return input;
}
function fieldControl(root, label) {
  const field = [...root.querySelectorAll("label.field")].find(item => item.querySelector("span")?.textContent === label);
  assert(field, `Missing field: ${label}`); return field.querySelector("input,select");
}
function change(control, value) {
  control.value = value; control.dispatchEvent(new Event("change", {bubbles:true}));
}
function contrastRatio(first, second) {
  const luminance = color => [1, 3, 5].map(start => parseInt(color.slice(start, start + 2), 16) / 255)
    .map(value => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4)
    .reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
  const a = luminance(first), b = luminance(second);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
async function harness(run, Device = TestDevice) {
  const root = document.getElementById("fixture");
  const device = new Device();
  const storage = new TestStore();
  storage.macroNames = async () => ({});
  storage.saveMacroName = async () => {};
  const notifications = Object.assign(new EventTarget(), {
    vendorId: device.vendorId, productId: device.productId, opened: false,
    collections: [{usagePage:0xffff, usage:1, children:[], inputReports:[{reportId:5, items:[{reportSize:8,reportCount:3}]}]}],
    async open() { this.opened = true; }, async close() { this.opened = false; },
  });
  const hid = new EventTarget();
  hid.requestDevice = async () => [device, notifications];
  const captures = [];
  const app = mount(root, {codec, hid, storage, wait: async () => {}, prepareHost: async source => {
    const capture = {source, stopped:false, start(receive) {
      receive(source === "ScreenAverage" ? {Rgb:[24,48,96]} : {Bands:Array(32).fill(4)});
    }, async stop() { this.stopped = true; }};
    captures.push(capture); return capture;
  }});
  async function connect() {
    await app.connect();
    await until(() => !app.view.macros.discoveryBusy);
    await app.intent({type:"read", feature:"macro"});
    button(root, "Macros").click();
    if (root.querySelector(".macro-library-screen")) button(root, "Edit").click();
  }
  const notify = () => notifications.dispatchEvent(Object.assign(new Event("inputreport"), {
    device:notifications, reportId:5, data:new DataView(Uint8Array.from([6,3,0]).buffer),
  }));
  try { await connect(); await run({root, app, device, storage, connect, notify, captures}); }
  finally { await app.destroy(); }
}
async function documentFor(app) {
  await app.intent({type:"initializeMacro"});
  const result = await app.intent({type:"exportMacroDocument", name:"Imported name", binding:null});
  assert(result.ok, result.error);
  await app.intent({type:"revert", feature:"macro"});
  return JSON.stringify(result.outcome.document);
}
function beginImport(root, pending) {
  const input = root.querySelector('input[type="file"]');
  assert(input, "Missing macro import control");
  Object.defineProperty(input, "files", {configurable:true, value:[{size:100, text:() => pending.promise}]});
  input.dispatchEvent(new Event("change", {bubbles:true}));
}

const tests = [
  ...galleryTests,
  ["appearance saves custom interface colours without device writes", async h => {
    const key = "byakko-appearance", previous = window.localStorage.getItem(key);
    try {
      const calls = h.device.calls.length;
      button(h.root, "Appearance").click();
      const dialog = h.root.querySelector(".appearance-dialog");
      assert(dialog?.open, "Appearance dialog did not open");
      change(fieldControl(dialog, "Theme"), "light");
      change(fieldControl(dialog, "Colour palette"), "custom");
      assert(document.documentElement.dataset.palette === "custom", "Custom palette did not apply");
      assert(!dialog.querySelector("div[hidden] input[type=color]"), "Custom controls stayed hidden");
      const canvas = fieldControl(dialog, "Canvas");
      const ink = fieldControl(dialog, "Text");
      canvas.value = "#f9f9f9";
      ink.value = "#f9f9f9";
      button(dialog, "Save custom colours").click();
      assert(dialog.querySelector('[role="status"]').textContent.includes("contrasting"), "Unreadable custom colours were accepted");
      assert(document.documentElement.style.getPropertyValue("--canvas") !== "#f9f9f9", "Invalid colours reached the interface");
      ink.value = "#111111";
      button(dialog, "Save custom colours").click();
      assert(document.documentElement.style.getPropertyValue("--canvas") === "#f9f9f9", "Valid custom canvas was not applied");
      assert(JSON.parse(window.localStorage.getItem(key)).custom.light.ink === "#111111", "Custom colours were not saved locally");
      change(fieldControl(dialog, "Edit custom colours for"), "dark");
      fieldControl(dialog, "Canvas").value = "#151515";
      button(dialog, "Save custom colours").click();
      change(fieldControl(dialog, "Theme"), "dark");
      assert(document.documentElement.style.getPropertyValue("--canvas") === "#151515", "Saved dark custom canvas was not applied");
      change(fieldControl(dialog, "Colour palette"), "stackskb");
      assert(document.documentElement.dataset.palette === "stackskb", "StacksKB palette did not apply");
      assert(!document.documentElement.style.getPropertyValue("--canvas"), "Custom override leaked into preset");
      assert(h.device.calls.length === calls, "Appearance sent a keyboard operation");
    } finally {
      if (previous === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, previous);
    }
  }],
  ["custom appearance keeps actual active and hover text readable", async h => {
    const key = "byakko-appearance", previous = window.localStorage.getItem(key);
    try {
      button(h.root, "Appearance").click();
      const dialog = h.root.querySelector(".appearance-dialog");
      change(fieldControl(dialog, "Theme"), "light");
      change(fieldControl(dialog, "Colour palette"), "custom");
      const setColors = colors => {
        for (const [name, value] of Object.entries(colors)) fieldControl(dialog, name).value = value;
        button(dialog, "Save custom colours").click();
        assert(!dialog.querySelector('[role="status"]').classList.contains("error"), "Readable custom palette was rejected");
      };
      const check = pairs => {
        const style = document.documentElement.style;
        for (const [foreground, background] of pairs) {
          const first = style.getPropertyValue(`--${foreground}`), second = style.getPropertyValue(`--${background}`);
          assert(contrastRatio(first, second) >= 4.5, `${foreground} on ${background} is unreadable: ${first} / ${second}`);
        }
      };
      setColors({Canvas:"#ffffff",Surface:"#ffffff",Text:"#767676","Muted text":"#767676",Accent:"#767676",Focus:"#767676",Rule:"#ffffff"});
      check([["ink","hover"],["accent","selected"],["ink","nav-hover"],["ink","nav-selected"],
        ["on-primary","primary-hover"],["on-accent","accent"],["disabled-ink","disabled-surface"],
        ["error","paper"],["error","hover"],["warning","canvas"]]);
      setColors({Canvas:"#767676",Surface:"#767676",Text:"#ffffff","Muted text":"#ffffff",Accent:"#000000",Focus:"#000000",Rule:"#000000"});
      check([["on-primary","primary-hover"],["on-accent","accent"],["ink","hover"],["accent","selected"],["pending","paper"]]);
      setColors({Canvas:"#000000",Surface:"#000000",Text:"#ffffff","Muted text":"#ffffff",Accent:"#777777",Focus:"#ffffff",Rule:"#ffffff"});
      check([["on-accent","accent"],["accent","selected"],["error","hover"]]);
    } finally {
      if (previous === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, previous);
    }
  }],
  ["a current import still stages its document and name", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending); pending.resolve(contents);
    await until(() => h.app.view.macros.editor.dirty);
    assert(nameInput(h.root).value === "Imported name", "Import metadata missing");
  }],
  ["an import cannot follow a slot change", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending);
    await h.app.intent({type:"selectMacro", slot:"slot-01"});
    await h.app.intent({type:"read", feature:"macro"});
    pending.resolve(contents); await tick();
    assert(h.app.view.macros.slot === "slot-01" && !h.app.view.macros.editor.dirty, "Import modified the new slot");
    assert(nameInput(h.root).value === "", "Import leaked metadata");
  }],
  ["an import cannot follow reconnecting the same HID object", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending);
    await h.app.disconnect(); await h.connect();
    pending.resolve(contents); await tick();
    assert(!h.app.view.macros.editor.dirty, "Import modified the new session");
    assert(nameInput(h.root).value === "", "Import leaked a name across reconnect");
  }],
  ["name-save completion preserves newer typing", async h => {
    const pending = deferred(); h.storage.saveMacroName = () => pending.promise;
    nameInput(h.root, "Submitted"); button(h.root, "Save name").click();
    nameInput(h.root, "Newer draft"); pending.resolve(); await tick();
    assert(nameInput(h.root).value === "Newer draft", "Save discarded newer name text");
  }],
  ["name-save success cannot leak across reconnect", async h => {
    const pending = deferred(); h.storage.saveMacroName = () => pending.promise;
    nameInput(h.root, "Old session"); button(h.root, "Save name").click();
    await h.app.disconnect(); await h.connect();
    assert(nameInput(h.root).value === "Old session", "Reconnect discarded the unsaved local draft");
    nameInput(h.root, "New session draft");
    pending.resolve(); await tick();
    assert(nameInput(h.root).value === "New session draft", "Old save changed the reconnected UI");
  }],
  ["name-save failure cannot overwrite a reconnected notice", async h => {
    const pending = deferred(); h.storage.saveMacroName = () => pending.promise;
    nameInput(h.root, "Old session"); button(h.root, "Save name").click();
    await h.app.disconnect(); await h.connect();
    const notice = h.root.querySelector('.status').textContent;
    pending.reject(new Error("old write failed")); await tick();
    assert(h.root.querySelector('.status').textContent === notice, "Old error replaced the current notice");
  }],
  ["onboard notifications retain unfinished numeric edits and defer reads", async h => {
    button(h.root, "Lighting").click();
    const input = h.root.querySelector('input[type="number"]');
    input.focus(); input.value = "2";
    const reads = () => h.device.calls.filter(call => call.kind === "send" && call.report[0] === 0x87).length;
    const before = reads();
    h.notify();
    assert(input.isConnected && document.activeElement === input && input.value === "2", "Notification replaced the active edit");
    await new Promise(resolve => setTimeout(resolve, 600));
    assert(reads() === before && h.app.view.observation.queued, "Notification bypassed the editing gate");
    input.dispatchEvent(new Event("change", {bubbles:true}));
    assert(h.app.view.lighting.editor.draft.brightness === 2, "Retained input could not commit");
    await until(() => !h.app.view.lighting.editor.dirty && !h.app.view.busy);
    assert(h.app.view.observation.queued, "Focused edit should keep the notification queued");
    document.getElementById("heading").focus();
    await until(() => !h.app.view.observation.queued && !h.app.view.busy && !h.app.view.lighting.editor.dirty);
    assert(reads() > before, "Observation did not resume after editing");
  }],
  ["foreground edits and autosave keep the active control and full keyboard", async h => {
    button(h.root, "Lighting").click();
    const input = fieldControl(h.root, "Brightness");
    const scroll = h.root.querySelector(".keyboard-scroll");
    const board = h.root.querySelector(".keyboard");
    assert(scroll.scrollWidth <= scroll.clientWidth + 1, "Keyboard needs horizontal scrolling");
    let focusouts = 0; input.addEventListener("focusout", () => focusouts++);
    input.focus({preventScroll:true});
    const before = board.getBoundingClientRect();
    change(input, "2");
    assert(input.isConnected && document.activeElement === input, "Foreground edit replaced the active control");
    await until(() => !h.app.view.lighting.editor.dirty && !h.app.view.busy);
    assert(input.isConnected && document.activeElement === input, "Autosave replaced the active control");
    assert(focusouts === 0, "Autosave blurred the active control");
    const after = h.root.querySelector(".keyboard").getBoundingClientRect();
    assert(Math.abs(after.x - before.x) < 1 && Math.abs(after.y - before.y) < 1, "Autosave shifted the keyboard");
    document.getElementById("heading").focus(); await tick();
    assert(fieldControl(h.root, "Brightness").value === "2", "Flushed view lost the saved value");
    const flushed = h.root.querySelector(".keyboard").getBoundingClientRect();
    assert(Math.abs(flushed.x - before.x) < 1 && Math.abs(flushed.y - before.y) < 1, "Flushed view shifted the keyboard");
  }],
  ["lighting mode selection updates its dependent controls without losing focus", async h => {
    button(h.root, "Lighting").click();
    const select = fieldControl(h.root, "Lighting mode");
    const current = h.app.view.lighting.editor.draft.effect;
    const effect = h.app.view.lighting.capabilities.effects.find(item => item.id !== current && item.options.length);
    assert(effect, "Missing alternative lighting mode with options");
    let focusouts = 0; select.addEventListener("focusout", () => focusouts++);
    select.focus(); change(select, `onboard:${effect.id}`);
    await until(() => h.app.view.lighting.editor.draft.effect === effect.id);
    await tick();
    assert(select.isConnected && document.activeElement === select, "Mode redraw replaced the selected control");
    assert(focusouts === 0, "Mode redraw closed the focused selector");
    assert(h.root.querySelector(".panel .card.form-grid select"), "Dependent mode options did not appear");
  }],
  ["focused lighting selector follows a fresh device read without losing its node", async h => {
    button(h.root, "Lighting").click();
    const select = fieldControl(h.root, "Lighting mode");
    const current = h.app.view.lighting.editor.draft.effect;
    const effect = h.app.view.lighting.capabilities.effects.find(item => item.id !== current && item.options.length);
    assert(effect, "Missing alternative lighting mode");
    select.focus(); h.device.lighting[1] = Number(effect.id);
    h.device.lighting[2] = Number(effect.options[0].id);
    await h.app.intent({type:"read", feature:"lighting"});
    assert(select.isConnected && document.activeElement === select, "Read replaced the focused mode selector");
    assert(select.value === `onboard:${effect.id}`, "Focused selector did not follow the newly read mode");
    assert(h.root.querySelector(".panel .card.form-grid select"), "Read did not update dependent mode controls");
  }],
  ["macro composer redraw preserves its type control and open document details", async h => {
    h.root.querySelector(".macro-composer").open = true;
    const documents = [...h.root.querySelectorAll("details")].find(item => item.querySelector("summary")?.textContent === "Import or export macro JSON");
    assert(documents, "Missing macro document details"); documents.open = true;
    const select = fieldControl(h.root, "Type");
    select.focus(); change(select, "Move");
    assert(select.isConnected && document.activeElement === select, "Composer redraw replaced the type control");
    assert(fieldControl(h.root, "Horizontal"), "Pointer fields did not replace key fields");
    assert([...h.root.querySelectorAll("details")].some(item => item.querySelector("summary")?.textContent === "Import or export macro JSON" && item.open), "Document details closed during redraw");
  }],
  ["disconnect updates connection and feature controls while a field is focused", async h => {
    const input = nameInput(h.root, "Keep local name"); input.focus();
    await h.app.disconnect();
    assert(h.root.querySelector(".device-name").textContent === "No keyboard connected", "Connection stayed stale during focused edit");
    assert(button(h.root, "Choose keyboard"), "Reconnect action did not appear");
    assert(nameInput(h.root).value === "Keep local name", "Disconnect lost local draft");
  }],
  ["header and keyboard buttons keep focus through unrelated edits", async h => {
    const disconnect = button(h.root, "Disconnect");
    disconnect.focus();
    await h.app.intent({type:"initializeMacro"});
    assert(disconnect.isConnected && document.activeElement === disconnect, "Unrelated edit replaced Disconnect");
    const key = h.root.querySelector("button.key");
    key.focus();
    await h.app.intent({type:"read", feature:"lighting"});
    assert(key.isConnected && document.activeElement === key, "Unrelated read replaced the focused key");
    const nextKey = h.root.querySelector('button.key[aria-pressed="false"]');
    nextKey.focus(); nextKey.click();
    assert(nextKey.isConnected && document.activeElement === nextKey && nextKey.getAttribute("aria-pressed") === "true", "Selecting a key lost keyboard focus");
    const read = button(h.root, "Read");
    read.focus();
    await h.app.intent({type:"edit", feature:"macro", change:{Repeat:1}});
    assert(read.isConnected && document.activeElement === read, "Unrelated edit replaced Read");
  }],
  ["background read completion retains input focus and current controls", async h => {
    const pending = deferred(); let entered = false;
    h.device.beforeReceive = request => {
      if (request[0] === 0x87) { entered = true; return pending.promise; }
    };
    const input = nameInput(h.root, "Unfinished name"); input.focus();
    await h.app.intent({type:"read", feature:"lighting"}, true);
    await until(() => entered);
    pending.resolve(); await until(() => !h.app.view.busy);
    assert(input.isConnected && document.activeElement === input && input.value === "Unfinished name", "Completion replaced the active edit");
    document.getElementById("heading").focus();
    await tick();
    assert(input.isConnected && nameInput(h.root) === input && input.value === "Unfinished name", "Read completion lost the local draft field");
    assert(h.app.view.lighting.editor.status === "Ready", "Read completion did not update feature state");
  }],
  ["an import retains newer edits to the same macro", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending);
    await h.app.intent({type:"edit", feature:"macro", change:{Repeat:2}});
    pending.resolve(contents); await tick();
    assert(h.app.view.macros.editor.draft.repeat_count === 2, "Late import overwrote repeat count");
    assert(nameInput(h.root).value === "", "Skipped import staged metadata");
  }],
  ["an import retains newer local name and event form edits", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending);
    nameInput(h.root, "Keep my name");
    const usage = fieldControl(h.root, "USB key usage");
    change(usage, "7");
    pending.resolve(contents); await tick();
    assert(!h.app.view.macros.editor.dirty, "Late import replaced the macro");
    assert(nameInput(h.root).value === "Keep my name" && fieldControl(h.root, "USB key usage").value === "7", "Import overwrote newer local fields");
  }],
  ["the most recently requested import wins", async h => {
    const contents = await documentFor(h.app), first = deferred(), second = deferred();
    beginImport(h.root, first); beginImport(h.root, second);
    const newest = JSON.parse(contents); newest.name = "Newest document";
    second.resolve(JSON.stringify(newest)); await until(() => h.app.view.macros.editor.dirty);
    first.resolve(contents); await tick();
    assert(nameInput(h.root).value === "Newest document", "Older import replaced the newer request");
  }],
  ["leaving Macros stops recording and releases held keys", async h => {
    await h.app.intent({type:"initializeMacro"});
    button(h.root, "Record input").click(); await until(() => h.app.view.recording);
    const down = new KeyboardEvent("keydown", {code:"KeyA", bubbles:true, cancelable:true});
    document.dispatchEvent(down);
    assert(down.defaultPrevented, "Recording did not capture the key");
    button(h.root, "Settings").click();
    assert(!h.app.view.recording, "Recording continued after navigation");
    const events = h.app.view.macros.editor.draft.events;
    assert(events.length === 2 && events[0].action.Key.pressed && !events[1].action.Key.pressed, "Held key was not released");
    const next = new KeyboardEvent("keydown", {code:"KeyB", bubbles:true, cancelable:true});
    document.dispatchEvent(next);
    assert(!next.defaultPrevented && h.app.view.macros.editor.draft.events.length === 2, "Hidden recorder captured ordinary input");
  }],
  ["disconnect retains an unsaved local name and close warns about it", async h => {
    nameInput(h.root, "Retained locally");
    await h.app.disconnect(); await h.connect();
    assert(nameInput(h.root).value === "Retained locally", "Disconnect discarded name text");
    const close = new Event("beforeunload", {cancelable:true}); window.dispatchEvent(close);
    assert(close.defaultPrevented, "Closing did not account for the local name draft");
  }],
  ["visible keymap controls save a selected binding", async h => {
    button(h.root, "Keymap").click();
    h.root.querySelector('button.key[aria-label="A"]').click();
    const select = fieldControl(h.root, "Action");
    const action = [...select.options].find(option => option.textContent === "F13");
    change(select, "");
    assert(!h.app.view.keymap.dirty, "Empty choice staged the first action");
    change(select, action.value);
    assert(h.app.view.keymap.dirty, "Action control did not stage a binding");
    button(h.root, "Save").click(); await until(() => !h.app.view.busy && !h.app.view.keymap.dirty);
    assert(h.device.calls.some(call => call.kind === "send" && call.report[0] === 0x13), "Remap did not reach the selected simulated device");
    assert(h.root.querySelector('button.key[aria-label="A · F13"]'), "Saved mapped legend missing");
    const sends = () => h.device.calls.filter(call => call.kind === "send" && call.report[0] === 0x13).length;
    const beforeReset = sends();
    button(h.root, "Reset key").click();
    assert(h.app.view.keymap.dirty && h.app.view.keymap.draft.base["slot-009"].Key === 4, "Reset did not stage A");
    assert(sends() === beforeReset, "Reset wrote before Save");
    button(h.root, "Save").click(); await until(() => !h.app.view.busy && !h.app.view.keymap.dirty);
    assert(sends() === beforeReset + 1 && h.root.querySelector('button.key[aria-label="A"]'), "Base key was not restored");
  }],
  ["Fn reset stages the verified factory assignment without changing protected positions", async h => {
    button(h.root, "Keymap").click();
    button(h.root.querySelector('[aria-label="Keyboard layer"]'), "Fn").click();
    h.root.querySelector('button.key[aria-label^="F1 ·"],button.key[aria-label="F1"]').click();
    const calls = h.device.calls.length;
    button(h.root, "Reset key").click();
    const {keymap, keyDefaults} = h.app.view;
    assert(keymap.dirty && JSON.stringify(keymap.draft.fn["slot-012"]) === JSON.stringify(keyDefaults.fn["slot-012"]), "Wrong F1 default");
    assert(!keyDefaults.fn["slot-000"] && h.device.calls.length === calls, "Reset staged a protected key or sent an early report");
    button(h.root, "Save").click();
    await until(() => !h.app.view.busy && !h.app.view.keymap.dirty);
    assert(h.device.fn.slice(48,52).join() === "3,0,112,0" && h.device.fn[2] === 41, "Incorrect Fn readback");
    button(h.root, "Presets").click();
    const before = h.device.calls.length;
    button(h.root, "Stage Fn defaults").click();
    const staged = h.app.view.keymap.draft;
    assert(h.app.view.keymap.dirty && staged.fn["slot-000"].Key === 41, "Fn preset did not preserve reserved keys");
    assert(Object.entries(keyDefaults.fn).every(([slot, value]) => JSON.stringify(staged.fn[slot]) === JSON.stringify(value)), "Incomplete defaults");
    assert(h.device.calls.length === before && JSON.stringify(staged.base) === JSON.stringify(keymap.draft.base), "Staging changed Base or sent a report");
  }],
  ["shortcut tab stages one selected key before saving", async h => {
    button(h.root, "Keymap").click();
    h.root.querySelector('button.key[aria-label="A"]').click();
    button(h.root, "Shortcut").click();
    const modifier = h.root.querySelector('.modifier-list input[type="checkbox"]');
    assert(modifier, "Shortcut modifiers missing");
    modifier.checked = true; modifier.dispatchEvent(new Event("change", {bubbles:true}));
    button(h.root, "Stage shortcut").click();
    await until(() => h.app.view.keymap.dirty);
    assert(h.app.view.keymap.draft.base["slot-038"]?.Shortcut ||
      JSON.stringify(h.app.view.keymap.draft.base).includes('"Shortcut"'), "Shortcut did not stage in keymap draft");
    assert(!h.device.calls.some(call => call.kind === "send" && call.report[0] === 0x13), "Staging wrote to the keyboard");
  }],
  ["local key preset stages both layers for review without writing", async h => {
    button(h.root, "Keymap").click();
    button(h.root, "Presets").click();
    const preset = (await h.app.intent({type:"exportKeyPreset"})).outcome.document;
    assert(!preset.assignments.some(edit => edit.key === "slot-059"), "Preset exposed reserved Fn key");
    for (const layer of ["base","fn"]) {
      preset.assignments.find(edit => edit.key === "slot-009" && edit.layer === layer).action = {Key:104};
    }
    const input = fieldControl(h.root, "Stage key preset");
    const data = new DataTransfer();
    data.items.add(new File([JSON.stringify(preset)], "keys.json"));
    input.files = data.files;
    input.dispatchEvent(new Event("change", {bubbles:true}));
    await until(() => h.app.view.keymap.dirty);
    assert(["base","fn"].every(layer => h.app.view.keymap.draft[layer]["slot-009"].Key === 104), "Missing staged F13");
    assert(!h.device.calls.some(call => call.kind === "send" && call.report[0] === 0x13), "Import wrote before Save");
  }],
  ["key preset gallery keeps a draft snapshot, renames, stages and confirms removal", async h => {
    button(h.root, "Keymap").click();
    button(h.root, "Presets").click();
    const gallery = () => h.root.querySelector(".saved-gallery");
    await until(() => gallery()?.textContent.includes("No saved presets"));
    for (const layer of ["base", "fn"]) {
      assert((await h.app.intent({type:"edit", feature:"keymap", change:{layer, key:"slot-009", action:{Key:104}}})).ok,
        "Could not stage assignments to capture");
    }
    const before = h.device.calls.length;
    const save = h.storage.addGalleryEntry.bind(h.storage);
    h.storage.addGalleryEntry = async () => { throw new Error("Synthetic storage failure"); };
    button(gallery(), "Save current assignments").click();
    await until(() => gallery()?.querySelector("form"));
    const name = fieldControl(gallery(), "Name");
    name.value = "My mapping"; name.dispatchEvent(new Event("input", {bubbles:true}));
    button(gallery(), "Save preset").click();
    await until(() => gallery().querySelector("[role=alert]")?.textContent.includes("Synthetic storage failure"));
    assert(fieldControl(gallery(), "Name").value === "My mapping", "A failed save lost the name");
    h.storage.addGalleryEntry = save;
    await h.app.intent({type:"revert", feature:"keymap"});
    button(gallery(), "Save preset").click();
    await until(() => gallery().querySelector("select")?.selectedOptions[0]?.textContent === "My mapping");
    button(gallery(), "Rename").click();
    const rename = fieldControl(gallery(), "Name");
    rename.value = "Work mapping"; rename.dispatchEvent(new Event("input", {bubbles:true}));
    button(gallery(), "Save name").click();
    await until(() => gallery().querySelector("select")?.selectedOptions[0]?.textContent === "Work mapping");
    button(gallery(), "Stage saved preset").click();
    await until(() => h.app.view.keymap.dirty && !gallery().querySelector("select").disabled);
    assert(["base", "fn"].every(layer => h.app.view.keymap.draft[layer]["slot-009"].Key === 104),
      "The saved document lost its Base or Fn assignments");
    assert([...gallery().querySelectorAll("button")].find(item => item.textContent === "Stage saved preset").disabled,
      "A saved preset could replace pending assignments");

    button(gallery(), "Delete").click();
    button(h.root.querySelector("dialog[open]"), "Cancel").click();
    await until(() => !gallery().querySelector("select").disabled);
    assert((await h.storage.galleryEntries("keys")).length === 1, "Cancelled removal deleted the mapping");
    button(gallery(), "Delete").click();
    button(h.root.querySelector("dialog[open]"), "Delete").click();
    await until(() => gallery().textContent.includes("No saved presets"));
    assert(h.app.view.keymap.dirty, "Removing the entry discarded the staged assignments");
    assert(h.device.calls.length === before, "Gallery management sent a device request");
  }],
  ["version-three IndexedDB reopens gallery records and preserves version-two stores", async () => {
    const databaseName = `byakko-gallery-test-${crypto.randomUUID()}`;
    const databases = [];
    const fixtureFactory = {open(_, version) {
      const request = indexedDB.open(databaseName, version);
      request.addEventListener("success", () => databases.push(request.result));
      return request;
    }};
    const device = {vendorId: 0x3151, productId: 0x4015, productName: "Fixture"};
    try {
      await new Promise((resolve, reject) => {
        const request = fixtureFactory.open("byakko", 2);
        request.onupgradeneeded = () => {
          const backups = request.result.createObjectStore("backups", {keyPath:"id", autoIncrement:true});
          backups.add({record:{feature:"settings"}});
          const names = request.result.createObjectStore("macroNames", {keyPath:"id"});
          names.put({...device, id:"fixture", slot:"slot-1", name:"My macro"});
        };
        request.onsuccess = () => { request.result.close(); resolve(); };
        request.onerror = () => reject(request.error);
      });
      const first = new BackupStore(fixtureFactory);
      const preset = await first.addGalleryEntry("keys", "Home", {assignments: []});
      await first.addGalleryEntry("lighting", "Blue", {key: [0, 0, 255]});
      await first.renameGalleryEntry(preset.id, "Work");
      const collision = await first.addGalleryEntry("keys", "work", {}).then(() => null, error => error);
      assert(collision?.message.includes("already"), "Duplicate preset name was accepted");
      const reopened = new BackupStore(fixtureFactory);
      const keys = await reopened.galleryEntries("keys");
      assert(keys.length === 1 && keys[0].name === "Work" && keys[0].value.assignments.length === 0,
        "A different storage connection did not see the renamed preset");
      assert((await reopened.galleryEntries("lighting"))[0]?.name === "Blue", "Gallery types were mixed");
      assert((await reopened.all())[0]?.record.feature === "settings", "The upgrade lost existing backups");
      assert((await reopened.macroNames(device))["slot-1"] === "My macro", "The upgrade lost existing macro names");
      await reopened.deleteGalleryEntry(preset.id);
      assert(!await first.renameGalleryEntry(preset.id, "Old name"), "A stale rename recreated a deleted record");
      assert(!(await first.galleryEntries("keys")).length, "Removal did not commit");
    } finally {
      for (const database of databases) database.close();
      await new Promise((resolve, reject) => {
        const request = indexedDB.deleteDatabase(databaseName);
        request.onsuccess = resolve;
        request.onerror = () => reject(request.error);
        request.onblocked = () => reject(new Error("Fixture database stayed open"));
      });
    }
  }],
  ["typing preset stages Base letter keys before saving", async h => {
    button(h.root, "Keymap").click();
    button(h.root, "Presets").click();
    const before = JSON.stringify(h.app.view.keymap.draft);
    button(h.root, "Dvorak").click();
    assert(JSON.stringify(h.app.view.keymap.draft) === before, "Choosing a preset changed the keymap");
    button(h.root, "Stage Dvorak").click();
    await until(() => h.app.view.keymap.dirty);
    assert(JSON.stringify(h.app.view.keymap.draft) !== before, "Typing preset did not stage");
    assert(!h.device.calls.some(call => call.kind === "send" && call.report[0] === 0x13), "Staging wrote to the keyboard");
  }],
  ["all 23 lighting modes remain reachable from the real selector", async h => {
    button(h.root, "Lighting").click();
    const choices = [...fieldControl(h.root, "Lighting mode").options].map(option => option.value);
    assert(choices.length === 23, "Lighting modes were lost");
    for (const value of choices) {
      change(fieldControl(h.root, "Lighting mode"), value); await tick();
      if (value.startsWith("onboard:")) {
        assert(h.app.view.lighting.editor.draft.effect === value.slice(8), `Mode ${value} did not stage`);
        await until(() => !h.app.view.busy && !h.app.view.lighting.editor.dirty);
      } else assert(h.root.querySelector('.host-card'), `Host form ${value} is missing`);
    }
  }],
  ["visible settings controls stage and save one setting", async h => {
    button(h.root, "Settings").click();
    await until(() => h.app.view.settings.editor.status === "Ready");
    const checkbox = h.root.querySelector('input[type="checkbox"]');
    const before = checkbox.checked; checkbox.checked = !before;
    checkbox.dispatchEvent(new Event("change", {bubbles:true}));
    assert(h.app.view.settings.editor.dirty, "Settings toggle did not stage");
    await until(() => !h.app.view.busy && !h.app.view.settings.editor.dirty);
    assert(h.storage.records.some(item => item.record.feature === "settings"), "Setting did not receive a backup");
  }],
  ["event form saves a paired macro and assigns its selected key", async h => {
    h.root.querySelector('button.key[aria-label="A"]').click();
    button(h.root, "Initialize empty macro").click(); await tick();
    button(h.root, "Add event").click(); await tick();
    const pressed = [...h.root.querySelectorAll('label')].find(label => label.textContent === "Press (release when unchecked)").querySelector('input');
    pressed.checked = false; pressed.dispatchEvent(new Event("change", {bubbles:true}));
    button(h.root, "Add event").click(); await tick();
    assert(h.app.view.macros.editor.draft.events.length === 2, "Event form did not add paired events");
    button(h.root, "Save and assign to selected key").click();
    await until(() => !h.app.view.busy && !h.app.view.macros.editor.dirty);
    assert(h.device.calls.some(call => call.kind === "send" && call.report[0] === 0x16), "Macro was not written");
    assert(JSON.stringify(h.app.view.keymap.draft).includes("Macro"), "Macro assignment was lost");
  }],
  ["host lighting controls restore the original bytes", async h => {
    await h.app.intent({type:"read", feature:"settings"});
    button(h.root, "Lighting").click();
    const mode = h.app.view.lighting.capabilities.host_modes.find(item => item.source === "ScreenAverage");
    const original = [...h.device.lighting];
    change(fieldControl(h.root, "Lighting mode"), `host:${mode.id}`);
    button(h.root, "Start host lighting").click(); await until(() => h.app.view.host.phase === "Active");
    const headerStop = button(h.root, "Stop host lighting");
    headerStop.focus(); change(fieldControl(h.root, "Screen sample"), "point");
    assert(headerStop.isConnected && document.activeElement === headerStop, "Host option update replaced the header Stop control");
    button(h.root, "Stop and restore").click(); await until(() => h.app.view.host.phase === "Idle");
    assert(h.captures.length === 1 && h.captures[0].stopped, "Capture lifecycle did not stop");
    assert(JSON.stringify([...h.device.lighting]) === JSON.stringify(original), "Host stop did not restore exact onboard bytes");
    const writes = h.device.calls.filter(call => call.kind === "send" && call.report[0] < 0x80);
    const restoration = writes.at(-1)?.report;
    assert(restoration?.[0] === 0x07 && JSON.stringify(restoration.slice(1,8)) === JSON.stringify(original.slice(1,8)), "Stop did not send the onboard restoration report");
  }],
  ["receiver Follow controls require Backlight and restore after screen and music capture", async h => {
    button(h.root, "Lighting").click();
    const select = id => {
      const control = fieldControl(h.root, "Lighting mode");
      assert(!control.disabled, "Lighting mode is unavailable");
      change(control, `host:${id}`);
    };
    select("screen-average");
    assert(h.root.querySelector(".host-card .primary")?.disabled, "Capture allowed before reading Backlight");
    button(h.root, "Open Settings").click();
    await until(() => h.app.view.settings.editor.status === "Ready");
    button(h.root, "Lighting").click();
    const original = [...h.device.keyboard.lighting];
    for (const id of ["screen-average", "music-follow-2", "music-follow-3"]) {
      select(id);
      const music = id !== "screen-average";
      h.device.calls.length = 0;
      button(h.root, "Start host lighting").click();
      await until(() => h.app.view.host.phase === "Active");
      if (music) {
        change(fieldControl(h.root, "Brightness · 4"), "2");
        await until(() => h.device.keyboard.lighting[3] === 2);
      }
      button(h.root, "Stop and restore").click();
      await until(() => h.app.view.host.phase === "Idle");
      const frames = h.device.calls.filter(call => [0xfe, 0x0d, 0x0e].includes(call.report?.[0]));
      assert(frames.length === 2 && frames[0].report[0] === 0xfe && frames[0].report[1] === (music ? 16 : 8) &&
        frames[1].report[0] === (music ? 0x0d : 0x0e), `Missing receiver frame for ${id}`);
      assert(h.captures.at(-1).stopped, `Still capturing for ${id}`);
      assert(JSON.stringify([...h.device.keyboard.lighting]) === JSON.stringify(original), `Failed to restore after ${id}`);
    }
  }, ReceiverDevice],
  ...[TestDevice, ReceiverDevice].map(Device => [`factory reset backs up, sends once and refreshes on ${Device.name}`, async h => {
    button(h.root, "Diagnostics").click();
    const keyboard = h.device.keyboard ?? h.device;
    // Begin with Wave, whose selected option exposes a different picture from layer one.
    keyboard.lighting.set([4, 2, 3, 0x17, 44, 88, 132], 1);
    const originalLighting = [...keyboard.lighting];
    const layers = keyboard.pictures.map(picture =>
      Array.from({length: 128}, (_, index) => [...picture.slice(index * 3, index * 3 + 3)]));
    const originalPicture = layers[originalLighting[4] >> 4];
    const equal = (actual, expected) => JSON.stringify(actual) === JSON.stringify(expected);
    let previousRecords = 0;
    const features = () => h.storage.records.slice(previousRecords).map(entry => entry.record.feature);
    const sends = () => keyboard.calls.filter(call => call.kind === "send" && call.report[0] === 0x02);
    const dialog = () => h.root.querySelector("dialog[open]");
    const requestReset = () => {
      button(h.root, "Factory reset").click();
      assert(dialog()?.textContent.includes("all three lighting layers") &&
        dialog().textContent.includes("temporarily"), "Reset confirmation omits the temporary layer changes");
    };
    const initial = keyboard.calls.length;
    requestReset();
    button(dialog(), "Cancel").click(); await tick();
    assert(!dialog() && initial === keyboard.calls.length && !features().length,
      "Cancelled reset touched device or storage");

    let events = [];
    let failFinalBackup = true;
    const storageError = "Synthetic final backup storage failure";
    h.storage.beforeSave = record => {
      events.push({ action: record.feature, lighting: [...keyboard.lighting] });
      if (failFinalBackup && record.feature === "factory-reset") throw new Error(storageError);
    };
    keyboard.beforeSend = report => {
      const common = { saved: features(), lighting: [...keyboard.lighting] };
      if (report[0] === 0x07) {
        if (report[1] === 13) events.push({ action: "select", layer: report[4] >> 4, ...common });
        else events.push({ action: "restore", ...common });
      }
      if (report[0] === 0x02) events.push({ action: "reset", ...common });
    };
    keyboard.beforeReceive = request => {
      if (request[0] === 0x87 && events.at(-1)?.action === "restore") {
        events.push({ action: "verify restore", lighting: [...keyboard.lighting] });
      }
    };
    const checkCapture = resetSent => {
      const order = ["factory-reset-start", "select", "select", "select", "restore", "verify restore", "factory-reset"];
      if (resetSent) order.push("reset");
      assert(equal(events.map(event => event.action), order), "Wrong backup, selector, restore or reset order");
      const selected = events.filter(event => event.action === "select");
      assert(equal(selected.map(event => event.layer).sort(), [0, 1, 2]), "Did not select each lighting layer once");
      assert(selected.every(event => equal(event.saved, ["factory-reset-start"])),
        "Temporary selector sent before the starting backup was committed");
      assert(equal(events.find(event => event.action === "verify restore").lighting, originalLighting),
        "Lighting readback did not match the original effect");
      assert(equal(events.find(event => event.action === "factory-reset").lighting, originalLighting),
        "Original lighting was not restored before saving the complete backup");
      if (resetSent) {
        const reset = events.at(-1);
        assert(equal(reset.saved, ["factory-reset-start", "factory-reset"]), "Reset sent before both backups were committed");
        assert(equal(reset.lighting, originalLighting), "Reset sent before restoring original lighting");
      }
    };

    requestReset();
    button(dialog(), "Reset keyboard").click();
    await until(() => !h.app.view.busy && h.root.textContent.includes(storageError));
    checkCapture(false);
    assert(!sends().length && equal(features(), ["factory-reset-start"]), "Backup failure allowed a reset or lost the starting backup");
    assert(equal([...keyboard.lighting], originalLighting), "Backup failure left a temporary lighting selection active");

    failFinalBackup = false;
    events = [];
    previousRecords = h.storage.records.length;
    requestReset();
    button(dialog(), "Reset keyboard").click();
    await until(() => h.app.view.archive.capturedBytes && !h.app.view.observation.queued && !h.app.view.busy);
    checkCapture(true);
    assert(sends().length === 1 && equal(features(), ["factory-reset-start", "factory-reset"]), "Wrong reset or backup count");
    assert(h.storage.records[0].record.feature === "factory-reset-start", "Retry lost the earlier backup");
    const archive = h.storage.records.at(-1).record.before;
    assert(archive.backend_id === "nia87" && archive.format_id === "byakko-configuration-v2" &&
      archive.bytes.length === h.app.view.archive.capturedBytes,
      "Complete native archive missing");
    const contents = new TextDecoder().decode(Uint8Array.from(archive.bytes));
    const configuration = JSON.parse(contents);
    assert(configuration.version === 2 && equal(configuration.lighting_layers, layers),
      "Complete backup did not preserve all 128 RGB triples from each of the three lighting layers");
    assert(equal(configuration.picture, originalPicture), "Complete backup changed the original picture");
    assert(equal(configuration.lighting.raw, originalLighting), "Complete backup changed original lighting bytes");
    assert(JSON.stringify(h.app.view.keymap.draft.fn["slot-012"]) === JSON.stringify(h.app.view.keyDefaults.fn["slot-012"]), "Stale Fn map after reset");
    button(h.root, "Review / export JSON").click();
    await until(() => h.root.querySelector('textarea[aria-label="Native archive JSON"]')?.closest("dialog").open);
    assert(h.root.querySelector('textarea[aria-label="Native archive JSON"]').value === contents,
      "Diagnostics did not export the exact complete backup");
  }, Device]),
  ["diagnostic controls capture and show exact archive JSON", async h => {
    button(h.root, "Diagnostics").click();
    assert(h.root.textContent.includes("Nia87 · Firmware 0x0100 · Profile 0"), "Missing cached firmware details");
    button(h.root, "Capture archive").click();
    await until(() => h.app.view.archive.status.kind === "ready");
    button(h.root, "Review / export JSON").click(); await tick();
    const input = h.root.querySelector('textarea[aria-label="Native archive JSON"]');
    assert(input.value && JSON.parse(input.value), "Archive review contents missing");
    assert(input.closest('dialog').open, "Archive review dialog did not open");
  }],
  ["a late import retains an unfinished focused numeric field", async h => {
    const contents = await documentFor(h.app), pending = deferred();
    beginImport(h.root, pending);
    h.root.querySelector(".macro-composer").open = true;
    const usage = fieldControl(h.root, "USB key usage"); usage.focus(); usage.value = "19";
    usage.dispatchEvent(new Event("input", {bubbles:true}));
    pending.resolve(contents); await tick();
    assert(!h.app.view.macros.editor.dirty, "Import overwrote an unfinished form edit");
    assert(usage.isConnected && document.activeElement === usage && usage.value === "19", "Skipped import erased the unfinished control");
  }],
  ["disconnect clears held pointer capture before a new recording", async h => {
    await h.app.intent({type:"initializeMacro"});
    button(h.root, "Record input").click(); await until(() => h.app.view.recording);
    h.root.querySelector('.record-capture').dispatchEvent(new PointerEvent("pointerdown", {button:0,bubbles:true,cancelable:true}));
    await h.app.disconnect(); await h.connect();
    await h.app.intent({type:"revert",feature:"macro"});
    await h.app.intent({type:"initializeMacro"});
    button(h.root, "Record input").click(); await until(() => h.app.view.recording);
    document.dispatchEvent(new PointerEvent("pointerup", {button:0,bubbles:true}));
    assert(h.app.view.macros.editor.draft.events.length === 0, "Old pointer release leaked into new recording");
    button(h.root, "Stop recording").click();
  }],
  ["a background notification preserves a visible failure's severity", async h => {
    h.device.beforeReceive = request => { if (request[0] === 0x87) throw new Error("Read failed"); };
    await h.app.intent({type:"read", feature:"lighting"});
    const status = h.root.querySelector('.status'), message = status.textContent;
    assert(status.classList.contains('error'), "Read failure was not marked");
    h.notify();
    assert(status.textContent === message && status.classList.contains('error'), "Notification erased failure severity");
  }],
  ["feature attention remains after an unrelated global notice", async h => {
    h.device.beforeReceive = request => { if (request[0] === 0x87) throw new Error("Lighting read failed"); };
    await h.app.intent({type:"read", feature:"lighting"});
    button(h.root, "Lighting").click();
    const attention = h.root.querySelector(".editor-attention");
    assert(attention?.textContent.includes("Lighting read failed"), "Lighting failure lacks feature guidance");
    assert(h.root.querySelector(".status").hidden, "Feature failure duplicated the global notice");
    await h.app.intent({type:"initializeMacro"});
    assert(h.root.querySelector(".status").hidden, "Unrelated notice duplicated the feature failure");
    assert(h.root.querySelector(".editor-attention")?.textContent.includes("Lighting read failed"), "Unrelated notice erased feature guidance");
    button(h.root, "Macros").click();
    assert(!h.root.querySelector(".status").hidden && h.root.querySelector(".status").textContent.includes("Macro ready"), "Routine notice did not return outside the affected editor");
  }],
  ["partial macro save uses one concise notice, then keeps keymap attention", async h => {
    await h.app.intent({type:"initializeMacro"});
    await h.app.intent({type:"edit", feature:"macro", change:{Insert:{at:0,event:{action:{Key:{usage:4,pressed:true}},delay_ms:10}}}});
    let failed = false;
    h.device.beforeSend = report => {
      if (report[0] === 0x13 && !failed) { failed = true; throw new Error("Synthetic keymap write failure"); }
    };
    const result = await h.app.intent({type:"saveAndAssignMacro",layer:"base",key:"slot-009",binding:"counted"});
    assert(result.outcome.kind === "assignmentFailed" && result.outcome.detail.macroSaved, "Fixture did not reach partial success");
    assert(!h.root.querySelector(".status").hidden && /Macro saved; key assignment failed/.test(h.root.querySelector(".status").textContent), "Partial success was not concise and visible");
    assert(!h.root.querySelector(".editor-attention"), "Partial success showed a duplicate notification");
    await h.app.intent({type:"edit",feature:"macro",change:{Repeat:2}});
    assert(h.root.querySelector(".status").hidden && /Keymap save failed/.test(h.root.querySelector(".editor-attention")?.textContent ?? ""), "Unresolved keymap failure did not persist after the next edit");
  }],
  ["macro discovery failure has one persistent notice and a retry", async h => {
    h.device.beforeReceive = request => { if (request[0] === 0x8b) throw new Error("Synthetic catalog read failure"); };
    const result = await h.app.intent({type:"discoverMacros"});
    assert(result.outcome.kind === "catalogFailed", "Fixture did not fail catalog discovery");
    const attention = h.root.querySelector(".editor-attention");
    assert(attention?.textContent === "Macro discovery failed. Retry discovery.", "Catalog failure was not concise");
    assert(attention.title.includes("Synthetic catalog read failure"), "Catalog detail was not retained");
    assert(h.root.querySelector(".status").hidden && !h.root.querySelector(".macro-library p.error"), "Catalog failure showed duplicate notices");
    await h.app.intent({type:"initializeMacro"});
    assert(h.root.querySelector(".editor-attention")?.textContent === "Macro discovery failed. Retry discovery.", "Unrelated notice erased catalog failure");
    h.device.beforeReceive = null;
    button(h.root, "Library").click();
    button(h.root, "Retry discovery").click();
    await until(() => !h.app.view.macros.discoveryBusy && !h.app.view.macros.discoveryError);
    assert(!h.root.querySelector(".editor-attention"), "Retry left stale catalog failure visible");
    assert(!h.root.querySelector(".status").hidden && !h.root.querySelector(".status").textContent, "Retry left a stale failure notice");
  }],
  ["closing or cancelling the discard dialog settles its pending action", async h => {
    const discard = createDiscardDialog({doc:document, win:window});
    h.root.append(discard.dialog);
    try {
      let accepted;
      const closed = discard.confirm().then(result => { accepted = result; });
      discard.dialog.close(); await until(() => accepted !== undefined); await closed;
      assert(accepted === false, "Closing left the pending discard undecided");
      const cancelled = discard.confirm();
      discard.dialog.dispatchEvent(new Event("cancel", {cancelable:true}));
      assert(await cancelled === false, "Escape/cancel did not decline discard");
      discard.dialog.close(); await tick();
      const confirmed = discard.confirm();
      const second = discard.confirm({title:"Factory reset this Nia87?", confirmLabel:"Reset keyboard"});
      button(h.root, "Discard changes").click();
      assert(!await second, "A different action reused an open confirmation");
      assert(await confirmed === true, "Explicit discard did not accept");
    } finally { discard.destroy(); discard.dialog.remove(); }
  }],
];

document.getElementById("run").addEventListener("click", async event => {
  event.target.disabled = true;
  const output = document.getElementById("results");
  output.textContent = "";
  let passed = 0;
  for (const [name, run, Device] of tests) {
    try { await harness(run, Device); passed++; output.textContent += `PASS ${name}\n`; }
    catch (error) { output.textContent += `FAIL ${name}: ${error.message}\n`; }
  }
  output.textContent += `${passed}/${tests.length} passed`;
  event.target.disabled = false;
});
document.getElementById("results").textContent = "Ready";
document.getElementById("run").disabled = false;
