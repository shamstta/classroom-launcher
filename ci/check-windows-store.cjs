// Optional browser acceptance. Requires Playwright with Chromium. No accounts or API calls.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');

const repo = path.resolve(__dirname, '..');
const output = process.argv[2] && path.resolve(process.argv[2]);
const origin = 'https://classroom.test';
const apps = [
  ['opencode', 'OpenCode', 'Build and test coding projects'],
  ['vscode', 'Visual Studio Code', 'Write and debug code'],
  ['blender', 'Blender', 'Model and animate in 3D'],
  ['arduino', 'Arduino IDE', 'Program microcontrollers'],
  ['processing', 'Processing', 'Create sketches and graphics'],
  ['godot', 'Godot', 'Build games'],
  ['codex', 'Codex', 'Work on a local coding project'],
].map(([id, name, description], index) => ({
  id, name, description, icon: id, installed: index === 0, member: index === 0,
  version: index === 0 ? '2.4.5' : null, latest: index === 0 ? '2.4.6' : null, update: index === 0,
}));
const assets = new Map([
  ['/', 'src/classroom_web/index.html'], ['/classroom.css', 'src/classroom_web/classroom.css'],
  ['/classroom.js', 'src/classroom_web/classroom.js'], ['/brand.png', 'assets/tta-logo.png'],
  ...apps.map(app => ['/icons/' + app.id + '.png', 'assets/apps/' + app.id + '.png']),
]);
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'application/javascript', '.png': 'image/png' };
const signedOut = {
  version: '0.1.5', signedIn: false, sharedOnly: true, account: '', folder: '', apps: [],
  projects: [], models: [], canApps: false, canSelectProject: false, canSelectModel: false,
  controls: { 'sign-in': true, changelog: true, help: true }, status: 'Sign in with your enrolled Google account.',
};
async function snapshot(page, name) {
  if (output) await page.screenshot({ path: path.join(output, name + '.png'), animations: 'disabled' });
}
async function signedInChecks(page, role) {
  const name = role === 'Student' ? 'Demo Student' : 'Demo Teacher';
  const id = role === 'Student' ? 'S17' : null;
  const project = 'practice-project';
  const state = {
    ...signedOut, signedIn: true, sharedOnly: false, account: name, accountName: name, studentId: id,
    accountMode: role + ' · Private PC', hasWorkspace: true, canReviewStage: role === 'Staff', folder: 'Selected local project', apps, canApps: true,
    projects: [project], selectedProject: project, canSelectProject: true,
    models: ['Private local Qwen'], selectedModel: 'Private local Qwen', canSelectModel: false,
    setup: ['Google sign-in', 'Codex CLI', 'Approved workspace', 'Local folder', 'Coding session']
      .map((name, index) => ({name, complete: index !== 1 && index !== 4})), setupNext: 'Install / update Codex CLI',
    controls: { 'sign-out': true, refresh: true, workspace: true, stage: role === 'Staff', folder: true,
      'install-codex': true, 'close-codex': true,
      opencode: true, codex: true, changelog: true, help: true }, status: 'Choose a local folder for your approved project.',
  };
  const render = value => page.evaluate(data => window.renderClassroom(data), value);
  await render({...signedOut, sharedOnly:false, status:'Restoring your saved sign-in…', controls:{...signedOut.controls, 'sign-in':false}});
  assert.equal(await page.getByRole('button',{name:/Continue with Google/}).isEnabled(), false);
  const priorSignIns = await page.evaluate(() => fixtureMessages.filter(m => m.type === 'sign-in').length);
  await render(state);
  assert.equal(await page.evaluate(() => fixtureMessages.filter(m => m.type === 'sign-in').length),priorSignIns);
  const rail = page.locator('.rail');
  const list = page.locator('#app-list');
  const details = page.locator('#details');
  const store = page.getByRole('button', {name: 'TTA Store', exact: true});
  const library = page.getByRole('button', {name: 'My Library', exact: true});
  assert.match(await rail.innerText(), new RegExp(name));
  if (id) assert.match(await rail.innerText(), /S17/);
  assert.equal(await list.locator('li').count(), 7);
  const geometry = await page.evaluate(() => {
    const box = selector => {
      const {x,y,width,height,right,bottom} = document.querySelector(selector).getBoundingClientRect();
      return {x,y,width,height,right,bottom};
    };
    return { rail: box('.rail'), list: box('#app-list'), last: box('#app-list li:last-child'),
      tabs: box('nav'), details: box('#details'), overflow: document.documentElement.scrollWidth > innerWidth };
  });
  assert(!geometry.overflow && geometry.rail.x < 4 && geometry.rail.width >= 195 && geometry.rail.width <= 245);
  assert(geometry.rail.height >= 670 && geometry.tabs.y < 155 && geometry.details.y < 160);
  assert(geometry.list.x >= geometry.rail.right && geometry.details.x > geometry.list.x + 360);
  assert(geometry.last.bottom <= 690 && geometry.last.bottom <= geometry.list.bottom + 2);
  await snapshot(page, 'windows-' + role.toLowerCase() + '-1016x705');
  const row = title => list.locator('li').filter({ hasText: title });
  const lastMessage = () => page.evaluate(() => window.fixtureMessages.at(-1));
  const targeted = row('Arduino IDE').getByRole('button', {name: /details/i});
  await targeted.focus();
  await page.keyboard.press('Enter');
  assert.match(await details.innerText(), /Arduino IDE/);
  await row('OpenCode').getByRole('button', { name: 'Open OpenCode', exact:true }).click();
  assert.deepEqual(await lastMessage(), {type:'app',value:{id:'opencode',action:'open'}});
  await library.click();
  assert.equal(await list.locator('li').count(), 1);
  await store.click();
  await page.locator('#search').fill('graphics');
  assert.equal(await list.locator('li').count(), 1);
  await page.locator('#search').fill('');
  await page.getByRole('button', {name:'Refresh apps'}).click();
  assert.equal((await lastMessage()).type, 'refresh');
  const stage = rail.locator('[data-command=stage]');
  assert.equal(await stage.isVisible(), role === 'Staff');
  if (role === 'Staff') {
    await stage.click();
    assert.equal((await lastMessage()).type, 'stage');
  }
  await rail.getByRole('button', {name:'Open pilot workspace'}).click();
  assert.equal((await lastMessage()).type, 'workspace');
  await rail.getByRole('button', {name:'Coding setup…'}).click();
  assert.equal(await page.getByRole('progressbar').getAttribute('value'), '3');
  const fallback = page.locator('#opencode-fallback');
  assert.equal(await fallback.evaluate(node => node.open), false);
  await fallback.locator('summary').click();
  assert.equal(await fallback.evaluate(node => node.open), true);
  await fallback.locator('summary').click();
  assert.match(await page.locator('#coding-steps').innerText(), /✓ Google sign-in/);
  await page.getByRole('button', {name:'Install / update Codex CLI'}).click();
  assert.equal((await lastMessage()).type, 'install-codex');
  await render({...state, componentProgress:'Downloading Codex CLI… 40%'});
  assert.match(await page.locator('#components-progress').innerText(), /40%/);
  await snapshot(page, 'windows-setup-' + role.toLowerCase());
  await page.getByRole('button', {name:'Choose local folder…'}).click();
  assert.equal((await lastMessage()).type, 'folder');
  await page.getByRole('button', {name:'Open Codex with TTA AI'}).click();
  assert.equal((await lastMessage()).type, 'codex');
  const codex = {folder:'Local test folder', output:'Ready for requests', running:false};
  await render({...state, codex});
  await page.locator('#codex-prompt').fill('Run the booking tests.');
  await page.getByRole('button', {name:'Send', exact:true}).click();
  assert.deepEqual(await lastMessage(), {type:'coding-prompt',value:'Run the booking tests.'});
  await render({...state, codex:{...codex, running:true, output:'Running a local command…'}});
  assert.equal(await page.getByRole('button', {name:'Send',exact:true}).isEnabled(), false);
  await render({...state, codex:{...codex, output:'3 tests passed'}});
  await snapshot(page, 'windows-codex-' + role.toLowerCase());
  await render({...state, codex:{...codex, output:'Sign-in expired.', restorePrompt:'Run the booking tests.'}});
  assert.equal(await page.locator('#codex-prompt').inputValue(), 'Run the booking tests.');
  await page.getByRole('button', {name:'Close coding session'}).click();
  assert.equal((await lastMessage()).type, 'close-codex');
  await render(state);
  await store.click();
  await page.setViewportSize({width:390,height:844});
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
  await snapshot(page, 'windows-narrow-' + role.toLowerCase());
  await rail.getByRole('button', {name:/sign out/i}).click();
  assert.equal((await lastMessage()).type, 'sign-out');
  await render(signedOut);
  assert(!await rail.isVisible() && !(await rail.textContent()).includes(name));
  assert.equal(await list.locator('li').count(), 0);
  await page.setViewportSize({width:1016,height:705});
  return geometry;
}
async function studentChatChecks(page) {
  const project = 'fixture-project';
  const signedIn = {
    ...signedOut, signedIn: true, role: 'student', accountName: 'Fixture Student',
    selectedProject: project, projects: [project], chatConsented: true, chatMatchesProject: true,
    controls: {'chat-prompt': true, 'chat-retry': true},
    chat: {generation: 1, messages: [], partial: '', running: false},
  };
  const render = value => page.evaluate(data => window.renderClassroom(data), value);
  const submissions = () => page.evaluate(() => fixtureMessages.filter(message => message.type === 'chat-prompt'));
  await render(signedIn);
  await page.locator('[data-tab="chat"]').click();
  const composer = page.locator('#chat-prompt');
  const send = page.locator('#chat-send');
  const hint = page.locator('#chat-hint');
  const question = 'Explain what a loop is.';
  await composer.fill(question);
  await send.click();
  assert.equal((await submissions()).at(-1).value, question);
  const sent = [{me: true, text: question}];
  await render({...signedIn, chat: {...signedIn.chat, running: true, messages: sent}});
  assert.match(await page.locator('#chat-log').innerText(), /TTA Auto is thinking/);
  const failed = {...signedIn, chat: {...signedIn.chat,
    messages: [...sent, {me: false, text: '⚠ You reached the private model’s short request limit.'}],
    retryUntilMs: Date.now() + 2300,
  }};
  const count = (await submissions()).length;
  await render(failed);
  assert.match(await hint.innerText(), /send again in \d+s/i);
  assert.equal(await send.isEnabled(), false);
  assert.equal(await page.getByRole('button', {name: /Retry/}).isEnabled(), false);
  assert.equal(await composer.isEditable(), true);
  await page.evaluate(() => document.documentElement.dataset.view = 'simple');
  await page.getByRole('button', {name: /Edit question/}).click();
  assert.equal(await composer.inputValue(), question);
  await composer.fill('Explain loops with a simple example.');
  await composer.press('Enter');
  assert.equal((await submissions()).length, count);
  await page.waitForFunction(() => !document.getElementById('chat-send').disabled);
  assert.equal((await submissions()).length, count);
  assert.equal(await composer.inputValue(), 'Explain loops with a simple example.');
  await snapshot(page, 'windows-student-chat-ready');

  // A new conversation, a different workspace, or a signed-out account must
  // not inherit a draft or show the prior conversation's timer.
  await render({...failed, chat: {...failed.chat, retryUntilMs: Date.now() + 60_000}});
  await snapshot(page, 'windows-student-chat-cooldown');
  await render({...failed, selectedProject: 'other-project', chatMatchesProject: false});
  assert.equal(await composer.inputValue(), '');
  assert.doesNotMatch(await hint.innerText(), /send again in/);
  await render({...signedIn, chat: {...signedIn.chat, generation: 2}});
  await composer.fill('Fixture draft');
  await render(signedOut);
  assert.equal(await composer.inputValue(), '');
}
async function answerChecks(page, role, view) {
  const source = '  function example() {\n\nRunning a local command…\n\n\treturn 42;  \n  }\n';
  const unsafe = '\t<img src=x onerror="window.fixtureInjected = true">\r\n  ```\r\n\r\n\t<style>body {display:none}</style>\r\n';
  const answer = 'Surrounding explanation\n```javascript\n' + source + '```\n\n' +
    '````html\r\n' + unsafe + '````\r\nClosing explanation.';
  const question = 'Show two examples.';
  const project = 'fixture-project';
  const state = {
    ...signedOut, signedIn: true, role: role.toLowerCase(), accountMode: role, accountName: 'Fixture User',
    folder: 'Selected project', selectedProject: project, projects: [project],
    chatConsented: true, chatMatchesProject: true, codexConsented: true,
    ready: {tools: true, project: true, folder: true},
    controls: {'chat-prompt': true, 'chat-retry': true, 'coding-prompt': true},
    chat: {generation: 2, messages: [], partial: '', running: false},
    codex: {folder: 'Selected project', output: '', running: false},
  };
  const setAnswer = (text, failure = false) => page.evaluate(data => window.renderClassroom(data), view === 'chat' ? {
    ...state, chat: {...state.chat, messages: [{me: true, text: question}, {me: false, text: failure ? '⚠ ' + text : text}]},
  } : {...state, codex: {...state.codex, output: 'You: ' + question + '\n\n' + text}});
  await page.evaluate(data => window.renderClassroom(data), state);
  await page.locator('.tabs [data-tab="' + view + '"]').click();
  if (view === 'code') {
    await page.locator('#codex-prompt').fill(question);
    await page.locator('#codex-send').click();
    assert.equal(await page.evaluate(() => fixtureMessages.at(-1).type), 'coding-prompt');
  }
  await page.evaluate(() => {
    window.fixtureClipboard = [];
    window.fixtureCopyMode = 'success';
    Object.defineProperty(navigator, 'clipboard', {configurable: true, value: {
      writeText(text) {
        if (fixtureCopyMode !== 'success') return Promise.reject(new Error('fixture: denied'));
        fixtureClipboard.push(text);
        return Promise.resolve();
      },
    }});
    document.execCommand = command => {
      if (command !== 'copy' || fixtureCopyMode !== 'fallback') return false;
      const transfer = new DataTransfer();
      const copied = !document.dispatchEvent(new ClipboardEvent('copy', {cancelable: true, clipboardData: transfer}));
      if (copied) fixtureClipboard.push(transfer.getData('text/plain'));
      return copied;
    };
  });
  await setAnswer(answer);
  const log = page.locator(view === 'chat' ? '#chat-log' : '#transcript');
  const buttons = log.locator('.code-copy');
  assert.equal(await buttons.count(), 2);
  assert.equal(await log.locator('pre code').nth(0).textContent(), source);
  assert.equal(await log.locator('pre code').nth(1).textContent(), unsafe);
  assert.equal(await log.locator('img, style, .activity').count(), 0);
  assert.equal(await page.evaluate(() => window.fixtureInjected), undefined);
  await buttons.nth(0).click();
  await buttons.nth(0).filter({hasText: 'Copied ✓'}).waitFor();
  await buttons.nth(1).focus();
  await page.keyboard.press('Enter');
  await buttons.nth(1).filter({hasText: 'Copied ✓'}).waitFor();
  await log.getByRole('button', {name: 'Copy', exact: true}).click();
  assert.deepEqual(await page.evaluate(() => fixtureClipboard), [source, unsafe, answer]);
  await page.evaluate(() => { fixtureCopyMode = 'fallback'; });
  await buttons.nth(1).click();
  assert.deepEqual(await page.evaluate(() => fixtureClipboard.at(-1)), unsafe);
  await page.evaluate(() => { fixtureCopyMode = 'failed'; });
  await buttons.nth(0).click();
  await buttons.nth(0).filter({hasText: 'Copy failed'}).waitFor();
  await buttons.nth(0).filter({hasText: 'Copy code'}).waitFor();
  assert.equal(await page.evaluate(() => fixtureClipboard.length), 4);
  await snapshot(page, 'windows-' + role.toLowerCase() + '-' + view + '-copy-code');

  const submissions = () => page.evaluate(() => fixtureMessages.filter(message =>
    ['chat-prompt', 'chat-retry', 'coding-prompt'].includes(message.type)).length);
  const before = await submissions();
  for (const text of [
    'TTA AI could not confirm this request. The outcome and any charge are unknown. Check Usage.',
    'TTA AI could not confirm this request because the gateway timed out. The outcome and any charge are unknown. Check Usage.',
    'TTA AI could not confirm this request. The provider usage is unverified and the reservation remains held. Check Usage.',
    'The Classroom gateway could not complete the request. (The gateway said: “Provider usage is unverified. The reservation remains held.”)',
  ]) {
    await setAnswer(text, true);
    assert.match(await log.innerText(), /unknown|reservation remains held/i);
    assert.equal(await log.getByRole('button', {name: /retry|send it again|continue in smaller steps/i}).count(), 0);
    assert.equal(await log.getByRole('button', {name: view === 'code' ? /report this problem/i : /edit question/i}).count(), 1);
  }
  assert.equal(await submissions(), before);
  await page.evaluate(data => window.renderClassroom(data), signedOut);
}
async function main() {
  if (output) fs.mkdirSync(output, {recursive: true});
  const browser = await chromium.launch({headless:true, executablePath:process.env.CHROMIUM_PATH || undefined});
  try {
    const page = await browser.newPage({viewport:{width:1016,height:705}});
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      const file = url.origin === origin && assets.get(url.pathname);
      if (!file) return route.abort();
      return route.fulfill({contentType:mime[path.extname(file)],body:fs.readFileSync(path.join(repo,file))});
    });
    await page.addInitScript(() => {
      window.fixtureMessages = [];
      window.ipc = {postMessage:message => window.fixtureMessages.push(JSON.parse(message))};
    });
    await page.goto(origin);
    await page.evaluate(data => window.renderClassroom(data), signedOut);
    assert.equal(await page.locator('#remember-row').isVisible(), false);
    await snapshot(page, 'windows-login');
    if (!process.env.TTA_CHAT_FIXTURE_ONLY) {
      for (const role of ['Student','Staff']) console.log(role, await signedInChecks(page,role));
      console.log('Both roles passed the desktop layout, delayed-model navigation, command, grant, narrow width and sign-out checks.');
    }
    await studentChatChecks(page);
    for (const role of ['Student', 'Staff']) {
      for (const view of ['chat', 'code']) await answerChecks(page, role, view);
    }
    assert.deepEqual(errors,[]);
    console.log('Student Chat passed running, cooldown, draft, no-replay, workspace and sign-out checks.');
    console.log('Both roles passed Chat and Code copy, clipboard-failure, and uncertain-usage renderer checks.');
  } finally { await browser.close(); }
}
main().catch(error => {console.error(error); process.exitCode = 1;});
