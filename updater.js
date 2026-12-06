'use strict';
// In-app updates from GitHub Releases.
// Installed copies download the new installer and restart into it.
// The portable .exe can't replace itself, so it opens the download page instead.
const { app, ipcMain, shell } = require('electron');
const { autoUpdater } = require('electron-updater');
const pkg = require('./package.json');

const feed = (pkg.build && pkg.build.publish) || {};
const configured = feed.provider === 'github' && feed.owner && feed.repo;
const releasesUrl = configured ? `https://github.com/${feed.owner}/${feed.repo}/releases/latest` : null;
const isPortable = !!process.env.PORTABLE_EXECUTABLE_DIR;
// Updates only run in a built copy. SNIDDL_UPDATE_TEST lets a dev run talk to the real feed.
const active = configured && (app.isPackaged || !!process.env.SNIDDL_UPDATE_TEST);

const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
let getWin = () => null;
let status = { state: active ? 'idle' : (configured ? 'dev' : 'unconfigured') };
let checking = null;

function send(next) {
  status = next;
  const w = getWin();
  if (w && !w.isDestroyed()) w.webContents.send('update-status', status);
}

function friendlyError(err, phase) {
  const m = String((err && err.message) || err || '');
  if (/404|No published versions|latest\.yml/i.test(m)) return "No updates have been published yet.";
  if (/ENOTFOUND|ECONNREFUSED|ETIMEDOUT|net::|ENETUNREACH|EAI_AGAIN/i.test(m)) return "Couldn't reach the update server. Check your internet connection.";
  if (/sha512|checksum/i.test(m)) return 'The download was damaged. Please try again.';
  return phase === 'download' ? "The update couldn't be downloaded. Please try again." : "Couldn't check for updates right now.";
}

function check() {
  if (!active) return Promise.resolve(status);
  if (checking) return checking;
  checking = autoUpdater.checkForUpdates()
    .catch(err => send({ state: 'error', phase: 'check', message: friendlyError(err) }))
    .finally(() => { checking = null; });
  return checking;
}

function setup(winGetter) {
  getWin = winGetter;

  ipcMain.handle('update:info', () => ({ version: app.getVersion(), portable: isPortable, active, releasesUrl, status }));
  ipcMain.handle('update:check', () => check().then(() => status));
  ipcMain.handle('update:download', () => {
    if (!active) return status;
    if (isPortable) { shell.openExternal(releasesUrl); return status; }
    send({ state: 'downloading', percent: 0, version: status.version });
    return autoUpdater.downloadUpdate()
      .then(() => status)
      .catch(err => { send({ state: 'error', phase: 'download', message: friendlyError(err, 'download'), version: status.version }); return status; });
  });
  ipcMain.handle('update:install', () => {
    if (status.state !== 'downloaded') return false;
    setImmediate(() => autoUpdater.quitAndInstall(true, true)); // silent install, then reopen Sniddl
    return true;
  });

  if (!active) return;

  autoUpdater.autoDownload = false;          // the user decides when to download
  autoUpdater.autoInstallOnAppQuit = true;   // a downloaded update also installs on next quit
  autoUpdater.allowPrerelease = false;
  if (!app.isPackaged) autoUpdater.forceDevUpdateConfig = true;
  autoUpdater.setFeedURL({ provider: 'github', owner: feed.owner, repo: feed.repo });

  autoUpdater.on('checking-for-update', () => send({ state: 'checking' }));
  autoUpdater.on('update-available', info => send({ state: 'available', version: info.version, portable: isPortable }));
  autoUpdater.on('update-not-available', () => send({ state: 'none', version: app.getVersion() }));
  autoUpdater.on('download-progress', p => send({ state: 'downloading', percent: Math.round(p.percent || 0), version: status.version }));
  autoUpdater.on('update-downloaded', info => send({ state: 'downloaded', version: info.version }));
  autoUpdater.on('error', err => {
    if (status.state === 'downloading') send({ state: 'error', phase: 'download', message: friendlyError(err, 'download'), version: status.version });
  });

  // Quietly check shortly after start-up, then every few hours.
  setTimeout(check, 8000);
  setInterval(check, CHECK_EVERY_MS);
}

module.exports = { setup };
