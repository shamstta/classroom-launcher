"use strict";

(() => {
  const byId = id => document.getElementById(id);
  let state;
  let tab = "home";
  let filter = "all";
  let selected = "";
  let toastTimer;

  function send(type, value) {
    window.ipc?.postMessage(JSON.stringify(value === undefined ? { type } : { type, value }));
  }
  function element(tag, text, className) {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    if (className) node.className = className;
    return node;
  }
  function icon(app) {
    if (!app.icon) {
      const item = element("span", "▤", "icon empty-icon");
      item.setAttribute("aria-hidden", "true");
      return item;
    }
    const item = element("img", undefined, "icon");
    item.alt = "";
    item.src = "/icons/" + encodeURIComponent(app.icon) + ".png";
    return item;
  }
  /* Markdown for AI answers. Builds DOM nodes from text only (never innerHTML),
     so model output cannot inject markup. Covers what chat answers use:
     headings, paragraphs, bullet/numbered lists, quotes, fenced code, inline
     code, bold, italic and links (shown as text; the app opens no pages). */
  function inline(parent, text) {
    const pattern = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*|(?<![\w])__[^_\n]+__(?![\w]))|(\*[^*\s][^*\n]*\*|(?<![\w])_[^_\s][^_\n]*_(?![\w]))|(\[[^\]\n]+\]\([^)\s]+\))/g;
    let last = 0;
    for (const match of text.matchAll(pattern)) {
      if (match.index > last) parent.append(text.slice(last, match.index));
      const token = match[0];
      if (match[1]) parent.append(element("code", token.slice(1, -1)));
      else if (match[2]) { const node = element("strong"); inline(node, token.slice(2, -2)); parent.append(node); }
      else if (match[3]) { const node = element("em"); inline(node, token.slice(1, -1)); parent.append(node); }
      else {
        const [, label, url] = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(token);
        const node = element("span", label, "md-link");
        node.title = url;
        parent.append(node, element("span", " (" + url + ")", "md-url"));
      }
      last = match.index + token.length;
    }
    if (last < text.length) parent.append(text.slice(last));
  }
  const copyValues = new WeakMap();
  function copyButton(label, text, className, title) {
    const button = element("button", label, className);
    button.type = "button";
    button.title = title;
    button.setAttribute("aria-live", "polite");
    copyValues.set(button, { label, text, timer: null });
    return button;
  }
  function openingFence(line) {
    return /^[ \t]*(`{3,}|~{3,})[ \t]*([\w+#.-]*)[ \t]*$/.exec(line);
  }
  function closesFence(line, marker) {
    const closing = line.trim();
    return closing.length >= marker.length && [...closing].every(char => char === marker[0]);
  }
  function markdown(text, copyable = false) {
    const root = element("div", undefined, "md");
    const lines = String(text).split(/(\r\n|[\r\n])/);
    let paragraph = [];
    let list = null;
    const flush = () => {
      if (paragraph.length) {
        const p = element("p");
        paragraph.forEach((line, index) => { if (index) p.append(element("br")); inline(p, line); });
        root.append(p);
        paragraph = [];
      }
    };
    const endList = () => { list = null; };
    for (let i = 0; i < lines.length; i += 2) {
      const line = lines[i];
      const fence = openingFence(line);
      if (fence) {
        flush(); endList();
        const code = [];
        while ((i += 2) < lines.length && !closesFence(lines[i], fence[1])) {
          code.push(lines[i], lines[i + 1] || "");
        }
        const source = code.join("");
        const block = element("div", undefined, "md-code-block");
        const header = element("div", undefined, "md-code-header");
        header.append(element("span", fence[2] || "Code"));
        if (copyable && i < lines.length) header.append(copyButton("Copy code", source, "code-copy", "Copy this code block"));
        const pre = element("pre", undefined, "md-code");
        pre.append(element("code", source));
        block.append(header, pre);
        root.append(block);
        continue;
      }
      if (!line.trim()) { flush(); endList(); continue; }
      const heading = /^(#{1,4})\s+(.*)$/.exec(line);
      if (heading) {
        flush(); endList();
        const node = element("h" + Math.min(6, heading[1].length + 2), undefined, "md-h");
        inline(node, heading[2]);
        root.append(node);
        continue;
      }
      const item = /^(\s*)([-*+•]|\d{1,3}[.)])\s+(.*)$/.exec(line);
      if (item) {
        flush();
        const ordered = /\d/.test(item[2]);
        const nested = item[1].length >= 2;
        let target = list;
        if (!target || target.ordered !== ordered && !nested) {
          const node = element(ordered ? "ol" : "ul");
          if (ordered) node.start = parseInt(item[2], 10) || 1;
          root.append(node);
          target = list = { node, ordered, last: null, sub: null };
        }
        if (nested && list.last) {
          if (!list.sub || list.subOwner !== list.last) {
            list.sub = element(ordered ? "ol" : "ul");
            list.subOwner = list.last;
            list.last.append(list.sub);
          }
          const li = element("li");
          inline(li, item[3]);
          list.sub.append(li);
        } else {
          const li = element("li");
          inline(li, item[3]);
          target.node.append(li);
          list.last = li;
          list.sub = null;
        }
        continue;
      }
      if (/^\s*>\s?/.test(line)) {
        flush(); endList();
        const quote = element("blockquote");
        inline(quote, line.replace(/^\s*>\s?/, ""));
        root.append(quote);
        continue;
      }
      if (/^\s*([-*_])\s*\1\s*\1[\s\1]*$/.test(line)) { flush(); endList(); root.append(element("hr")); continue; }
      if (list && /^\s{2,}\S/.test(line) && list.last) { list.last.append(" "); inline(list.last, line.trim()); continue; }
      endList();
      paragraph.push(line);
    }
    flush();
    return root;
  }
  function bubble(text, mine, copyable) {
    const node = element("div", undefined, "bubble " + (mine ? "me" : "ai"));
    if (mine) {
      // Attached files travel with the question; show their names, not their contents.
      const [question, ...files] = text.split("\n\n[Attached file: ");
      node.textContent = question;
      for (const file of files) node.append(element("span", "📄 " + file.split("]")[0], "file-chip sent"));
    } else node.append(markdown(text, copyable));
    if (!mine && copyable) node.append(copyButton("Copy", text, "bubble-tool", "Copy this answer"));
    return node;
  }
  function copyText(button) {
    const value = copyValues.get(button);
    const done = ok => {
      clearTimeout(value.timer);
      button.textContent = ok ? "Copied ✓" : "Copy failed";
      value.timer = setTimeout(() => { button.textContent = value.label; }, 1600);
    };
    const fallback = () => {
      // Set the clipboard payload directly. A textarea value normalizes CRLF.
      let copied = false;
      const onCopy = event => {
        if (!event.clipboardData) return;
        event.clipboardData.setData("text/plain", value.text);
        event.preventDefault();
        copied = true;
      };
      document.addEventListener("copy", onCopy, { capture: true, once: true });
      try { done(document.execCommand("copy") && copied); } catch { done(false); }
      finally { document.removeEventListener("copy", onCopy, true); }
    };
    try {
      if (navigator.clipboard?.writeText) {
        navigator.clipboard.writeText(value.text).then(() => done(true), fallback);
        return;
      }
    } catch { /* The legacy clipboard path may still be available. */ }
    fallback();
  }

  /* Wallpapers drawn by ci/make-backgrounds.py. Each style offers its own set; any saved choice still works. */
  const STYLE_NAMES = { adult: "Classic", kids: "Playful" };
  const WALLPAPERS = {
    adult: [["none", "Plain"], ["aurora", "Aurora"], ["waves", "Waves"], ["mountains", "Mountains"], ["dhaka", "Dhaka nights"],
      ["teagarden", "Tea garden"], ["circuit", "Circuit"], ["scifi", "Neon city"], ["bangladesh", "Riverside"], ["movies", "Cinema"]],
    kids: [["none", "Plain"], ["game", "Pixel game"], ["cartoon", "Cartoon land"], ["ocean", "Ocean"], ["dinosaurs", "Dinosaurs"],
      ["jungle", "Sundarbans"], ["candy", "Candy land"], ["scifi", "Space"], ["bangladesh", "Riverside"], ["movies", "Movie night"]],
  };
  function wallpaperName(art) {
    for (const list of Object.values(WALLPAPERS)) for (const [key, name] of list) if (key === art) return name;
    return "Plain";
  }
  function renderWallpapers(style, art) {
    const grid = byId("wallpapers");
    if (!grid) return;
    const list = WALLPAPERS[style] || WALLPAPERS.adult;
    const hadFocus = grid.contains(document.activeElement);
    grid.replaceChildren(...list.map(([key, name]) => {
      const button = element("button", undefined, "wallpaper");
      button.type = "button";
      button.dataset.artChoice = key;
      button.setAttribute("aria-pressed", String(key === art));
      const thumb = element("span", undefined, "wallpaper-thumb");
      thumb.dataset.thumb = key;
      button.append(thumb, element("span", name, "wallpaper-name"));
      return button;
    }));
    byId("look-hint").textContent = "· " + STYLE_NAMES[style] + " picks";
    if (hadFocus) grid.querySelector("[aria-pressed=true]")?.focus();
  }
  let lookReturn = null;
  function openPersonalise() {
    byId("account-menu").hidden = true;
    byId("account-button").setAttribute("aria-expanded", "false");
    lookReturn = document.activeElement;
    byId("personalise").hidden = false;
    byId("personalise").querySelector("[aria-pressed=true]")?.focus();
  }
  function closePersonalise() {
    byId("personalise").hidden = true;
    lookReturn?.focus?.();
  }

  /* Appearance: Classic/Playful style x Auto/Light/Dark x background artwork, saved on this PC by the app. */
  let theme = "";
  function applyTheme(next) {
    const [style, mode, art = "none", view = "standard"] = (next || "adult-auto").split("-");
    theme = style + "-" + mode + "-" + art + "-" + view;
    document.documentElement.dataset.style = style;
    document.documentElement.dataset.mode = mode;
    document.documentElement.dataset.art = art;
    document.documentElement.dataset.view = view;
    for (const button of document.querySelectorAll("[data-view-choice]")) button.setAttribute("aria-pressed", String(button.dataset.viewChoice === view));
    const more = byId("code-more");
    if (more && view === "advanced") more.open = true;
    renderWallpapers(style, art);
    const look = byId("look-summary");
    if (look) look.textContent = STYLE_NAMES[style] + " · " + ({ auto: "Auto", light: "Light", dark: "Dark" })[mode] + " · " + wallpaperName(art);
    for (const button of document.querySelectorAll("[data-style-choice]")) button.setAttribute("aria-pressed", String(button.dataset.styleChoice === style));
    for (const button of document.querySelectorAll("[data-mode-choice]")) button.setAttribute("aria-pressed", String(button.dataset.modeChoice === mode));
  }
  applyTheme("adult-auto");

  /* In-app consent before the first Chat or Code request of a session. */
  let consentAction = null;
  let consentReturn = null;
  function askConsent(kind, then) {
    const chat = kind === "chat";
    const editor = kind === "hosted";
    const own = !chat && !editor && ["openai", "anthropic"].includes(state.ownKeys?.use);
    const model = own ? (state.ownKeys.use === "openai" ? "your OpenAI key" : "your Claude key") : "TTA Auto";
    const managed = !own && !editor;
    const staff = state.role === "staff";
    const transport = staff
      ? "TTA Auto may use the school’s private model or approved hosted Claude. You can separately allow DeepSeek for new public questions."
      : "TTA Auto uses the school’s private model. Where approved for this workspace, DeepSeek may receive a new question only, with no previous messages or tool output.";
    byId("consent-title").textContent = chat ? "Before you ask TTA Auto" : editor ? "Open OpenCode with TTA Auto" : "Before Codex starts";
    byId("consent-text").textContent = own
      ? "This coding conversation, relevant project excerpts and tool output may go directly to the provider for " + model + ". Your key pays for those requests."
      : chat ? "Your question, conversation and any attachments you choose go through the TTA gateway. " + transport
      : editor ? "OpenCode sends prompts, relevant project excerpts and tool output through the TTA gateway. TTA Auto can use only providers already approved for this workspace."
      : "Your prompt, relevant project excerpts and tool output go through the TTA gateway. " + transport;
    const points = chat
      ? ["Chat can’t edit your files. Send attachments only when you want them included.", "Don’t share passwords or personal details."]
      : ["Only the selected project folder is in scope.", "Publishing to the preview server is a separate action."];
    if (!own) points.push("Requests count toward your project’s AI allowance.");
    if (editor) points.push("Choose “Private local Qwen” to keep model requests on the private route.");
    if (managed && staff) points.push("Only allow DeepSeek for prompts that contain no personal information, credentials or private material.");
    if (managed && !staff) points.push("If you allow Claude below and it is separately approved for this workspace, Claude can receive conversation history, relevant project excerpts and tool output. Do not share private material.");
    byId("consent-points").replaceChildren(...points.map(point => element("li", point)));
    byId("consent-provider-row").hidden = !managed;
    byId("consent-provider").checked = false;
    byId("consent-provider-label").textContent = staff
      ? "Allow DeepSeek for public material in this workspace"
      : "Allow Claude to receive conversation and project context";
    byId("consent-hosting").hidden = state.role !== "student";
    const approvedProject = state.selectedProject;
    const approvedRole = state.role;
    consentAction = () => {
      if (state?.signedIn && state.selectedProject === approvedProject && state.role === approvedRole) {
        then(managed && byId("consent-provider").checked);
      }
    };
    consentReturn = document.activeElement;
    byId("consent").hidden = false;
    byId("consent-yes").focus();
  }
  function closeConsent(accepted) {
    byId("consent").hidden = true;
    const action = consentAction;
    consentAction = null;
    if (accepted && action) action();
    consentReturn?.focus?.();
  }

  // Problems stay on screen until closed; other notices fade after 7 seconds.
  const NOTICE_PROBLEM = /could not|couldn.t|cannot|can.t|failed|refused|expired|error|unavailable|not approved|needs|supports|stopped|first|no longer|invalid|too long|run out|ran out|denied|missing|sign in again/i;
  function toast(text) {
    const node = byId("toast");
    clearTimeout(toastTimer);
    if (!text) { node.hidden = true; return; }
    byId("toast-text").textContent = text;
    const problem = NOTICE_PROBLEM.test(text) && !/^(Stopped\.|You stopped)/.test(text);
    node.classList.toggle("problem", problem);
    node.setAttribute("role", problem ? "alert" : "status");
    node.hidden = false;
    if (!problem) toastTimer = setTimeout(() => { node.hidden = true; }, 7000);
  }

  // Projects only carry an ID; give people something friendlier to read.
  function projectLabel(id) {
    if (!id) return "No project selected";
    const list = state?.projects || [];
    if (list.length <= 1) return "Your coding project";
    return "Project " + (list.indexOf(id) + 1) + " · " + id.slice(-6);
  }

  function readiness() {
    const steps = state?.setup || [];
    const tools = state.ready?.tools ?? !!steps[1]?.complete;
    const project = state.ready?.project ?? !!steps[2]?.complete;
    const folder = state.ready?.folder ?? !!steps[3]?.complete;
    return { tools, project, folder, all: tools && project && folder };
  }

  /* Navigation */
  function show(next) {
    tab = next;
    for (const id of ["setup", "home", "chat", "code", "apps"]) byId(id).hidden = id !== tab;
    for (const button of document.querySelectorAll(".tabs [data-tab]")) {
      button.setAttribute("aria-current", button.dataset.tab === tab ? "page" : "false");
    }
    byId("account-menu").hidden = true;
    byId("account-button").setAttribute("aria-expanded", "false");
    if (tab === "apps") renderApps();
    if (tab === "code") renderChat(true);
    if (tab === "chat") { renderAsk(true); byId("chat-prompt").focus(); }
  }

  /* Ask TTA AI */
  let lastAsk = "";
  /* The conversation list beside Chat, like ChatGPT and Claude. */
  let lastSide = "";
  function renderChatSide() {
    const recent = state.recent || { chats: [] };
    const key = JSON.stringify([recent.chats, recent.openChat]);
    if (key === lastSide) return;
    lastSide = key;
    const list = byId("chat-history");
    list.replaceChildren(...(recent.chats || []).map(entry => {
      const item = element("li", undefined, entry.id === recent.openChat ? "open" : undefined);
      const open = element("button", undefined, "side-open");
      open.type = "button";
      open.dataset.openChat = entry.id;
      open.append(element("span", entry.title || "Untitled", "side-name"), element("span", ago(entry.updated), "side-when"));
      open.title = entry.title || "Untitled";
      item.append(open);
      return item;
    }));
    if (!recent.chats?.length) list.append(element("li", "Your chats appear here.", "recent-empty"));
  }
  let chatRetryTimer;
  function chatRetrySeconds() {
    if (!state?.chatMatchesProject) return 0;
    return Math.max(0, Math.ceil(((state?.chat?.retryUntilMs ?? 0) - Date.now()) / 1000));
  }
  function renderChatRetry() {
    clearTimeout(chatRetryTimer);
    const remaining = chatRetrySeconds();
    const ready = Boolean(state.controls?.["chat-prompt"]);
    byId("chat-send").disabled = !ready || remaining > 0;
    const retry = byId("chat-log").querySelector('[data-command="chat-retry"]');
    if (retry) retry.disabled = remaining > 0 || !state.controls?.["chat-retry"];
    byId("chat-hint").textContent = remaining > 0 ? `You can send again in ${remaining}s. Nothing will resend automatically.`
      : state.chat?.running ? "TTA AI is answering…"
      : ready ? "Press Enter to send, Shift+Enter for a new line."
      : state.chatMatchesProject === false ? "Switch back to this conversation’s workspace or start a new chat."
      : "Chat needs an approved workspace for TTA Auto.";
    if (remaining > 0) chatRetryTimer = setTimeout(renderChatRetry, 250);
  }
  function renderAsk(force) {
    const chat = state.chat || { messages: [], partial: "", running: false };
    const key = JSON.stringify(chat);
    const sendable = Boolean(state.controls?.["chat-prompt"]);
    byId("chat-prompt").disabled = !sendable;
    renderChatSide();
    byId("chat-send").hidden = chat.running;
    byId("chat-stop").hidden = !chat.running;
    const files = chat.files || [];
    const chips = byId("chat-files");
    chips.hidden = !files.length;
    chips.replaceChildren(...files.map((file, index) => {
      const chip = element("span", "📄 " + file.name + " ", "file-chip");
      const remove = element("button", "×", "chip-remove");
      remove.type = "button";
      remove.dataset.detach = String(index);
      remove.setAttribute("aria-label", "Remove " + file.name);
      chip.append(remove);
      return chip;
    }));
    if (!force && key === lastAsk) {
      renderChatRetry();
      return;
    }
    const grew = (JSON.parse(lastAsk || "{\"messages\":[]}").messages || []).length < chat.messages.length;
    lastAsk = key;
    // The question is cleared only once the app has accepted it (it may ask for consent first).
    if (grew && chat.messages[chat.messages.length - 1]?.me) byId("chat-prompt").value = "";
    const log = byId("chat-log");
    log.replaceChildren();
    if (!chat.messages.length && !chat.running) {
      const empty = element("div", undefined, "empty-chat");
      empty.append(element("h2", "What do you want to learn?"),
        element("p", "Ask about code, an error message or a topic from class."));
      const ideas = element("div", undefined, "suggestions");
      for (const idea of ["Explain what a variable is", "What does this error mean: undefined is not a function?", "Give me a hint for a for-loop exercise"]) {
        const chip = element("button", idea);
        chip.type = "button";
        chip.dataset.ask = idea;
        ideas.append(chip);
      }
      empty.append(ideas);
      log.append(empty);
    }
    for (const message of chat.messages) {
      if (!message.me && message.text.startsWith("\u26a0")) log.append(element("div", message.text.replace(/^\u26a0\s*/, ""), "bubble error"));
      else log.append(bubble(message.text, message.me, true));
    }
    if (chat.running) {
      if (chat.partial) log.append(bubble(chat.partial, false));
      else log.append(element("span", "TTA Auto is thinking…", "activity wait"));
    } else if (chat.messages.some(message => message.me)) {
      const tools = element("div", undefined, "turn-tools");
      const retry = element("button", "↻ Retry", "ghost-button");
      retry.type = "button"; retry.dataset.command = "chat-retry"; retry.title = "Ask the last question again";
      const edit = element("button", "✎ Edit question", "ghost-button");
      edit.type = "button"; edit.dataset.editLast = "";
      if (chat.messages.at(-1)?.text.startsWith("\u26a0")) edit.classList.add("edit-rejected");
      edit.title = "Put your last question back in the box to change it";
      const latest = chat.messages.at(-1)?.text || "";
      if (!latest.startsWith("\u26a0") || !unconfirmedTurn(latest.replace(/^\u26a0\s*/, ""))) tools.append(retry);
      tools.append(edit);
      log.append(tools);
    }
    log.scrollTop = log.scrollHeight;
    renderChatRetry();
  }

  /* Setup */
  function renderSetup() {
    const ready = readiness();
    const busyTools = Boolean(state.componentProgress) && !ready.tools;
    const running = Boolean(state.setupRunning);
    const mark = (id, done, active) => {
      const step = byId(id);
      step.classList.toggle("done", done);
      step.classList.toggle("active", !done && active);
    };
    mark("step-tools", ready.tools, busyTools || (running && !ready.tools));
    mark("step-project", ready.project, running && ready.tools && !ready.project);
    mark("step-folder", ready.folder, running && ready.tools && ready.project && !ready.folder);
    byId("tools-text").textContent = ready.tools
      ? "The coding assistant is installed and up to date."
      : state.componentProgress || "Installs the official Codex tools for your account. No administrator needed.";
    byId("tools-action").textContent = ready.tools ? "Check for update" : "Install";
    const projects = state.projects || [];
    byId("project-text").textContent = !projects.length
      ? "Your school has not approved a coding project for this account yet. Ask your teacher."
      : projects.length === 1 ? "Your school approved one coding project for you."
      : "Choose the project you want to work on.";
    byId("project").hidden = projects.length <= 1;
    const folder = state.folder || state.defaultFolder || "";
    const text = byId("folder-text");
    text.replaceChildren();
    if (folder) {
      text.append(ready.folder ? "Your files are saved in " : "Classroom will create ", element("span", folder, "path"),
        ready.folder ? "." : " for your files.");
    } else {
      text.append("A folder for your files, outside your private user folder.");
    }
    const go = byId("setup-go");
    go.textContent = ready.all ? "Start coding" : running ? "Setting up…" : "Set up everything";
    go.dataset.command = ready.all ? "" : "setup";
    go.disabled = running || (!ready.all && !state.controls?.setup);
    byId("setup-progress").textContent = ready.all ? "Everything is ready." : running ? (state.setupStatus || "Working…") : "";
    byId("setup-sub").textContent = ready.all
      ? "This PC is ready. You can repair or change anything below."
      : "The AI Portal installs everything for you. This takes a few minutes the first time.";
  }

  /* Home */
  function renderHome() {
    const ready = readiness();
    const first = state.accountName && !/^(Staff|Student)$/.test(state.accountName) ? state.accountName.split(" ")[0] : "";
    const hour = new Date().getHours();
    const greeting = hour < 5 ? "Working late" : hour < 12 ? "Good morning" : hour < 17 ? "Good afternoon" : "Good evening";
    const student = state.role === "student";
    byId("home-kicker").textContent = student ? "Your learning space" : "Your workspace";
    byId("home-title").textContent = greeting + (first ? ", " + first : "");
    byId("home-sub").textContent = student ? "Ask a question, practise, or keep building your project."
      : "Ask anything, open a project, or pick up where you left off.";
    const ideas = student
      ? ["Explain loops with a simple example", "Quiz me on HTML basics", "Give me a fun beginner project idea"]
      : ["Plan a lesson on functions", "Write a rubric for a web project", "Explain this error message"];
    const ideaKey = ideas.join("|");
    if (byId("home-ideas").dataset.key !== ideaKey) {
      byId("home-ideas").dataset.key = ideaKey;
      byId("home-ideas").replaceChildren(...ideas.map(idea => {
        const chip = element("button", idea);
        chip.type = "button";
        chip.dataset.homeAsk = idea;
        return chip;
      }));
    }
    renderStats();
    byId("setup-notice").hidden = ready.all;
    byId("notice-text").textContent = !ready.tools ? "The coding assistant is not installed yet."
      : !ready.project ? "Choose your project." : "Choose where your files are saved.";
    byId("home-project").textContent = projectLabel(state.selectedProject);
    byId("home-folder").textContent = state.folder || "No folder yet";
    byId("home-folder").hidden = !state.folder;
    byId("home-code").disabled = !ready.all;
    const apps = (state.apps || []).filter(app => app.web || (app.member && app.installed));
    const grid = byId("quick-apps");
    grid.replaceChildren();
    for (const app of apps.slice(0, 8)) {
      const button = element("button");
      button.type = "button";
      button.dataset.appId = app.id;
      button.dataset.appAction = app.web ? "web" : "open";
      button.disabled = !state.canApps;
      button.append(icon(app), element("span", app.name));
      button.setAttribute("aria-label", app.web ? "Open " + app.name + " in your browser" : "Open " + app.name);
      grid.append(button);
    }
    if (!apps.length) grid.append(element("p", "Apps you install appear here.", "small muted"));
    renderRecent();
  }

  const plural = (count, word) => count + " " + word + (count === 1 ? "" : "s");
  function renderStats() {
    const stats = byId("home-stats");
    const recent = state.recent || { chats: [], code: [] };
    const base = state.usage?.base;
    const own = state.ownKeys?.use === "openai" || state.ownKeys?.use === "anthropic";
    const items = [
      ["💬", plural(recent.chats?.length || 0, "chat")],
      ["🧑‍💻", plural(recent.code?.length || 0, "coding session")],
    ];
    if (own) items.push(["🔑", "Code uses your own " + (state.ownKeys.use === "openai" ? "OpenAI" : "Claude") + " key"]);
    else if (base) {
      const used = Math.min(100, (Number(base.used_basis_points) || 0) / 100);
      items.push(["⚡", base.state === "available" ? (100 - used).toFixed(0) + "% allowance left" : "Allowance ended"]);
    }
    const key = JSON.stringify(items) + (base ? base.ends_at : "");
    if (stats.dataset.key === key) return;
    stats.dataset.key = key;
    stats.replaceChildren(...items.map(([emoji, text]) => {
      const chip = element("span", undefined, "stat");
      chip.append(element("span", emoji, "stat-icon"), element("span", text));
      return chip;
    }));
    if (base?.state === "available" && !own) {
      const used = Math.min(100, (Number(base.used_basis_points) || 0) / 100);
      const meter = element("span", undefined, "meter adv-only");
      meter.title = used.toFixed(1) + "% used" + (base.ends_at ? " · until " + new Date(base.ends_at * 1000).toLocaleDateString() : "");
      const fill = element("span", undefined, "meter-fill");
      fill.style.width = Math.max(2, used) + "%";
      meter.append(fill);
      stats.append(meter, element("span", meter.title, "small muted adv-only"));
    }
  }
  function ago(seconds) {
    const diff = Math.max(0, Date.now() / 1000 - seconds);
    if (diff < 60) return "just now";
    if (diff < 3600) return Math.floor(diff / 60) + " min ago";
    if (diff < 86400) return Math.floor(diff / 3600) + " h ago";
    if (diff < 172800) return "yesterday";
    return new Date(seconds * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" });
  }
  function recentItem(entry, kind, open) {
    const item = element("li", undefined, "recent-item" + (open ? " open" : ""));
    const button = element("button", undefined, "recent-open");
    button.type = "button";
    button.dataset[kind === "chat" ? "openChat" : "openCode"] = entry.id;
    const meta = (open ? "Open now · " : "") + ago(entry.updated) + " · " + entry.count + (entry.count === 1 ? " message" : " messages");
    button.append(element("span", entry.title || "Untitled", "ri-title"), element("span", meta, "ri-meta"));
    if (entry.preview) button.append(element("span", entry.preview.replace(/[*#`_>]/g, "").replace(/\s+/g, " "), "ri-preview"));
    item.append(button);
    if (kind === "chat") {
      const forget = element("button", "✕", "ri-forget");
      forget.type = "button";
      forget.dataset.forgetChat = entry.id;
      forget.title = "Remove from history";
      forget.setAttribute("aria-label", "Remove “" + (entry.title || "chat") + "” from history");
      item.append(forget);
    }
    return item;
  }
  let lastRecent = "";
  function renderRecent() {
    const recent = state.recent || { chats: [], code: [] };
    // Rebuild only when something changed: cheaper, and the entrance animation runs once.
    const key = JSON.stringify([recent, state.folder, Math.floor(Date.now() / 60000)]);
    if (key === lastRecent) return;
    lastRecent = key;
    const chats = byId("recent-chats"), code = byId("recent-code");
    chats.replaceChildren(...recent.chats.map(entry => recentItem(entry, "chat", entry.id === recent.openChat)));
    code.replaceChildren(...recent.code.map(entry => recentItem(entry, "code", entry.id === recent.openCode)));
    if (!recent.chats.length) chats.append(element("li", "Your conversations with TTA AI appear here.", "recent-empty"));
    for (const list of [chats, code]) list.classList.toggle("overflowing", list.scrollHeight > list.clientHeight + 4);
    if (!recent.code.length) code.append(element("li", state.folder ? "Projects you build in Code appear here." : "Choose a project folder to see your coding work.", "recent-empty"));
    byId("recent-note").textContent = recent.saved === false
      ? "On a shared PC, history is kept only until you sign out. Tick “Keep me signed in” on your own PC to keep it." : "";
  }

  /* Code */
  // The native side sends one log; split it into bubbles and activity chips.
  function unconfirmedTurn(text) {
    return /^(?:TTA AI could not confirm this request|The TTA AI answer was interrupted|Classroom could not confirm the gateway request)|reservation remains held/i.test(text);
  }
  const PROBLEM = /^(Codex did not complete|Codex could not|Codex stopped|Codex ended|The Classroom gateway|The TTA gateway|TTA AI could not confirm this request|The TTA AI answer was interrupted|Classroom could not confirm the gateway request|The assistant\u2019s reply was too long|Classroom is busy|Classroom sign-in|Classroom approval|This model or project|The gateway limit|Your TTA AI allowance)/;
  /* A problem in the Code tab: shown apart from answers, with the next step as a button. */
  function problem(text) {
    const node = element("div", undefined, "bubble notice");
    node.append(element("strong", "⚠ Something stopped the assistant", "notice-title"), markdown(text));
    const actions = element("div", undefined, "notice-actions");
    if (!unconfirmedTurn(text) && /too long for the TTA gateway|more in one reply than the TTA gateway allows/.test(text)) {
      const go = element("button", "Continue in smaller steps", "primary");
      go.type = "button";
      go.dataset.suggest = "Continue in smaller steps: at most 150 lines per edit.";
      go.dataset.submit = "true";
      actions.append(go);
    }
    if (!unconfirmedTurn(text) && /thought this was a repeat|Codex did not complete|could not complete the request|could not reach/.test(text) && lastCodePrompt) {
      const again = element("button", "Send it again", "primary");
      again.type = "button";
      again.dataset.resend = "true";
      actions.append(again);
    }
    if (/sign-in or project approval expired|Sign in again/i.test(text)) {
      const out = element("button", "Sign out, then sign in again");
      out.type = "button";
      out.dataset.command = "sign-out";
      actions.append(out);
    }
    if (/New conversation/.test(text)) {
      const fresh = element("button", "Start a new conversation");
      fresh.type = "button";
      fresh.dataset.command = "close-codex";
      actions.append(fresh);
    }
    const report = element("button", "Report this problem");
    report.type = "button";
    report.dataset.reportProblem = text;
    actions.append(report);
    node.append(actions);
    return node;
  }
  /* "Open in browser" for each web page in the coding folder. */
  let lastPages = "";
  function renderPages() {
    const pages = state.pages || [];
    const key = JSON.stringify(pages);
    if (key === lastPages) return;
    lastPages = key;
    byId("code-pages").hidden = !pages.length;
    byId("page-list").replaceChildren(...pages.map(({ path, updated }) => {
      const button = element("button", undefined, "page-open");
      button.type = "button";
      button.dataset.openPage = path;
      button.title = "Open " + path + " in your web browser";
      button.append("Open " + path, element("span", updated ? "made " + ago(updated) : "", "page-age"));
      return button;
    }));
  }
  function transcriptParts(output) {
    // The native transcript uses blank lines between entries. A blank line
    // inside a fence remains part of the answer, even before a tool-like line.
    const parts = [];
    let marker = "";
    let chunk = [];
    for (const part of (output || "").split("\n\n")) {
      chunk.push(part);
      for (const line of part.split(/\r\n|[\r\n]/)) {
        if (marker) {
          if (closesFence(line, marker)) marker = "";
        } else {
          marker = openingFence(line)?.[1] || "";
        }
      }
      if (marker) continue;
      parts.push(chunk.join("\n\n"));
      chunk = [];
    }
    if (chunk.length) parts.push(chunk.join("\n\n"));
    return parts;
  }
  function chatItems(output) {
    const items = [];
    for (const part of transcriptParts(output)) {
      if (!part.trim()) continue;
      let match;
      if (part.startsWith("You: ")) items.push({ kind: "me", text: part.slice(5) });
      else if (part === "Running a local command…") items.push({ kind: "activity", text: "Running a command…", tone: "wait" });
      else if ((match = /^Command finished with exit code (-?\d+)\.$/.exec(part))) {
        const last = [...items].reverse().find(item => item.kind === "activity" && item.tone === "wait");
        const tone = match[1] === "0" ? "ok" : "bad";
        const text = match[1] === "0" ? "Command finished" : "Command failed (exit code " + match[1] + ")";
        if (last) Object.assign(last, { text, tone }); else items.push({ kind: "activity", text, tone });
      } else if (part === "Local project files changed.") items.push({ kind: "activity", text: "Files changed", tone: "ok" });
      else if (PROBLEM.test(part)) items.push({ kind: "problem", text: part });
      else {
        const previous = items[items.length - 1];
        if (previous?.kind === "ai") previous.text += "\n\n" + part;
        else items.push({ kind: "ai", text: part });
      }
    }
    return items;
  }
  let lastChat = "";
  function renderChat(force) {
    const codex = state.codex;
    const key = JSON.stringify([codex?.output, codex?.running, codex?.preparing, state.selectedProject,
      state.editorOpen, state.controls?.["coding-prompt"], readiness().all]);
    byId("code-project").textContent = projectLabel(state.selectedProject);
    byId("code-folder").textContent = (codex?.folder || state.folder || "Choose a folder to start").replace(/^\\\\\?\\/, "");
    renderOwnKeys();
    renderProjects();
    renderAllowance();
    renderPages();
    renderCodeModel();
    renderChanges();
    renderAttached();
    if (!force && key === lastChat) return;
    lastChat = key;
    const log = byId("transcript");
    log.replaceChildren();
    const items = chatItems(codex?.output);
    if (!items.length) {
      const empty = element("div", undefined, "empty-chat");
      empty.append(element("h2", "What would you like to build?"),
        element("p", "The assistant can create files, change code and run tests in your project folder."));
      const ideas = element("div", undefined, "suggestions");
      for (const idea of ["Create hello.txt containing “Hello Classroom”", "Explain the files in this folder", "Make a simple web page"]) {
        const chip = element("button", idea);
        chip.type = "button";
        chip.dataset.suggest = idea;
        ideas.append(chip);
      }
      empty.append(ideas);
      log.append(empty);
    }
    for (const item of items) {
      if (item.kind === "activity") log.append(element("span", item.text, "activity " + (item.tone || "")));
      else if (item.kind === "problem") log.append(problem(item.text));
      else log.append(bubble(item.text, item.kind === "me", true));
    }
    if (codex?.running) {
      const busy = items.length && items[items.length - 1].kind !== "me";
      // The long "preparing" note is only for a conversation's first request, while its workspace is made.
      log.append(element("span", codex.preparing
        ? "Preparing your secure workspace… the first request on a new project can take about a minute."
        : busy ? "Working…" : "Starting…", "activity wait"));
    }
    log.scrollTop = log.scrollHeight;
    const ready = readiness();
    const blocked = !ready.all || codex?.running || !state.controls?.["coding-prompt"];
    byId("codex-send").hidden = Boolean(codex?.running);
    byId("code-stop").hidden = !codex?.running;
    byId("codex-prompt").disabled = byId("codex-send").disabled = Boolean(blocked);
    byId("codex-prompt").placeholder = state.editorOpen ? "Close OpenCode to use Code here." : "Ask the assistant to create, change or test something…";
    byId("composer-hint").textContent = !ready.all ? "Finish setup first: Home → Continue setup."
      : state.editorOpen ? "OpenCode is open on this project. Close the OpenCode window to use Code here, so the two don't change the same files at once."
      : codex?.running ? "The assistant is working. You can keep this window open."
      : "Press Enter to send, Shift+Enter for a new line. Files stay in your project folder." + payerNote();
  }
  // Which AI Code uses: the TTA allowance or a saved own key (staff only).
  function renderCodeModel() {
    const keys = state?.ownKeys;
    const row = byId("code-model-row");
    const saved = keys ? ["openai", "anthropic"].filter(name => keys[name]?.saved) : [];
    const select = byId("code-model-select");
    const items = [["tta", "TTA Auto"],
      ...saved.map(name => [name, (name === "openai" ? "My OpenAI key" : "My Claude key") + (keys[name].model ? " · " + keys[name].model : "")])];
    const key = JSON.stringify(items);
    if (select.dataset.key !== key) { select.dataset.key = key; select.replaceChildren(...items.map(([value, text]) => new Option(text, value))); }
    select.value = keys?.use || "tta";
    row.hidden = false;
    select.disabled = !saved.length || Boolean(state.codex?.running);
  }
  // What the assistant changed in the folder during the last request.
  function renderChanges() {
    const changes = state?.changes;
    const files = changes?.files || [];
    const panel = byId("changes");
    panel.hidden = !files.length;
    if (!files.length) return;
    byId("changes-title").textContent = "The assistant changed " + files.length + (files.length === 1 ? " file" : " files");
    byId("undo-changes").hidden = !changes.canUndo;
    const marks = { added: ["＋", "added"], changed: ["✎", "changed"], deleted: ["－", "deleted"] };
    byId("change-list").replaceChildren(...files.slice(0, 200).map(file => {
      const [mark, word] = marks[file.kind] || ["•", file.kind];
      const item = element("li", undefined, "change " + file.kind);
      item.append(element("span", mark, "change-mark"), element("code", file.path), element("span", word, "change-kind"));
      return item;
    }));
  }
  let attachCounter = 0;
  function renderAttached() {
    const attached = state?.attached;
    if (!attached || attached.counter === attachCounter) return;
    const first = attachCounter === 0 && attached.counter > 0 && !attached.files?.length;
    attachCounter = attached.counter;
    if (first || !attached.files?.length) return;
    const box = byId("codex-prompt");
    const lines = attached.files.map(path => "- " + path).join("\n");
    box.value = (box.value.trim() ? box.value.trimEnd() + "\n\n" : "") + "Use these files I added to the project:\n" + lines;
    box.focus();
  }
  // The TTA allowance this account has left, from state.usage (the TTA server's "usage" answer).
  function renderAllowance() {
    const line = byId("allowance");
    const base = state?.usage?.base;
    if (!base || state?.ownKeys?.use === "openai" || state?.ownKeys?.use === "anthropic") { line.hidden = true; return; }
    const used = Math.min(100, Math.max(0, (Number(base.used_basis_points) || 0) / 100));
    const ends = base.ends_at ? new Date(base.ends_at * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" }) : "";
    line.textContent = base.state === "available"
      ? `TTA AI allowance: ${used.toFixed(1)}% used${ends ? ` · until ${ends}` : ""}`
      : "Your TTA AI allowance has run out or ended. Ask your teacher, or use your own API key (More options).";
    line.classList.toggle("warn", base.state !== "available" || used >= 80);
    line.hidden = false;
  }
  function payerNote() {
    const payer = state?.ownKeys?.use;
    return payer === "openai" ? " Paid by your own OpenAI key." : payer === "anthropic" ? " Paid by your own Claude key." : "";
  }

  /* Apps */
  function action(label, app, name, primary, disabled) {
    const button = element("button", label, primary ? "primary" : undefined);
    button.type = "button";
    button.dataset.appId = app.id;
    button.dataset.appAction = name;
    button.disabled = disabled;
    return button;
  }
  function renderApps() {
    const search = byId("search").value.trim().toLocaleLowerCase();
    const available = (state.apps || []).filter(app => (filter !== "mine" || app.web || app.builtIn || (app.member && app.installed))
      && (!search || [app.name, app.description].some(text => (text || "").toLocaleLowerCase().includes(search))));
    byId("app-count").textContent = available.length + (available.length === 1 ? " app" : " apps");
    if (!available.some(app => app.id === selected)) selected = available[0]?.id || "";
    const list = byId("app-list");
    list.replaceChildren();
    for (const app of available) {
      const card = element("button", undefined, "card app-card");
      card.type = "button";
      card.dataset.app = app.id;
      card.setAttribute("aria-pressed", String(app.id === selected));
      const name = element("span", app.name, "name");
      if (app.builtIn) name.append(element("span", "Built in", "tag web"));
      else if (app.web) name.append(element("span", "Web app", "tag web"));
      else if (app.member && app.installed) name.append(element("span", "Installed", "tag"));
      if (app.update) name.append(element("span", "Update", "tag update"));
      card.append(icon(app), name, element("span", app.description, "desc"));
      const item = element("li");
      item.append(card);
      list.append(item);
    }
    const details = byId("details");
    details.replaceChildren(element("p", "App details", "overline"));
    const app = available.find(entry => entry.id === selected);
    if (!app) {
      details.append(element("p", search ? "No apps match your search."
        : filter === "mine" ? "Install apps from All apps and they appear here." : "No approved apps are available yet.", "muted"));
      return;
    }
    const head = element("div");
    head.append(icon(app));
    details.append(head, element("h2", app.name), element("p", app.description, "muted"));
    if (app.builtIn) details.append(element("p", "Codex is built into Classroom and works with TTA AI in the Code tab. Nothing else to download.", "detail-meta"));
    if (app.web) details.append(element("p", "Runs in your web browser. Nothing to install.", "detail-meta"));
    if (app.installed && !app.web && !app.builtIn) details.append(element("p", "Installed" + (app.version ? " · version " + app.version : ""), "detail-meta"));
    if (app.update && app.latest) details.append(element("p", "Version " + app.latest + " is available.", "small"));
    const actions = element("div", undefined, "actions");
    if (app.builtIn) {
      const ready = readiness().all;
      const go = element("button", ready ? "Open Code" : "Finish setup", "primary");
      go.type = "button";
      go.dataset.tab = ready ? "code" : "setup";
      actions.append(go);
    } else if (app.web) {
      actions.append(action("Open in browser", app, "web", true, !state.canApps));
    } else if (app.installed) {
      actions.append(action(app.member ? "Open" : "Add to My apps", app, app.member ? "open" : "add", true, !state.canApps));
      if (app.update) actions.append(action("Update", app, "update", false, !state.canApps));
    } else {
      actions.append(action(state.installing === app.id ? "Installing…" : "Install", app, "install", true,
        !state.canApps || Boolean(state.installing)));
      actions.append(action("I already have it…", app, "add", false, !state.canApps || state.installing === app.id));
    }
    details.append(actions);
  }

  function options(node, values, value, label) {
    const records = values.map(text => [text, label ? label(text) : text]);
    if (JSON.stringify(records) !== node.dataset.options) {
      node.dataset.options = JSON.stringify(records);
      node.replaceChildren(...records.map(([id, text]) => new Option(text, id)));
    }
    node.value = value || "";
  }

  window.renderClassroom = next => {
    const changedUser = Boolean(state?.signedIn) !== next.signedIn;
    const consentChanged = changedUser || state?.role !== next.role || state?.selectedProject !== next.selectedProject
      || state?.ownKeys?.use !== next.ownKeys?.use || state?.selectedModel !== next.selectedModel;
    if (consentAction && consentChanged) closeConsent(false);
    if (changedUser || state?.selectedProject !== next.selectedProject
      || state?.chat?.generation !== next.chat?.generation) byId("chat-prompt").value = "";
    const previousDraft = state?.codex?.restorePrompt;
    const previousStatus = state?.status;
    const wasReady = state ? readiness().all : false;
    state = next;
    for (const version of document.querySelectorAll(".version")) version.textContent = "AI Portal " + next.version;
    if (next.theme && applyTheme.saved !== next.theme) { applyTheme.saved = next.theme; applyTheme(next.theme); }
    document.documentElement.dataset.role = next.role || "";
    byId("sign-in").hidden = next.signedIn;
    byId("classroom").hidden = !next.signedIn;
    byId("remember-row").hidden = next.sharedOnly;
    byId("device-tip").textContent = next.sharedOnly
      ? "Shared PC: the AI Portal forgets this session when you sign out."
      : "Leave this unticked on a shared or school PC.";
    byId("status").textContent = next.signedIn ? "" : next.status;
    byId("remember").disabled = !next.controls?.["sign-in"];
    for (const button of document.querySelectorAll("[data-command]")) {
      const command = button.dataset.command;
      if (!command) continue;
      button.disabled = !next.controls?.[command];
      if (command === "stage") button.hidden = !next.canReviewStage;
      if (command === "workspace") button.hidden = !next.hasWorkspace;
    }
    if (!next.signedIn) {
      if (changedUser) { byId("remember").checked = false; byId("sign-in").querySelector("button")?.focus(); }
      toast("");
      return;
    }
    const name = next.accountName || next.account || "";
    byId("identity").textContent = name;
    byId("account-short").textContent = name.split(" ")[0];
    byId("avatar").textContent = (name.trim()[0] || "T").toUpperCase();
    byId("account-mode").textContent = next.accountMode || "";
    byId("update-pill").hidden = !next.update;
    byId("update-pill").textContent = next.update ? "⬆ Version " + next.update + " is ready" : "";
    byId("student-id").textContent = next.studentId ? "Student ID " + next.studentId : "";
    options(byId("project"), next.projects || [], next.selectedProject, projectLabel);
    byId("project").disabled = !next.canSelectProject;
    options(byId("model"), next.models || [], next.selectedModel);
    byId("model").disabled = !next.canSelectModel;
    if (next.status && next.status !== previousStatus) toast(next.status);
    const ready = readiness();
    if (changedUser) {
      filter = "all"; selected = ""; byId("search").value = "";
      show(ready.all ? "home" : "setup");
    } else if (ready.all && !wasReady && tab === "setup" && next.setupRunning === false) {
      show("home");
    }
    if (next.codex && !previousDraft && next.codex.restorePrompt) byId("codex-prompt").value = next.codex.restorePrompt;
    renderSetup();
    renderHome();
    renderChat(false);
    renderAsk(false);
    if (tab === "apps") renderApps();
  };

  document.addEventListener("click", event => {
    if (!event.isTrusted) return;
    const button = event.target.closest("button");
    const menu = byId("account-menu");
    if (!menu.hidden && !event.target.closest(".account")) {
      menu.hidden = true;
      byId("account-button").setAttribute("aria-expanded", "false");
    }
    if (!button || button.disabled) return;
    if (button.dataset.consent) { closeConsent(button.dataset.consent === "yes"); return; }
    if (button.hasAttribute("data-open-hosting")) { closeConsent(false); send("workspace"); return; }
    if (button.hasAttribute("data-personalise")) { openPersonalise(); return; }
    if (button.hasAttribute("data-close-look")) { closePersonalise(); return; }
    if (button.hasAttribute("data-report-problem")) { openReport(button.dataset.reportProblem); return; }
    if (button.hasAttribute("data-close-report")) { closeReport(); return; }
    if (button.hasAttribute("data-own-keys")) { openOwnKeys(); return; }
    if (button.hasAttribute("data-open-projects")) { openProjects(); return; }
    if (button.hasAttribute("data-close-projects")) { closeProjects(); return; }
    if (button.dataset.openRecent) { send("open-recent", button.dataset.openRecent); closeProjects(); return; }
    if (button.closest("#projects") && button.dataset.command === "folder") closeProjects();
    if (button.hasAttribute("data-close-own-keys")) { closeOwnKeys(); return; }
    if (button.id === "own-key-remove") { send("own-key-remove", byId("own-key-provider").value); return; }
    if (button.dataset.resend) { submitCode(lastCodePrompt); return; }
    if (button.dataset.openChat) { send("open-chat", button.dataset.openChat); show("chat"); return; }
    if (button.dataset.forgetChat) { send("forget-chat", button.dataset.forgetChat); return; }
    if (button.dataset.openPage) { send("open-page", button.dataset.openPage); return; }
    if (button.dataset.openCode) {
      const id = button.dataset.openCode;
      const open = () => { send("open-code-session", id); show("code"); };
      if (state.codexConsented) open(); else askConsent("code", allowProvider => { send("codex-consent", allowProvider); open(); });
      return;
    }
    if (copyValues.has(button)) { copyText(button); return; }
    if (button.dataset.detach !== undefined) { send("chat-detach", Number(button.dataset.detach)); return; }
    if (button.dataset.editLast !== undefined) {
      const last = [...(state.chat?.messages || [])].reverse().find(message => message.me);
      if (!last) return;
      const box = byId("chat-prompt");
      box.value = last.text.split("\n\n[Attached file: ")[0];
      if (!state.chat.messages.at(-1)?.text.startsWith("\u26a0")) send("chat-edit");
      box.focus();
      return;
    }
    if (button.dataset.styleChoice || button.dataset.modeChoice || button.dataset.artChoice || button.dataset.viewChoice) {
      const [style, mode, art, view] = theme.split("-");
      const next = [button.dataset.styleChoice || style, button.dataset.modeChoice || mode, button.dataset.artChoice || art,
        button.dataset.viewChoice || view].join("-");
      applyTheme(next);
      send("theme", next);
      return;
    }
    const { command, tab: target, app, appAction, appId, filter: nextFilter, suggest } = button.dataset;
    if (button.id === "account-button") {
      menu.hidden = !menu.hidden;
      button.setAttribute("aria-expanded", String(!menu.hidden));
    } else if (button.id === "setup-go" && !command) {
      show("code");
    } else if (command === "opencode" && state?.selectedModel && state.selectedModel !== "Private local Qwen") {
      askConsent("hosted", () => { send("opencode-consent"); send("opencode"); });
    } else if (command && command !== "chat-prompt") {
      send(command, command === "sign-in" ? byId("remember").checked : undefined);
      if (button.dataset.thenTab && state?.signedIn) show(button.dataset.thenTab);
    } else if (target && state?.signedIn) {
      show(target);
    } else if (nextFilter) {
      filter = nextFilter;
      for (const other of document.querySelectorAll("[data-filter]")) other.setAttribute("aria-pressed", String(other === button));
      selected = "";
      renderApps();
    } else if (button.dataset.homeAsk) {
      byId("home-ask-input").value = button.dataset.homeAsk;
      byId("home-ask-input").focus();
    } else if (button.dataset.ask) {
      byId("chat-prompt").value = button.dataset.ask;
      byId("chat-prompt").focus();
    } else if (command === "chat-prompt") {
      return;
    } else if (suggest) {
      if (button.dataset.submit) { submitCode(suggest); return; }
      byId("codex-prompt").value = suggest;
      byId("codex-prompt").focus();
    } else if (app) {
      selected = app;
      renderApps();
      if (matchMedia("(max-width: 860px)").matches) byId("details").focus();
    } else if (appAction === "open" && appId === "opencode") {
      // Opened from here, OpenCode would start on its own free model. Send people to the
      // TTA-connected launch instead.
      show("code");
      const more = byId("code-more");
      if (more) { more.open = true; more.scrollIntoView({ behavior: "smooth", block: "start" }); }
      byId("model")?.focus();
      toast("Choose a model, then click Open OpenCode to use OpenCode on your TTA account.");
    } else if (appAction && appId) {
      send("app", { id: appId, action: appAction });
    }
  });
  document.addEventListener("keydown", event => {
    if (!byId("report").hidden && event.key === "Escape") { event.preventDefault(); closeReport(); return; }
    if (!byId("own-keys").hidden && event.key === "Escape") { event.preventDefault(); closeOwnKeys(); return; }
    if (!byId("projects").hidden && event.key === "Escape") { event.preventDefault(); closeProjects(); return; }
    if (!byId("personalise").hidden) {
      if (event.key === "Escape") { event.preventDefault(); closePersonalise(); }
      else if (event.key === "Tab") {
        const buttons = [...byId("personalise").querySelectorAll("button")];
        const index = buttons.indexOf(document.activeElement);
        event.preventDefault();
        buttons[(index + (event.shiftKey ? buttons.length - 1 : 1) + buttons.length) % buttons.length].focus();
      }
      return;
    }
    if (!byId("consent").hidden) {
      if (event.key === "Escape") { event.preventDefault(); closeConsent(false); }
      else if (event.key === "Tab") {
        // Keep keyboard focus inside the dialog.
        const buttons = [...byId("consent").querySelectorAll("button,input")].filter(control => !control.closest("[hidden]"));
        const index = buttons.indexOf(document.activeElement);
        event.preventDefault();
        buttons[(index + (event.shiftKey ? buttons.length - 1 : 1)) % buttons.length].focus();
      }
      return;
    }
    if (event.key === "Escape" && !byId("account-menu").hidden) {
      byId("account-menu").hidden = true;
      byId("account-button").setAttribute("aria-expanded", "false");
      byId("account-button").focus();
    }
  });
  /* Sends a Code request, asking for consent the first time. */
  let lastCodePrompt = "";
  function submitCode(prompt) {
    if (!state || state.codex?.running || !state.controls?.["coding-prompt"]) return;
    const go = () => { lastCodePrompt = prompt; send("coding-prompt", prompt); byId("codex-prompt").value = ""; };
    if (state.codexConsented) go();
    else askConsent("code", allowProvider => { send("codex-consent", allowProvider); go(); });
  }
  /* Report a problem: a picture of the window is taken before the form appears. */
  let reportReturn = null;
  function openReport(text) {
    reportReturn = document.activeElement;
    send("problem-snapshot");
    byId("report-text").value = text ? "The portal showed: " + text + "\n\n" : "";
    byId("report-picture").checked = false;
    byId("report-send").checked = false;
    byId("report-send-row").hidden = !state?.reportInbox;
    byId("report-note").textContent = state?.reportInbox
      ? "The report is always saved on this PC, and its folder opens afterwards. It is sent to TTA only if you tick the box above. Reports include what you write, the portal's error log and, only if you tick it, the picture. They never include your files or chats, and TTA deletes them after 30 days."
      : "The report is saved on this PC only. Nothing is sent anywhere. Its folder opens afterwards so you can check it, delete the picture, or pass it to your TTA teacher or administrator.";
    setTimeout(() => { byId("report").hidden = false; byId("report-text").focus(); }, 250);
  }
  let projectsReturn = null;
  const SOURCE = { github: "from GitHub", copy: "copied", folder: "folder on this PC", recent: "folder on this PC" };
  function renderProjects() {
    const busy = Boolean(state?.projectBusy);
    byId("projects-busy").hidden = !busy;
    byId("clone-button").disabled = busy || Boolean(state?.codex?.running);
    const list = state?.recentProjects || [];
    byId("recent-projects-block").hidden = !list.length;
    byId("recent-projects").replaceChildren(...list.map(row => {
      const button = element("button");
      button.type = "button";
      button.dataset.openRecent = row.path;
      button.disabled = busy || Boolean(state?.codex?.running);
      button.append(element("strong", row.name), element("small", row.path + " · " + (SOURCE[row.source] || "")));
      return button;
    }));
  }
  function openProjects() {
    projectsReturn = document.activeElement;
    renderProjects();
    byId("projects").hidden = false;
    byId("clone-link").focus();
  }
  function closeProjects() {
    byId("projects").hidden = true;
    projectsReturn?.focus?.();
  }
  byId("clone-form").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted || state?.projectBusy) return;
    const link = byId("clone-link").value.trim();
    if (!/^(https?:\/\/(www\.)?github\.com\/|github\.com\/)?[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+/.test(link)) {
      byId("clone-link").setCustomValidity("Paste a GitHub link like https://github.com/owner/project");
      byId("clone-link").reportValidity();
      return;
    }
    send("clone-repo", link);
    byId("clone-link").value = "";
    closeProjects();
  });
  byId("clone-link").addEventListener("input", () => byId("clone-link").setCustomValidity(""));
  let ownKeysReturn = null;
  function renderOwnKeys() {
    const own = state?.ownKeys;
    byId("own-keys-button").hidden = !own;
    if (!own) { if (!byId("own-keys").hidden) closeOwnKeys(); return; }
    for (const name of ["openai", "anthropic"]) {
      const row = own[name] || {};
      byId("own-" + name + "-status").textContent = row.saved ? "· saved, uses " + (row.model || "?") : "· no key saved";
    }
    for (const radio of document.querySelectorAll("input[name=own-use]")) {
      radio.checked = radio.value === own.use;
      radio.disabled = radio.value !== "tta" && !own[radio.value]?.saved;
    }
    byId("own-key-remove").disabled = !own[byId("own-key-provider").value]?.saved;
  }
  function openOwnKeys() {
    ownKeysReturn = document.activeElement;
    byId("own-key-value").value = "";
    renderOwnKeys();
    byId("own-keys").hidden = false;
    document.querySelector("input[name=own-use]:checked")?.focus();
  }
  function closeOwnKeys() {
    byId("own-key-value").value = "";
    byId("own-keys").hidden = true;
    ownKeysReturn?.focus?.();
  }
  for (const radio of document.querySelectorAll("input[name=own-use]")) {
    radio.addEventListener("change", event => { if (event.isTrusted && radio.checked) send("own-key-use", radio.value); });
  }
  byId("own-key-provider").addEventListener("change", renderOwnKeys);
  byId("own-key-form").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted) return;
    const key = byId("own-key-value").value.trim();
    if (!key) return;
    send("own-key-save", { provider: byId("own-key-provider").value, key });
    byId("own-key-value").value = "";
  });
  function closeReport() {
    byId("report").hidden = true;
    reportReturn?.focus?.();
  }
  byId("report-form").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted) return;
    send("report-problem", { text: byId("report-text").value.slice(0, 4000), picture: byId("report-picture").checked, send: byId("report-send").checked });
    closeReport();
  });
  byId("codex-form").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted || !state || state.codex?.running) return;
    const field = byId("codex-prompt");
    const prompt = field.value.trim();
    if (!prompt || new TextEncoder().encode(prompt).length > 8000) {
      field.setCustomValidity("Use a shorter request, up to 8,000 characters.");
      field.reportValidity();
      return;
    }
    submitCode(prompt);
  });
  byId("codex-prompt").addEventListener("keydown", event => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); byId("codex-form").requestSubmit(); }
  });
  byId("toast-close").addEventListener("click", () => toast(""));
  byId("code-model-select").addEventListener("change", event => { if (event.isTrusted) send("own-key-use", event.target.value); });
  byId("chat-form").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted || !state?.controls?.["chat-prompt"] || chatRetrySeconds() > 0) return;
    const field = byId("chat-prompt");
    const prompt = field.value.trim();
    if (!prompt || new TextEncoder().encode(prompt).length > 8000) {
      field.setCustomValidity("Use a shorter question, up to 8,000 characters.");
      field.reportValidity();
      return;
    }
    sendChat(prompt);
  });
  function sendChat(prompt) {
    if (state.chatConsented) send("chat-prompt", prompt);
    else askConsent("chat", allowProvider => { send("chat-consent", allowProvider); send("chat-prompt", prompt); });
  }
  byId("home-ask").addEventListener("submit", event => {
    event.preventDefault();
    if (!event.isTrusted) return;
    const field = byId("home-ask-input");
    const prompt = field.value.trim();
    if (!prompt) { show("chat"); return; }
    if (!state?.controls?.["chat-prompt"]) { show("chat"); byId("chat-prompt").value = prompt; return; }
    field.value = "";
    show("chat");
    // A question from Home starts its own chat instead of joining the one left open.
    if ((state?.chat?.messages || []).length && !state.chat.running) send("chat-clear");
    // Kept in the box only while the notice is up, so Not now does not lose the question.
    byId("chat-prompt").value = state.chatConsented ? "" : prompt;
    sendChat(prompt);
  });
  byId("chat-prompt").addEventListener("keydown", event => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); byId("chat-form").requestSubmit(); }
  });
  byId("chat-prompt").addEventListener("input", event => event.target.setCustomValidity(""));
  byId("codex-prompt").addEventListener("input", event => event.target.setCustomValidity(""));
  byId("search").addEventListener("input", () => state?.signedIn && renderApps());
  byId("project").addEventListener("change", () => send("project", byId("project").value));
  byId("model").addEventListener("change", () => send("model", byId("model").value));
  for (const button of document.querySelectorAll("[data-command]")) button.disabled = true;
  send("ready");
})();

document.addEventListener("click", event => {
  if (!event.isTrusted || !event.target.closest || !event.target.closest("#code-more-open")) return;
  const more = document.getElementById("code-more");
  if (!more) return;
  more.open = true;
  more.scrollIntoView({ behavior: "smooth", block: "start" });
});
