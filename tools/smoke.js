// Smoke test: boots the real app, opens a busy channel, tries pin + update UI, saves a screenshot, quits.
// Run: node_modules\.bin\electron tools\smoke.js   (add SNIDDL_UPDATE_TEST=1 to also check the update feed)
const path = require('path');
const fs = require('fs');
const os = require('os');
const { app, BrowserWindow } = require('electron');
const outDir = path.join(os.tmpdir(), 'sniddl-smoke');
fs.mkdirSync(outDir, { recursive: true });
app.setPath('userData', path.join(outDir, 'userdata'));
// Launched as tools/smoke.js, Electron would report its own version; use Sniddl's (or a fake one to test updates).
app.getVersion = () => process.env.SNIDDL_FAKE_VERSION || require('../package.json').version;
require(path.join(__dirname, '..', 'main.js'));
const wait = ms => new Promise(r => setTimeout(r, ms));

app.whenReady().then(async () => {
  try {
    await wait(2500);
    const win = BrowserWindow.getAllWindows()[0];
    const wc = win.webContents;
    const q = js => wc.executeJavaScript(js);
    const pre = await q(`({desktop: !!(window.sniddl && window.sniddl.desktop), updatesSection: !document.getElementById('updateSection').hidden, version: document.getElementById('verText').textContent})`);
    await q(`openChannel('xqc'); 1`);
    await wait(12000);
    const stats = await q(`({msgs: document.querySelectorAll('.chat .msg').length, emotes: document.querySelectorAll('.chat .emote').length, status: document.querySelector('#status .stext').textContent})`);
    await q(`document.getElementById('pinBtn').click(); 1`); await wait(400);
    const pinned = win.isAlwaysOnTop();
    await q(`document.getElementById('pinBtn').click(); 1`); await wait(300);
    let update = null;
    if (process.env.SNIDDL_UPDATE_TEST) {
      update = await q(`window.sniddl.updates.check()`);
      if (update && update.state === 'available' && process.env.SNIDDL_UPDATE_DOWNLOAD) {
        await q(`window.sniddl.updates.download()`);
        update = await q(`window.sniddl.updates.info().then(i => i.status)`);
      }
      await wait(500);
      update.banner = await q(`document.getElementById('updateBar').classList.contains('show') ? document.getElementById('updateBar').textContent : null`);
    }
    fs.writeFileSync(path.join(outDir, 'smoke.png'), (await wc.capturePage()).toPNG());
    console.log('RESULT', JSON.stringify({ pre, stats, pinned, unpinned: !win.isAlwaysOnTop(), update }));
  } catch (e) {
    console.log('ERROR', e && e.stack);
  }
  app.exit(0);
});
