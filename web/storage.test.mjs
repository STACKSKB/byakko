import test from "node:test";
import assert from "node:assert/strict";
import { BackupStore } from "./storage.mjs";

test("version-three upgrade preserves backups and macro names and adds the gallery index", async () => {
  const stores = new Set(["backups", "macroNames"]);
  const records = new Map();
  const indexes = new Map();
  let closed = false;
  const database = {
    close() { closed = true; },
    objectStoreNames: { contains: name => stores.has(name) },
    createObjectStore(name, options) {
      assert.equal(name, "gallery");
      assert.deepEqual(options, { keyPath: "id", autoIncrement: true });
      stores.add(name);
      return { createIndex(name, path) { indexes.set(name, path); } };
    },
    transaction(name) {
      const transaction = {
        objectStore() {
          return {
            getAll() { return { result: [...records.values()] }; },
            put(record) { records.set(record.id, record); },
            delete(id) { records.delete(id); },
          };
        },
      };
      assert.equal(stores.has(name), true);
      queueMicrotask(() => transaction.oncomplete());
      return transaction;
    },
  };
  const indexedDB = {
    open(name, version) {
      assert.equal(name, "byakko");
      assert.equal(version, 3);
      const request = { result: database };
      queueMicrotask(() => { request.onupgradeneeded(); request.onsuccess(); });
      return request;
    },
  };
  const storage = new BackupStore(indexedDB);
  const selected = { vendorId: 0x3151, productId: 0x4015 };
  await storage.saveMacroName(selected, "slot-1", "Launch editor");
  assert.deepEqual(await storage.macroNames(selected), { "slot-1": "Launch editor" });
  assert.deepEqual(await storage.macroNames({ vendorId: 0x3151, productId: 0x4011 }), {});
  await storage.saveMacroName(selected, "slot-1", "");
  assert.deepEqual(await storage.macroNames(selected), {});
  assert.deepEqual([...stores], ["backups", "macroNames", "gallery"]);
  assert.equal(indexes.get("kind"), "kind");
  database.onversionchange();
  assert.equal(closed, true);
});

test("a blocked upgrade reports recovery, then accepts backup and name retries after opening", async () => {
  const backups = [], names = new Map(), transactions = [];
  const database = {
    close() {},
    transaction(name, mode, options) {
      transactions.push({ name, mode, options });
      const transaction = {
        objectStore() {
          return name === "backups" ? {
            add(record) { backups.push(record); },
            getAll() { return { result: backups }; },
          } : {
            put(record) { names.set(record.id, record); },
            getAll() { return { result: [...names.values()] }; },
          };
        },
      };
      queueMicrotask(() => transaction.oncomplete());
      return transaction;
    },
  };
  const request = { result: database };
  let opens = 0;
  const storage = new BackupStore({ open() { opens++; return request; } });
  const device = { vendorId: 0x3151, productId: 0x4015, productName: "Nia87" };

  request.onblocked();
  await assert.rejects(storage.save({ feature: "lighting" }, device), /Close other Byakko tabs/);
  await assert.rejects(storage.saveMacroName(device, "slot-1", "Launch editor"), /Close other Byakko tabs/);
  assert.equal(transactions.length, 0, "no storage transaction starts while opening is blocked");

  request.onsuccess();
  await storage.save({ feature: "lighting" }, device);
  await storage.saveMacroName(device, "slot-1", "Launch editor");
  assert.equal((await storage.all())[0].record.feature, "lighting");
  assert.deepEqual(await storage.macroNames(device), { "slot-1": "Launch editor" });
  assert.equal(opens, 1, "recovery reuses the original IndexedDB open request");
  assert.deepEqual(transactions.slice(0, 2), [
    { name: "backups", mode: "readwrite", options: { durability: "strict" } },
    { name: "macroNames", mode: "readwrite", options: { durability: "strict" } },
  ]);
});

test("a blocked upgrade that ends in an open error stays unavailable", async () => {
  const request = {};
  let transactions = 0;
  request.result = { transaction() { transactions++; } };
  const storage = new BackupStore({ open() { return request; } });
  const device = { vendorId: 0x3151, productId: 0x4015 };

  request.onblocked();
  await assert.rejects(storage.save({}, device), /Close other Byakko tabs/);
  const openError = new Error("Storage upgrade failed");
  request.error = openError;
  request.onerror();
  await assert.rejects(storage.save({}, device), error => error === openError);
  assert.equal(transactions, 0);
});
