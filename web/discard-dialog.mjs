// SPDX-License-Identifier: GPL-3.0-or-later
import { node, button } from "./widgets.mjs";

export function createDiscardDialog({doc, win}) {
  const dialog = node(doc, "dialog", undefined, "discard-dialog");
  const controls = node(doc, "div", undefined, "actions");
  const titleNode = node(doc, "h2", "Discard macro edits?");
  const descriptionNode = node(doc, "p", "The current macro draft has unsaved changes.");
  dialog.append(titleNode, descriptionNode, controls);
  let pending = null;
  function finish(accepted) {
    const current = pending;
    pending = null;
    current?.resolve(accepted);
  }
  const cancelled = () => finish(false);
  const closed = () => { if (!dialog.open) finish(false); };
  dialog.addEventListener("cancel", cancelled);
  dialog.addEventListener("close", closed);
  return {
    dialog,
    confirm({title = "Discard macro edits?", description = "The current macro draft has unsaved changes.",
      cancelLabel = "Keep editing", confirmLabel = "Discard changes"} = {}) {
      // Confirmation belongs only to the action named in the visible dialog.
      if (pending) return Promise.resolve(false);
      titleNode.textContent = title;
      descriptionNode.textContent = description;
      if (typeof dialog.showModal !== "function") return Promise.resolve(Boolean(win.confirm?.([title, description].join("\n\n"))));
      let resolve;
      const promise = new Promise(complete => { resolve = complete; });
      pending = {resolve};
      controls.replaceChildren(
        button(doc, cancelLabel, () => { finish(false); dialog.close(); }),
        button(doc, confirmLabel, () => { finish(true); dialog.close(); }, false, "danger"),
      );
      dialog.showModal();
      return promise;
    },
    destroy() {
      finish(false);
      dialog.removeEventListener("cancel", cancelled);
      dialog.removeEventListener("close", closed);
      if (dialog.open) dialog.close();
    },
  };
}
