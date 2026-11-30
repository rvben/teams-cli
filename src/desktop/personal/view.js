async function personalView(request) {
  let clicked = false;
  let submitted = false;
  let draftInserted = false;
  let originalEditor;
  let previousIds = new Set();
  function inspect() {
    const trustedOrigin = request.workSchool === true
      ? ["https://teams.microsoft.com", "https://teams.cloud.microsoft"].includes(location.origin)
      : location.origin === "https://teams.live.com";
    if (window !== window.top || !trustedOrigin) {
      return { error: "sign_in" };
    }
    const visible = (element) =>
      element instanceof HTMLElement &&
      element.checkVisibility() &&
      !element.closest('[hidden],[aria-hidden="true"]') &&
      element.getClientRects().length > 0;
    const shown = (root, selector) =>
      Array.from(root.querySelectorAll(selector)).filter(visible);
    const chatId = (text) =>
      text?.match(/(?:19:[a-zA-Z0-9_:.-]+@[a-zA-Z0-9.]+|48:notes)$/)?.[0];
    const rows = shown(document, '[role="treeitem"]').flatMap((row) => {
      const labels = (row.getAttribute("aria-labelledby") || "")
        .split(/\s+/)
        .map((id) => document.getElementById(id))
        .filter((el) => visible(el) && row.contains(el));
      const label = labels.find((el) => chatId(el.id));
      const id =
        chatId(row.getAttribute("data-fui-tree-item-value")) ||
        chatId(label?.id);
      if (!id || (label && chatId(label.id) !== id)) return [];
      const title =
        label?.innerText.trim() ||
        row.innerText
          .split("\n")
          .find((s) => s.trim())
          ?.trim();
      return title ? [{ id, row, title }] : [];
    });
    if (!rows.length) return { error: "chat_list_unavailable" };
    if (request.op === "chats") {
      return {
        items: rows.map(({ id, title }) => ({ id, topic: title })),
        source: "rendered_ui",
        partial: true,
      };
    }
    const matching = rows.filter((row) => row.id === request.chat);
    if (!matching.length && request.op === "open" && !clicked)
      return { error: "chat_row_pending" };
    if (matching.length !== 1) return { error: "chat_unavailable" };
    const controls = shown(document, "button[data-track-thread-id]").filter(
      (el) =>
        !el.closest(
          '[role="treeitem"],[aria-label="Message List"],[id^="message-body-"]',
        ),
    );
    const composer = shown(
      document,
      '[data-tid="chat-pane-compose-message-footer"] [data-tid="ckeditor"][contenteditable="true"][role="textbox"]',
    );
    const bound =
      composer.length === 1 &&
      controls.length > 0 &&
      controls.every(
        (el) => el.getAttribute("data-track-thread-id") === request.chat,
      );
    const messagesIn = (root) =>
      shown(root, '[id^="message-body-"]').filter(
        (el) =>
          /^message-body-\d+$/.test(el.id) &&
          !el.closest('[role="treeitem"],[contenteditable=true]'),
      );
    let pane;
    if (bound) {
      for (
        let el = composer[0].parentElement;
        el && el !== document.body;
        el = el.parentElement
      ) {
        if (rows.some(({ row }) => el.contains(row))) break;
        if (
          controls.every((control) => el.contains(control)) &&
          messagesIn(el).length
        ) {
          pane = el;
          break;
        }
      }
    }
    if (request.op === "open" && !clicked) {
      // During startup Teams can paint saved history before its header and composer.
      // Wait for the previous pane to identify itself before snapshotting a transition.
      const previous = messagesIn(document);
      const threads = new Set(controls.map((el) => el.getAttribute("data-track-thread-id")));
      if (!previous.length || threads.size !== 1 || composer.length !== 1)
        return { error: "chat_not_selected" };
      if (!bound) {
        previousIds = new Set(previous.map((el) => el.id));
      }
      clicked = true;
      matching[0].row.click();
      return { error: "chat_not_selected" };
    }
    if (!bound) return { error: "chat_not_selected" };
    if (request.op === "open") {
      const stillPrevious = messagesIn(document).some((el) =>
        previousIds.has(el.id),
      );
      return !pane || stillPrevious ? { error: "chat_not_selected" } : { opened: true };
    }
    if (request.op === "send") {
      if (submitted) {
        if (!pane) return { error: "unconfirmed" };
        const matches = messagesIn(pane).filter(
          (el) =>
            !previousIds.has(el.id) &&
            el.innerText.trim() === request.body.trim(),
        );
        if (matches.length !== 1) return { error: "unconfirmed" };
        // Only an explicit delivery status in the same individual message can acknowledge the send.
        const entry = matches[0].closest(
          '[role="listitem"],[data-tid="chat-pane-message"]',
        );
        if (!entry || messagesIn(entry).length !== 1)
          return { error: "unconfirmed" };
        const delivered = shown(entry, "[aria-label]").some(
          (el) =>
            !matches[0].contains(el) &&
            /^(sent|delivered)$/i.test(el.getAttribute("aria-label") || ""),
        );
        return delivered
          ? {
              id: matches[0].id.slice("message-body-".length),
              chatId: request.chat,
              delivery_state: "submitted",
            }
          : { error: "unconfirmed" };
      }
      if (!pane) return { error: "send_unavailable" };
      const editor = composer[0];
      const footer = editor.closest(
        '[data-tid="chat-pane-compose-message-footer"]',
      );
      const buttons = shown(
        footer,
        'button[data-tid="sendMessageCommands-send"]',
      );
      if (buttons.length !== 1) return { error: "send_unavailable" };
      const normalize = (text) => text.replace(/\r\n/g, "\n");
      const desired = normalize(request.body);
      const hasAttachments =
        !!editor.querySelector("img,[contenteditable=false]") ||
        shown(
          footer,
          'img,video,audio,canvas,blockquote,a[href],[role="listitem"],[data-tid]',
        ).some((el) => {
          if (editor.contains(el) || el === editor || el.contains(editor))
            return false;
          const marker = el.getAttribute("data-tid") || "";
          if (
            /(?:attachment|upload|file-preview|file-card|quote|reply-to|forwarded)/i.test(
              marker,
            )
          )
            return !el.matches('button[data-tid="attach-files-button"]');
          return (
            el.matches(
              'img,video,audio,canvas,blockquote,a[href],[role="listitem"]',
            ) && !el.closest("button")
          );
        }) ||
        shown(footer, 'button,[role="button"]').some((el) =>
          /^(?:remove|discard) (?:file|attachment|quote|reply)/i.test(
            el.getAttribute("aria-label") || el.title || "",
          ),
        );
      const plainDraft = () => {
        if (normalize(editor.innerText) === desired) return true;
        const blocks = [...editor.children];
        return (
          blocks.length > 0 &&
          [...editor.childNodes].every(
            (n) => n.nodeType === 1 && n.tagName === "P",
          ) &&
          blocks.map((p) => normalize(p.innerText)).join("\n") === desired
        );
      };
      if (!draftInserted) {
        if (hasAttachments || (editor.innerText.trim() && !plainDraft()))
          return { error: "draft_exists" };
        previousIds = new Set(messagesIn(pane).map((el) => el.id));
        originalEditor = editor;
        editor.focus();
        if (document.activeElement !== editor)
          return { error: "send_unavailable" };
        if (!plainDraft()) {
          if (!document.execCommand("insertText", false, request.body))
            return { error: "send_unavailable" };
          if (!plainDraft() || document.activeElement !== editor) {
            if (document.activeElement === editor) document.execCommand("undo");
            return {
              error: editor.innerText.trim() ? "draft_review" : "draft_changed",
            };
          }
        }
        draftInserted = true;
        return { error: "draft_pending" };
      }
      if (editor !== originalEditor || hasAttachments || !plainDraft())
        return { error: "draft_changed" };
      if (
        buttons[0].disabled ||
        buttons[0].getAttribute("aria-disabled") === "true"
      )
        return { error: "draft_pending" };
      submitted = true;
      buttons[0].click();
      return { error: "unconfirmed" };
    }
    if (request.op === "history") {
      if (!pane) return { error: "history_unavailable" };
      const items = messagesIn(pane).flatMap((el) => {
        const id = el.id.match(/^message-body-(\d+)$/)?.[1];
        const text = el.innerText.trim();
        return id
          ? [{ id, body: text ? { contentType: "text", content: text } : null }]
          : [];
      });
      if (!items.length) return { error: "history_unavailable" };
      return { items, source: "rendered_ui", partial: true };
    }
    return { error: "unsupported" };
  }
  let result = inspect();
  if (request.op === "send" && result.error === "draft_pending")
    result = inspect();
  if (
    request.op === "send" &&
    !submitted &&
    !(draftInserted && result.error === "draft_pending")
  ) {
    return result.error === "draft_pending"
      ? { error: "send_unavailable" }
      : result;
  }
  if (
    !["chats", "open", "send"].includes(request.op) ||
    ![
      "chat_not_selected",
      "chat_list_unavailable",
      "chat_row_pending",
      "draft_pending",
      "unconfirmed",
    ].includes(result.error)
  )
    return result;
  return new Promise((resolve) => {
    const finish = (value) => {
      observer.disconnect();
      clearTimeout(timer);
      resolve(submitted && value.error ? { error: "unconfirmed" } : value);
    };
    const observer = new MutationObserver(() => {
      result = inspect();
      if (
        !result.error ||
        (request.op === "open" && !clicked && result.error === "chat_unavailable") ||
        (request.op === "send" && !submitted && result.error !== "draft_pending")
      )
        finish(result);
    });
    const timer = setTimeout(() => {
      const error = result.error === "chat_row_pending" ? "chat_unavailable" : "view_timeout";
      finish({ error });
    }, 10000);
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: [
        "aria-labelledby",
        "data-fui-tree-item-value",
        "id",
        "data-track-thread-id",
        "class",
        "aria-disabled",
        "disabled",
        "aria-label",
      ],
    });
    const current = inspect();
    if (
      !current.error ||
      (request.op === "send" && !submitted && current.error !== "draft_pending")
    )
      finish(current);
  });
}
