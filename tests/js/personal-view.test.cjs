const fs = require("node:fs"),
  path = require("node:path"),
  vm = require("node:vm");
const assert = require("node:assert/strict"),
  test = require("node:test");
const script = fs.readFileSync(
  path.join(__dirname, "../../src/desktop/personal/view.js"),
  "utf8",
);
function fixture(initialThread, withAttachment = false, origin = "https://teams.live.com", painted = true) {
  let id = "48:notes";
  let thread = initialThread,
    mounted = !!initialThread,
    observer, observedAttributes, timeout, duplicate = false;
  class Element {
    checkVisibility() {
      return true;
    }
    getClientRects() {
      return [{}];
    }
    closest() {
      return null;
    }
    contains(item) {
      return this === item;
    }
    getAttribute() {
      return null;
    }
    querySelector() {
      return null;
    }
    matches() {
      return false;
    }
    querySelectorAll() {
      return [];
    }
  }
  const root = new Element(),
    pane = new Element(),
    editor = new Element(),
    control = new Element(),
    row = new Element(),
    msg = new Element();
  root.querySelectorAll = (selector) => {
    if (selector === '[role="treeitem"]') return duplicate ? [row, row] : [row];
    if (selector.includes("contenteditable") && selector.includes("textbox"))
      return mounted ? [editor] : [];
    if (selector === "button[data-track-thread-id]")
      return mounted ? [control] : [];
    if (selector.includes("message-body-")) return painted ? [msg] : [];
    return [];
  };
  pane.contains = (el) => [control, editor, msg, pane].includes(el);
  editor.parentElement = pane;
  pane.parentElement = root;
  pane.querySelectorAll = (selector) =>
    selector.includes("message-body-") && painted ? [msg] : [];
  row.innerText = "Synthetic self";
  row.getAttribute = (k) => (k === "data-fui-tree-item-value" ? id : null);
  control.getAttribute = (k) => (k === "data-track-thread-id" ? thread : null);
  const footer = new Element(),
    send = new Element(),
    attachment = new Element();
  attachment.getAttribute = (k) =>
    k === "data-tid" ? "attachment-preview" : null;
  editor.innerText = "";
  editor.closest = (selector) =>
    selector.includes("chat-pane-compose-message-footer") ? footer : null;
  footer.querySelectorAll = (selector) =>
    selector.includes("sendMessageCommands-send")
      ? [send]
      : withAttachment && selector.includes("[data-tid]")
        ? [attachment]
        : [];
  msg.id = "message-body-100";
  msg.innerText = "Synthetic note";
  let clicks = 0;
  row.click = () => {
    clicks++;
    thread = id;
  };
  const document = {
    querySelectorAll: (s) => root.querySelectorAll(s),
    body: root,
    documentElement: root,
    getElementById: () => null,
  };
  const window = {};
  window.top = window;
  const view = vm.runInNewContext("(" + script + ")", {
    HTMLElement: Element,
    window,
    document,
    location: { origin },
    setTimeout(callback, delay) {
      timeout = callback;
      return setTimeout(callback, delay);
    },
    clearTimeout,
    MutationObserver: class {
      constructor(fn) {
        observer = fn;
      }
      observe(_node, options) { observedAttributes = options.attributeFilter; }
      disconnect() {
        observer = undefined;
      }
    },
  });
  return {
    view,
    clicks: () => clicks,
    paintRow(value) {
      id = value;
      if (observedAttributes?.includes("data-fui-tree-item-value")) observer?.();
    },
    paintDuplicateRows(value) { id = value; duplicate = true; observer?.(); },
    expire() { timeout(); },
    paintHeader(value) {
      mounted = true;
      thread = value;
      observer?.();
    },
    restoreMessage() { painted = true; observer?.(); },
    replaceMessage() {
      msg.id = "message-body-200";
      observer?.();
    },
  };
}
test("opening restored history waits for the identity of its still-mounting pane", async () => {
  const f = fixture(null);
  const opened = f.view({ op: "open", chat: "48:notes" });
  assert.equal(f.clicks(), 0);
  f.paintHeader("48:notes");
  f.paintHeader("48:notes");
  assert.equal((await opened).opened, true);
  assert.equal(f.clicks(), 1);
});
test("a new pane header cannot expose the previous conversation's history", async () => {
  const f = fixture("19:fixture@thread.v2");
  let settled = false;
  const opened = f.view({ op: "open", chat: "48:notes" }).then((v) => {
    settled = true;
    return v;
  });
  await Promise.resolve();
  assert.equal(settled, false);
  f.replaceMessage();
  assert.equal((await opened).opened, true);
  assert.equal(
    (await f.view({ op: "history", chat: "48:notes" })).items[0].id,
    "200",
  );
});

test("a staged attachment outside the text editor blocks a plain-text send", async () => {
  const f = fixture("48:notes", true);
  assert.equal(
    (await f.view({ op: "send", chat: "48:notes", body: "Just text" })).error,
    "draft_exists",
  );
});

test("the selected account type restricts reads to its Teams sites", async () => {
  for (const origin of ["https://teams.microsoft.com", "https://teams.cloud.microsoft"]) {
    const f = fixture("48:notes", false, origin);
    assert.equal((await f.view({op: "chats", workSchool: true})).items.length, 1);
    assert.equal((await f.view({op: "chats"})).error, "sign_in");
  }
  for (const origin of ["https://teams.live.com", "https://teams.microsoft.com.example.org"]) {
    assert.equal((await fixture("48:notes", false, origin).view({op: "chats", workSchool: true})).error, "sign_in");
  }
});

test("a blank restoring pane cannot supply another chat's history to a cold read", async () => {
  const f = fixture(null, false, "https://teams.microsoft.com", false);
  let resolved = false;
  const opening = f.view({op:"open",chat:"48:notes",workSchool:true}).then(v => {resolved=true;return v});
  assert.equal(f.clicks(),0);
  f.restoreMessage();
  assert.equal(f.clicks(),0);
  f.paintHeader("19:previous@thread.v2");
  f.paintHeader("48:notes");
  await Promise.resolve();
  assert.equal(resolved,false);
  f.replaceMessage();
  assert.equal((await opening).opened,true);
});

test("opening a chat waits for its row when the sidebar paints in stages", async () => {
  const f = fixture("19:previous@thread.v2");
  f.paintRow("19:previous@thread.v2");
  const opening = f.view({ op: "open", chat: "48:notes" });
  assert.equal(f.clicks(), 0);
  f.paintRow("48:notes");
  assert.equal(f.clicks(), 1);
  f.replaceMessage();
  assert.equal((await opening).opened, true);
});

test("a missing or ambiguous chat never opens the first available row", async () => {
  for (const ambiguous of [false, true]) {
    const f = fixture("19:previous@thread.v2");
    f.paintRow("19:previous@thread.v2");
    const opening = f.view({ op: "open", chat: "48:notes" });
    if (ambiguous) f.paintDuplicateRows("48:notes");
    else f.expire();
    assert.equal((await opening).error, "chat_unavailable");
    assert.equal(f.clicks(), 0);
  }
});

test("a selected row may remount while its conversation is opening", async () => {
  const f = fixture("19:previous@thread.v2");
  const opening = f.view({ op: "open", chat: "48:notes" });
  assert.equal(f.clicks(), 1);
  f.paintRow("19:other@thread.v2");
  f.paintRow("48:notes");
  f.replaceMessage();
  assert.equal((await opening).opened, true);
  assert.equal(f.clicks(), 1);
});
