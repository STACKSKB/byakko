// SPDX-License-Identifier: GPL-3.0-or-later
// Test-only Nia87 transport. Never imported by the production bootstrap.
export class TestDevice extends EventTarget {
  vendorId = 0x3151;
  productId = 0x4015;
  productName = "Simulated Nia87";
  opened = false;
  collections = [{ usagePage: 0xffff, usage: 2, children: [], featureReports: [
    { reportId: 0, items: [{ reportSize: 8, reportCount: 64 }] },
  ] }];
  calls = [];
  base = new Uint8Array(512);
  fn = new Uint8Array(512);
  lighting = new Uint8Array(64);
  pictures = Array.from({ length: 3 }, (_, layer) =>
    Uint8Array.from({ length: 384 }, (_, byte) => (20 + 31 * layer + byte) % 256));
  macros = Array.from({ length: 50 }, () => new Uint8Array(256));
  settings = [0x91, 0x97, 0x92, 0x86].map(opcode => {
    const reply = new Uint8Array(64);
    reply[0] = opcode;
    return reply;
  });
  request = null;
  beforeSend = null;
  beforeReceive = null;
  constructor() {
    super();
    this.lighting.set([0x87, 1, 4, 4, 7, 12, 34, 56]);
    this.lighting[63] = 0xa5;
    this.base.set([0, 0, 4, 0], 9 * 4);
    this.base.set([0, 0, 5, 0], 40 * 4);
    this.fn.set([0, 0, 41, 0], 0); // Protected Fn+Esc capture remains lossless.
    this.settings[0][2] = 4;
    this.settings[1][1] = 1;
    for (const [index, seconds] of [120, 180, 600, 900].entries()) {
      this.settings[2][1 + index * 2] = seconds & 0xff;
      this.settings[2][2 + index * 2] = seconds >> 8;
    }
    this.settings[3][7] = 0x79;
    this.settings[3][50] = 0xa5;
  }
  async open() { this.calls.push({ kind: "open" }); this.opened = true; }
  async close() { this.calls.push({ kind: "close" }); this.opened = false; }
  async sendFeatureReport(id, data) {
    if (id !== 0 || data.length !== 64 || !this.opened) throw new Error("Unexpected test report shape/open state");
    const report = Uint8Array.from(data);
    this.calls.push({ kind: "send", report: [...report] });
    await this.beforeSend?.(report);
    if (report[0] >= 0x80) { this.request = report; return; }
    if (report[0] === 0x02) {
      if (report[7] !== 0xfd || report.some((v, i) => i !== 0 && i !== 7 && v)) throw new Error("Invalid reset report");
      // Sentinel change distinguishes refreshed bindings from the cached test map.
      this.fn.set([3, 0, 112, 0], 12 * 4);
    } else if (report[0] === 0x13 || report[0] === 0x15) {
      (report[0] === 0x13 ? this.base : this.fn).set(report.slice(8, 12), report[2] * 4);
    } else if (report[0] === 0x07) {
      this.lighting.set(report.slice(1, 8), 1);
    } else if (report[0] === 0x0d || report[0] === 0x0e) {
      // Host frames affect current output without replacing onboard settings.
    } else if (report[0] === 0x16) {
      this.macros[report[1]].set(report.slice(8, 8 + report[3]), report[2] * 56);
    } else if (report[0] === 0x0c) {
      const picture = this.pictures[this.lighting[4] >> 4];
      const offset = report[4] * 56;
      picture.set(report.slice(8, 8 + Math.min(56, 384 - offset)), offset);
    } else if (report[0] === 0x11) {
      this.settings[0][2] = report[2];
    } else if (report[0] === 0x17) {
      this.settings[1][1] = report[1];
    } else if (report[0] === 0x12) {
      this.settings[2].set(report.slice(8, 16), 1);
    } else if (report[0] === 0x06) {
      const replyChecksum = this.settings[3][7];
      this.settings[3].set(report);
      this.settings[3][0] = 0x86;
      this.settings[3][7] = replyChecksum;
    } else throw new Error(`Unexpected setter ${report[0]}`);
  }
  async receiveFeatureReport(id) {
    if (id !== 0 || !this.opened || !this.request) throw new Error("Unexpected test receive");
    const request = this.request;
    this.calls.push({ kind: "receive", opcode: request[0], slot: request[1], page: request[2] });
    await this.beforeReceive?.(request);
    let response;
    switch (request[0]) {
      case 0x80: response = new Uint8Array(64); response.set([0x80, 0, 1]); break;
      case 0x85: response = new Uint8Array(64); response[0] = 0x85; break;
      case 0x87: response = this.lighting.slice(); break;
      case 0x89: response = this.base.slice(request[2] * 64, (request[2] + 1) * 64); break;
      case 0x90: response = this.fn.slice(request[2] * 64, (request[2] + 1) * 64); break;
      case 0x8b: response = this.macros[request[1]].slice(request[2] * 64, (request[2] + 1) * 64); break;
      case 0x8c: response = this.pictures[this.lighting[4] >> 4].slice(request[2] * 64, (request[2] + 1) * 64); break;
      case 0x91: response = this.settings[0].slice(); break;
      case 0x97: response = this.settings[1].slice(); break;
      case 0x92: response = this.settings[2].slice(); break;
      case 0x86: response = this.settings[3].slice(); break;
      default: throw new Error(`Unexpected read ${request[0]}`);
    }
    // Deliberately use an offset DataView like native browser buffers may.
    const framed = new Uint8Array(70);
    framed.set(response, 3);
    return new DataView(framed.buffer, 3, 64);
  }
}

export class ReceiverDevice extends TestDevice {
  productId = 0x4011;
  productName = "Simulated Nia87 receiver";
  keyboard = new TestDevice();
  selected = false;
  pending = false;
  online = true;
  ready = true;
  boardId = 0x095f;
  statusFlag = null;
  showReply = true;
  replyReadyOnPoll = 1;
  replyPolls = 0;
  reply = null;
  constructor() {
    super();
    this.keyboard.opened = true;
  }
  async sendFeatureReport(id, data) {
    if (id !== 0 || data.length !== 64 || !this.opened) throw Error("Unexpected receiver report");
    const report = Uint8Array.from(data);
    this.calls.push({ kind: "send", report: [...report] });
    switch (report[0]) {
      case 0xf7: {
        const status = new Uint8Array(64);
        if (this.pending) this.replyPolls++;
        status[0] = Number(this.pending && this.showReply && this.replyPolls >= this.replyReadyOnPoll);
        status[3] = Number(!this.online);
        status[5] = Number(this.ready);
        status[7] = 0x7f; // Opaque retained bytes are not status flags.
        if (this.statusFlag !== null) status[5] = this.statusFlag;
        this.reply = status;
        return;
      }
      case 0xf6:
        if (report[1] !== 10) throw Error("Unexpected receiver target");
        this.selected = true;
        return;
      case 0xfc:
        if (!this.pending) throw Error("No relayed reply to release");
        this.reply = this.keyboardReply;
        this.pending = false;
        return;
      default:
        if (!this.selected) throw Error("Keyboard report sent without receiver target selection");
        this.selected = false;
        if (report[0] === 0xfe) {
          // The next-frame length is a setter despite its high opcode.
          await this.keyboard.beforeSend?.(report);
        } else if (report[0] === 0x8f) {
          this.keyboardReply = new Uint8Array(64);
          this.keyboardReply.set([0x8f, this.boardId & 0xff, this.boardId >> 8]);
          this.pending = true;
          this.replyPolls = 0;
        } else {
          await this.keyboard.sendFeatureReport(0, report);
          if (report[0] >= 0x80) {
            const view = await this.keyboard.receiveFeatureReport(0);
            this.keyboardReply = new Uint8Array(view.buffer, view.byteOffset, view.byteLength).slice();
            this.pending = true;
            this.replyPolls = 0;
          }
        }
    }
  }
  async receiveFeatureReport(id) {
    if (id !== 0 || !this.opened || !this.reply) throw Error("Unexpected receiver GET");
    this.calls.push({ kind: "receive" });
    const result = this.reply;
    this.reply = null;
    return new DataView(result.buffer.slice(0));
  }
}

export class TestStore {
  records = [];
  beforeSave = null;
  #gallery = new Map();
  #nextGalleryId = 1;
  constructor(log = []) { this.log = log; }
  async save(record, device) {
    await this.beforeSave?.(record);
    this.log.push({ kind: "backup", feature: record.feature });
    this.records.push(structuredClone({ record, vendorId: device.vendorId, productId: device.productId }));
  }
  async all() { return structuredClone(this.records); }
  async galleryEntries(kind) {
    return structuredClone([...this.#gallery.values()].filter(entry => entry.kind === kind));
  }
  async addGalleryEntry(kind, name, value) {
    const entry = {id: this.#nextGalleryId++, kind, name, value};
    this.#gallery.set(entry.id, structuredClone(entry));
    return entry;
  }
  async renameGalleryEntry(id, name) {
    const entry = this.#gallery.get(id);
    if (!entry) return;
    entry.name = name;
    return structuredClone(entry);
  }
  async deleteGalleryEntry(id) { this.#gallery.delete(id); }
}
