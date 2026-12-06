'use strict';
const { app, BrowserWindow, ipcMain, shell, screen, Menu } = require('electron');
const path = require('path');
const fs = require('fs');

// Only one Sniddl window at a time: launching again focuses the open one.
if (!app.requestSingleInstanceLock()) { app.quit(); }

const stateFile = () => path.join(app.getPath('userData'), 'window-state.json');
function loadState() {
  try { return JSON.parse(fs.readFileSync(stateFile(), 'utf8')); } catch { return {}; }
}
function saveState(win) {
  if (!win || win.isDestroyed()) return;
  const s = { bounds: win.getNormalBounds(), maximized: win.isMaximized(), onTop: win.isAlwaysOnTop() };
  try { fs.writeFileSync(stateFile(), JSON.stringify(s)); } catch {}
}
function visibleOnSomeScreen(b) {
  return screen.getAllDisplays().some(d => {
    const a = d.workArea;
    return b.x + 100 > a.x && b.y + 50 > a.y && b.x < a.x + a.width - 100 && b.y < a.y + a.height - 50;
  });
}

let win = null;
function createWindow() {
  const st = loadState();
  const bounds = st.bounds && visibleOnSomeScreen(st.bounds) ? st.bounds : { width: 460, height: 760 };
  win = new BrowserWindow({
    ...bounds,
    minWidth: 340, minHeight: 400,
    title: 'Sniddl',
    backgroundColor: '#0f1115',
    icon: path.join(__dirname, 'build', 'icon.png'),
    autoHideMenuBar: true,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      autoplayPolicy: 'no-user-gesture-required', // alert sounds can play before you click anything
    },
  });
  Menu.setApplicationMenu(null);
  if (st.maximized) win.maximize();
  if (st.onTop) win.setAlwaysOnTop(true, 'floating');
  win.once('ready-to-show', () => win.show());

  // Links (profiles, URLs in chat) open in the user's normal browser, never inside the app.
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) shell.openExternal(url);
    return { action: 'deny' };
  });
  win.webContents.on('will-navigate', (e, url) => {
    if (url !== win.webContents.getURL()) { e.preventDefault(); if (/^https?:\/\//i.test(url)) shell.openExternal(url); }
  });
  // Ctrl+R reload and Ctrl+Shift+I devtools still work without a menu bar
  win.webContents.on('before-input-event', (e, input) => {
    if (input.type !== 'keyDown') return;
    if (input.control && !input.shift && input.key.toLowerCase() === 'r') { win.webContents.reload(); e.preventDefault(); }
    if (input.control && input.shift && input.key.toLowerCase() === 'i') { win.webContents.toggleDevTools(); e.preventDefault(); }
  });

  let saveTimer;
  const queueSave = () => { clearTimeout(saveTimer); saveTimer = setTimeout(() => saveState(win), 400); };
  win.on('resize', queueSave); win.on('move', queueSave);
  win.on('close', () => saveState(win));
  win.on('always-on-top-changed', (_e, on) => win.webContents.send('pin-changed', on));

  win.loadFile(path.join(__dirname, 'app', 'index.html'));
}

ipcMain.handle('pin:get', () => !!win && win.isAlwaysOnTop());
ipcMain.handle('pin:set', (_e, on) => {
  if (!win) return false;
  win.setAlwaysOnTop(!!on, 'floating');
  saveState(win);
  return win.isAlwaysOnTop();
});

app.on('second-instance', () => { if (win) { if (win.isMinimized()) win.restore(); win.focus(); } });
app.whenReady().then(() => {
  createWindow();
  require('./updater').setup(() => win);
});
app.on('window-all-closed', () => app.quit());
