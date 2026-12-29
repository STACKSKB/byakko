// SPDX-License-Identifier: GPL-3.0-or-later
import { node, button, field, choice, text } from "./widgets.mjs";

// Gallery records are local snapshots. The feature owns staging and device Apply.
export function createGallery({doc, storage, kind, heading, item, saveLabel, selectLabel, redraw, confirmDelete}) {
  let entries = null, selected = "", busy = false, naming = null;
  let notice = "", error = false;

  async function perform(operation, failure) {
    if (busy) return;
    busy = true;
    notice = "";
    error = false;
    try { await operation(); }
    catch (problem) { notice = `${failure} ${text(problem)}`; error = true; }
    finally { busy = false; redraw(); }
  }

  function reload() {
    return perform(async () => {
      entries = await storage.galleryEntries(kind);
      if (!entries.some(entry => String(entry.id) === selected)) selected = String(entries[0]?.id ?? "");
    }, "Could not open the local gallery.");
  }

  function beginSave(snapshot) {
    void perform(async () => {
      naming = { value: await snapshot(), name: "" };
    }, `Could not capture the current ${item}.`);
  }

  function submitName() {
    const pending = naming;
    const name = pending.name.trim();
    if (!name || name.length > 80) {
      notice = "Enter a name of 1 to 80 characters.";
      error = true;
      redraw();
      return;
    }
    const renaming = pending.id !== undefined;
    void perform(async () => {
      const entry = renaming ? await storage.renameGalleryEntry(pending.id, name) :
        await storage.addGalleryEntry(kind, name, pending.value);
      if (!entry) {
        entries = entries.filter(item => item.id !== pending.id);
        selected = String(entries[0]?.id ?? "");
        naming = null;
        throw new Error("This entry was deleted in another tab.");
      }
      entries = renaming ? entries.map(record => record.id === entry.id ? entry : record) : [...entries, entry];
      selected = String(entry.id);
      naming = null;
      notice = renaming ? "Name updated." : "Saved to this browser.";
    }, renaming ? "Could not rename the entry." : "Could not save to the local gallery.");
    redraw();
  }

  function remove(entry) {
    void perform(async () => {
      if (!await confirmDelete({
        title: `Delete “${entry.name}”?`,
        description: "This removes the entry saved in this browser.",
        cancelLabel: "Cancel",
        confirmLabel: "Delete",
      })) return;
      await storage.deleteGalleryEntry(entry.id);
      entries = entries.filter(record => record.id !== entry.id);
      selected = String(entries[0]?.id ?? "");
      notice = "Deleted from this browser.";
    }, "Could not delete the entry.");
    redraw();
  }

  function render(parent, {canSave, canSelect, snapshot, select, thumbnail}) {
    if (!entries && !busy && !error) void reload();
    const box = node(doc, "section", undefined, "saved-gallery");
    box.append(node(doc, "h3", heading));
    if (entries) {
      const entry = entries.find(record => String(record.id) === selected);
      if (entry) {
        field(doc, box, `Saved ${item}`, choice(doc, entries.map(record => [record.id, record.name]),
          selected, value => { selected = value; notice = ""; error = false; redraw(); }, busy || Boolean(naming)));
        if (thumbnail) box.append(thumbnail(entry.value));
      } else box.append(node(doc, "p", `No saved ${item}s.`, "muted"));
      const controls = node(doc, "div", undefined, "actions");
      const editing = busy || Boolean(naming);
      controls.append(button(doc, saveLabel, () => beginSave(snapshot), editing || !canSave));
      if (entry) {
        controls.append(
          button(doc, selectLabel, () => {
            const current = entries.find(record => String(record.id) === selected);
            if (current) void perform(() => select(current), `Could not open the saved ${item}.`);
          }, editing || !canSelect),
          button(doc, "Rename", () => {
            const current = entries.find(record => String(record.id) === selected);
            if (!current) return;
            notice = ""; error = false;
            naming = { id: current.id, name: current.name };
            redraw();
          }, editing),
          button(doc, "Delete", () => {
            const current = entries.find(record => String(record.id) === selected);
            if (current) remove(current);
          }, editing),
        );
      }
      box.append(controls);
      if (naming) {
        const form = node(doc, "form");
        const input = node(doc, "input");
        input.type = "text"; input.maxLength = 80; input.value = naming.name; input.disabled = busy;
        input.addEventListener("input", () => { naming.name = input.value; });
        field(doc, form, "Name", input);
        const row = node(doc, "div", undefined, "actions");
        const submit = node(doc, "button", naming.id === undefined ? `Save ${item}` : "Save name", "primary");
        submit.type = "submit"; submit.disabled = busy;
        row.append(submit, button(doc, "Cancel", () => { naming = null; notice = ""; error = false; redraw(); }, busy));
        form.addEventListener("submit", event => { event.preventDefault(); if (!busy && naming) submitName(); });
        form.append(row);
        box.append(form);
      }
    } else if (busy) box.append(node(doc, "p", "Opening local gallery…", "muted"));
    else box.append(button(doc, "Retry local gallery", () => { void reload(); redraw(); }));
    if (notice) {
      const status = node(doc, "p", notice, error ? "gallery-notice error" : "gallery-notice muted");
      status.setAttribute("role", error ? "alert" : "status");
      box.append(status);
    }
    parent.append(box);
  }

  return { render };
}
