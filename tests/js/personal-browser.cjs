#!/usr/bin/env node
const assert = require("node:assert/strict");
const fs = require("node:fs");
if (process.argv.includes("--version")) {
  console.log("Chromium 150.0.0.0");
  return;
}
if (process.argv.includes("--new-window")) {
  assert(!process.argv.some((arg) => arg.startsWith("--remote-debugging")));
  assert(process.argv.includes("https://teams.microsoft.com/v2/"));
  process.once("SIGTERM", () => {
    fs.writeFileSync(process.env.TEST_LOGIN_MARKER + ".closed", "closed");
    process.exit(0);
  });
  fs.writeFileSync(process.env.TEST_LOGIN_MARKER, "visible");
  setInterval(() => {}, 60_000);
  return;
}
assert(process.argv.includes("--remote-debugging-pipe"));
assert(!process.argv.some((arg) => arg.startsWith("--remote-debugging-port")));
const input = fs.createReadStream(null, { fd: 3 });
let buffer = "";
let loaded = false;
function lifecycle(loaderId) {
  fs.writeSync(4, JSON.stringify({method:"Page.lifecycleEvent",sessionId:"owned",params:{name:"DOMContentLoaded",frameId:"top",loaderId}}) + "\0");
}
input.on("data", (chunk) => {
  buffer += chunk.toString("utf8");
  let end;
  while ((end = buffer.indexOf("\0")) >= 0) {
    const request = JSON.parse(buffer.slice(0, end));
    buffer = buffer.slice(end + 1);
    let result;
    switch (request.method) {
      case "Target.createTarget":
        assert.equal(request.params.url, "about:blank");
        result = { targetId: "fixture" };
        break;
      case "Target.attachToTarget":
        assert.equal(request.params.targetId, "fixture");
        result = { sessionId: "owned" };
        break;
      case "Page.enable":
      case "Page.setLifecycleEventsEnabled":
        result = {};
        break;
      case "Page.navigate":
        assert.equal(request.sessionId, "owned");
        assert.equal(request.params.url, process.env.TEST_WORK_SESSION ? "https://teams.microsoft.com/v2/" : "https://teams.live.com/v2/");
        result = {frameId:"top",loaderId:"new"};
        lifecycle("previous");
        setTimeout(() => { loaded = true; lifecycle("new"); }, 120);
        break;
      case "Runtime.evaluate": {
        assert.equal(request.sessionId, "owned");
        if (process.env.TEST_COLD_NAVIGATION && !loaded) {
          result = { result: {value:{error:"sign_in"}} };
          break;
        }
        const text = request.params.expression;
        const action = JSON.parse(text.slice(text.lastIndexOf(")(") + 2, -1));
        assert.equal(action.workSchool, !!process.env.TEST_WORK_SESSION);
        if (action.op === "send" && process.env.TEST_VIEW_EXCEPTION) {
          result = {exceptionDetails: {text: "Synthetic navigation"}, result: {type:"object"}};
          break;
        }
        const reply = {
          chats: { items: [{ id: "48:notes", topic: "Synthetic self-chat" }] },
          open: { opened: true },
          send: { id: "112", chatId: process.env.TEST_OTHER_CHAT ? "19:other@thread.v2" : action.chat, delivery_state: "submitted" },
          history: {
            items: [
              {
                id: "111",
                body: {
                  contentType: "text",
                  content: "Synthetic personal history",
                },
              },
            ],
          },
        }[action.op];
        assert(reply, "Unexpected operation reached the browser");
        result = { result: { value: reply } };
        break;
      }
      case "Browser.close":
        process.exit(0);
      default:
        throw Error("Unexpected browser command");
    }
    fs.writeSync(4, JSON.stringify({ id: request.id, result }) + "\0");
  }
});
