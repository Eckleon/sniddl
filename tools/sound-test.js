// Sound alert test (volume 0, so nothing is audible): checks the 5 sounds load,
// counts alerts for "every message" vs "mentions", and screenshots the Sound settings.
// Run: node_modules\.bin\electron tools\sound-test.js
const path = require('path');
const fs = require('fs');
const os = require('os');
const { app, BrowserWindow } = require('electron');
const outDir = path.join(os.tmpdir(), 'sniddl-smoke');
fs.mkdirSync(outDir, { recursive: true });
app.setPath('userData', path.join(outDir, 'userdata-sound'));
app.getVersion = () => require('../package.json').version;
require(path.join(__dirname, '..', 'main.js'));
const wait = ms => new Promise(r => setTimeout(r, ms));

app.whenReady().then(async () => {
  try {
    await wait(2500);
    const win = BrowserWindow.getAllWindows()[0];
    const q = js => win.webContents.executeJavaScript(js);
    await q(`
      window.__plays = [];
      const orig = HTMLMediaElement.prototype.play;
      HTMLMediaElement.prototype.play = function(){ const p = orig.call(this); const n = this.src.split('/').pop();
        p.then(() => __plays.push('ok:' + n)).catch(e => __plays.push('err:' + e.name)); return p; };
      settings.volume = 0; 1`);
    const loaded = await q(`Promise.all(SOUNDS.map(s => new Promise(r => { const a = soundEls[s.id];
      if (a.readyState >= 3) return r(s.id + ':ok'); a.addEventListener('canplaythrough', () => r(s.id + ':ok'), {once:true});
      a.addEventListener('error', () => r(s.id + ':ERROR'), {once:true}); setTimeout(() => r(s.id + ':timeout'), 4000); })))`);
    // Every message, busy channel, 10 s
    await q(`settings.soundWhen = 'all'; settings.sound = 'pop'; openChannel('xqc'); 1`);
    await wait(12000);
    const every = await q(`({plays: __plays.length, errors: __plays.filter(p => p.startsWith('err')).length, msgs: document.querySelectorAll('.chat .msg').length, sample: __plays.slice(0,2)})`);
    // Mentions only: should stay silent unless someone says the (made-up) name
    await q(`__plays = []; window.__alerts = []; const oa = alertFor; alertFor = lvl => { __alerts.push(lvl + ':' + settings.soundWhen); return oa(lvl); }; settings.soundWhen = 'mentions'; settings.username = 'zz_nobody_zz'; 1`);
    await wait(6000);
    const mentionsOnly = await q(`({plays: __plays.slice(), alerts: __alerts.filter(a => !a.startsWith('1:')).slice(0, 10), total: __alerts.length})`);
    // Mute button
    const mute = await q(`document.getElementById('soundBtn').click(); const a = !soundsActive(); document.getElementById('soundBtn').click(); ({mutedAfterClick: a, onAfterSecondClick: soundsActive()})`);
    await q(`settings.soundWhen = 'mentions'; settings.sound = 'chime'; settings.volume = 0.6; renderSoundUi(); openDrawer(); document.querySelector('#drawer .drawer-body').scrollTop = 0; 1`);
    win.setSize(900, 760); await wait(600);
    fs.writeFileSync(path.join(outDir, 'sound-settings.png'), (await win.webContents.capturePage()).toPNG());
    console.log('RESULT', JSON.stringify({ loaded, every, mentionsOnly, mute }));
  } catch (e) { console.log('ERROR', e && e.stack); }
  app.exit(0);
});
