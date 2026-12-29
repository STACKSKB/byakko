// SPDX-License-Identifier: GPL-3.0-or-later
import { bindingLabel, bindingChanges } from "./keymap_view.mjs";
import { node, button, field, choice, actions, download, text } from "./widgets.mjs";
import { createGallery } from "./gallery.mjs";

export function createKeymapForm({ doc, win, runtime, storage, redraw, confirmDiscard }) {
  let tool = "remap", preset = "Colemak";
  let shortcutKey = runtime.view.descriptor.shortcuts?.keys[0]?.usage ?? 4;
  const shortcutMods = new Set();
  const gallery = createGallery({doc, storage, kind: "keys", heading: "Key preset gallery", item: "preset",
    saveLabel: "Save current assignments", selectLabel: "Stage saved preset", redraw, confirmDelete: confirmDiscard});

  async function exportPreset() {
    const result = await runtime.intent({type:"exportKeyPreset"});
    if (!result.ok) throw new Error(result.error);
    return result.outcome.document;
  }

  async function stagePreset(document) {
    const target = runtime.identity();
    const result = await runtime.intent({type:"stageKeyPreset", document});
    if (!result.ok || !runtime.isCurrent(target)) return;
    runtime.announce(runtime.view.keymap.dirty ?
      "Review the preset before saving assignments." : "Assignments already match this preset.");
  }

  function localPreset(form, editor) {
    form.append(node(doc, "p", "Key presets include Base and Fn assignments.", "muted"),
      node(doc, "p", "Keeps macro bindings, reserved keys and unknown assignments unchanged.", "muted"));
    gallery.render(form, {
      canSave: editor.canEdit,
      canSelect: editor.canEdit && !editor.dirty,
      snapshot: exportPreset,
      select: entry => stagePreset(entry.value),
    });
    form.append(node(doc, "h3", "Key preset files"));
    const input = node(doc, "input");
    input.type = "file"; input.accept = ".json"; input.disabled = !editor.canEdit || editor.dirty;
    const target = runtime.identity();
    input.addEventListener("change", async () => {
      const file = input.files[0];
      if (!file) return;
      input.value = "";
      try {
        if (file.size > 65536) throw new Error("Key presets must be at most 64 KiB.");
        const document = JSON.parse(await file.text());
        if (!runtime.isCurrent(target)) throw new Error("Keyboard changed. Choose the file again.");
        await stagePreset(document);
      } catch (error) { runtime.announce(text(error), true); }
    });
    field(doc, form, "Stage key preset", input);
    form.append(button(doc, "Save key preset", async () => {
      try { download(doc, win, "byakko-keys.json", JSON.stringify(await exportPreset(), null, 2)); }
      catch (error) { runtime.announce(text(error), true); }
    }, !editor.canEdit));
  }

  function render(panel, view, { layer, key }, macroNames) {
    const editor = view.keymap, descriptor = view.descriptor;
    panel.append(node(doc, "h2", "Keys"));
    panel.append(actions(doc, editor, "keymap", input => runtime.intent(input)));
    const selected = descriptor.keys.find(item => item.id === key);
    const layerData = descriptor.layers.find(item => item.id === layer);
    const protectedKey = !selected?.writable || layerData?.read_only_keys.includes(key);
    const selectedCard = node(doc, "section", undefined, "key-target");
    selectedCard.append(node(doc, "h3", `${selected?.label ?? "Key"} · ${layerData?.label ?? "Layer"}`));
    const before = bindingLabel(descriptor, editor.baseline?.bindings?.[layer]?.[key], layer, key, macroNames).full;
    const after = bindingLabel(descriptor, editor.draft?.[layer]?.[key], layer, key, macroNames).full;
    selectedCard.append(node(doc, "p", protectedKey ? "Reserved onboard key" : before === after ? after : `${before} → ${after}`, "key-assignment"));
    const keyDefault = view.keyDefaults?.[layer]?.[key];
    if (keyDefault && !protectedKey) {
      const atDefault = JSON.stringify(editor.draft?.[layer]?.[key]) === JSON.stringify(keyDefault);
      selectedCard.append(button(doc, "Reset key", () => void runtime.intent({type: "stageKeyDefault", layer, key}),
        !editor.canEdit || atDefault));
    }
    panel.append(selectedCard);

    const tools = node(doc, "div", undefined, "key-tools");
    tools.setAttribute("role", "tablist");
    for (const [id, label] of [["remap", "Remap"], ["shortcut", "Shortcut"], ["presets", "Presets"]]) {
      const tab = button(doc, label, () => { tool = id; redraw(); }, false, tool === id ? "active" : "");
      tab.setAttribute("role", "tab"); tab.setAttribute("aria-selected", String(tool === id));
      tools.append(tab);
    }
    panel.append(tools);
    const form = node(doc, "div", undefined, "key-editor");
    if (tool === "remap") {
      const select = node(doc, "select");
      select.disabled = !editor.canEdit || protectedKey;
      const placeholder = node(doc, "option", "Choose action");
      placeholder.value = ""; select.append(placeholder);
      const groups = new Map();
      descriptor.actions.forEach((item, index) => {
        const category = item.category || "Other";
        let group = groups.get(category);
        if (!group) { group = node(doc, "optgroup"); group.label = category; groups.set(category, group); select.append(group); }
        const option = node(doc, "option", item.label); option.value = String(index); group.append(option);
      });
      select.value = "";
      select.addEventListener("change", () => {
        if (select.value === "") return;
        const action = descriptor.actions[Number(select.value)]?.action;
        if (action) void runtime.edit("keymap", { layer, key, action });
      });
      field(doc, form, "Action", select);
    } else if (tool === "shortcut") {
      const shortcuts = descriptor.shortcuts;
      if (!shortcuts) form.append(node(doc, "p", "Shortcuts unavailable", "muted"));
      else {
        const mods = node(doc, "div", undefined, "modifier-list");
        for (const modifier of shortcuts.modifiers) {
          const label = node(doc, "label", modifier.label);
          const input = node(doc, "input"); input.type = "checkbox"; input.checked = shortcutMods.has(modifier.usage);
          input.disabled = !editor.canEdit || protectedKey;
          input.addEventListener("change", () => { input.checked ? shortcutMods.add(modifier.usage) : shortcutMods.delete(modifier.usage); });
          label.prepend(input); mods.append(label);
        }
        form.append(mods);
        field(doc, form, "Key", choice(doc, shortcuts.keys.map(item => [item.usage, item.label]), shortcutKey,
          value => { shortcutKey = Number(value); }, !editor.canEdit || protectedKey));
        form.append(button(doc, "Stage shortcut", () => void runtime.edit("keymap", {
          layer, key, action: { Shortcut: { modifiers: [...shortcutMods], key: shortcutKey } },
        }), !editor.canEdit || protectedKey, "primary"));
      }
    } else {
      if (layer === "base") {
        const scope = node(doc, "p", "Base layer letter keys", "muted"); form.append(scope);
        const presets = node(doc, "div", undefined, "preset-options");
        for (const name of ["Colemak", "Dvorak"]) {
          const option = button(doc, name, () => { preset = name; redraw(); }, false, preset === name ? "active" : "");
          option.setAttribute("aria-pressed", String(preset === name));
          presets.append(option);
        }
        form.append(presets);
        form.append(button(doc, `Stage ${preset}`, () => void runtime.intent({type:"stageTypingPreset", layer, preset}),
        !editor.canEdit || layer !== "base", "primary"));
      } else if (layer === "fn" && view.keyDefaults?.fn) {
        form.append(button(doc, "Stage Fn defaults", () => void runtime.intent({type:"stageFnDefaults"}),
          !editor.canEdit || editor.dirty || view.busy));
      }
      localPreset(form, editor);
    }
    if (protectedKey && tool !== "presets") form.append(node(doc, "p", "This key cannot be changed.", "muted"));
    panel.append(form);
    const changes = bindingChanges(descriptor, editor.baseline, editor.draft, macroNames);
    if (changes.length) {
      const review = node(doc, "div", undefined, "card keymap-changes");
      review.append(node(doc, "h3", "Pending changes"));
      for (const change of changes) review.append(node(doc, "p", `${change.layer} / ${change.key}: ${change.before} → ${change.after}`));
      panel.append(review);
    }
  }
  return { render };
}
